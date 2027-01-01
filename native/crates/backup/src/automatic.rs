//! Shared local-day recovery points for the native runtime and share import.
//! Only the scheduler rotates checkpoints, under the library and repository locks.
use crate::{
    automatic_policy::{self, Kind, Point},
    ensure, full, incremental, Failure, Result,
};
use chrono::{DateTime, Local, Utc};
use mathbank_core::{files, paths::Project};
use mathbank_storage::writer::Writer;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::HashSet, fs, io::ErrorKind, path::Path};
use uuid::Uuid;
mod store;
use store::{Record, Store};

const STORE_NAME: &str = "automatic-backup-v4";

/// Closed-library command. Running applications already own the OS lock.
pub fn tick(project: &Project) -> Result<Value> {
    mathbank_storage::native_library::verify(project).map_err(|_| Failure::Invalid)?;
    let _lock = mathbank_storage::RuntimeLock::acquire(project).map_err(|_| Failure::Invalid)?;
    run(project, Utc::now(), false)
}

/// The caller must hold the asset lifecycle guard for the whole operation.
pub fn scheduled(writer: &Writer) -> Result<Value> {
    run(writer.project(), Utc::now(), false)
}

/// Only share import may reuse a verified v3 point with documented missing
/// images. It must deliver these warnings even if a later import stage fails.
pub fn before_import(writer: &Writer) -> Result<Value> {
    run(writer.project(), Utc::now(), true)
}

fn run(project: &Project, now: DateTime<Utc>, import: bool) -> Result<Value> {
    let mut store = Store::open(project, now)?;
    let mut created = vec![];
    let today = now.with_timezone(&Local).date_naive();
    let existing = store
        .index
        .records
        .iter()
        .filter(|r| {
            r.kind == Kind::Incremental
                && r.published.with_timezone(&Local).date_naive() == today
                && (import || matches!(r.missing(), Ok(0)))
        })
        .min_by_key(|r| std::cmp::Reverse((matches!(r.missing(), Ok(0)), r.published)))
        .cloned();
    let reused = existing.is_some();
    let daily = if let Some(record) = existing {
        let temp = tempfile::tempdir_in(&store.root)?;
        let info = store
            .repo
            .materialize(&record.id, &temp.path().join("verify.zip"))?;
        record.check(&store.root)?;
        ensure(info["missing_upload_count"] == record.missing()?)?;
        record
    } else {
        let temp = tempfile::tempdir_in(&store.root)?;
        let archive = temp.path().join("daily.zip");
        let info = full::create(project, &archive, import)?;
        store.confirm()?;
        let prior = store
            .index
            .records
            .iter()
            .filter(|r| r.kind == Kind::Incremental)
            .max_by_key(|r| r.published)
            .map(|r| r.id.as_str());
        match store.repo.publish(&archive, prior) {
            Ok(id) => {
                let record = store.register(Kind::Incremental, id, now, &info)?;
                created.push(record.clone());
                record
            }
            Err(Failure::File(e))
                if !import
                    && store.index.plan(now)?.full_due
                    && !matches!(e.kind(), ErrorKind::InvalidData | ErrorKind::NotFound) =>
            {
                // Only an already verified complete archive is eligible. Never
                // retire an older point during an emergency fallback.
                store.confirm()?;
                let id = Uuid::new_v4();
                let target = store.root.join("full").join(format!("{id}.zip"));
                fs::hard_link(&archive, &target)?;
                files::sync_directory(target.parent().ok_or(Failure::Invalid)?)?;
                fs::remove_file(archive)?;
                let info = full::verify(&target)?;
                let record = store.register(Kind::Full, id, now, &info)?;
                return Ok(
                    json!({"created":[record],"daily_ready":false,"emergency_full":true,
                    "scheduler_installed":false,"deletions":0,"deleted_objects":0,
                    "retention_candidates":[],"backup_warnings":[{"message":"日增量写入失败，已核验并保留独立完整备份。"}]}),
                );
            }
            Err(e) => return Err(e),
        }
    };
    let mut deletions = 0;
    let mut objects = 0;
    if !import {
        if !store.index.retiring.is_empty() {
            deletions += store.index.retiring.len();
            objects += store.retire(true)?;
        }
        if let Some(i) = store.index.plan(now)?.promote {
            let source = &store.index.records[i];
            ensure(source.missing()? == 0)?;
            store.confirm()?;
            let id = Uuid::new_v4();
            let destination = store.root.join("full").join(format!("{id}.zip"));
            let info = store.repo.materialize(&source.id, &destination)?;
            source.check(&store.root)?;
            ensure(info["assets_complete"] == true)?;
            created.push(store.register(Kind::Full, id, source.published, &info)?);
        }
        let candidates = store.index.plan(now)?.retention_candidates;
        if !candidates.is_empty() {
            ensure(
                !candidates
                    .iter()
                    .any(|&i| store.index.records[i].id == daily.id),
            )?;
            deletions += candidates.len();
            store.prepare_retirement(&candidates)?;
            objects += store.retire(false)?;
        }
    }
    store.confirm()?;
    let missing = daily.missing()?;
    let warnings = if missing > 0 {
        vec![
            json!({"message":format!("当日备份有 {missing} 张引用图片缺失，恢复后需另行补齐。"),"missing_upload_count":missing}),
        ]
    } else {
        vec![]
    };
    Ok(
        json!({"created":created,"daily_ready":true,"reused_snapshot":reused,
        "backup":daily.id,"backup_path":format!(".system_generated/{STORE_NAME}/{}",daily.relative_path()),
        "backup_warnings":warnings,"retention_candidates":[],"deletions":deletions,
        "deleted_objects":objects,"scheduler_installed":false}),
    )
}

impl Store<'_> {
    fn register(
        &mut self,
        kind: Kind,
        id: Uuid,
        published: DateTime<Utc>,
        info: &Value,
    ) -> Result<Record> {
        let mut record = Record {
            kind,
            id: id.to_string(),
            published,
            receipt: None,
        };
        record.stamp(&self.root, info)?;
        self.index.records.push(record.clone());
        self.save()?;
        Ok(record)
    }

    fn prepare_retirement(&mut self, candidates: &[usize]) -> Result<()> {
        ensure(self.index.retiring.is_empty())?;
        for &i in candidates.iter().rev() {
            self.index.retiring.push(self.index.records.remove(i));
        }
        Ok(())
    }

    fn retire(&mut self, resume: bool) -> Result<usize> {
        self.confirm()?;
        let mut retiring = HashSet::new();
        for r in &self.index.retiring {
            match r.check(&self.root) {
                Err(Failure::File(e)) if resume && e.kind() == ErrorKind::NotFound => continue,
                other => other?,
            }
            if r.kind == Kind::Incremental {
                retiring.insert(r.id.as_str());
            }
        }
        let inventory = self.repo.inventory(&retiring, resume)?;
        for r in &self.index.records {
            r.check(&self.root)?;
        }
        for r in &self.index.retiring {
            if !resume {
                r.check(&self.root)?;
            }
        }
        // Commit retirement before the first unlink. Recovery recomputes
        // references, including any manual checkpoints published meanwhile.
        if !resume {
            self.save()?;
        }
        let deleted = self.repo.reclaim(&inventory, || self.confirm())?;
        for r in &self.index.retiring {
            self.confirm()?;
            match r.check(&self.root) {
                Err(Failure::File(e)) if resume && e.kind() == ErrorKind::NotFound => continue,
                other => other?,
            }
            let path = self.root.join(r.relative_path());
            fs::remove_file(&path)?;
            files::sync_directory(path.parent().ok_or(Failure::Invalid)?)?;
        }
        self.index.retiring.clear();
        self.save()?;
        Ok(deleted)
    }
}

#[cfg(test)]
mod tests;
