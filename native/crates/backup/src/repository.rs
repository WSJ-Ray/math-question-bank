//! Pin the directory identities used by an automatic backup transaction.
//! A path hash alone would silently adopt a replacement database or store.
use crate::{ensure, Failure, Result};
use mathbank_core::files;
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};

#[cfg(windows)]
fn identity(file: &File) -> Result<(u64, u64, u64)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is borrowed from a live file and the output is writable.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok((
        info.dwVolumeSerialNumber.into(),
        (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
        info.nNumberOfLinks.into(),
    ))
}

#[cfg(unix)]
fn identity(meta: &fs::Metadata) -> (u64, u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (meta.dev(), meta.ino(), meta.nlink())
}

pub(super) fn file_id(path: &Path) -> Result<(u64, u64, u64)> {
    #[cfg(windows)]
    {
        identity(&files::open(path)?)
    }
    #[cfg(unix)]
    {
        // Closing an extra descriptor for SQLite can release POSIX record locks.
        let meta = fs::symlink_metadata(path)?;
        ensure(meta.is_file() && !files::linked(&meta))?;
        Ok(identity(&meta))
    }
}

pub(super) struct Directory {
    pub path: PathBuf,
    pub id: (u64, u64),
    #[cfg(windows)]
    _handle: File,
}

impl Directory {
    pub fn open(path: &Path) -> Result<Self> {
        files::directory(path)?;
        #[cfg(windows)]
        let handle = {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::{
                FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
                FILE_SHARE_WRITE,
            };
            let f = fs::OpenOptions::new()
                .read(true)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .open(path)?;
            let meta = f.metadata()?;
            ensure(meta.is_dir() && !files::linked(&meta))?;
            f
        };
        #[cfg(windows)]
        let (device, number, _) = identity(&handle)?;
        #[cfg(unix)]
        let (device, number, _) = {
            let meta = fs::symlink_metadata(path)?;
            ensure(meta.is_dir() && !files::linked(&meta))?;
            identity(&meta)
        };
        Ok(Self {
            path: path.into(),
            id: (device, number),
            #[cfg(windows)]
            _handle: handle,
        })
    }

    pub fn check(&self) -> Result<()> {
        ensure(Self::open(&self.path)?.id == self.id)
    }
}

pub(super) struct Lease {
    _file: File,
    path: PathBuf,
    id: (u64, u64, u64),
}

impl Lease {
    pub fn acquire(root: &Path, exclusive: bool) -> Result<Self> {
        let path = root.join(".repository.lock");
        let file = files::lock_handle(&path)?;
        if exclusive {
            file.try_lock()
        } else {
            file.try_lock_shared()
        }
        .map_err(|_| Failure::Invalid)?;
        #[cfg(windows)]
        let id = identity(&file)?;
        #[cfg(unix)]
        let id = identity(&file.metadata()?);
        ensure(id.2 == 1 && id == file_id(&path)?)?;
        Ok(Self {
            _file: file,
            path,
            id,
        })
    }

    pub fn check(&self) -> Result<()> {
        ensure(file_id(&self.path)? == self.id)
    }
}
