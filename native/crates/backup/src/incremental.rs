//! Deduplicated storage for verified native backup ZIPs. Publication never
//! overwrites a checkpoint or restores into a live library.
use crate::{ensure, full, Failure, Result};
use mathbank_core::{files, paths::Project};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

const BLOCK: usize = 256 * 1024;
const MAX_ZIP: u64 = 11 << 30;
const MAX_MANIFEST: u64 = 4 << 20;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u8,
    size: u64,
    blocks: Vec<String>,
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
    fn validate(&self) -> Result<()> {
        ensure(
            self.version == 1
                && (1..=MAX_ZIP).contains(&self.size)
                && (self.blocks.len() as u64) == self.size.div_ceil(BLOCK as u64)
                && self.blocks.iter().all(|k| valid_key(k)),
        )
    }
}

fn roots(store: &Path, create: bool) -> Result<(PathBuf, PathBuf)> {
    let resolved = Project::open(store).map_err(|_| Failure::Invalid)?;
    ensure(resolved.root() == store)?;
    let objects = store.join("objects");
    let snapshots = store.join("snapshots");
    files::descend(store, &objects, create)?;
    files::descend(store, &snapshots, create)?;
    Ok((objects, snapshots))
}

fn checked_block(objects: &Path, digest: &str, want: usize) -> Result<Vec<u8>> {
    ensure(valid_key(digest) && (1..=BLOCK).contains(&want))?;
    let bytes = files::read(&objects.join(digest), want as u64)?;
    ensure(bytes.len() == want && key(&bytes) == digest)?;
    Ok(bytes)
}

fn write_archive(manifest: &Manifest, objects: &Path, out: &mut impl Write) -> Result<()> {
    manifest.validate()?;
    let mut remaining = manifest.size;
    for digest in &manifest.blocks {
        let want = remaining.min(BLOCK as u64) as usize;
        out.write_all(&checked_block(objects, digest, want)?)?;
        remaining -= want as u64;
    }
    ensure(remaining == 0)
}

/// The store is a caller-selected, existing private directory. Returns an
/// opaque checkpoint ID after verifying reconstruction of the saved blocks.
pub fn publish(store: &Path, archive: &Path) -> Result<Uuid> {
    full::verify(archive)?;
    let (objects, snapshots) = roots(store, true)?;
    let mut input = files::open(archive)?;
    let size = input.metadata()?.len();
    ensure((1..=MAX_ZIP).contains(&size))?;
    let mut blocks = Vec::new();
    let mut buf = vec![0; BLOCK];
    let mut remaining = size;
    while remaining > 0 {
        let want = remaining.min(BLOCK as u64) as usize;
        let chunk = &mut buf[..want];
        input.read_exact(chunk)?;
        let digest = key(chunk);
        let path = objects.join(&digest);
        match files::atomic(&path, chunk, false) {
            Ok(()) => (),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                checked_block(&objects, &digest, want)?;
            }
            Err(e) => return Err(e.into()),
        }
        blocks.push(digest);
        remaining -= want as u64;
    }
    ensure(input.read(&mut buf[..1])? == 0)?;
    let manifest = Manifest {
        version: 1,
        size,
        blocks,
    };
    let mut check = tempfile::NamedTempFile::new_in(store)?;
    write_archive(&manifest, &objects, check.as_file_mut())?;
    check.as_file().sync_all()?;
    full::verify(check.path())?;
    let encoded = serde_json::to_vec(&manifest)?;
    ensure(encoded.len() as u64 <= MAX_MANIFEST)?;
    let id = Uuid::new_v4();
    files::atomic(&snapshots.join(format!("{id}.json")), &encoded, false)?;
    Ok(id)
}

/// Materialize a new, verified full backup ZIP. Restoring its contents remains
/// the existing separate full::restore_copy operation.
pub fn materialize(store: &Path, id: &str, destination: &Path) -> Result<()> {
    let id = Uuid::parse_str(id).map_err(|_| Failure::Invalid)?;
    let (objects, snapshots) = roots(store, false)?;
    let manifest: Manifest = serde_json::from_slice(&files::read(
        &snapshots.join(format!("{id}.json")),
        MAX_MANIFEST,
    )?)?;
    ensure(destination.is_absolute() && destination.extension().is_some_and(|ext| ext == "zip"))?;
    let parent = destination.parent().ok_or(Failure::Invalid)?;
    files::directory(parent)?;
    let resolved = Project::open(parent).map_err(|_| Failure::Invalid)?;
    ensure(resolved.root() == parent)?;
    let mut staging = tempfile::NamedTempFile::new_in(parent)?;
    write_archive(&manifest, &objects, staging.as_file_mut())?;
    staging.as_file().sync_all()?;
    full::verify(staging.path())?;
    staging
        .persist_noclobber(destination)
        .map_err(|e| e.error)?;
    files::sync_directory(parent)?;
    Ok(())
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
    fn rejects_invalid_manifest_before_opening_blocks() {
        let mut m = Manifest {
            version: 1,
            size: 4,
            blocks: vec!["../escape".to_string()],
        };
        assert!(m.validate().is_err());
        m.blocks = vec![key(b"data"), key(b"data")];
        assert!(m.validate().is_err());
    }
}
