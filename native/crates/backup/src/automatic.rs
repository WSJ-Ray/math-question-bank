//! A single explicit scheduler tick for a closed, registered library.
//! An external timer may invoke it. The tick does not enable background jobs
//! or delete snapshots; it reports retention candidates after publication.
use crate::{
    automatic_policy::{self, Kind, Point},
    ensure, full, incremental, Failure, Result,
};
use chrono::{DateTime, Utc};
use mathbank_core::{files, paths::Project};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::HashSet, fs, io::ErrorKind, path::Path};
use uuid::Uuid;

const INDEX_LIMIT: u64 = 2 << 20;
const MAX_RECORDS: usize = 4096;

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RecordKind {
    Incremental,
    Full,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    kind: RecordKind,
    published: DateTime<Utc>,
    id: String,
}

impl Record {
    fn point(&self) -> Point {
        let kind = match self.kind {
            RecordKind::Incremental => Kind::Incremental,
            RecordKind::Full => Kind::Full,
        };
        Point {
            kind,
            published: self.published,
        }
    }

    fn backing_file(&self, store: &Path) -> std::path::PathBuf {
        match self.kind {
            RecordKind::Incremental => store
                .join("incremental")
                .join("snapshots")
                .join(format!("{}.json", self.id)),
            RecordKind::Full => store.join("full").join(format!("{}.zip", self.id)),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Index {
    version: u8,
    records: Vec<Record>,
}

impl Index {
    fn read(path: &Path, store: &Path) -> Result<Self> {
        let index: Self = match files::read(path, INDEX_LIMIT) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(e) if e.kind() == ErrorKind::NotFound => Self {
                version: 1,
                records: vec![],
            },
            Err(e) => return Err(e.into()),
        };
        let mut ids = HashSet::new();
        ensure(
            index.version == 1
                && index.records.len() <= MAX_RECORDS
                && index.records.iter().all(|record| {
                    Uuid::parse_str(&record.id).is_ok_and(|id| id.to_string() == record.id)
                        && ids.insert(record.id.as_str())
                }),
        )?;
        for record in &index.records {
            let path = record.backing_file(store);
            files::descend(store, path.parent().ok_or(Failure::Invalid)?, false)?;
            files::open(&path)?;
        }
        Ok(index)
    }

    fn plan(&self, at: DateTime<Utc>) -> Result<automatic_policy::Plan> {
        let points = self.records.iter().map(Record::point).collect::<Vec<_>>();
        automatic_policy::plan(at, &points).ok_or(Failure::Invalid)
    }
}

pub fn tick(project: &Project) -> Result<Value> {
    tick_at(project, Utc::now())
}

fn tick_at(project: &Project, now: DateTime<Utc>) -> Result<Value> {
    mathbank_storage::native_library::verify(project).map_err(|_| Failure::Invalid)?;
    let _lock = mathbank_storage::RuntimeLock::acquire(project).map_err(|_| Failure::Invalid)?;
    let store = project.state().join("automatic-backup-v4");
    files::descend(project.root(), &store, true)?;
    let incremental_store = store.join("incremental");
    let full_store = store.join("full");
    files::descend(&store, &incremental_store, true)?;
    files::descend(&store, &full_store, true)?;
    let path = store.join("index.json");
    let mut index = Index::read(&path, &store)?;
    let due = index.plan(now)?;
    let mut added = Vec::new();
    if due.incremental_due || due.full_due {
        let count = usize::from(due.incremental_due) + usize::from(due.full_due);
        ensure(index.records.len() + count <= MAX_RECORDS)?;
        let temp = tempfile::tempdir_in(&store)?;
        let archive = temp.path().join("verified.zip");
        full::create(project, &archive, false)?;
        if due.incremental_due {
            let id = incremental::publish(&incremental_store, &archive)?;
            added.push(Record {
                kind: RecordKind::Incremental,
                published: now,
                id: id.to_string(),
            });
        }
        if due.full_due {
            let id = Uuid::new_v4();
            fs::hard_link(&archive, full_store.join(format!("{id}.zip")))?;
            files::sync_directory(&full_store)?;
            added.push(Record {
                kind: RecordKind::Full,
                published: now,
                id: id.to_string(),
            });
        }
    }
    let created = serde_json::to_value(&added)?;
    if !added.is_empty() {
        index.records.extend(added);
        let bytes = serde_json::to_vec(&index)?;
        ensure(bytes.len() as u64 <= INDEX_LIMIT)?;
        files::atomic(&path, &bytes, true)?;
    }
    let retained = index
        .plan(now)?
        .retention_candidates
        .into_iter()
        .map(|n| index.records[n].id.as_str())
        .collect::<Vec<_>>();
    Ok(json!({
        "created": created,
        "retention_candidates": retained,
        "deletions": 0,
        "scheduler_installed": false
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_registered_library_creates_and_reconstructs_points() {
        let dir = tempfile::tempdir().unwrap();
        let project =
            mathbank_storage::native_library::create(&dir.path().join("library")).unwrap();
        let writer = mathbank_storage::writer::Writer::open_native(&project).unwrap();
        let base = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        assert!(tick_at(&project, base).is_err());
        drop(writer);
        let first = tick_at(&project, base).unwrap();
        let created = first["created"].as_array().unwrap();
        assert_eq!(created.len(), 2);
        let daily = created
            .iter()
            .find(|entry| entry["kind"] == "incremental")
            .unwrap();
        let store = project
            .state()
            .join("automatic-backup-v4")
            .join("incremental");
        let restored = project.state().join("verified-reconstruction.zip");
        incremental::materialize(&store, daily["id"].as_str().unwrap(), &restored).unwrap();
        full::verify(&restored).unwrap();
        assert!(tick_at(&project, base).unwrap()["created"]
            .as_array()
            .unwrap()
            .is_empty());
        let next = tick_at(&project, base + chrono::Duration::days(1)).unwrap();
        let daily_only = next["created"].as_array().unwrap();
        assert_eq!(daily_only.len(), 1);
        assert_eq!(daily_only[0]["kind"], "incremental");
        let later = tick_at(&project, base + chrono::Duration::days(7)).unwrap();
        assert_eq!(later["created"].as_array().unwrap().len(), 2);
        assert_eq!(later["deletions"], 0);
    }

    #[test]
    fn damaged_or_missing_record_is_not_treated_as_an_empty_index() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.json");
        assert!(Index::read(&path, dir.path()).unwrap().records.is_empty());
        files::atomic(&path, b"{ damaged", false).unwrap();
        assert!(Index::read(&path, dir.path()).is_err());
        let data = Index {
            version: 1,
            records: vec![Record {
                kind: RecordKind::Full,
                published: DateTime::from_timestamp(1_800_000_000, 0).unwrap(),
                id: Uuid::new_v4().to_string(),
            }],
        };
        files::atomic(&path, &serde_json::to_vec(&data).unwrap(), true).unwrap();
        assert!(Index::read(&path, dir.path()).is_err());
    }
}
