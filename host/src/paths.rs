//! Where Mau keeps its files on the Mac, and how they are protected. Everything of ours is in
//! one folder, ~/.config/mau; `MAU_CONFIG_DIR` moves all of it (tests run a second host with
//! its own). A few parts take a variable of their own on top, so a test can point just that
//! part elsewhere. Keys, pairings, chats' names, uploads and dictations are private: the
//! folders are 0700 and the files 0600, also on installs from before this was so.

use std::{
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result};

pub(crate) fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
}

/// ~/.config/mau, or `MAU_CONFIG_DIR`.
pub fn config_dir() -> PathBuf {
    std::env::var_os("MAU_CONFIG_DIR").map(PathBuf::from).unwrap_or_else(|| home().join(".config/mau"))
}

/// A folder in the config folder, unless `var` names another.
fn part(var: &str, name: &str) -> PathBuf {
    std::env::var_os(var).map(PathBuf::from).unwrap_or_else(|| config_dir().join(name))
}

/// Photos and other files for agents; the message names the path. The phone recognizes such
/// paths by their ".config/mau/uploads/" part.
pub fn uploads_dir() -> PathBuf {
    part("MAU_UPLOADS_DIR", "uploads")
}

/// Dictations kept for training speech models.
pub fn dictations_dir() -> PathBuf {
    part("MAU_DICTATIONS_DIR", "dictations")
}

/// What Claude Code's and Codex's hooks tell about their sessions (see `hooks`).
pub fn hooks_dir() -> PathBuf {
    part("MAU_CLAUDE_HOOKS", "claude-hooks")
}

/// Where the status-line script drops Claude's status (see `meta`).
pub fn status_dir() -> PathBuf {
    part("MAU_CLAUDE_STATUS", "claude-status")
}

/// Speech models for the phone: big and public, so not in the config folder but in
/// ~/Library/Application Support/Mau/Models, on Linux the XDG data folder's mau/models (in the
/// config folder when it is moved).
pub fn models_dir() -> PathBuf {
    match std::env::var_os("MAU_CONFIG_DIR") {
        Some(d) => PathBuf::from(d).join("Models"),
        None if cfg!(target_os = "macos") => home().join("Library/Application Support/Mau/Models"),
        None => std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|d| d.is_absolute())
            .unwrap_or_else(|| home().join(".local/share"))
            .join("mau/models"),
    }
}

/// Claude Code's own folder: ~/.claude, or `CLAUDE_CONFIG_DIR`.
pub fn claude_home() -> PathBuf {
    std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from).unwrap_or_else(|| home().join(".claude"))
}

/// Codex's own folder: ~/.codex, or `CODEX_HOME`.
pub fn codex_home() -> PathBuf {
    std::env::var_os("CODEX_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".codex"))
}

/// Creates `dir` (and its parents) for this user only: 0700.
pub fn private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)
}

/// Opens a new file only this user can read; fails when the name is taken.
pub fn create_private(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
}

/// Writes a file only this user can read (mode 0600 from the start), atomically: a reader
/// sees the old content or the new, never half of it. For everything secret in the config dir.
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::{
        io::Write,
        sync::atomic::{AtomicU64, Ordering},
    };
    static N: AtomicU64 = AtomicU64::new(0);
    private_dir(path.parent().context("no parent")?)?;
    let name = path.file_name().context("no file name")?.to_string_lossy();
    let tmp = path.with_file_name(format!(".{name}.{}.{}.tmp", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_file(&tmp);
    let written = (|| {
        let mut f = create_private(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(written?)
}

/// Takes `mode` away from group and others on `path` when it is ours and not a link.
fn tighten(path: &Path, mode: u32) {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return };
    let current = meta.permissions().mode() & 0o777;
    if meta.file_type().is_symlink() || meta.uid() != crate::uid() || current & !mode == 0 {
        return;
    }
    if let Err(e) = std::fs::set_permissions(path, std::fs::Permissions::from_mode(current & mode)) {
        eprintln!("{}: {e}", path.display());
    }
}

/// Installs from before kept the config folder (and uploads, dictations, hooks' files) open
/// for everyone on the Mac to read: made private, once per start. The folders and the files
/// right in them.
pub fn tighten_existing() {
    let config = config_dir();
    let mut dirs = vec![config.clone()];
    for d in [uploads_dir(), dictations_dir(), hooks_dir(), status_dir()] {
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    for dir in dirs {
        // A folder that is a link (dotfiles kept elsewhere) is the user's business.
        if !std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
            continue;
        }
        tighten(&dir, 0o700);
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            match e.file_type() {
                Ok(t) if t.is_file() => tighten(&e.path(), 0o600),
                Ok(t) if t.is_dir() && dir == config => tighten(&e.path(), 0o700),
                _ => {}
            }
        }
    }
}

/// Uploads are for the agent to read once; after this long they are taken away. Dictations
/// stay: they are kept for training on purpose.
pub const UPLOADS_KEPT: Duration = Duration::from_secs(30 * 86_400);
/// A ".part" left by an upload that never finished.
const PART_KEPT: Duration = Duration::from_secs(86_400);

/// Removes files in `dir` older than `age` (".part" files after a day). Returns how many.
pub fn sweep_uploads(dir: &Path, age: Duration) -> usize {
    let mut gone = 0;
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(meta) = e.metadata() else { continue };
        let Some(old) = meta.modified().ok().and_then(|t| t.elapsed().ok()) else { continue };
        let limit = if e.path().extension().is_some_and(|x| x == "part") { PART_KEPT.min(age) } else { age };
        if meta.is_file() && old > limit && std::fs::remove_file(e.path()).is_ok() {
            gone += 1;
        }
    }
    gone
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_files_and_folders() {
        let root = std::env::temp_dir().join(format!("mau-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("a/b");
        private_dir(&dir).unwrap();
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        write_private(&dir.join("k"), b"x").unwrap();
        assert_eq!(std::fs::metadata(dir.join("k")).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(create_private(&dir.join("k")).is_err(), "a name already taken");
        // An old install's open folder and file get closed.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(dir.join("open"), "x").unwrap();
        std::fs::set_permissions(dir.join("open"), std::fs::Permissions::from_mode(0o644)).unwrap();
        tighten(&dir, 0o700);
        tighten(&dir.join("open"), 0o600);
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(std::fs::metadata(dir.join("open")).unwrap().permissions().mode() & 0o777, 0o600);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn old_uploads_go() {
        let dir = std::env::temp_dir().join(format!("mau-sweep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        private_dir(&dir).unwrap();
        let set_age = |name: &str, days: u64| {
            let p = dir.join(name);
            std::fs::write(&p, "x").unwrap();
            let t = std::time::SystemTime::now() - Duration::from_secs(days * 86_400 + 60);
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
        };
        set_age("old.jpg", 31);
        set_age("new.jpg", 2);
        set_age("cut.part", 2);
        assert_eq!(sweep_uploads(&dir, UPLOADS_KEPT), 2);
        assert!(dir.join("new.jpg").exists() && !dir.join("old.jpg").exists() && !dir.join("cut.part").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
