//! Cross-process lock serializing *hardware write sessions* (GUI apply, CLI commands,
//! `--restore-last`) against the background restore guard.
//!
//! The guard (`restore::guard_loop`) only re-asserts the 3-Zone frame while it can take this lock
//! without blocking, so it never interleaves HID++ traffic with a Flash write in progress.
//! The lock file is world-readable; `flock(2)` works on a read-only descriptor, so a root-owned
//! file (created by the udev-launched instance) is still usable by the desktop user and vice versa.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn lock_path() -> PathBuf {
    PathBuf::from("/tmp/mousectl-hw.lock")
}

fn open_lock_file() -> Option<File> {
    let path = lock_path();
    // Open an existing file first (never O_CREAT on it: `fs.protected_regular` forbids that on
    // files owned by another user in sticky /tmp), then fall back to creating it.
    if let Ok(f) = OpenOptions::new().read(true).open(&path) {
        return Some(f);
    }
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = f.set_permissions(std::fs::Permissions::from_mode(0o666));
    }
    Some(f)
}

/// Held lock; released on drop.
pub struct HwLock(#[allow(dead_code)] File);

/// Non-blocking attempt (used by the guard).
pub fn try_acquire() -> Option<HwLock> {
    let f = open_lock_file()?;
    match f.try_lock() {
        Ok(()) => Some(HwLock(f)),
        Err(TryLockError::WouldBlock) => None,
        // Cannot lock at all (odd filesystem): do not block the caller.
        Err(TryLockError::Error(_)) => Some(HwLock(f)),
    }
}

/// Blocking acquisition with a timeout; on timeout returns `None` and the caller proceeds
/// without the lock rather than hanging the CLI/GUI.
pub fn acquire(timeout: Duration) -> Option<HwLock> {
    let f = open_lock_file()?;
    let deadline = Instant::now() + timeout;
    loop {
        match f.try_lock() {
            Ok(()) => return Some(HwLock(f)),
            Err(TryLockError::WouldBlock) => {
                if Instant::now() >= deadline {
                    eprintln!("[mousectl][diag] hwlock ocupado por >{timeout:?}; prosseguindo sem lock");
                    return None;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(TryLockError::Error(_)) => return Some(HwLock(f)),
        }
    }
}
