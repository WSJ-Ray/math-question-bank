//! Deduplicated storage for verified native backup ZIPs. Publication never
//! overwrites a checkpoint or restores into a live library.
use crate::{
    ensure, full,
    repository::{Directory, Lease},
    Failure, Result,
};
use mathbank_core::{files, paths::Project};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io::{ErrorKind, Read, Write},
    path::Path,
};
use uuid::Uuid;

const BLOCK: usize = 256 * 1024;
pub(super) const MAX_ZIP: u64 = 11 << 30;
// The v3 root references bounded shared shards for large member sets.
pub(super) const MAX_MANIFEST: u64 = 4 << 20;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u8,
    size: u64,
    blocks: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    database: Option<Database>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tail: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    shards: Vec<members::Shard>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Database {
    start: u64,
    size: u64,
    page: u32,
}

fn key(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn valid_key(key: &str) -> bool {
    key.len() == 64
        && key
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl Manifest {
    // v1: fixed ZIP blocks. v2: header, page catalogs, then the ZIP tail.
    // v3: compressed page packs and a fresh block boundary at each member.
    // Bound the number of catalog references before any filesystem reads.
    fn segments(&self) -> Result<Vec<(usize, usize)>> {
        ensure(
            (1..=MAX_ZIP).contains(&self.size)
                && self.tail.len() <= full::MAX_FILES + 2
                && (self.version == 3 || (self.tail.is_empty() && self.shards.is_empty()))
                && (self.tail.is_empty() || self.shards.is_empty()),
        )?;
        let mut segments = Vec::new();
        let mut append = |mut n: u64, page: usize| {
            while n > 0 {
                let bytes = n.min(BLOCK as u64);
                segments.push((bytes as usize, page));
                n -= bytes;
            }
        };
        match (self.version, &self.database) {
            (1, None) => append(self.size, 0),
            (2 | 3, Some(db)) => {
                ensure(
                    (512..=65536).contains(&db.page)
                        && db.page.is_power_of_two()
                        && db.start > 0
                        && db.start < self.size
                        && db.size > 0
                        && db.size < self.size - db.start
                        && db.size.is_multiple_of(u64::from(db.page)),
                )?;
                append(db.start, 0);
                append(db.size, db.page as usize);
                let mut rest = self.size - db.start - db.size;
                if self.version == 2 {
                    append(rest, 0);
                } else if !self.shards.is_empty() {
                    members::validate(&self.shards, rest)?;
                } else {
                    for &len in &self.tail {
                        ensure(len > 0 && len <= rest)?;
                        append(len, 0);
                        rest -= len;
                    }
                    ensure(rest == 0)?;
                }
            }
            _ => return Err(Failure::Invalid),
        }
        Ok(segments)
    }
    fn validate(&self) -> Result<()> {
        ensure(
            self.blocks.len() == self.segments()?.len() && self.blocks.iter().all(|k| valid_key(k)),
        )
    }

    fn read(snapshots: &Path, id: &str) -> Result<Self> {
        let id = Uuid::parse_str(id).map_err(|_| Failure::Invalid)?;
        let m: Self = serde_json::from_slice(&files::read(
            &snapshots.join(format!("{id}.json")),
            MAX_MANIFEST,
        )?)?;
        m.validate()?;
        Ok(m)
    }

    fn previous_catalog(
        &self,
        objects: &Path,
        group: usize,
        page: usize,
    ) -> Result<Option<Vec<u8>>> {
        let Some(db) = self
            .database
            .as_ref()
            .filter(|d| self.version == 3 && d.page as usize == page)
        else {
            return Ok(None);
        };
        let offset = group as u64 * BLOCK as u64;
        if offset >= db.size {
            return Ok(None);
        }
        let len = (db.size - offset).min(BLOCK as u64) as usize;
        let index = db.start.div_ceil(BLOCK as u64) as usize + group;
        checked_block(
            objects,
            &self.blocks[index],
            pages::catalog_size(self.version, len, page),
        )
        .map(Some)
    }
}

fn layout(archive: &Path, size: u64) -> Result<(Option<Database>, Vec<u64>)> {
    let mut zip = full::archive(archive)?;
    let mut file = zip.by_name(full::DATABASE)?;
    if file.compression() != zip::CompressionMethod::Stored {
        return Ok((None, vec![]));
    }
    let mut header = [0; 18];
    file.read_exact(&mut header)?;
    ensure(&header[..16] == b"SQLite format 3\0")?;
    let n = u16::from_be_bytes([header[16], header[17]]);
    let db = Database {
        start: file.data_start(),
        size: file.size(),
        page: if n == 1 { 65536 } else { n.into() },
    };
    drop(file);
    let end = db.start.checked_add(db.size).ok_or(Failure::Invalid)?;
    let mut cuts = vec![end, zip.central_directory_start(), size];
    ensure(end <= cuts[1] && cuts[1] < size)?;
    for i in 0..zip.len() {
        let offset = zip.by_index_raw(i)?.header_start();
        if offset > end {
            ensure(offset < size)?;
            cuts.push(offset);
        }
    }
    cuts.sort_unstable();
    cuts.dedup();
    Ok((Some(db), cuts.windows(2).map(|w| w[1] - w[0]).collect()))
}

mod members;
mod pages;
mod retention;

pub(super) struct Repository {
    root: Directory,
    objects: Directory,
    snapshots: Directory,
    lease: Lease,
}

impl Repository {
    pub fn open(store: &Path, create: bool, exclusive: bool) -> Result<Self> {
        let resolved = Project::open(store).map_err(|_| Failure::Invalid)?;
        ensure(resolved.root() == store)?;
        let root = Directory::open(store)?;
        let lease = Lease::acquire(store, exclusive)?;
        let child = |name| {
            let path = store.join(name);
            files::descend(store, &path, create)?;
            Directory::open(&path)
        };
        let repo = Self {
            root,
            objects: child("objects")?,
            snapshots: child("snapshots")?,
            lease,
        };
        repo.check()?;
        Ok(repo)
    }

    pub fn ids(&self) -> [(u64, u64); 3] {
        [self.root.id, self.objects.id, self.snapshots.id]
    }

    pub fn check(&self) -> Result<()> {
        self.root.check()?;
        self.objects.check()?;
        self.snapshots.check()?;
        self.lease.check()
    }
}

fn checked_block(objects: &Path, digest: &str, want: usize) -> Result<Vec<u8>> {
    ensure(valid_key(digest) && (1..=BLOCK).contains(&want))?;
    let bytes = files::read(&objects.join(digest), want as u64)?;
    ensure(bytes.len() == want && key(&bytes) == digest)?;
    Ok(bytes)
}

fn write_archive(manifest: &Manifest, objects: &Path, out: &mut impl Write) -> Result<()> {
    manifest.validate()?;
    for (digest, (want, page)) in manifest.blocks.iter().zip(manifest.segments()?) {
        if page == 0 {
            out.write_all(&checked_block(objects, digest, want)?)?;
        } else {
            let catalog = checked_block(
                objects,
                digest,
                pages::catalog_size(manifest.version, want, page),
            )?;
            pages::restore(manifest.version, &catalog, objects, page, out)?;
        }
    }
    for shard in &manifest.shards {
        shard.visit(objects, |digest, len| {
            out.write_all(&checked_block(objects, digest, len)?)?;
            Ok(())
        })?;
    }
    Ok(())
}

fn store_object(objects: &Path, chunk: &[u8]) -> Result<String> {
    let digest = key(chunk);
    let path = objects.join(&digest);
    match files::open(&path) {
        Ok(_) => {
            checked_block(objects, &digest, chunk.len())?;
        }
        Err(e) if e.kind() == ErrorKind::NotFound => match files::atomic(&path, chunk, false) {
            Ok(()) => (),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                checked_block(objects, &digest, chunk.len())?;
            }
            Err(e) => return Err(e.into()),
        },
        Err(e) => return Err(e.into()),
    }
    Ok(digest)
}

/// The store is a caller-selected, existing private directory. Returns an
/// opaque checkpoint ID after verifying reconstruction of the saved blocks.
pub fn publish(store: &Path, archive: &Path) -> Result<Uuid> {
    Repository::open(store, true, true)?.publish(archive, None)
}

impl Repository {
    pub fn publish(&self, archive: &Path, previous: Option<&str>) -> Result<Uuid> {
        full::verify(archive)?;
        self.check()?;
        let objects = &self.objects.path;
        let snapshots = &self.snapshots.path;
        let mut input = files::open(archive)?;
        let size = input.metadata()?.len();
        ensure((1..=MAX_ZIP).contains(&size))?;
        let (database, tail) = layout(archive, size)?;
        let prior = previous
            .map(|id| Manifest::read(snapshots, id))
            .transpose()?;
        let mut manifest = Manifest {
            version: if database.is_some() { 3 } else { 1 },
            database,
            tail,
            shards: vec![],
            size,
            blocks: Vec::new(),
        };
        let mut buf = vec![0; BLOCK];
        let mut group = 0;
        for (want, page) in manifest.segments()? {
            let chunk = &mut buf[..want];
            input.read_exact(chunk)?;
            let digest = if page == 0 {
                store_object(objects, chunk)?
            } else {
                let old = prior
                    .as_ref()
                    .map(|m| m.previous_catalog(objects, group, page))
                    .transpose()?
                    .flatten();
                group += 1;
                pages::capture(objects, chunk, page, old.as_deref())?
            };
            manifest.blocks.push(digest);
        }
        ensure(input.read(&mut buf[..1])? == 0)?;
        manifest.compact(objects)?;
        let mut check = tempfile::NamedTempFile::new_in(&self.root.path)?;
        write_archive(&manifest, objects, check.as_file_mut())?;
        check.as_file().sync_all()?;
        full::verify(check.path())?;
        let encoded = serde_json::to_vec(&manifest)?;
        ensure(encoded.len() as u64 <= MAX_MANIFEST)?;
        let id = Uuid::new_v4();
        self.check()?;
        files::atomic(&snapshots.join(format!("{id}.json")), &encoded, false)?;
        Ok(id)
    }
}

/// Materialize a new, verified full backup ZIP. Restoring its contents remains
/// the existing separate full::restore_copy operation.
pub fn materialize(store: &Path, id: &str, destination: &Path) -> Result<()> {
    Repository::open(store, false, false)?
        .materialize(id, destination)
        .map(|_| ())
}

impl Repository {
    pub fn materialize(&self, id: &str, destination: &Path) -> Result<serde_json::Value> {
        self.check()?;
        let manifest = Manifest::read(&self.snapshots.path, id)?;
        ensure(
            destination.is_absolute() && destination.extension().is_some_and(|ext| ext == "zip"),
        )?;
        let parent = destination.parent().ok_or(Failure::Invalid)?;
        files::directory(parent)?;
        let resolved = Project::open(parent).map_err(|_| Failure::Invalid)?;
        ensure(resolved.root() == parent)?;
        let (mut staging, destination) = files::stage_for(destination)?;
        write_archive(&manifest, &self.objects.path, staging.as_file_mut())?;
        staging.as_file().sync_all()?;
        let report = full::verify(staging.path())?;
        self.check()?;
        staging
            .persist_noclobber(destination)
            .map_err(|e| e.error)?;
        files::sync_directory(parent)?;
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verified_blocks_reconstruct_and_damage_fails() {
        let dir = tempfile::tempdir().unwrap();
        let data = b"synthetic";
        let digest = key(data);
        let path = dir.path().join(&digest);
        files::atomic(&path, data, false).unwrap();
        let manifest = Manifest {
            version: 1,
            database: None,
            tail: vec![],
            shards: vec![],
            size: data.len() as u64,
            blocks: vec![digest],
        };
        let mut output = Vec::new();
        write_archive(&manifest, dir.path(), &mut output).unwrap();
        assert_eq!(output, data);
        files::atomic(&path, b"corrupted", true).unwrap();
        assert!(write_archive(&manifest, dir.path(), &mut Vec::new()).is_err());
    }

    #[test]
    fn v2_raw_pages_reconstruct_and_remain_live_during_rotation() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = Project::open(tmp.path()).unwrap();
        let repo = Repository::open(dir.root(), true, true).unwrap();
        let objects = &repo.objects.path;
        let first = vec![3u8; 4096];
        let second = vec![7u8; 4096];
        let catalog = format!(
            "{}{}",
            store_object(objects, &first).unwrap(),
            store_object(objects, &second).unwrap()
        );
        let m = Manifest {
            version: 2,
            database: Some(Database {
                start: 4,
                size: 8192,
                page: 4096,
            }),
            tail: vec![],
            shards: vec![],
            size: 8200,
            blocks: vec![
                store_object(objects, b"head").unwrap(),
                store_object(objects, catalog.as_bytes()).unwrap(),
                store_object(objects, b"tail").unwrap(),
            ],
        };
        let raw = serde_json::to_vec(&m).unwrap();
        let keep = Uuid::new_v4().to_string();
        let old = Uuid::new_v4().to_string();
        for id in [&keep, &old] {
            files::atomic(&repo.snapshots.path.join(format!("{id}.json")), &raw, false).unwrap();
        }
        let inventory = repo
            .inventory(&std::collections::HashSet::from([old.as_str()]), false)
            .unwrap();
        assert_eq!(repo.reclaim(&inventory, || Ok(())).unwrap(), 0);
        let mut out = vec![];
        write_archive(
            &Manifest::read(&repo.snapshots.path, &keep).unwrap(),
            objects,
            &mut out,
        )
        .unwrap();
        assert_eq!(out, [&b"head"[..], &first, &second, b"tail"].concat());
    }

    #[test]
    fn rejects_invalid_manifest_before_opening_blocks() {
        let mut m = Manifest {
            version: 1,
            database: None,
            tail: vec![],
            shards: vec![],
            size: 4,
            blocks: vec!["../escape".to_string()],
        };
        assert!(m.validate().is_err());
        m.blocks = vec![key(b"data"), key(b"data")];
        assert!(m.validate().is_err());
        m.version = 3;
        m.database = Some(Database {
            start: 1,
            size: 512,
            page: 512,
        });
        m.size = 514;
        for bad in [vec![], vec![0, 1], vec![u64::MAX], vec![2], vec![1, 1]] {
            m.tail = bad;
            assert!(m.segments().is_err());
        }
    }
}
