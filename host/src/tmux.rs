//! tmux backend: find panes that run an agent, read them, type into them, open new ones.

use std::process::Stdio;

use anyhow::{Context, Result, bail};
use tokio::{io::AsyncWriteExt, process::Command};

#[derive(Clone, Debug, Default)]
pub struct Tmux {
    /// `-L <socket>`: a private server (tests); None = the user's default server.
    pub socket: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Pane {
    pub id: String,
    pub pid: u32,
    pub cwd: String,
    pub title: String,
    /// Unix seconds of the window's last activity.
    pub activity: i64,
    /// The active pane of the active window of a session a terminal shows.
    pub visible: bool,
    /// The tmux session's name, and its place among the sessions (1 = the first made).
    pub session: String,
    pub session_order: u32,
}

impl Tmux {
    fn cmd(&self) -> Command {
        let mut c = Command::new("tmux");
        // launchd gives no UTF-8 locale; without -u tmux turns tabs and non-ASCII into '_'.
        c.arg("-u");
        if std::env::var_os("LANG").is_none() && std::env::var_os("LC_ALL").is_none() {
            c.env("LANG", "en_US.UTF-8");
        }
        if let Some(s) = &self.socket {
            c.args(["-L", s]);
        }
        c.stdin(Stdio::null()).kill_on_drop(true);
        c
    }

    async fn run(&self, args: &[&str]) -> Result<String> {
        let out = self.cmd().args(args).output().await.context("tmux")?;
        if !out.status.success() {
            bail!("tmux {}: {}", args.first().unwrap_or(&""), String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// All panes, or none when no tmux server runs.
    pub async fn panes(&self) -> Vec<Pane> {
        const F: &str = "#{pane_id}\t#{pane_pid}\t#{session_id}\t#{session_name}\t#{window_activity}\t#{pane_active}#{window_active}#{session_attached}\t#{pane_current_path}\t#{pane_title}";
        let Ok(out) = self.run(&["list-panes", "-a", "-F", F]).await else { return vec![] };
        parse_panes(&out)
    }

    /// The last `history` lines of scrollback plus the screen, with colours, wrapped lines
    /// joined (the phone wraps to its own width).
    pub async fn capture(&self, pane: &str, history: u32) -> Result<String> {
        let start = format!("-{history}");
        self.run(&["capture-pane", "-p", "-e", "-J", "-t", pane, "-S", &start]).await
    }

    /// Just the visible screen (for status detection).
    pub async fn screen(&self, pane: &str) -> Result<String> {
        self.run(&["capture-pane", "-p", "-J", "-t", pane]).await
    }

    /// Pastes `text` (bracketed if the app asked for it) and optionally presses Enter.
    pub async fn send_text(&self, pane: &str, text: &str, submit: bool) -> Result<()> {
        if !text.is_empty() {
            // A buffer of its own per paste: two sends at once must not swap texts.
            static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let buffer = format!("mau-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
            let mut child = self.cmd().args(["load-buffer", "-b", &buffer, "-"]).stdin(Stdio::piped()).spawn()?;
            child.stdin.take().context("stdin")?.write_all(text.as_bytes()).await?;
            let status = child.wait().await?;
            anyhow::ensure!(status.success(), "tmux load-buffer failed");
            self.run(&["paste-buffer", "-p", "-d", "-b", &buffer, "-t", pane]).await?;
        }
        if submit {
            // TUIs treat an Enter glued to a paste as part of it; give them a beat.
            tokio::time::sleep(std::time::Duration::from_millis(60)).await;
            self.run(&["send-keys", "-t", pane, "Enter"]).await?;
        }
        Ok(())
    }

    /// Ctrl+U `times` over, in one write.
    pub async fn kill_rows(&self, pane: &str, times: usize) -> Result<()> {
        let mut args = vec!["send-keys", "-t", pane];
        args.extend(std::iter::repeat_n("C-u", times));
        self.run(&args).await.map(|_| ())
    }

    pub async fn key(&self, pane: &str, key: &str) -> Result<()> {
        let name = match key {
            "Enter" | "Escape" | "Up" | "Down" | "Tab" | "Right" | "Left" | "BTab" => key,
            // Claude Code: the queued message goes now (the running command moves to the background).
            "SendNow" => return self.run(&["send-keys", "-t", pane, "C-x", "C-s"]).await.map(|_| ()),
            k if k.chars().count() == 1 => return self.run(&["send-keys", "-t", pane, "-l", k]).await.map(|_| ()),
            other => bail!("unknown key {other}"),
        };
        self.run(&["send-keys", "-t", pane, name]).await.map(|_| ())
    }

    /// Starts `command` in a new detached session named `name`; returns the pane id.
    pub async fn new_session(&self, name: &str, cwd: &str, command: &str) -> Result<String> {
        let out = self.run(&["new-session", "-d", "-P", "-F", "#{pane_id}", "-s", name, "-c", cwd, command]).await?;
        Ok(out.trim().to_string())
    }

    pub async fn close(&self, pane: &str) -> Result<()> {
        self.run(&["kill-pane", "-t", pane]).await.map(|_| ())
    }

    /// tmux is there to start a session in.
    pub async fn installed(&self) -> bool {
        self.run(&["-V"]).await.is_ok()
    }

    pub async fn session_exists(&self, name: &str) -> bool {
        self.run(&["has-session", "-t", &format!("={name}")]).await.is_ok()
    }

    pub async fn kill_server(&self) {
        let _ = self.run(&["kill-server"]).await;
    }
}

/// `list-panes` lines in `Tmux::panes`'s format.
fn parse_panes(out: &str) -> Vec<Pane> {
    out.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.splitn(8, '\t').collect();
            Some(Pane {
                id: f.first()?.to_string(),
                pid: f.get(1)?.parse().ok()?,
                // "$3": tmux numbers its sessions as it makes them.
                session_order: f.get(2)?.trim_start_matches('$').parse::<u32>().map_or(0, |n| n + 1),
                session: f.get(3)?.to_string(),
                activity: f.get(4)?.parse().unwrap_or(0),
                visible: f.get(5).is_some_and(|v| v.starts_with("11") && v.len() > 2 && &v[2..] != "0"),
                // The path and the title last: either may hold a tab, the title more often.
                cwd: f.get(6)?.to_string(),
                title: f.get(7).unwrap_or(&"").to_string(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panes_carry_their_tmux_session() {
        let out = "%1\t100\t$0\tmain\t1700000000\t111\t/a\tclaude\twith a tab\n%7\t200\t$4\twork\t0\t100\t/b\t\n";
        let panes = parse_panes(out);
        assert_eq!(panes.len(), 2);
        assert_eq!((panes[0].session.as_str(), panes[0].session_order, panes[0].title.as_str()), ("main", 1, "claude\twith a tab"));
        assert!(panes[0].visible && !panes[1].visible);
        assert_eq!((panes[0].cwd.as_str(), panes[0].activity, panes[1].cwd.as_str()), ("/a", 1_700_000_000, "/b"));
        assert_eq!((panes[1].session.as_str(), panes[1].session_order, panes[1].title.as_str()), ("work", 5, ""));
    }
}
