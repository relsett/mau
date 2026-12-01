//! `mau claude …` / `mau codex …`: starts the agent where the phone can see it.
//! Inside tmux or a Herdr pane the agent simply runs there; anywhere else it gets
//! a new tmux session named after the folder, and the terminal attaches to it.

use std::{os::unix::process::CommandExt, path::Path, process::Command};

use anyhow::{Result, bail};

pub fn run(agent: &str, args: &[String]) -> Result<()> {
    if find(agent).is_none() {
        bail!("{agent} is not installed");
    }
    if std::env::var_os("TMUX").is_some() || std::env::var_os("HERDR_PANE_ID").is_some() {
        return Err(Command::new(agent).args(args).exec().into());
    }
    let Some(tmux) = find("tmux") else {
        bail!("Mau needs tmux: brew install tmux");
    };
    let dir = std::env::current_dir()?;
    let taken = String::from_utf8_lossy(
        &Command::new(&tmux).args(["list-sessions", "-F", "#{session_name}"]).output().map(|o| o.stdout).unwrap_or_default(),
    )
    .lines()
    .map(str::to_string)
    .collect::<Vec<_>>();
    let name = session_name(&dir, agent, &taken);
    Err(Command::new(tmux)
        .args(["new-session", "-s", &name, "-c"])
        .arg(&dir)
        .arg("--")
        .arg(agent)
        .args(args)
        .exec()
        .into())
}

/// "mau-claude", then "mau-claude-2", … — tmux forbids "." and ":" in names.
fn session_name(dir: &Path, agent: &str, taken: &[String]) -> String {
    let folder = dir.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    let clean: String = folder.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
    let base = match clean.trim_matches('-') {
        "" => agent.to_string(),
        f => format!("{f}-{agent}"),
    };
    (1..)
        .map(|n| if n == 1 { base.clone() } else { format!("{base}-{n}") })
        .find(|n| !taken.contains(n))
        .unwrap()
}

/// The user's shell, for login shells that find the agents' PATH: `SHELL`, which launchd and
/// systemd services may lack, else zsh (the Mac's default) or bash (Linux's).
pub fn login_shell() -> String {
    std::env::var("SHELL")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| if Path::new("/bin/zsh").is_file() { "/bin/zsh".into() } else { "/bin/bash".into() })
}

/// The program on PATH, plus Homebrew's folders that a fresh shell may lack.
pub fn find(name: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var("PATH").unwrap_or_default();
    path.split(':')
        .chain(["/opt/homebrew/bin", "/usr/local/bin"])
        .map(|d| Path::new(d).join(name))
        .find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        let taken = vec!["mau-claude".to_string()];
        assert_eq!(session_name(Path::new("/Users/me/mau"), "codex", &taken), "mau-codex");
        assert_eq!(session_name(Path::new("/Users/me/mau"), "claude", &taken), "mau-claude-2");
        assert_eq!(session_name(Path::new("/Users/me/my.site"), "claude", &[]), "my-site-claude");
        assert_eq!(session_name(Path::new("/"), "claude", &[]), "claude");
    }
}
