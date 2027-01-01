//! Bounded reads and atomic publication inside trusted, explicitly chosen roots.
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
};

pub fn linked(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.is_symlink()
    }
}
pub fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

pub fn directory(path: &Path) -> io::Result<()> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || linked(&m) {
        return Err(invalid());
    }
    Ok(())
}
/// Check each component below a previously resolved root, including Windows junctions.
pub fn descend(root: &Path, dir: &Path, create: bool) -> io::Result<()> {
    directory(root)?;
    let mut current = root.to_owned();
    for part in dir.strip_prefix(root).map_err(|_| invalid())?.components() {
        let Component::Normal(name) = part else {
            return Err(invalid());
        };
        current.push(name);
        if create {
            let opts = fs::DirBuilder::new();
            #[cfg(unix)]
            let opts = {
                use std::os::unix::fs::DirBuilderExt;
                let mut opts = opts;
                opts.mode(0o700);
                opts
            };
            match opts.create(&current) {
                Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
                _ => (),
            }
        }
        directory(&current)?;
    }
    Ok(())
}

fn regular(path: &Path, create: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options
        .read(true)
        .write(create)
        .create(create)
        .truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let f = options.open(path)?;
    let m = f.metadata()?;
    if linked(&m) || !m.is_file() {
        return Err(invalid());
    }
    Ok(f)
}
pub fn open(path: &Path) -> io::Result<File> {
    regular(path, false)
}
pub fn lock_handle(path: &Path) -> io::Result<File> {
    regular(path, true)
}
pub fn read(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let f = open(path)?;
    if f.metadata()?.len() > limit {
        return Err(invalid());
    }
    let mut data = Vec::new();
    f.take(limit.saturating_add(1)).read_to_end(&mut data)?;
    if data.len() as u64 > limit {
        return Err(invalid());
    }
    Ok(data)
}
pub fn sync_directory(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}
/// Use this directory for both staging and publication. tempfile calls
/// MoveFileExW directly, so Windows needs a verbatim path for long names.
/// Callers still validate all components below the trusted root with descend.
pub fn publication_dir(dir: &Path) -> io::Result<PathBuf> {
    directory(dir)?;
    #[cfg(windows)]
    return fs::canonicalize(dir);
    #[cfg(not(windows))]
    Ok(dir.to_owned())
}
/// Resolve only the already checked directory, never the final file.
pub fn publication_path(path: &Path) -> io::Result<PathBuf> {
    let dir = path.parent().ok_or_else(invalid)?;
    let name = path.file_name().ok_or_else(invalid)?;
    Ok(publication_dir(dir)?.join(name))
}
/// Keep both paths on the same volume for an atomic rename.
pub fn stage_for(path: &Path) -> io::Result<(tempfile::NamedTempFile, PathBuf)> {
    let path = publication_path(path)?;
    let file = tempfile::NamedTempFile::new_in(path.parent().ok_or_else(invalid)?)?;
    Ok((file, path))
}
pub fn atomic(path: &Path, data: &[u8], replace: bool) -> io::Result<()> {
    let path = publication_path(path)?;
    let dir = path.parent().ok_or_else(invalid)?;
    if fs::symlink_metadata(&path).is_ok_and(|m| !m.is_file() || linked(&m)) {
        return Err(invalid());
    }
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(data)?;
    file.as_file().sync_all()?;
    if replace {
        file.persist(&path)?;
    } else {
        file.persist_noclobber(&path)?;
    }
    sync_directory(dir)
}

#[cfg(all(test, windows))]
#[test]
fn long_publication_preserves_no_clobber_and_atomic_replacement() {
    use std::os::windows::ffi::OsStrExt;
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("a".repeat(120)).join("b".repeat(120));
    descend(root.path(), &dir, true).unwrap();
    let dst = dir.join(format!("{}.png", "c".repeat(64)));
    assert!(dst.as_os_str().encode_wide().count() > 260);
    atomic(&dst, b"first", false).unwrap();
    assert_eq!(
        atomic(&dst, b"second", false).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(read(&dst, 8).unwrap(), b"first");
    atomic(&dst, b"second", true).unwrap();
    assert_eq!(read(&dst, 8).unwrap(), b"second");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
}
