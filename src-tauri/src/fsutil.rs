//! Filesystem helpers for sharing config files with other processes safely.
//!
//! `~/.codex/auth.json` and the switcher's own `accounts.json`/`settings.json`
//! are read by other processes (the Codex desktop app, the Codex CLI) that may
//! open the file at any time. A plain `fs::write` truncates the file before the
//! new bytes land, so a crash, a concurrent read, or a full disk mid-write can
//! leave behind a truncated or empty file that downstream readers fail to parse.
//!
//! `atomic_write_with_backup` avoids that by writing to a sibling temp file and
//! renaming it over the destination — the destination path always contains
//! either the old complete content or the new complete content, never a partial
//! write. It also keeps a `.bak` copy of the previous content so a bad write can
//! be manually recovered from.
//!
//! Atomic writes keep any single write intact, but they cannot make a
//! read-decide-write sequence exclusive: two processes can both read, both
//! decide, and both write, each write perfectly atomic and the result still
//! wrong. `FileLock` covers that case, and is what `auth::token_refresh` uses to
//! stop a second copy of the app from spending an account's single-use refresh
//! token at the same moment as this one.

use std::fs;
use std::fs::{File, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// Write `content` to `path` atomically, keeping a `.bak` copy of whatever was
/// there before. `unix_mode` (e.g. `0o600`) is applied to the temp file before
/// it replaces the destination, so the permissions are never briefly wrong.
pub fn atomic_write_with_backup(
    path: &Path,
    content: &[u8],
    #[cfg_attr(not(unix), allow(unused_variables))] unix_mode: Option<u32>,
) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create directory: {}", parent.display()))?;
    }

    if path.exists() {
        let backup_path = backup_path_for(path);
        // Backing up is best-effort: a failure here must never block the
        // actual write the caller asked for.
        if let Err(err) = fs::copy(path, &backup_path) {
            eprintln!(
                "Warning: failed to back up {} to {}: {err}",
                path.display(),
                backup_path.display()
            );
        }
    }

    let tmp_path = tmp_path_for(path);

    {
        let mut tmp_file = fs::File::create(&tmp_path)
            .with_context(|| format!("Failed to create temp file: {}", tmp_path.display()))?;
        tmp_file
            .write_all(content)
            .with_context(|| format!("Failed to write temp file: {}", tmp_path.display()))?;
        tmp_file
            .sync_all()
            .with_context(|| format!("Failed to sync temp file: {}", tmp_path.display()))?;

        #[cfg(unix)]
        if let Some(mode) = unix_mode {
            use std::os::unix::fs::PermissionsExt;
            tmp_file
                .set_permissions(fs::Permissions::from_mode(mode))
                .with_context(|| {
                    format!("Failed to set permissions on temp file: {}", tmp_path.display())
                })?;
        }
    }

    fs::rename(&tmp_path, path).with_context(|| {
        format!(
            "Failed to atomically replace {} with {}",
            path.display(),
            tmp_path.display()
        )
    })?;

    Ok(())
}

fn tmp_path_for(path: &Path) -> PathBuf {
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("tmp");
    // Include our own pid so two instances racing to write the same file
    // never collide on the same temp path.
    path.with_file_name(format!(".{file_name}.tmp-{}", std::process::id()))
}

fn backup_path_for(path: &Path) -> PathBuf {
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("bak");
    path.with_file_name(format!("{file_name}.bak"))
}

/// An exclusive advisory lock on a lock file, held for as long as this guard is
/// alive and released when it drops.
///
/// The lock is owned by the OS, not by us, which is the whole point: the kernel
/// drops it when the file handle closes, and that includes the case where the
/// holding process is force-killed or crashes mid-refresh. A hand-rolled lock
/// file — write our PID, have the next process check whether that PID is still
/// alive, guess at a staleness timeout — has to reason about all of that
/// explicitly and gets it wrong when a PID is recycled. Here there is no stale
/// state to detect and nothing to reap at startup.
///
/// This is `std::fs::File::try_lock` (stable since Rust 1.89), which is
/// `LockFileEx` on Windows and `flock` on Unix. No extra crate is pulled in for
/// it: `fs2` and `fd-lock` wrap those same two syscalls, and this project has no
/// MSRV pin while CI builds on `dtolnay/rust-toolchain@stable`, so the std
/// version is available everywhere we build.
pub struct FileLock {
    file: File,
}

impl FileLock {
    /// Try once to take the lock at `path`, without waiting.
    ///
    /// `Ok(None)` means someone else holds it right now. That is an ordinary
    /// outcome rather than a failure, so it is reported separately from `Err`,
    /// which is reserved for a lock file we could not use at all.
    ///
    /// This never blocks: `try_lock` returns immediately either way, so it is
    /// safe to call from async code without `spawn_blocking`.
    pub fn try_acquire(path: &Path) -> Result<Option<Self>> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("Failed to create directory: {}", parent.display()))?;
        }

        // Deliberately not `.truncate(true)`: nothing ever reads this file's
        // contents — the lock lives on the open handle, not on anything stored
        // inside it — so rewriting it on every acquisition would be pure churn.
        //
        // For the same reason the lock file is never deleted. Unlinking it while
        // another process still holds a handle to it would let the next process
        // create a brand new file at the same path and lock *that* instead,
        // which looks like it worked and silently provides no exclusion at all.
        let file = fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(path)
            .with_context(|| format!("Failed to open lock file: {}", path.display()))?;

        match file.try_lock() {
            Ok(()) => Ok(Some(Self { file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(err)) => {
                Err(err).with_context(|| format!("Failed to lock file: {}", path.display()))
            }
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        // Closing the handle releases the lock on its own; unlocking first just
        // makes the release explicit and independent of when the `File` is
        // actually closed.
        let _ = self.file.unlock();
    }
}

#[cfg(test)]
mod tests {
    use super::{atomic_write_with_backup, FileLock};
    use std::fs;

    #[test]
    fn writes_new_file_and_leaves_no_temp_behind() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data.json");

        atomic_write_with_backup(&path, b"{\"a\":1}", None).unwrap();

        assert_eq!(fs::read_to_string(&path).unwrap(), "{\"a\":1}");
        let leftover: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".tmp-"))
            .collect();
        assert!(leftover.is_empty(), "temp file left behind: {leftover:?}");
    }

    #[test]
    fn backs_up_previous_content_before_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data.json");

        atomic_write_with_backup(&path, b"old", None).unwrap();
        atomic_write_with_backup(&path, b"new", None).unwrap();

        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(
            fs::read_to_string(path.with_file_name("data.json.bak")).unwrap(),
            "old"
        );
    }

    #[test]
    fn file_lock_creates_missing_parent_directory() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("locks").join("refresh-abc.lock");

        let lock = FileLock::try_acquire(&path).unwrap();

        assert!(lock.is_some(), "expected an uncontended lock to be granted");
        assert!(path.exists(), "lock file was not created at {path:?}");
    }

    #[test]
    fn file_lock_is_exclusive_while_held_and_reusable_after_release() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("refresh-abc.lock");

        let first = FileLock::try_acquire(&path).unwrap();
        assert!(first.is_some());

        // A second acquisition of the same lock file must be refused rather
        // than granted-in-parallel. This is the property the whole mechanism
        // rests on, and it is enforced per open handle, so a separate process
        // asking for the same path is turned away the same way.
        assert!(
            FileLock::try_acquire(&path).unwrap().is_none(),
            "lock was granted twice at the same time"
        );

        drop(first);

        assert!(
            FileLock::try_acquire(&path).unwrap().is_some(),
            "lock was not released when its guard dropped"
        );
    }

    #[test]
    fn file_lock_does_not_disturb_an_existing_lock_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("refresh-abc.lock");

        drop(FileLock::try_acquire(&path).unwrap());
        // Acquiring must neither truncate nor unlink the file, since deleting it
        // out from under another process's handle would silently break exclusion.
        let lock = FileLock::try_acquire(&path).unwrap();

        assert!(lock.is_some());
        assert!(path.exists());
    }
}
