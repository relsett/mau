//! Herdr's desktop app, through herdr-core (`hc`): the runtime that runs the app's terminals and
//! keeps them when the window closes. JSON-RPC 2.0, one message per line on its socket. The
//! app's spaces and tabs are a document in the core ("herdr-app"); a terminal shows in the
//! window by its `herdr.space` label. Herdr TUI is another program with its own server
//! (`herdr.rs`): the two share no agents.
//!
//! The core tells a program's state only when the program reports it (OSC 7501, as Claude Code
//! does); it does not recognise agents. Which agent runs, and its transcript, are found by the
//! terminal's process, as in tmux.

use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
};

/// The label that puts a terminal in one of the app's spaces.
const SPACE_LABEL: &str = "herdr.space";
/// The app's own document: its spaces, their tabs and panes.
const LAYOUT_DOC: &str = "herdr-app";

/// Frames after `hello` with `framed`: `[channel u32 LE][kind u8][len u32 LE][payload]`.
const FRAME_DATA: u8 = 0;
const FRAME_CLOSE: u8 = 2;

#[derive(Clone, Debug)]
pub struct HerdrCore {
    pub socket: PathBuf,
    /// The window's own socket: which terminal it shows.
    pub window: PathBuf,
    /// How long a started agent has to keep running before it counts as started.
    pub launch_wait: Duration,
    /// The last layout the core gave: kept while it is slow, so sessions keep their groups.
    layout: Arc<Mutex<Option<Layout>>>,
    /// Terminals an answer is being typed into.
    answering: Arc<Mutex<HashSet<String>>>,
    /// The last list of terminals, and the question for the next one while it is out.
    list: Arc<tokio::sync::Mutex<List>>,
}

#[derive(Debug, Default)]
struct List {
    last: Option<Vec<Terminal>>,
    asked: Option<tokio::task::JoinHandle<Result<Vec<Terminal>>>>,
}

impl Default for HerdrCore {
    fn default() -> Self {
        let home = std::env::var("HOME").unwrap_or_default();
        let app_home = std::env::var("HERDR_APP_HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(home).join(".config/herdr-app"));
        HerdrCore {
            socket: socket_path(),
            window: app_home.join("herdr-app.sock"),
            launch_wait: Duration::from_millis(1500),
            layout: Default::default(),
            answering: Default::default(),
            list: Default::default(),
        }
    }
}

/// Keeps another request from typing into the same terminal meanwhile, even from a second phone.
struct Answering<'a>(&'a HerdrCore, &'a str);

impl Drop for Answering<'_> {
    fn drop(&mut self) {
        self.0.answering.lock().unwrap().remove(self.1);
    }
}

/// Where the core listens: `HC_SOCKET`, else `<session>.sock` in the runtime folder when there
/// is one (Linux), else in the session's state folder (the Mac).
fn socket_path() -> PathBuf {
    if let Ok(s) = std::env::var("HC_SOCKET") {
        return PathBuf::from(s);
    }
    let session = std::env::var("HC_SESSION").unwrap_or_else(|_| "default".into());
    let runtime = std::env::var("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .ok()
        .or_else(|| Some(PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() }))))
        .map(|d| d.join("herdr-core"))
        .filter(|d| d.is_dir());
    if let Some(dir) = runtime {
        return dir.join(format!("{session}.sock"));
    }
    let home = std::env::var("HOME").unwrap_or_default();
    let state = std::env::var("XDG_STATE_HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(home).join(".local/state"));
    state.join("herdr-core").join(&session).join(format!("{session}.sock"))
}

/// One live terminal the app shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Terminal {
    /// "t7": given out again only after the core restarts.
    pub address: String,
    pub created_ms: i64,
    /// The terminal's own program (the agent, or the shell it runs in).
    pub pid: u32,
    pub cwd: String,
    pub title: String,
    /// What the program says it does: idle, working, done, blocked or error. None: it says nothing.
    pub state: Option<String>,
    pub space: String,
    pub tab: String,
}

/// The app's spaces in sidebar order, with their tabs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub spaces: Vec<Space>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Space {
    pub id: String,
    /// As the sidebar shows it: your name for it, else its folder ("~" for home).
    pub name: String,
    /// Tab id and the name you gave it ("" when you gave none).
    pub tabs: Vec<(String, String)>,
    /// Where its terminals start ("" when the app says none).
    pub folder: String,
}

impl Layout {
    pub fn from_doc(v: &Value) -> Layout {
        let s = |x: &Value, k: &str| x.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let spaces = v
            .get("spaces")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|sp| Space {
                id: s(sp, "id"),
                name: Some(s(sp, "name")).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| folder_name(&s(sp, "folder"))),
                tabs: sp.get("tabs").and_then(Value::as_array).into_iter().flatten().map(|t| (s(t, "id"), s(t, "name"))).collect(),
                folder: s(sp, "folder"),
            })
            .filter(|sp| !sp.id.is_empty())
            .collect();
        Layout { spaces }
    }

    /// The space and its place in the sidebar (1 = top).
    pub fn space(&self, id: &str) -> Option<(&Space, u32)> {
        self.spaces.iter().enumerate().find(|(_, s)| s.id == id).map(|(i, s)| (s, i as u32 + 1))
    }

    /// The name you gave the tab, if any.
    pub fn tab_name(&self, space: &str, tab: &str) -> Option<&str> {
        let (sp, _) = self.space(space)?;
        sp.tabs.iter().find(|(id, _)| id == tab).map(|(_, n)| n.trim()).filter(|n| !n.is_empty())
    }
}

/// A space without a name of yours is called after its folder, as the app does.
fn folder_name(path: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    if path.is_empty() {
        return String::new();
    }
    if !home.is_empty() && path.trim_end_matches('/') == home.trim_end_matches('/') {
        return "~".into();
    }
    std::path::Path::new(path).file_name().and_then(|s| s.to_str()).unwrap_or(path).to_string()
}

/// How long a call may take: a send waits for a draft you are typing at the desk (up to 60 s);
/// anything the once-a-second scan or a tap on the phone asks must not hang them.
fn timeout(method: &str) -> Duration {
    match method {
        "terminal.send" => Duration::from_secs(70),
        "terminal.run" => Duration::from_secs(30),
        // With another computer linked over a bad line the core takes 3 s; nobody waits for it
        // (`listed`).
        "terminal.list" => Duration::from_secs(10),
        _ => Duration::from_secs(3),
    }
}

/// How long a scan waits for the terminals before it takes the last ones.
const LIST_WAIT: Duration = Duration::from_millis(500);
/// And with none to take.
const FIRST_LIST_WAIT: Duration = Duration::from_secs(4);

fn request(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

/// The result of a reply, or its error as `herdr-core <method>: <kind>: <message>`.
fn result_of(method: &str, v: Value) -> Result<Value> {
    if let Some(err) = v.get("error") {
        let kind = err.pointer("/data/kind").and_then(Value::as_str).unwrap_or("error");
        bail!("herdr-core {method}: {kind}: {}", err.get("message").and_then(Value::as_str).unwrap_or_default());
    }
    v.get("result").cloned().ok_or_else(|| anyhow!("herdr-core {method}: no result"))
}

fn frame(channel: u32, kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(9 + payload.len());
    f.extend_from_slice(&channel.to_le_bytes());
    f.push(kind);
    f.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    f.extend_from_slice(payload);
    f
}

impl HerdrCore {
    async fn connect(&self) -> Result<UnixStream> {
        tokio::time::timeout(Duration::from_secs(2), UnixStream::connect(&self.socket))
            .await
            .context("herdr-core: connect timeout")?
            .context("herdr-core not running")
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value> {
        result_of(method, self.ask(method, params).await?)
    }

    /// The core's reply as it came: a result, or its error.
    async fn ask(&self, method: &str, params: Value) -> Result<Value> {
        let (r, mut w) = self.connect().await?.into_split();
        w.write_all(format!("{}\n", request(1, method, params)).as_bytes()).await?;
        let mut r = BufReader::new(r);
        let answer = async {
            loop {
                let mut line = String::new();
                anyhow::ensure!(r.read_line(&mut line).await? > 0, "herdr-core {method}: connection closed");
                let v: Value = serde_json::from_str(&line).context("herdr-core: bad json")?;
                // Only the answer: notifications carry no id.
                if v.get("id").is_some() {
                    return Ok(v);
                }
            }
        };
        tokio::time::timeout(timeout(method), answer).await.context("herdr-core: no answer")?
    }

    /// The live terminals the app shows (those with a space). An error means the core did not
    /// answer (not running, or busy), not that it runs none.
    async fn terminals(&self) -> Result<Vec<Terminal>> {
        let v = self.call("terminal.list", json!({})).await?;
        Ok(parse_terminals(&v))
    }

    /// The terminals, or the last ones while the core is slow to say: a silent core has closed
    /// none of them. The question stays out meanwhile, and its answer counts when it comes.
    /// An error means the core is not there, or has said nothing yet. True: the core said it now.
    pub async fn listed(&self) -> Result<(Vec<Terminal>, bool)> {
        let mut list = self.list.lock().await;
        let mut asked = list.asked.take().unwrap_or_else(|| {
            let core = self.clone();
            tokio::spawn(async move { core.terminals().await })
        });
        let wait = if list.last.is_some() { LIST_WAIT } else { FIRST_LIST_WAIT };
        let Ok(answer) = tokio::time::timeout(wait, &mut asked).await else {
            list.asked = Some(asked);
            return list.last.clone().map(|l| (l, false)).context("herdr-core: no answer yet");
        };
        match answer? {
            Ok(now) => {
                list.last = Some(now.clone());
                Ok((now, true))
            }
            Err(e) => match &list.last {
                Some(last) if e.is::<tokio::time::error::Elapsed>() => Ok((last.clone(), false)),
                _ => {
                    list.last = None;
                    Err(e)
                }
            },
        }
    }

    /// The app's spaces and tabs; empty when the app has written none. A core that does not
    /// answer gets the last layout it gave.
    pub async fn layout(&self) -> Layout {
        match self.call("doc.get", json!({"name": LAYOUT_DOC})).await {
            Ok(v) => {
                let layout = Layout::from_doc(v.get("value").unwrap_or(&v));
                *self.layout.lock().unwrap() = Some(layout.clone());
                layout
            }
            Err(_) => self.layout.lock().unwrap().clone().unwrap_or_default(),
        }
    }

    /// Asks the app's window, one request a connection; an error with no window open.
    pub(crate) async fn window(&self, request: Value) -> Result<Value> {
        let ask = async {
            let stream = UnixStream::connect(&self.window).await.context("Herdr's window is closed")?;
            let (r, mut w) = stream.into_split();
            w.write_all(format!("{request}\n").as_bytes()).await?;
            let mut line = String::new();
            BufReader::new(r).read_line(&mut line).await?;
            serde_json::from_str::<Value>(&line).context("Herdr's window: bad json")
        };
        // Making a space starts its terminal first.
        let wait = if request.get("do").is_some() { Duration::from_secs(20) } else { Duration::from_secs(1) };
        tokio::time::timeout(wait, ask).await.context("Herdr's window did not answer")?
    }

    /// The window is open: only it makes a space.
    pub async fn window_open(&self) -> bool {
        self.window(json!({"status": {}})).await.is_ok()
    }

    /// The terminal in the window's focused pane; None with no window open.
    pub async fn focused(&self) -> Option<String> {
        let (status, ls) = tokio::join!(self.window(json!({"status": {}})), self.window(json!({"ls": {}})));
        focused_terminal(&status.ok()?, &ls.ok()?)
    }

    pub async fn running(&self) -> bool {
        self.ask("doc.get", json!({"name": LAYOUT_DOC})).await.is_ok()
    }

    /// The screen, with `lines` lines of history above it.
    pub async fn read(&self, terminal: &str, lines: u32) -> Result<String> {
        let v = self.call("terminal.read", json!({"terminal": terminal, "lines": lines})).await?;
        Ok(v.get("text").and_then(Value::as_str).unwrap_or_default().to_string())
    }

    /// `submit`: pasted and sent with Enter, as the core does it (after a draft you are typing at
    /// the desk). Otherwise typed and left in the agent's box.
    pub async fn send_text(&self, terminal: &str, text: &str, submit: bool) -> Result<()> {
        if !submit {
            return self.type_raw(terminal, text).await;
        }
        if text.is_empty() {
            return self.keys(terminal, &["enter"]).await;
        }
        match self.call("terminal.send", json!({"terminal": terminal, "text": text})).await {
            // Typing into an open question would answer it.
            Err(e) if e.to_string().contains(": blocked:") => bail!("The agent waits for an answer first"),
            r => r.map(|_| ()),
        }
    }

    /// Text and Enter, even while the agent reads as blocked: Codex asking without stopping
    /// waits for a message. One answer at a time, and none over one still in the composer.
    pub async fn type_in(&self, terminal: &str, text: &str) -> Result<()> {
        anyhow::ensure!(self.answering.lock().unwrap().insert(terminal.to_string()), "An answer is already being sent.");
        let _answering = Answering(self, terminal);
        anyhow::ensure!(!crate::herdr::codex_answer_in_input(&self.read(terminal, 80).await?), "Check the unsent answer in Codex.");
        self.call("terminal.send", json!({"terminal": terminal, "text": text, "force": true})).await.map(|_| ())
    }

    pub async fn keys(&self, terminal: &str, keys: &[&str]) -> Result<()> {
        self.call("terminal.keys", json!({"terminal": terminal, "keys": keys})).await.map(|_| ())
    }

    pub async fn kill_rows(&self, terminal: &str, times: usize) -> Result<()> {
        self.keys(terminal, &vec!["ctrl+u"; times]).await
    }

    pub async fn key(&self, terminal: &str, key: &str) -> Result<()> {
        match key_names(key) {
            Some(names) => self.keys(terminal, &names).await,
            // A character the core has no key name for (capitals, Cyrillic, signs): typed.
            None if key.chars().count() == 1 => self.type_raw(terminal, key).await,
            None => bail!("unknown key {key}"),
        }
    }

    /// Types `text` as if at the keyboard: through a stream attached at the terminal's own size,
    /// so the window's view of it does not change.
    async fn type_raw(&self, terminal: &str, text: &str) -> Result<()> {
        if text.is_empty() {
            return Ok(());
        }
        let t = self.call("terminal.get", json!({"terminal": terminal})).await?;
        let size = |k: &str| t.get(k).and_then(Value::as_u64).unwrap_or(0);
        let (cols, rows) = (size("cols"), size("rows"));
        anyhow::ensure!(cols > 0 && rows > 0, "herdr-core: {terminal} has no size");
        let mut stream = self.connect().await?;
        let typed = async {
            let hello = request(1, "hello", json!({"framed": true, "generation": 1}));
            stream.write_all(format!("{hello}\n").as_bytes()).await?;
            // The reply to `hello` is the last plain line; frames follow it.
            let mut line = Vec::new();
            loop {
                let b = stream.read_u8().await?;
                if b == b'\n' {
                    break;
                }
                line.push(b);
            }
            result_of("hello", serde_json::from_slice(&line)?)?;
            let attach = request(2, "terminal.attach", json!({"terminal": terminal, "cols": cols, "rows": rows}));
            stream.write_all(&frame(0, FRAME_DATA, attach.to_string().as_bytes())).await?;
            // The terminal's output comes on its channel meanwhile: passed over.
            let channel = loop {
                let channel = stream.read_u32_le().await?;
                let _kind = stream.read_u8().await?;
                let len = stream.read_u32_le().await? as usize;
                anyhow::ensure!(len <= 16 << 20, "herdr-core: frame too long");
                let mut payload = vec![0; len];
                stream.read_exact(&mut payload).await?;
                if channel != 0 {
                    continue;
                }
                let v: Value = serde_json::from_slice(&payload)?;
                if v.get("id").and_then(Value::as_u64) == Some(2) {
                    let r = result_of("terminal.attach", v)?;
                    break r.get("channel").and_then(Value::as_u64).ok_or_else(|| anyhow!("herdr-core: attach gave no channel"))? as u32;
                }
            };
            stream.write_all(&frame(channel, FRAME_DATA, text.as_bytes())).await?;
            stream.write_all(&frame(channel, FRAME_CLOSE, &[])).await?;
            stream.flush().await?;
            anyhow::Ok(())
        };
        tokio::time::timeout(Duration::from_secs(5), typed).await.context("herdr-core: typing took too long")??;
        // The core takes the close after the text; hanging up at once could cut it short.
        tokio::time::sleep(Duration::from_millis(100)).await;
        Ok(())
    }

    /// Ends the terminal (the app closes its pane) and drops its record.
    pub async fn close(&self, terminal: &str) -> Result<()> {
        self.call("terminal.kill", json!({"terminal": terminal})).await?;
        for _ in 0..10 {
            if self.call("terminal.rm", json!({"terminal": terminal})).await.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        Ok(())
    }

    /// The spaces, numbered after `after` (the Spaces list puts Herdr TUI's first).
    pub async fn spaces(&self, after: u32) -> Vec<mau_core::proto::Space> {
        self.layout()
            .await
            .spaces
            .into_iter()
            .enumerate()
            .map(|(i, s)| mau_core::proto::Space {
                id: s.id,
                name: s.name,
                number: after + i as u32 + 1,
                holder: Some(crate::sessions::Backend::HerdrGui.name().into()),
                folder: Some(s.folder).filter(|f| !f.is_empty()),
            })
            .collect()
    }

    /// Starts the agent in a new tab of `space` and returns its terminal's address. It runs in
    /// your login shell, as in tmux, so it finds its PATH whatever the core was started with;
    /// when it ends, so does its tab.
    pub async fn new_session(&self, argv: Vec<String>, cwd: &str, space: &str) -> Result<String> {
        let agent = argv.first().cloned().unwrap_or_default();
        let line = argv.iter().map(|a| crate::server::shell_quote(a)).collect::<Vec<_>>().join(" ");
        // oh-my-zsh's update question as the shell starts would take what comes next.
        let argv = [crate::launch::login_shell(), "-lic".into(), format!("exec {line}")];
        let v = self.call("terminal.run", json!({"argv": argv, "cwd": cwd, "labels": {SPACE_LABEL: space}, "env": crate::herdr::shell_env()})).await?;
        let address = v.get("address").and_then(Value::as_str).ok_or_else(|| anyhow!("herdr-core: no terminal started"))?.to_string();
        // An agent that is not there, or ends at once, leaves a finished terminal.
        tokio::time::sleep(self.launch_wait).await;
        let t = self.call("terminal.get", json!({"terminal": address})).await?;
        if t.get("state").and_then(Value::as_str) == Some("finished") {
            let said = self.read(&address, 20).await.unwrap_or_default();
            let said = said.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("it ended at once").to_string();
            let _ = self.call("terminal.rm", json!({"terminal": address})).await;
            bail!("{agent} did not start: {said}");
        }
        Ok(address)
    }

    /// Makes a space called `name` (None: after its folder, as the app does), starts the agent
    /// in a tab there and returns its terminal's address. The window makes the space, as its
    /// own New space does, and keeps showing what it shows. The space comes with a bare shell;
    /// the agent gets a tab of its own, started as in any space (your login shell, `shell_env`,
    /// its tab ending with it), and the shell goes: with it the space too when the agent did
    /// not start.
    pub async fn new_space(&self, argv: Vec<String>, cwd: &str, name: Option<&str>) -> Result<String> {
        let mut args = json!({"folder": cwd, "focus": false});
        if let Some(name) = name.map(str::trim).filter(|n| !n.is_empty()) {
            args["name"] = json!(name);
        }
        let v = self.window(json!({"do": "space.new", "args": args})).await?;
        if let Some(e) = v.get("error").and_then(Value::as_str) {
            bail!("Herdr: {e}");
        }
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(String::from);
        let (space, shell) = s("space").zip(s("terminal")).ok_or_else(|| anyhow!("Herdr: no space made"))?;
        let started = self.new_session(argv, cwd, &space).await;
        let _ = self.close(&shell).await;
        started
    }

    /// The space a session in `cwd` would join: the one that already runs one there.
    pub async fn space_for(&self, cwd: &str) -> Option<String> {
        self.listed().await.ok()?.0.into_iter().find(|t| t.cwd == cwd).map(|t| t.space)
    }
}

/// The core's names for Mau's keys; None for a character it has no name for.
fn key_names(key: &str) -> Option<Vec<&'static str>> {
    let one = |k: &'static str| Some(vec![k]);
    match key {
        "Escape" => one("esc"),
        "Enter" => one("enter"),
        "Up" => one("up"),
        "Down" => one("down"),
        "Left" => one("left"),
        "Right" => one("right"),
        "Tab" => one("tab"),
        "BTab" => one("shift+tab"),
        " " => one("space"),
        // Claude Code: the queued message goes now.
        "SendNow" => Some(vec!["ctrl+x", "ctrl+s"]),
        // Its key names take a lower-case letter or a digit as itself (a capital comes out small).
        k if k.len() == 1 && k.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()) => {
            const KEYS: &str = "abcdefghijklmnopqrstuvwxyz0123456789";
            let at = KEYS.find(k)?;
            Some(vec![&KEYS[at..at + 1]])
        }
        _ => None,
    }
}

/// The terminal in the focused pane, from the window's `status` and `ls`.
fn focused_terminal(status: &Value, ls: &Value) -> Option<String> {
    let pane = status.get("focused_pane").and_then(Value::as_str)?;
    ls.get("spaces")?
        .as_array()?
        .iter()
        .flat_map(|s| s.get("tabs").and_then(Value::as_array).into_iter().flatten())
        .flat_map(|t| t.get("terminals").and_then(Value::as_array).into_iter().flatten())
        .find(|t| t.get("pane").and_then(Value::as_str) == Some(pane))
        .and_then(|t| t.get("terminal").and_then(Value::as_str))
        .map(String::from)
}

fn parse_terminals(v: &Value) -> Vec<Terminal> {
    let s = |x: &Value, k: &str| x.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    v.get("terminals")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|t| t.get("state").and_then(Value::as_str) == Some("live"))
        .filter_map(|t| {
            let labels = t.get("labels").cloned().unwrap_or_default();
            // Workers started without a space stay out of the window, and out of the list.
            let space = labels.get(SPACE_LABEL).and_then(Value::as_str).filter(|s| !s.is_empty())?.to_string();
            Some(Terminal {
                address: s(t, "address"),
                created_ms: t.get("created_ms").and_then(Value::as_i64).unwrap_or(0),
                pid: t.get("pid").and_then(Value::as_u64).unwrap_or(0) as u32,
                cwd: s(t, "cwd"),
                title: s(t, "title"),
                state: t.pointer("/status/state").and_then(Value::as_str).map(String::from),
                space,
                tab: labels.get("herdr.tab").and_then(Value::as_str).unwrap_or_default().to_string(),
            })
        })
        .filter(|t| !t.address.is_empty() && t.pid > 0)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A core that answers `terminal.list` after `wait` ms (over a minute: never) with one
    /// terminal, whose pid counts the questions; anything else at once, with an error.
    fn core(wait: Arc<std::sync::atomic::AtomicU64>) -> (HerdrCore, tokio::task::JoinHandle<()>) {
        use std::sync::atomic::Ordering;
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let socket = std::env::temp_dir().join(format!("mau-hc-{}-{}.sock", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_file(&socket);
        let core = HerdrCore { socket, ..Default::default() };
        let listener = tokio::net::UnixListener::bind(&core.socket).unwrap();
        let serving = tokio::spawn(async move {
            let mut asked = 0;
            while let Ok((stream, _)) = listener.accept().await {
                let (r, mut w) = stream.into_split();
                let mut line = String::new();
                if BufReader::new(r).read_line(&mut line).await.unwrap_or(0) == 0 {
                    continue;
                }
                let list = line.contains("terminal.list");
                asked += u32::from(list);
                let (wait, asked) = (wait.load(Ordering::Relaxed), asked);
                tokio::spawn(async move {
                    let reply = if list {
                        tokio::time::sleep(Duration::from_millis(wait)).await;
                        json!({"id": 1, "result": {"terminals": [{"address": "t1", "state": "live", "pid": asked, "labels": {"herdr.space": "s1"}}]}})
                    } else {
                        json!({"id": 1, "error": {"message": "no such document"}})
                    };
                    let _ = w.write_all(format!("{reply}\n").as_bytes()).await;
                });
            }
        });
        (core, serving)
    }

    #[tokio::test]
    async fn a_slow_core_keeps_its_terminals() {
        use std::sync::atomic::{AtomicU64, Ordering};
        let wait = Arc::new(AtomicU64::new(0));
        let (core, serving) = core(wait.clone());
        let said = |l: Result<(Vec<Terminal>, bool)>| l.map(|(l, now)| (l[0].pid, now)).unwrap();
        assert_eq!(said(core.listed().await), (1, true));

        // Slow: the last list at once, and one question out, not one a scan.
        wait.store(3000, Ordering::Relaxed);
        assert_eq!(said(core.listed().await), (1, false));
        assert_eq!(said(core.listed().await), (1, false));
        // The late answer counts.
        tokio::time::sleep(Duration::from_millis(2500)).await;
        assert_eq!(said(core.listed().await), (2, true));
        // Slow is still running, whatever it says.
        assert!(core.running().await);

        // Gone: an error, and nothing kept from before.
        serving.abort();
        let _ = serving.await;
        std::fs::remove_file(&core.socket).unwrap();
        assert!(core.listed().await.is_err());
        assert!(core.listed().await.is_err());
        assert!(!core.running().await);
    }

    #[tokio::test]
    async fn a_silent_core_keeps_its_terminals_past_the_limit() {
        use std::sync::atomic::{AtomicU64, Ordering};
        let wait = Arc::new(AtomicU64::new(0));
        let (core, _serving) = core(wait.clone());
        assert!(core.listed().await.unwrap().1);
        wait.store(100_000, Ordering::Relaxed);
        let start = std::time::Instant::now();
        while start.elapsed() < timeout("terminal.list") + Duration::from_secs(1) {
            let (list, now) = core.listed().await.unwrap();
            assert_eq!((list.len(), now), (1, false));
        }
        let _ = std::fs::remove_file(&core.socket);
    }

    #[test]
    fn terminals_the_window_shows() {
        let v = json!({"terminals": [
            {"address": "t1", "state": "live", "pid": 10, "cwd": "/x", "title": "Claude Code", "created_ms": 5,
             "status": {"app": "claude-code", "state": "working"},
             "labels": {"herdr.space": "sp1", "herdr.tab": "tb1", "where": "x / 1"}},
            {"address": "t2", "state": "live", "pid": 11, "cwd": "/y", "status": null, "labels": {"herdr.space": "sp1"}},
            {"address": "t3", "state": "live", "pid": 12, "cwd": "/z", "labels": {}},
            {"address": "t4", "state": "finished", "pid": 13, "labels": {"herdr.space": "sp1"}},
        ]});
        let list = parse_terminals(&v);
        assert_eq!(list.iter().map(|t| t.address.as_str()).collect::<Vec<_>>(), ["t1", "t2"], "a worker without a space and a finished one stay out");
        assert_eq!(list[0], Terminal {
            address: "t1".into(),
            created_ms: 5,
            pid: 10,
            cwd: "/x".into(),
            title: "Claude Code".into(),
            state: Some("working".into()),
            space: "sp1".into(),
            tab: "tb1".into(),
        });
        assert_eq!(list[1].state, None, "a program that reports nothing");
    }

    #[test]
    fn spaces_and_tabs_from_the_apps_document() {
        let home = std::env::var("HOME").unwrap();
        let doc = json!({"spaces": [
            {"id": "sp1", "name": "", "folder": home, "tabs": [{"id": "tb1", "name": ""}]},
            {"id": "sp2", "name": "api", "folder": "/code/api", "tabs": [{"id": "tb2", "name": "fix login"}]},
            {"id": "sp3", "name": " ", "folder": "/code/web", "tabs": []},
        ]});
        let layout = Layout::from_doc(&doc);
        let names: Vec<_> = layout.spaces.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["~", "api", "web"]);
        assert_eq!(layout.space("sp2").map(|(s, n)| (s.name.as_str(), n)), Some(("api", 2)));
        assert_eq!(layout.tab_name("sp2", "tb2"), Some("fix login"));
        assert_eq!(layout.tab_name("sp1", "tb1"), None, "a tab called by its number");
        assert_eq!(Layout::from_doc(&json!(null)), Layout::default());
    }

    #[test]
    fn keys_by_the_cores_names() {
        assert_eq!(key_names("Escape").unwrap(), ["esc"]);
        assert_eq!(key_names("BTab").unwrap(), ["shift+tab"]);
        assert_eq!(key_names("SendNow").unwrap(), ["ctrl+x", "ctrl+s"]);
        assert_eq!(key_names("3").unwrap(), ["3"]);
        assert_eq!(key_names(" ").unwrap(), ["space"]);
        assert_eq!(key_names("Y"), None, "a capital is typed, the key would come out small");
        assert_eq!(key_names("д"), None);
    }

    #[test]
    fn the_terminal_the_window_shows() {
        let ls = json!({"spaces": [{"tabs": [
            {"terminals": [{"terminal": "t1", "pane": "p1"}]},
            {"terminals": [{"terminal": "t7", "pane": "adopt:p:t7"}, {"terminal": "t8", "pane": "p8"}]},
        ]}]});
        assert_eq!(focused_terminal(&json!({"focused_pane": "adopt:p:t7"}), &ls).as_deref(), Some("t7"));
        assert_eq!(focused_terminal(&json!({"focused_pane": "p9"}), &ls), None);
        assert_eq!(focused_terminal(&json!({"error": "x"}), &ls), None);
    }

    #[test]
    fn frames_as_the_core_reads_them() {
        assert_eq!(frame(1, FRAME_DATA, b"hi"), [1, 0, 0, 0, 0, 2, 0, 0, 0, b'h', b'i']);
        assert_eq!(frame(7, FRAME_CLOSE, &[]), [7, 0, 0, 0, 2, 0, 0, 0, 0]);
    }

    #[test]
    fn errors_say_their_kind() {
        let e = result_of("terminal.send", json!({"error": {"code": -32000, "message": "t1 is blocked", "data": {"kind": "blocked"}}})).unwrap_err();
        assert_eq!(e.to_string(), "herdr-core terminal.send: blocked: t1 is blocked");
        assert_eq!(result_of("x", json!({"result": {"a": 1}})).unwrap(), json!({"a": 1}));
    }
}
