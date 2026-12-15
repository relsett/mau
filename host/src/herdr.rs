//! Herdr backend over its socket API (newline-delimited JSON: {id, method, params} →
//! {id, result} | {id, error}). Herdr already tracks agents, their state and session ids.

use std::{collections::HashSet, path::PathBuf, sync::{Arc, Mutex}, time::Duration};

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
};

/// `space` for a new session that opens a new Herdr space.
pub const NEW_SPACE: &str = "new";

/// For the shell of a pane opened for an agent: oh-my-zsh asks whether to update as the shell
/// starts, every time until answered, and would take the first letter Herdr types as the
/// answer. The shells you open yourself still ask.
pub(crate) fn shell_env() -> Value {
    json!({"DISABLE_AUTO_UPDATE": "true"})
}

#[derive(Clone, Debug)]
pub struct Herdr {
    pub socket: PathBuf,
    /// How long a started agent has to show up in front of its pane's shell.
    pub launch_wait: Duration,
    answering: Arc<Mutex<HashSet<String>>>,
}

/// How a start typed into a pane's shell went.
#[derive(Debug, PartialEq)]
enum Launch {
    /// The agent runs in front of the shell.
    Running,
    /// The shell ran the command without its first letters ("command not found: odex"): what
    /// it said, and the shell (to type it again for).
    Eaten { said: String, shell: String },
    /// Neither seen in time (a slow shell, an agent that ended at once), or Herdr cannot tell.
    Unknown,
}

#[derive(Clone, Debug)]
pub struct Agent {
    pub pane_id: String,
    /// Herdr's id of the pane's terminal: unlike the pane id, never given out again.
    pub terminal: String,
    pub agent: String,
    pub status: String,
    pub cwd: String,
    pub title: String,
    /// Claude session id / Codex thread id.
    pub session: Option<String>,
    /// The pane is the one in front in Herdr.
    pub focused: bool,
    pub tab_id: String,
    /// The tab's label: Herdr's own (the tab's number, "Shell", "New thread", then the agent's
    /// title) until you rename the tab; see `sessions::herdr_default_label`.
    pub tab_label: String,
    pub space_id: String,
    pub space_label: String,
    /// The space's place in Herdr's sidebar (1 = top).
    pub space_number: u32,
}

/// A split tab can follow either pane's title as focus moves. Don't mistake the
/// other agent's title for a manual rename of this pane.
fn tab_label(tab: &Value, pane: &Value, agents: &[Value]) -> String {
    let label = tab["label"].as_str().unwrap_or_default();
    // The pane's optional name below can replace its terminal title. Don't let
    // a copy of the launch command on the tab take precedence over that name.
    if pane["agent"] == "agy" && pane["terminal_title_stripped"] == label && label.starts_with("agy ") {
        return String::new();
    }
    if tab["pane_count"].as_u64().unwrap_or(0) > 1 && agents.iter().any(|other| {
        other["tab_id"] == pane["tab_id"] && other["pane_id"] != pane["pane_id"]
            && (other["terminal_title_stripped"] == label || other["name"] == label)
    }) {
        return String::new();
    }
    label.to_string()
}

impl Default for Herdr {
    fn default() -> Self {
        let home = std::env::var("HOME").unwrap_or_default();
        let socket = std::env::var("HERDR_SOCKET").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(home).join(".config/herdr/herdr.sock"));
        Herdr { socket, launch_wait: Duration::from_secs(8), answering: Default::default() }
    }
}

/// How long a call may take: starting an agent waits for it to be ready; anything the
/// once-a-second scan or a tap on the phone asks must not hang them.
fn timeout(method: &str) -> Duration {
    match method {
        "agent.start" | "workspace.create" | "tab.create" => Duration::from_secs(60),
        "agent.prompt" => Duration::from_secs(10),
        _ => Duration::from_secs(2),
    }
}

pub(crate) const CODEX_REPLY: &str = "<send_user_message_question_reply>";

/// The last › is Codex's composer. Earlier ones can be messages in the chat.
pub(crate) fn codex_answer_in_input(screen: &str) -> bool {
    // A long reply wraps. Stop at the gap before the footer, which can quote the
    // opening message of this thread, including the very same tag.
    let mut input = String::new();
    let mut reading = false;
    for line in screen.lines().map(str::trim) {
        if line.starts_with('›') {
            input.clear();
            reading = true;
        } else if line.is_empty() {
            reading = false;
        }
        if reading {
            input.push_str(line);
        }
    }
    input.contains(CODEX_REPLY)
}

/// Keep another request from pasting into the same pane before Enter, even from a second phone.
struct Answering<'a>(&'a Herdr, &'a str);

impl Drop for Answering<'_> {
    fn drop(&mut self) {
        self.0.answering.lock().unwrap().remove(self.1);
    }
}

impl Herdr {
    pub async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let stream = tokio::time::timeout(Duration::from_secs(2), UnixStream::connect(&self.socket))
            .await
            .context("herdr: connect timeout")?
            .context("herdr not running")?;
        let (r, mut w) = stream.into_split();
        let req = json!({"id": "mau", "method": method, "params": params});
        w.write_all(format!("{req}\n").as_bytes()).await?;
        let mut line = String::new();
        tokio::time::timeout(timeout(method), BufReader::new(r).read_line(&mut line))
            .await
            .context("herdr: no answer")??;
        let v: Value = serde_json::from_str(&line).context("herdr: bad json")?;
        if let Some(err) = v.get("error") {
            let code = err.get("code").and_then(Value::as_str).unwrap_or("error");
            bail!("herdr {method}: {code}: {}", err.get("message").and_then(Value::as_str).unwrap_or_default());
        }
        v.get("result").cloned().ok_or_else(|| anyhow!("herdr {method}: no result"))
    }

    pub async fn running(&self) -> bool {
        self.call("agent.list", json!({})).await.is_ok()
    }

    /// The agents Herdr runs. An error means Herdr did not answer (not running, or busy), not
    /// that it runs none.
    pub async fn agents(&self) -> Result<Vec<Agent>> {
        let (agents, tabs, spaces) =
            tokio::join!(self.call("agent.list", json!({})), self.call("tab.list", json!({})), self.call("workspace.list", json!({})));
        let v = agents?;
        let s = |a: &Value, k: &str| a.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let find = |list: &Result<Value>, key: &str, field: &str, id: &str| -> Option<Value> {
            list.as_ref().ok()?.get(key)?.as_array()?.iter().find(|x| x.get(field).and_then(Value::as_str) == Some(id)).cloned()
        };
        Ok(v.get("agents")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .map(|a| {
                        let tab = find(&tabs, "tabs", "tab_id", &s(a, "tab_id")).unwrap_or_default();
                        let space = find(&spaces, "workspaces", "workspace_id", &s(a, "workspace_id")).unwrap_or_default();
                        (a, tab, space)
                    })
                    .map(|(a, tab, space)| Agent {
                        tab_id: s(a, "tab_id"),
                        tab_label: tab_label(&tab, a, list),
                        space_id: s(a, "workspace_id"),
                        space_label: s(&space, "label"),
                        space_number: space.get("number").and_then(Value::as_u64).unwrap_or(0) as u32,
                        pane_id: s(a, "pane_id"),
                        terminal: s(a, "terminal_id"),
                        agent: s(a, "agent"),
                        status: s(a, "agent_status"),
                        cwd: s(a, "cwd"),
                        title: if a["agent"] == "agy" && !s(a, "name").is_empty() {
                            s(a, "name")
                        } else {
                            s(a, "terminal_title_stripped")
                        },
                        session: a.pointer("/agent_session/value").and_then(Value::as_str).map(String::from),
                        focused: a.get("focused").and_then(Value::as_bool).unwrap_or(false),
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    /// The pid of the shell a pane runs (its agent is a child of it).
    pub async fn shell_pid(&self, pane: &str) -> Result<u32> {
        let v = self.call("pane.process_info", json!({"pane_id": pane})).await?;
        v.pointer("/process_info/shell_pid").and_then(Value::as_u64).map(|p| p as u32).ok_or_else(|| anyhow!("herdr pane.process_info: no shell"))
    }

    pub async fn read(&self, pane: &str, lines: u32, ansi: bool) -> Result<String> {
        let source = if ansi { "recent_unwrapped" } else { "visible" };
        let v = self
            .call(
                "pane.read",
                json!({"pane_id": pane, "source": source, "lines": lines, "format": if ansi {"ansi"} else {"text"}, "strip_ansi": !ansi}),
            )
            .await?;
        Ok(v.pointer("/read/text").or_else(|| v.get("text")).and_then(Value::as_str).unwrap_or_default().to_string())
    }

    /// Submits a prompt the way Herdr does it for each agent; falls back to raw text + Enter
    /// when the agent sits at a question (Herdr refuses prompts then).
    pub async fn send_text(&self, pane: &str, text: &str, submit: bool) -> Result<()> {
        if submit && !text.is_empty() {
            match self.call("agent.prompt", json!({"target": pane, "text": text})).await {
                Ok(_) => return Ok(()),
                // Typing into an open question would answer it (Enter on "No, exit" quits).
                Err(e) if e.to_string().contains("blocked") => anyhow::bail!("The agent waits for an answer first"),
                // Herdr does not count the pane as its agent yet (a Codex just started from the
                // phone): typed into its composer, the prompt goes all the same.
                Err(e) if e.to_string().contains("agent_not_ready") => {}
                Err(e) => return Err(e),
            }
        }
        self.paste(pane, text, submit.then_some(Duration::from_millis(60))).await
    }

    async fn paste(&self, pane: &str, text: &str, enter_after: Option<Duration>) -> Result<()> {
        if !text.is_empty() {
            self.call("pane.send_text", json!({"pane_id": pane, "text": text})).await?;
        }
        if let Some(wait) = enter_after {
            tokio::time::sleep(wait).await;
            self.key(pane, "Enter").await?;
        }
        Ok(())
    }

    /// Codex with an open question reads as blocked to Herdr, yet it waits for a message.
    pub async fn type_in(&self, pane: &str, text: &str) -> Result<()> {
        anyhow::ensure!(self.answering.lock().unwrap().insert(pane.to_string()), "An answer is already being sent.");
        let _answering = Answering(self, pane);
        // A previous attempt can still be in the box. Neither append to it nor submit
        // whatever else the user may have typed there.
        const UNSENT: &str = "Check the unsent answer in Codex.";
        anyhow::ensure!(!codex_answer_in_input(&self.read(pane, 80, false).await?), UNSENT);
        // At 60 ms Codex 0.177 can still take Enter as a newline in the paste.
        self.paste(pane, text, Some(Duration::from_millis(350))).await?;
        // Let it redraw. Never press Enter a second time on the user's behalf.
        if text.starts_with(CODEX_REPLY) {
            tokio::time::sleep(Duration::from_millis(350)).await;
            if let Ok(screen) = self.read(pane, 80, false).await {
                anyhow::ensure!(!codex_answer_in_input(&screen), UNSENT);
            }
        }
        Ok(())
    }

    /// Ctrl+U `times` over, in one call.
    pub async fn kill_rows(&self, pane: &str, times: usize) -> Result<()> {
        self.call("pane.send_keys", json!({"pane_id": pane, "keys": vec!["ctrl+u"; times]})).await.map(|_| ())
    }

    pub async fn key(&self, pane: &str, key: &str) -> Result<()> {
        let name = match key {
            "Escape" => "esc",
            "Enter" => "Enter",
            "Up" | "Down" | "Tab" | "Right" | "Left" => key,
            "BTab" => "shift+tab",
            // Claude Code: the queued message goes now (the running command moves to the background).
            "SendNow" => {
                return self.call("pane.send_keys", json!({"pane_id": pane, "keys": ["ctrl+x", "ctrl+s"]})).await.map(|_| ());
            }
            k if k.chars().count() == 1 => {
                return self.call("pane.send_text", json!({"pane_id": pane, "text": k})).await.map(|_| ());
            }
            other => bail!("unknown key {other}"),
        };
        self.call("pane.send_keys", json!({"pane_id": pane, "keys": [name]})).await.map(|_| ())
    }

    pub async fn close(&self, pane: &str) -> Result<()> {
        self.call("pane.close", json!({"pane_id": pane})).await.map(|_| ())
    }

    /// Names the tab; "" hands its name back to the agent's title.
    pub async fn rename_tab(&self, tab: &str, label: &str) -> Result<()> {
        self.call("tab.rename", json!({"tab_id": tab, "label": label})).await.map(|_| ())
    }

    /// The spaces (workspaces) in sidebar order, each with the folder its agents work in.
    pub async fn spaces(&self) -> Vec<mau_core::proto::Space> {
        let (list, agents) = tokio::join!(self.call("workspace.list", json!({})), self.agents());
        let Ok(v) = list else { return vec![] };
        let agents = agents.unwrap_or_default();
        let mut list: Vec<_> = v
            .get("workspaces")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|w| {
                let id = w.get("workspace_id").and_then(Value::as_str).unwrap_or_default().to_string();
                mau_core::proto::Space {
                    folder: common_folder(agents.iter().filter(|a| a.space_id == id).map(|a| a.cwd.as_str())),
                    id,
                    name: w.get("label").and_then(Value::as_str).unwrap_or_default().to_string(),
                    number: w.get("number").and_then(Value::as_u64).unwrap_or(0) as u32,
                    holder: Some(crate::sessions::Backend::Herdr.name().into()),
                }
            })
            .filter(|s| !s.id.is_empty())
            .collect();
        list.sort_by_key(|s| s.number);
        list
    }

    /// Opens a tab in `space`, or in the space that already works in `cwd` (or a new one,
    /// called `space_name`, else after its folder), starts the agent there and returns its
    /// pane id. The tab has no label of its own, so Herdr names it after the agent's title,
    /// like a tab opened by hand.
    pub async fn new_session(&self, agent: &str, cwd: &str, name: &str, args: Vec<String>, space: Option<String>, space_name: Option<String>) -> Result<String> {
        let workspace = match space {
            // The phone asked for a space of its own.
            Some(s) if s == NEW_SPACE => None,
            Some(s) => Some(s),
            None => self.agents().await?.into_iter().find(|a| a.cwd == cwd).map(|a| a.space_id),
        };
        let tab_id = match workspace {
            Some(ws) => {
                let v = self.call("tab.create", json!({"workspace_id": ws, "cwd": cwd, "env": shell_env()})).await?;
                v.pointer("/tab/tab_id").and_then(Value::as_str).map(String::from)
            }
            None => {
                let named = space_name.as_deref().map(str::trim).filter(|n| !n.is_empty());
                let label = named.or_else(|| std::path::Path::new(cwd).file_name().and_then(|s| s.to_str())).unwrap_or("mau");
                let v = self.call("workspace.create", json!({"cwd": cwd, "label": label, "env": shell_env()})).await?;
                v.pointer("/workspace/active_tab_id").and_then(Value::as_str).map(String::from)
            }
        }
        .ok_or_else(|| anyhow!("herdr: no tab created"))?;
        let panes = self.call("pane.list", json!({})).await?;
        let pane_id = panes
            .get("panes")
            .and_then(Value::as_array)
            .and_then(|l| l.iter().find(|p| p.get("tab_id").and_then(Value::as_str) == Some(&tab_id)))
            .and_then(|p| p.get("pane_id").and_then(Value::as_str))
            .ok_or_else(|| anyhow!("herdr: new tab has no pane"))?
            .to_string();
        self.start_in(&pane_id, agent, name, &args).await?;
        Ok(pane_id)
    }

    /// Starts the agent in the fresh pane's shell and sees it run.
    async fn start_in(&self, pane_id: &str, agent: &str, name: &str, args: &[String]) -> Result<()> {
        // `args` go as a list: Herdr types the command into the pane's shell and quotes each
        // argument for that shell itself (it refuses one it cannot encode safely, with
        // `invalid_agent_argument`), so they are passed as they are, not shell-quoted here.
        self.start_agent(pane_id, agent, name, args).await?;
        // Herdr types it into a shell that may still be starting, and one that asks something
        // as it starts takes the first letter as its answer (oh-my-zsh's "Would you like to
        // update? [Y/n]", kept away by `shell_env`, is one): the shell ran "odex …", the
        // agent never started, yet Herdr listed the pane as the agent's and the phone typed
        // into a bare shell. Seen so, the shell is idle again, and Herdr, still waiting for
        // its agent there, takes no second start: the command is typed again here.
        let (said, shell) = match self.watch_launch(pane_id, agent, 0).await {
            Launch::Running | Launch::Unknown => return Ok(()),
            Launch::Eaten { said, shell } => (said, shell),
        };
        let typed = match command_line(&shell, agent, args) {
            Some(line) => self.paste(pane_id, &line, Some(Duration::from_millis(60))).await.is_ok(),
            None => false,
        };
        if typed {
            match self.watch_launch(pane_id, agent, 1).await {
                Launch::Running | Launch::Unknown => return Ok(()),
                Launch::Eaten { .. } => {}
            }
        }
        // A pane Herdr counts as the agent's would show on the phone as a session.
        let _ = self.close(pane_id).await;
        bail!("{agent} did not start: {said}")
    }

    /// Watches the pane until the agent runs in front of its shell, or the shell says it ran
    /// the command without its first letters more than `eaten_before` times.
    async fn watch_launch(&self, pane: &str, agent: &str, eaten_before: usize) -> Launch {
        let started = std::time::Instant::now();
        loop {
            let info = match self.call("pane.process_info", json!({"pane_id": pane})).await {
                Ok(v) => v.get("process_info").cloned().unwrap_or(v),
                // "unknown variant `pane.process_info`": a Herdr from before it.
                Err(e) if e.to_string().contains("unknown variant") => return Launch::Unknown,
                Err(_) => Value::Null,
            };
            let front: Vec<&Value> = info.get("foreground_processes").and_then(Value::as_array).into_iter().flatten().collect();
            let field = |p: &Value, k: &str| p.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
            if front.iter().any(|p| ["name", "argv0", "cmdline"].iter().any(|k| field(p, k).contains(agent))) {
                return Launch::Running;
            }
            let shell_in_front = info.get("shell_pid").is_some_and(|s| !s.is_null() && Some(s) == info.get("foreground_process_group_id"));
            if shell_in_front {
                let screen = self.read(pane, 60, false).await.unwrap_or_default();
                let eaten: Vec<&str> = screen.lines().filter(|l| eaten_line(l, agent)).collect();
                if eaten.len() > eaten_before {
                    let shell = front.first().map(|p| field(p, "name")).unwrap_or_default();
                    return Launch::Eaten { said: eaten.last().unwrap().trim().to_string(), shell };
                }
            }
            if started.elapsed() >= self.launch_wait {
                return Launch::Unknown;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// `agent.start`, again while the shell in a fresh pane is not yet idle for Herdr.
    async fn start_agent(&self, pane: &str, agent: &str, name: &str, args: &[String]) -> Result<()> {
        let mut last = Err(anyhow!("herdr: agent did not start"));
        for _ in 0..10 {
            last = self.call("agent.start", json!({"name": name, "kind": agent, "pane_id": pane, "args": args, "timeout_ms": 30000})).await;
            match &last {
                Ok(_) => break,
                Err(e) if e.to_string().contains("not_ready") || e.to_string().contains("shell") => {
                    tokio::time::sleep(Duration::from_millis(500)).await
                }
                Err(_) => break,
            }
        }
        last.map(|_| ())
    }
}

/// The folder most of a space's agents work in; the first of them when it is a tie.
fn common_folder<'a>(folders: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut seen: Vec<(&str, usize)> = vec![];
    for f in folders.filter(|f| !f.is_empty()) {
        match seen.iter_mut().find(|(known, _)| *known == f) {
            Some((_, n)) => *n += 1,
            None => seen.push((f, 1)),
        }
    }
    // `max_by_key` keeps the last of equals: the first wins when looked at from the end.
    seen.into_iter().rev().max_by_key(|(_, n)| *n).map(|(f, _)| f.to_string())
}

/// A shell's word that it ran the agent's name without its first letters: "zsh: command not
/// found: odex", "bash: laude: command not found", "fish: Unknown command: odex".
fn eaten_line(line: &str, agent: &str) -> bool {
    (line.contains("not found") || line.contains("Unknown command"))
        && line.split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_')).any(|w| w.len() >= 2 && w.len() < agent.len() && agent.ends_with(w))
}

/// The agent's command line as `shell` reads it, or None for a shell we do not know how to
/// quote for, or an argument with a control character (a Tab completes as it is typed).
fn command_line(shell: &str, agent: &str, args: &[String]) -> Option<String> {
    if args.iter().any(|a| a.chars().any(|c| c.is_control() && c != '\n')) {
        return None;
    }
    let quote = |a: &String| match shell.trim_start_matches('-') {
        // In fish's single quotes, \ and \' are escapes.
        "fish" => Some(format!("'{}'", a.replace('\\', "\\\\").replace('\'', "\\'"))),
        "zsh" | "bash" | "sh" | "dash" | "ksh" => Some(crate::server::shell_quote(a)),
        _ => None,
    };
    let args: Option<Vec<String>> = args.iter().map(quote).collect();
    Some(std::iter::once(agent.to_string()).chain(args?).collect::<Vec<_>>().join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::UnixListener;

    /// How the fake pane's shell takes what is typed into it.
    #[derive(Clone, Copy)]
    enum Shell {
        /// It runs the agent.
        Runs,
        /// A form answer already sits in the Codex composer.
        Unsent,
        /// Codex took Enter as a newline.
        Newline,
        /// A question as it starts takes the first letter of the first command; then it runs.
        EatsFirst,
        /// It never runs the agent ("odex", then its own error).
        Never,
        /// A Herdr without `pane.process_info`.
        Old,
        /// `pane.process_info` fails all along (Herdr busy).
        Busy,
    }

    struct Fake {
        herdr: Herdr,
        calls: Arc<Mutex<Vec<(String, Value)>>>,
        socket: PathBuf,
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.socket);
        }
    }

    impl Fake {
        fn count(&self, method: &str) -> usize {
            self.calls.lock().unwrap().iter().filter(|(m, _)| m == method).count()
        }
        fn params(&self, method: &str) -> Vec<Value> {
            self.calls.lock().unwrap().iter().filter(|(m, _)| m == method).map(|(_, p)| p.clone()).collect()
        }
    }

    /// A Herdr with one space ("w1", its agent in "/x") and a fresh pane for each new tab.
    fn fake(shell: Shell) -> Fake {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let socket = std::env::temp_dir().join(format!("mau-herdr-{}-{n}.sock", std::process::id()));
        let _ = std::fs::remove_file(&socket);
        let listener = UnixListener::bind(&socket).unwrap();
        let calls = Arc::new(Mutex::new(Vec::<(String, Value)>::new()));
        let seen = calls.clone();
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else { return };
                let seen = seen.clone();
                tokio::spawn(async move {
                    let (r, mut w) = stream.into_split();
                    let mut line = String::new();
                    BufReader::new(r).read_line(&mut line).await.unwrap();
                    let req: Value = serde_json::from_str(&line).unwrap();
                    let method = req["method"].as_str().unwrap().to_string();
                    // Commands typed into the shell so far: Herdr's start, then ours.
                    let typed = {
                        let mut calls = seen.lock().unwrap();
                        calls.push((method.clone(), req["params"].clone()));
                        calls.iter().filter(|(m, _)| m == "agent.start" || m == "pane.send_text").count()
                    };
                    let running = match shell {
                        Shell::Runs | Shell::Unsent | Shell::Newline => typed >= 1,
                        Shell::EatsFirst => typed >= 2,
                        Shell::Never | Shell::Old | Shell::Busy => false,
                    };
                    let eaten = match shell {
                        Shell::EatsFirst => typed.min(1),
                        Shell::Never => typed,
                        _ => 0,
                    };
                    let screen: String = (0..eaten).map(|_| "% odex -- hi\nzsh: command not found: odex\n").collect::<String>() + "% \n";
                    let screen = if matches!(shell, Shell::Unsent) || (matches!(shell, Shell::Newline) && typed > 0) {
                        "› <send_user_message_question_reply>[]</send_user_message_question_reply>"
                    } else {
                        &screen
                    };
                    let reply = match method.as_str() {
                        "agent.list" => json!({"result": {"agents": [{"pane_id": "w1:p1", "workspace_id": "w1", "cwd": "/x"}]}}),
                        "tab.list" | "workspace.list" => json!({"result": {}}),
                        "workspace.create" => json!({"result": {"workspace": {"workspace_id": "w2", "active_tab_id": "w2:t1"}}}),
                        "tab.create" => json!({"result": {"tab": {"tab_id": "w1:t2"}}}),
                        "pane.list" => json!({"result": {"panes": [{"pane_id": "w2:p1", "tab_id": "w2:t1"}, {"pane_id": "w1:p2", "tab_id": "w1:t2"}]}}),
                        "agent.start" | "pane.send_text" | "pane.send_keys" | "pane.close" => json!({"result": {"type": "ok"}}),
                        "pane.process_info" => match shell {
                            Shell::Old => json!({"error": {"code": "invalid_request", "message": "invalid request: unknown variant `pane.process_info`"}}),
                            Shell::Busy => json!({"error": {"code": "timeout", "message": "busy"}}),
                            _ if running => json!({"result": {"process_info": {"shell_pid": 10, "foreground_process_group_id": 11,
                                "foreground_processes": [{"name": "node", "argv0": "node", "cmdline": "node /opt/homebrew/bin/codex -- hi"}]}}}),
                            _ => json!({"result": {"process_info": {"shell_pid": 10, "foreground_process_group_id": 10,
                                "foreground_processes": [{"name": "zsh", "argv0": "-zsh", "cmdline": "-zsh"}]}}}),
                        },
                        "pane.read" => json!({"result": {"read": {"text": screen}}}),
                        _ => json!({"error": {"code": "unexpected", "message": method}}),
                    };
                    w.write_all(format!("{reply}\n").as_bytes()).await.unwrap();
                });
            }
        });
        Fake { herdr: Herdr { socket: socket.clone(), launch_wait: Duration::from_millis(600), answering: Default::default() }, calls, socket }
    }

    fn hi() -> Vec<String> {
        vec!["--".into(), "hi".into()]
    }

    #[test]
    fn split_tabs_keep_each_agents_title() {
        let agents = [
            json!({"tab_id":"t1","pane_id":"p1","terminal_title_stripped":"Checkout"}),
            json!({"tab_id":"t1","pane_id":"p2","agent":"agy","name":"research","terminal_title_stripped":"agy --add-dir /app"}),
            json!({"tab_id":"t2","pane_id":"p3","terminal_title_stripped":"Team"}),
        ];
        let label = |title: &str, pane: usize| tab_label(&json!({"label":title,"pane_count":2}), &agents[pane], &agents);
        assert_eq!(label("agy --add-dir /app", 1), "");
        assert_eq!(label("Checkout", 1), "");
        assert_eq!(label("research", 0), "");
        assert_eq!(label("Team", 1), "Team");
        assert_eq!(label("Team", 0), "Team");
    }

    #[test]
    fn only_a_reply_still_in_the_composer_blocks_another() {
        let reply = "› <send_user_message_question_reply>[{}]</send_user_message_question_reply>";
        assert!(codex_answer_in_input(&format!("{reply}\n  More text\n  ? for shortcuts")));
        assert!(codex_answer_in_input("› Draft <send_user_message_\n  question_reply>[]"));
        assert!(!codex_answer_in_input(&format!("{reply}\n• Working\n› Ask Codex to do anything")));
        assert!(!codex_answer_in_input(&format!("› Ask Codex to do anything\n\n  model · {CODEX_REPLY}…")));
    }

    #[tokio::test]
    async fn codex_gets_one_enter_after_the_paste() {
        let reply = "<send_user_message_question_reply>[]</send_user_message_question_reply>";
        for shell in [Shell::Runs, Shell::Newline] {
            let f = fake(shell);
            let result = f.herdr.type_in("w1:p1", reply).await;
            assert_eq!(result.is_ok(), matches!(shell, Shell::Runs));
            assert_eq!(f.params("pane.send_text"), [json!({"pane_id": "w1:p1", "text": reply})]);
            assert_eq!(f.params("pane.send_keys"), [json!({"pane_id": "w1:p1", "keys": ["Enter"]})]);
        }
    }

    #[tokio::test]
    async fn simultaneous_answers_cannot_share_a_paste() {
        let f = fake(Shell::Runs);
        let other = f.herdr.clone();
        let (one, two) = tokio::join!(f.herdr.type_in("w1:p1", "Tea"), other.type_in("w1:p1", "Coffee"));
        assert_ne!(one.is_ok(), two.is_ok());
        assert_eq!((f.count("pane.send_text"), f.count("pane.send_keys")), (1, 1));
        assert!(f.herdr.answering.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn an_unsent_reply_is_left_for_the_user() {
        let f = fake(Shell::Unsent);
        assert!(f.herdr.type_in("w1:p1", "Coffee").await.is_err());
        assert_eq!((f.count("pane.send_text"), f.count("pane.send_keys")), (0, 0));
    }

    #[tokio::test]
    async fn an_agent_whose_first_letter_the_shell_ate_is_typed_again() {
        let f = fake(Shell::EatsFirst);
        assert_eq!(f.herdr.new_session("codex", "/y", "y-1", hi(), None, None).await.unwrap(), "w2:p1");
        assert_eq!(f.count("agent.start"), 1);
        assert_eq!(f.params("pane.send_text"), [json!({"pane_id": "w2:p1", "text": "codex '--' 'hi'"})]);
        // The agent's shell asks nothing as it starts (see `shell_env`).
        assert_eq!(f.params("workspace.create")[0]["env"]["DISABLE_AUTO_UPDATE"], "true");
    }

    #[tokio::test]
    async fn an_agent_that_starts_is_left_alone() {
        // In the space that already works in the folder: a tab there.
        let f = fake(Shell::Runs);
        assert_eq!(f.herdr.new_session("codex", "/x", "x-1", hi(), None, None).await.unwrap(), "w1:p2");
        assert_eq!(f.params("tab.create")[0]["env"]["DISABLE_AUTO_UPDATE"], "true");
        assert_eq!((f.count("agent.start"), f.count("pane.send_text"), f.count("pane.close")), (1, 0, 0));
    }

    #[tokio::test]
    async fn a_new_space_takes_its_name_or_its_folders() {
        for (name, label) in [(Some(" returns "), "returns"), (Some("  "), "y"), (None, "y")] {
            let f = fake(Shell::Runs);
            f.herdr.new_session("codex", "/x/y", "y-1", hi(), Some(NEW_SPACE.into()), name.map(String::from)).await.unwrap();
            assert_eq!(f.params("workspace.create")[0]["label"], label);
        }
    }

    #[test]
    fn a_space_works_where_most_of_its_agents_do() {
        assert_eq!(common_folder(["/a", "/b", "/b", ""].into_iter()).as_deref(), Some("/b"));
        assert_eq!(common_folder(["/a", "/b"].into_iter()).as_deref(), Some("/a"));
        assert_eq!(common_folder([""].into_iter()), None);
    }

    #[tokio::test]
    async fn an_agent_that_never_runs_is_an_error_and_its_pane_goes() {
        let f = fake(Shell::Never);
        let e = f.herdr.new_session("codex", "/y", "y-1", hi(), None, None).await.unwrap_err();
        assert_eq!(e.to_string(), "codex did not start: zsh: command not found: odex");
        assert_eq!((f.count("pane.send_text"), f.count("pane.close")), (1, 1));
    }

    #[tokio::test]
    async fn when_herdr_cannot_say_nothing_is_typed_again() {
        for shell in [Shell::Old, Shell::Busy] {
            let f = fake(shell);
            assert_eq!(f.herdr.new_session("codex", "/y", "y-1", hi(), None, None).await.unwrap(), "w2:p1");
            assert_eq!((f.count("agent.start"), f.count("pane.send_text")), (1, 0));
        }
    }

    #[test]
    fn what_the_shell_says_of_an_eaten_name() {
        assert!(eaten_line("zsh: command not found: odex", "codex"));
        assert!(eaten_line("bash: laude: command not found", "claude"));
        assert!(eaten_line("fish: Unknown command: dex", "codex"));
        assert!(!eaten_line("zsh: command not found: codex", "codex"), "the whole name is another trouble");
        assert!(!eaten_line("zsh: command not found: x", "codex"));
        assert!(!eaten_line("error: file not found: index", "codex"));
        assert!(!eaten_line("Reply codex hello", "codex"));
    }

    #[test]
    fn a_command_typed_again_is_quoted_for_its_shell() {
        let args = vec!["--".to_string(), r"it's a\b".to_string()];
        assert_eq!(command_line("-zsh", "codex", &args).unwrap(), r"codex '--' 'it'\''s a\b'");
        assert_eq!(command_line("bash", "codex", &args).unwrap(), r"codex '--' 'it'\''s a\b'");
        assert_eq!(command_line("fish", "codex", &args).unwrap(), r"codex '--' 'it\'s a\\b'");
        assert_eq!(command_line("nu", "codex", &args), None);
        assert_eq!(command_line("zsh", "codex", &["a\tb".to_string()]), None);
        assert!(command_line("zsh", "codex", &["two\nlines".to_string()]).is_some());
    }
}
