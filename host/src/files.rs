//! Files the agents wrote or named, for the phone to open (`Request::FileInfo`, `Request::File`):
//! the report, the page, the PDF an agent made. The phone asks for the paths in the agent's
//! messages and edits; the Mac hands a file over only when its session's transcript names it,
//! and never one that holds keys or other programs' settings.

use std::path::{Component, Path, PathBuf};

use anyhow::{Result, anyhow};
use mau_core::proto::RemoteFile;

/// The largest file the phone takes (core/src/client.rs `AGENT_FILE_MAX`, the same: it
/// refuses a bigger size, and reads no more than the size given).
pub const MAX: u64 = 50 << 20;

/// What a path a session named is judged by.
pub struct Scope {
    /// The session's folder: relative paths are read against it. None: the session is gone.
    pub cwd: Option<PathBuf>,
    /// Its transcripts (a subagent's too): the file must be named in one of them.
    pub transcripts: Vec<PathBuf>,
    /// Home, as written and with links resolved.
    pub homes: Vec<PathBuf>,
    /// The agents' own hidden folders in home (~/.claude, ~/.codex, ~/.omp), likewise: the
    /// only hidden folders in home whose files may go.
    pub agent_homes: Vec<PathBuf>,
}

impl Scope {
    pub fn new(cwd: Option<PathBuf>, transcripts: Vec<PathBuf>) -> Scope {
        let both = |p: PathBuf| {
            let real = p.canonicalize().ok();
            std::iter::once(p).chain(real).collect::<Vec<_>>()
        };
        let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
        Scope {
            cwd,
            transcripts,
            homes: both(home.clone()),
            agent_homes: [crate::paths::claude_home(), crate::paths::codex_home(), home.join(".omp")]
                .into_iter()
                .flat_map(both)
                .collect(),
        }
    }
}

/// The file `path` (as the agent wrote it) names, for the phone: an existing file of at most
/// `MAX` bytes, named in one of the session's transcripts, not a secret (`secret`), and for
/// a relative path inside the session's folder. Touches the file system.
pub fn find(path: &str, scope: &Scope) -> Result<(PathBuf, RemoteFile)> {
    let text = path.trim();
    anyhow::ensure!(!text.is_empty() && !text.contains('\0'), "no file named");
    let home = scope.homes.first().filter(|h| h.is_absolute());
    let (named, inside) = if let Some(rest) = text.strip_prefix("~/") {
        (home.ok_or_else(|| anyhow!("no home folder"))?.join(rest), None)
    } else if Path::new(text).is_absolute() {
        (PathBuf::from(text), None)
    } else {
        let cwd = scope.cwd.as_ref().ok_or_else(|| anyhow!("{text}: the session is gone"))?;
        (cwd.join(text), Some(cwd))
    };
    let real = named.canonicalize().map_err(|e| open_error(e, text))?;
    anyhow::ensure!(!secret(&named, scope) && !secret(&real, scope), "{text}: Mau doesn't hand out files like this");
    if let Some(cwd) = inside {
        let cwd = cwd.canonicalize().map_err(|e| anyhow!("{}: {e}", cwd.display()))?;
        anyhow::ensure!(real.starts_with(&cwd), "{text}: outside the session's folder");
    }
    let meta = std::fs::metadata(&real).map_err(|e| open_error(e, text))?;
    anyhow::ensure!(meta.is_file(), "{text}: not a file");
    anyhow::ensure!(meta.len() <= MAX, "{text}: too big ({} MB, at most {} MB)", meta.len() >> 20, MAX >> 20);
    let forms = [text.to_string(), named.to_string_lossy().into_owned(), real.to_string_lossy().into_owned()];
    anyhow::ensure!(
        scope.transcripts.iter().any(|t| forms.iter().any(|f| crate::server::mentions(t, f))),
        "{text}: not a file the agent named"
    );
    let modified_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64);
    let file = RemoteFile { path: real.to_string_lossy().into_owned(), size: meta.len(), modified_ms };
    Ok((real, file))
}

/// What a refusal over macOS's privacy protection says after the path, then the binary to let
/// in and ")": the phone looks for it to say it in its own words (`MauError.noAccess`,
/// ios/App/Backend.swift; keep the two the same).
pub const NO_ACCESS: &str = "macOS keeps Mau out of this folder (Full Disk Access for ";

/// `e`, the error opening `path`, in words that say what to do when it is macOS's: Documents,
/// Desktop, Downloads, iCloud Drive and other disks are closed to a host launchd started (it
/// gets no prompt, only "Operation not permitted") until it has Full Disk Access.
pub fn open_error(e: std::io::Error, path: &str) -> anyhow::Error {
    const EPERM: i32 = 1;
    // On Linux "Operation not permitted" is the file's own business (attributes, AppArmor).
    if e.raw_os_error() != Some(EPERM) || !cfg!(target_os = "macos") {
        return anyhow!("{path}: {e}");
    }
    anyhow!(
        "{path}: {NO_ACCESS}{}). On the Mac: System Settings → Privacy & Security → Full Disk Access, add mau-host with + and turn it on, then run `mau install`.",
        exe()
    )
}

/// Whether this process may read what macOS protects: its own privacy database opens only then.
/// Linux has no such gate.
pub fn full_disk_access() -> bool {
    if !cfg!(target_os = "macos") {
        return true;
    }
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from).filter(|h| h.is_absolute()) else { return true };
    std::fs::File::open(home.join("Library/Application Support/com.apple.TCC/TCC.db")).is_ok()
}

/// What to add in System Settings: this binary.
pub fn exe() -> String {
    std::env::current_exe().ok().and_then(|p| p.canonicalize().ok()).map_or_else(|| "mau-host".into(), |p| p.display().to_string())
}

/// A file that holds keys, tokens or passwords, or lives where such files do: a repository's
/// insides, the ssh, cloud and keychain folders, and any hidden folder right in home but the
/// agents' own (~/.config and the like keep other programs' tokens).
fn secret(p: &Path, scope: &Scope) -> bool {
    const DIRS: &[&str] = &[".git", ".ssh", ".gnupg", ".aws", ".azure", ".kube", ".docker", ".password-store", "keychains"];
    const NAMES: &[&str] = &[
        ".netrc", ".npmrc", ".pypirc", ".pgpass", ".htpasswd", "credentials", "credentials.json", ".credentials.json", "auth.json",
    ];
    const EXTS: &[&str] = &[".pem", ".key", ".p8", ".p12", ".pfx", ".keychain", ".keychain-db", ".kdbx", ".mobileprovision"];
    let name = p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let env = name.starts_with(".env") && ![".example", ".sample", ".template"].iter().any(|e| name.ends_with(e));
    let keys = ["id_rsa", "id_ed25519", "id_ecdsa", "id_dsa"].iter().any(|k| name.starts_with(k));
    let named = env || keys || NAMES.contains(&name.as_str()) || EXTS.iter().any(|e| name.ends_with(e)) || name.ends_with("_history");
    let in_dir = p
        .components()
        .any(|c| matches!(c, Component::Normal(s) if DIRS.contains(&s.to_string_lossy().to_ascii_lowercase().as_str())));
    let hidden_in_home = scope.homes.iter().any(|h| {
        p.strip_prefix(h)
            .ok()
            .and_then(|r| r.components().next())
            .is_some_and(|c| c.as_os_str().to_string_lossy().starts_with('.'))
    }) && !scope.agent_homes.iter().any(|h| p.starts_with(h));
    named || in_dir || hidden_in_home
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_files_the_agent_named_and_no_secrets() {
        let root = std::env::temp_dir().join(format!("mau-files-{}", std::process::id())).canonicalize_or_self();
        let _ = std::fs::remove_dir_all(&root);
        let (home, project, elsewhere) = (root.join("home"), root.join("home/src/app"), root.join("other"));
        for d in [&project.join("out"), &project.join(".git"), &home.join(".config/gh"), &home.join(".claude/plans"), &elsewhere] {
            std::fs::create_dir_all(d).unwrap();
        }
        let files = [
            project.join("out/report.md"),
            project.join("notes.md"),
            project.join(".env"),
            project.join(".env.example"),
            project.join(".git/config"),
            project.join("server.pem"),
            home.join(".config/gh/hosts.yml"),
            home.join(".claude/plans/plan.md"),
            elsewhere.join("page.html"),
            elsewhere.join("unnamed.txt"),
        ];
        for f in &files {
            std::fs::write(f, "x").unwrap();
        }
        std::os::unix::fs::symlink(home.join(".config/gh/hosts.yml"), project.join("hosts.md")).unwrap();
        let transcript = root.join("t.jsonl");
        let mut said: Vec<String> = files.iter().filter(|f| !f.ends_with("unnamed.txt")).map(|f| f.display().to_string()).collect();
        said.extend(["out/report.md".into(), "hosts.md".into(), "../../../other/page.html".into(), "~/.claude/plans/plan.md".into()]);
        std::fs::write(&transcript, said.join("\n")).unwrap();
        let scope = Scope {
            cwd: Some(project.clone()),
            transcripts: vec![transcript],
            homes: vec![home.clone()],
            agent_homes: vec![home.join(".claude")],
        };
        let get = |p: &str| find(p, &scope).map(|(real, f)| (real, f.size));

        let (real, size) = get("out/report.md").expect("relative, named");
        assert_eq!((real, size), (project.join("out/report.md"), 1));
        assert!(get(&project.join("notes.md").display().to_string()).is_ok(), "absolute, named");
        assert!(get(&elsewhere.join("page.html").display().to_string()).is_ok(), "outside the project, named");
        assert!(get("~/.claude/plans/plan.md").is_ok(), "the agent's own folder");
        assert!(get(&project.join(".env.example").display().to_string()).is_ok(), "an example is not a secret");

        assert!(get(&elsewhere.join("unnamed.txt").display().to_string()).is_err(), "never named");
        assert!(get(&project.join(".env").display().to_string()).is_err(), ".env");
        assert!(get(&project.join(".git/config").display().to_string()).is_err(), "a repository's insides");
        assert!(get(&project.join("server.pem").display().to_string()).is_err(), "a key");
        assert!(get(&home.join(".config/gh/hosts.yml").display().to_string()).is_err(), "another program's settings");
        assert!(get("hosts.md").is_err(), "a link to a secret");
        assert!(get("../../../other/page.html").is_err(), "relative, out of the session's folder");
        assert!(get(&project.join("out").display().to_string()).is_err(), "a folder");
        assert!(get("").is_err());

        let gone = Scope { cwd: None, ..scope };
        assert!(find("out/report.md", &gone).is_err(), "relative without a session");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn macos_refusal_says_what_to_do() {
        let denied = open_error(std::io::Error::from_raw_os_error(1), "~/Documents/report.pdf").to_string();
        if cfg!(target_os = "macos") {
            assert!(denied.starts_with(&format!("~/Documents/report.pdf: {NO_ACCESS}{})", exe())), "{denied}");
            assert!(denied.contains("mau install"), "{denied}");
        } else {
            assert!(!denied.contains(NO_ACCESS), "Linux has no Full Disk Access: {denied}");
        }
        let other = open_error(std::io::Error::from_raw_os_error(13), "a.pdf").to_string();
        assert!(!other.contains(NO_ACCESS), "a file's own permissions are not macOS's: {other}");
    }

    trait OrSelf {
        fn canonicalize_or_self(self) -> PathBuf;
    }

    impl OrSelf for PathBuf {
        /// The temp folder is behind a link on macOS (/var → /private/var).
        fn canonicalize_or_self(self) -> PathBuf {
            std::fs::create_dir_all(&self).ok();
            self.canonicalize().unwrap_or(self)
        }
    }
}
