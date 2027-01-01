//! Build the live reference set again on every attempt, including manual
//! snapshots. Only objects reachable from a registered retiring manifest can
//! become candidates. Never infer ownership by listing the object directory.
use super::*;
use crate::repository::file_id;
use rusqlite::{params, Connection};
use std::{collections::HashSet, fs};

pub(crate) struct Inventory {
    db: Connection,
    _scratch: tempfile::NamedTempFile,
}

fn was_removed(error: &Failure) -> bool {
    matches!(error, Failure::File(e) if e.kind()==ErrorKind::NotFound)
}

impl Repository {
    pub(crate) fn inventory(&self, retiring: &HashSet<&str>, resume: bool) -> Result<Inventory> {
        self.check()?;
        // An on-disk set keeps the memory bound independent of the page count.
        let scratch = tempfile::NamedTempFile::new_in(&self.root.path)?;
        let mut db = Connection::open(scratch.path())?;
        db.execute_batch(
            "PRAGMA journal_mode=OFF;
            CREATE TABLE refs(hash TEXT PRIMARY KEY, size INTEGER NOT NULL,
                live INTEGER, catalog INTEGER) WITHOUT ROWID;",
        )?;
        let tx = db.transaction()?;
        {
            let mut add = tx.prepare(
                "INSERT INTO refs VALUES(?,?,?,?)
                ON CONFLICT(hash) DO UPDATE SET live=max(live,excluded.live),
                catalog=max(catalog,excluded.catalog) WHERE size=excluded.size",
            )?;
            let mut seen = HashSet::new();
            for item in fs::read_dir(&self.snapshots.path)? {
                let path = item?.path();
                if path.extension().is_none_or(|ext| ext != "json") {
                    continue;
                }
                let id = path
                    .file_stem()
                    .and_then(|v| v.to_str())
                    .ok_or(Failure::Invalid)?;
                let live = !retiring.contains(id);
                if !live {
                    seen.insert(id.to_owned());
                }
                let manifest: Manifest =
                    serde_json::from_slice(&files::read(&path, MAX_MANIFEST)?)?;
                manifest.validate()?;
                for (digest, (len, page)) in manifest.blocks.iter().zip(manifest.segments()?) {
                    let size = if page == 0 {
                        len
                    } else {
                        pages::catalog_size(manifest.version, len, page)
                    };
                    ensure(add.execute(params![digest, size as i64, live, page != 0])? == 1)?;
                    if page == 0 {
                        continue;
                    }
                    let catalog = match checked_block(&self.objects.path, digest, size) {
                        Ok(bytes) => bytes,
                        Err(e) if resume && !live && was_removed(&e) => continue,
                        Err(e) => return Err(e),
                    };
                    pages::references(manifest.version, &catalog, page, |hash, bytes| {
                        ensure(add.execute(params![hash, bytes as i64, live, false])? == 1)
                    })?;
                }
                for shard in &manifest.shards {
                    let (key, len) = shard.id();
                    ensure(add.execute(params![key, len as i64, live, true])? == 1)?;
                    let result = shard.visit(&self.objects.path, |hash, bytes| {
                        ensure(add.execute(params![hash, bytes as i64, live, false])? == 1)
                    });
                    match result {
                        Err(e) if resume && !live && was_removed(&e) => continue,
                        other => other?,
                    }
                }
            }
            ensure(resume || seen.len() == retiring.len())?;
        }
        tx.commit()?;
        // No unlink until every retained and retiring object passes preflight.
        let inventory = Inventory {
            db,
            _scratch: scratch,
        };
        inventory.for_each(|key, size, live| {
            match checked_block(&self.objects.path, key, size) {
                Ok(_) => {
                    if !live {
                        ensure(file_id(&self.objects.path.join(key))?.2 == 1)?;
                    }
                    Ok(())
                }
                Err(e) if resume && !live && was_removed(&e) => Ok(()),
                Err(e) => Err(e),
            }
        })?;
        self.check()?;
        Ok(inventory)
    }

    pub(crate) fn reclaim(
        &self,
        inventory: &Inventory,
        confirm: impl Fn() -> Result<()>,
    ) -> Result<usize> {
        let mut count = 0;
        // Leaves first, catalogs second. A crash can only lose a catalog after
        // all leaves unique to it have gone. Manifests are removed by the caller last.
        for catalog in [false, true] {
            confirm()?;
            inventory.for_each_retiring(catalog, |key, size| {
                let path = self.objects.path.join(key);
                let before = match file_id(&path) {
                    Ok(id) => id,
                    Err(e) if was_removed(&e) => return Ok(()),
                    Err(e) => return Err(e),
                };
                checked_block(&self.objects.path, key, size)?;
                self.objects.check()?;
                ensure(before.2 == 1 && file_id(&path)? == before)?;
                fs::remove_file(path)?;
                count += 1;
                Ok(())
            })?;
            files::sync_directory(&self.objects.path)?;
        }
        Ok(count)
    }
}

impl Inventory {
    fn for_each(&self, mut check: impl FnMut(&str, usize, bool) -> Result<()>) -> Result<()> {
        let mut q = self.db.prepare("SELECT hash,size,live FROM refs")?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            check(
                &r.get::<_, String>(0)?,
                r.get::<_, u32>(1)? as usize,
                r.get(2)?,
            )?;
        }
        Ok(())
    }

    fn for_each_retiring(
        &self,
        catalog: bool,
        mut check: impl FnMut(&str, usize) -> Result<()>,
    ) -> Result<()> {
        let mut q = self
            .db
            .prepare("SELECT hash,size FROM refs WHERE live=0 AND catalog=?")?;
        let mut rows = q.query([catalog])?;
        while let Some(r) = rows.next()? {
            check(&r.get::<_, String>(0)?, r.get::<_, u32>(1)? as usize)?;
        }
        Ok(())
    }
}
