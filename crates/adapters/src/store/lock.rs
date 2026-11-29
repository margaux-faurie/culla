//! The source lock file `<key>.lock` next to each session database (design/file-engine.md
//! §2.2): recovery and apply hold it for their whole duration, so no second process recovers or
//! applies the same source.

use std::fmt;
use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

use culla_core::volume::SourceKey;

/// A held source lock. Dropping it releases the lock; the file itself stays (Culla never
/// removes it, and an unheld file means nothing).
#[derive(Debug)]
pub struct SourceLock {
    // Held for its lock: released when the handle closes.
    _file: File,
    key: SourceKey,
    path: PathBuf,
}

/// Why the lock was not taken.
#[derive(Debug)]
pub enum LockError {
    /// Another holder has it (another instance applying or recovering this source): change
    /// nothing in its database and show the source as busy.
    Busy,
    /// The lock file could not be opened or created.
    Io(io::Error),
}

impl fmt::Display for LockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Busy => f.write_str("the source is being applied or recovered elsewhere"),
            Self::Io(e) => write!(f, "the source lock could not be opened: {e}"),
        }
    }
}

impl std::error::Error for LockError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Busy => None,
            Self::Io(e) => Some(e),
        }
    }
}

impl SourceLock {
    /// The source this lock is for.
    pub fn key(&self) -> &SourceKey {
        &self.key
    }

    /// The lock file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Takes the lock at `path` for `key` without waiting: the file is created if missing
    /// (never truncated), opened with share mode 0 on Windows, and locked exclusively
    /// (`File::try_lock`) on every platform.
    pub(crate) fn acquire(path: PathBuf, key: SourceKey) -> Result<Self, LockError> {
        let file = match open(&path, true) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                open(&path, false).map_err(busy_or_io)?
            }
            Err(e) => return Err(busy_or_io(e)),
        };
        match file.try_lock() {
            Ok(()) => Ok(Self {
                _file: file,
                key,
                path,
            }),
            Err(TryLockError::WouldBlock) => Err(LockError::Busy),
            Err(TryLockError::Error(e)) => Err(busy_or_io(e)),
        }
    }
}

/// Opens the lock file for reading and writing, creating it only when `create_new` (so an
/// existing file is never truncated or replaced).
fn open(path: &Path, create_new: bool) -> io::Result<File> {
    let mut o = OpenOptions::new();
    o.read(true).write(true).create_new(create_new);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.share_mode(0);
    }
    o.open(path)
}

/// `ERROR_SHARING_VIOLATION` (32) and `ERROR_LOCK_VIOLATION` (33) mean another holder.
fn busy_or_io(e: io::Error) -> LockError {
    if cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33)) {
        LockError::Busy
    } else {
        LockError::Io(e)
    }
}
