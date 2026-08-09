//! Filesystem helpers for safe, atomic config writes.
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

use std::fs;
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

#[cfg(test)]
mod tests {
    use super::atomic_write_with_backup;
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
}
