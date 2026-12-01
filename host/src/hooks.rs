//! What Claude Code and Codex are doing, told by the agent itself through its hooks rather
//! than read off the screen: `mau install` adds `mau-host hook` to the hooks in
//! ~/.claude/settings.json (and `mau-host hook codex` to ~/.codex/hooks.json); the agent
//! runs it on each event with the event as JSON on stdin, and it keeps the session's state in
//! ~/.config/mau/claude-hooks/<session id>.json for the scan to read.
//!
//! The screen stays the fallback: sessions started before the hooks were there, Codex hooks
//! not yet trusted (Codex skips a new hook until you trust it in `/hooks`), and what the hooks
//! don't tell (the choices a question offers, a dialog before the hooks run).

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use mau_core::proto::Status;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The agent whose hooks call us.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Agent {
    Claude,
    Codex,
}

impl Agent {
    /// The events whose hook we add, all with the same command.
    fn events(self) -> &'static [&'static str] {
        match self {
            Agent::Claude => &[
                "SessionStart",
                "UserPromptSubmit",
                "PreToolUse",
                "PostToolUse",
                "PostToolUseFailure",
                "PermissionRequest",
                "PreCompact",
                "Stop",
                "StopFailure",
                "SessionEnd",
            ],
            Agent::Codex => &["SessionStart", "UserPromptSubmit", "PreToolUse", "PostToolUse", "PermissionRequest", "Stop", "Interrupt", "SessionEnd"],
        }
    }

    /// What follows the binary in the hook's command.
    fn args(self) -> &'static str {
        match self {
            Agent::Claude => "hook",
            Agent::Codex => "hook codex",
        }
    }

    /// The file that holds the agent's hooks; `None`: the agent is not set up here.
    fn hooks_file(self) -> Option<PathBuf> {
        match self {
            Agent::Claude => Some(crate::paths::claude_home().join("settings.json")),
            Agent::Codex => {
                let dir = crate::paths::codex_home();
                dir.is_dir().then(|| dir.join("hooks.json"))
            }
        }
    }
}

/// One session's state as its last hook left it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct HookState {
    pub status: Status,
    /// When the hook ran, unix ms.
    pub at_ms: i64,
    /// For a blocked session: what it asks (Claude's own words, or the tool it wants to use).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<String>,
    /// When Claude began to compact its context on its own (unix ms; 0: it isn't). One while it
    /// waits for you (before its prompt cache expires) is a minute or two of a spinner with no
    /// turn behind it. `status` and `at_ms` stay what the event before it said.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub compacting_ms: i64,
}

pub fn dir() -> PathBuf {
    crate::paths::hooks_dir()
}

/// A session id as a file name: Claude's are UUIDs; anything else is not ours to write.
fn file(dir: &Path, session: &str) -> Option<PathBuf> {
    let ok = !session.is_empty() && session.len() <= 64 && session.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    ok.then(|| dir.join(format!("{session}.json")))
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

/// The state an event leaves the session in: `None` = the event says nothing about it.
fn state_of(event: &Value) -> Option<(Status, Option<String>)> {
    let s = |k: &str| event.get(k).and_then(Value::as_str).unwrap_or_default();
    match s("hook_event_name") {
        // Claude waits for your answer to its own question, or to its plan.
        // Its question and choices come from the transcript; Claude also asks to "allow" them.
        "PreToolUse" | "PermissionRequest" if matches!(s("tool_name"), "AskUserQuestion" | "ExitPlanMode") => Some((Status::Blocked, None)),
        "UserPromptSubmit" | "PreToolUse" | "PostToolUse" | "PostToolUseFailure" => Some((Status::Working, None)),
        "PermissionRequest" => Some((Status::Blocked, (!s("tool_name").is_empty()).then(|| format!("Allow {}?", s("tool_name"))))),
        // Claude starts over after compacting, in a turn too: that says nothing.
        "SessionStart" if s("source") == "compact" => None,
        // Codex says when you stop it; Claude doesn't (its transcript notes it).
        "SessionStart" | "Stop" | "StopFailure" | "Interrupt" => Some((Status::Idle, None)),
        _ => None,
    }
}

/// `mau-host hook [codex]`: records one event. Never fails the agent. Prints only a
/// permission decision from the phone (what some hooks print goes into Claude's context).
/// Codex's prompts are still answered with keys.
pub fn record(input: &[u8], agent: Agent) -> Option<String> {
    let dir = dir();
    let (session, ask) = record_in(&dir, input, crate::sessions::now_ms(), agent == Agent::Claude).ok()??;
    let allow = wait_for_answer(&dir, &session, &ask, Duration::from_millis(250), ASK_WAIT)?;
    // Claude runs no hook after a "no" that stops it: say here what it does now (unless
    // another prompt of the session still waits).
    if pending_asks_in(&dir, &session, crate::sessions::now_ms()).is_empty() {
        let state = HookState { status: if allow { Status::Working } else { Status::Idle }, at_ms: crate::sessions::now_ms(), question: None, compacting_ms: 0 };
        let _ = write(&dir, &format!("{session}.json"), &state);
    }
    Some(decision(allow))
}

/// What Claude gets from the phone's answer. A "no" stops Claude, as "No" in the terminal does.
fn decision(allow: bool) -> String {
    let decision = if allow {
        json!({ "behavior": "allow" })
    } else {
        json!({ "behavior": "deny", "message": "The user said no from their phone.", "interrupt": true })
    };
    json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": decision } }).to_string()
}

/// Records the event; for a permission request (with `asks`), also the ask the phone may answer.
fn record_in(dir: &Path, input: &[u8], now: i64, asks: bool) -> Result<Option<(String, Ask)>> {
    let event: Value = serde_json::from_slice(input)?;
    let session = event.get("session_id").and_then(Value::as_str).unwrap_or_default();
    let path = file(dir, session).context("no session id")?;
    let name = event.get("hook_event_name").and_then(Value::as_str).unwrap_or_default();
    if name == "SessionEnd" {
        let _ = std::fs::remove_file(&path);
        for (ask, _) in asks_in(dir, session) {
            remove_ask(dir, session, &ask.id);
        }
        return Ok(None);
    }
    settle_asks(dir, session, &event);
    if name == "SessionStart" {
        sweep(dir, Duration::from_secs(7 * 24 * 3600));
    }
    if name == "PreCompact" {
        // Claude compacting on its own is marked, the state before it kept: whether it was in a
        // turn the scan tells (you may have stopped Claude since, which fires no hook). One you
        // asked for is work, and takes an older mark away. Unknown state: nothing to keep.
        let Some(before) = read_in(dir, session) else { return Ok(None) };
        let manual = event.get("trigger").and_then(Value::as_str) == Some("manual");
        let state = HookState { compacting_ms: if manual { 0 } else { now }, ..before };
        write(dir, &format!("{session}.json"), &state)?;
        return Ok(None);
    }
    let Some((status, question)) = state_of(&event) else { return Ok(None) };
    let state = HookState { status, at_ms: now, question, compacting_ms: 0 };
    crate::paths::private_dir(dir)?;
    write(dir, &format!("{session}.json"), &state)?;
    // Claude's own question and plan need the answers in the tool's input: those stay keys.
    let tool = event.get("tool_name").and_then(Value::as_str).unwrap_or_default();
    if !asks || name != "PermissionRequest" || matches!(tool, "AskUserQuestion" | "ExitPlanMode") {
        return Ok(None);
    }
    let ask = Ask {
        id: format!("{}-{now}", std::process::id()),
        pid: std::process::id(),
        at_ms: now,
        tool: tool.to_string(),
        input: event.get("tool_input").cloned().unwrap_or(Value::Null),
    };
    write(dir, &format!("{session}.{}.ask", ask.id), &ask)?;
    Ok(Some((session.to_string(), ask)))
}

/// Takes away what sessions that ended without SessionEnd left (a killed agent, Codex's own
/// helper sessions): files not touched in `age`.
fn sweep(dir: &Path, age: Duration) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > age);
        if old && e.file_type().is_ok_and(|t| t.is_file()) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// A new name, then a rename: no reader sees half a file. No fsync: this runs on every tool
/// call, and a state lost in a crash is replaced by the next event.
/// Only this user may read them (0600): an ask carries the command Claude wants to run.
fn write(dir: &Path, name: &str, value: &impl Serialize) -> Result<()> {
    use std::{
        io::Write,
        sync::atomic::{AtomicU64, Ordering},
    };
    static N: AtomicU64 = AtomicU64::new(0);
    let tmp = dir.join(format!(".{name}.{}.{}.tmp", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_file(&tmp);
    crate::paths::create_private(&tmp)?.write_all(&serde_json::to_vec(value)?)?;
    std::fs::rename(&tmp, dir.join(name))?;
    Ok(())
}

// MARK: Answering permission requests from the phone
//
// Claude shows its permission prompt at once and runs the PermissionRequest hook alongside;
// whichever answers first wins. So the hook leaves an ask for the host and waits for the
// phone's answer, while the prompt stays in the terminal for you at the Mac. Answered there,
// Claude doesn't stop the hook: the events that follow take the ask away, and the hook goes.
//
// Each request has its own ask, and the phone's answer goes to the one whose command (or
// file) the prompt on screen shows; when that is not clear, the answer is keys as before.

/// How long the hook waits for the phone (Claude's limit for it is a little longer).
const ASK_WAIT: Duration = Duration::from_secs(590);
const PERMISSION_TIMEOUT_S: u64 = 600;

/// A permission prompt the phone can answer through the waiting hook.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Ask {
    /// This request (one hook run): `<pid>-<ms>`.
    pub id: String,
    /// The hook waiting for the answer.
    pub pid: u32,
    pub at_ms: i64,
    pub tool: String,
    pub input: Value,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
struct Answer {
    allow: bool,
}

/// The session's asks, with their files.
fn asks_in(dir: &Path, session: &str) -> Vec<(Ask, PathBuf)> {
    if file(dir, session).is_none() {
        return vec![];
    }
    let prefix = format!("{session}.");
    let Ok(entries) = std::fs::read_dir(dir) else { return vec![] };
    entries
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| n.starts_with(&prefix) && n.ends_with(".ask")))
        .filter_map(|e| Some((serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok()?, e.path())))
        .collect()
}

fn ask_file(dir: &Path, session: &str, id: &str, ext: &str) -> PathBuf {
    dir.join(format!("{session}.{id}.{ext}"))
}

fn remove_ask(dir: &Path, session: &str, id: &str) {
    let _ = std::fs::remove_file(ask_file(dir, session, id, "ask"));
    let _ = std::fs::remove_file(ask_file(dir, session, id, "answer"));
}

/// Events after an ask that show its prompt was answered at the Mac: its tool ran (or
/// failed), the turn ended or a new one began.
fn settle_asks(dir: &Path, session: &str, event: &Value) {
    let s = |k: &str| event.get(k).and_then(Value::as_str).unwrap_or_default();
    for (ask, _) in asks_in(dir, session) {
        let done = match s("hook_event_name") {
            "PostToolUse" | "PostToolUseFailure" => s("tool_name") == ask.tool && event.get("tool_input") == Some(&ask.input),
            "UserPromptSubmit" | "Stop" | "StopFailure" | "SessionStart" => true,
            _ => false,
        };
        if done {
            remove_ask(dir, session, &ask.id);
        }
    }
}

/// The phone's answer to `ask`: `None` once the ask is gone (answered at the Mac) or the
/// wait is over.
fn wait_for_answer(dir: &Path, session: &str, ask: &Ask, every: Duration, limit: Duration) -> Option<bool> {
    let started = std::time::Instant::now();
    loop {
        // Taken: renamed, so the host knows this hook has it (and not that it was cleared).
        let taken = ask_file(dir, session, &ask.id, "taken");
        if std::fs::rename(ask_file(dir, session, &ask.id, "answer"), &taken).is_ok() {
            let answer = std::fs::read(&taken).ok().and_then(|b| serde_json::from_slice::<Answer>(&b).ok());
            remove_ask(dir, session, &ask.id);
            return answer.map(|a| a.allow);
        }
        if !ask_file(dir, session, &ask.id, "ask").exists() {
            return None;
        }
        if started.elapsed() >= limit {
            remove_ask(dir, session, &ask.id);
            return None;
        }
        std::thread::sleep(every);
    }
}

/// A choice of Claude's permission prompt that is a plain yes (`true`) or no (`false`).
pub fn plain_answer(label: &str) -> Option<bool> {
    match label.trim() {
        "Yes" => Some(true),
        "No" => Some(false),
        l if l.starts_with("No, and tell Claude") => Some(false),
        _ => None,
    }
}

/// The asks of `session` whose hook still waits.
fn pending_asks_in(dir: &Path, session: &str, now: i64) -> Vec<Ask> {
    asks_in(dir, session)
        .into_iter()
        .map(|(ask, _)| ask)
        // A hook Claude stopped at its timeout leaves its ask behind; its pid may live again.
        .filter(|a| now - a.at_ms < PERMISSION_TIMEOUT_S as i64 * 1000)
        .filter(|a| unsafe { libc::kill(a.pid as libc::pid_t, 0) } == 0)
        .collect()
}

/// What the prompt for `ask` shows of it: the start of the command, the file's name, the URL.
fn shown(ask: &Ask) -> Option<String> {
    let field = |k: &str| ask.input.get(k).and_then(Value::as_str);
    let text = match ask.tool.as_str() {
        "Bash" | "PowerShell" => field("command")?.lines().next()?.to_string(),
        "Edit" | "MultiEdit" | "Write" | "Read" | "NotebookEdit" => {
            let path = field("file_path").or_else(|| field("notebook_path"))?;
            Path::new(path).file_name()?.to_string_lossy().into_owned()
        }
        "WebFetch" => field("url")?.to_string(),
        _ => return None,
    };
    let text: String = text.chars().filter(|c| !c.is_whitespace()).take(40).collect();
    (text.chars().count() >= 3).then_some(text)
}

/// The waiting ask of Claude session `session` that the prompt on `screen` is for: only one
/// may fit, or none is.
pub fn ask_on_screen(session: &str, screen: &[mau_core::proto::Line]) -> Option<Ask> {
    ask_on_screen_in(&dir(), session, screen, crate::sessions::now_ms())
}

fn ask_on_screen_in(dir: &Path, session: &str, screen: &[mau_core::proto::Line], now: i64) -> Option<Ask> {
    let prompt = prompt_text(screen)?;
    let asks = pending_asks_in(dir, session, now);
    // A waiting ask we can't recognise might be the one on screen.
    if asks.iter().any(|a| shown(a).is_none()) {
        return None;
    }
    let mut fit = asks.iter().filter(|a| shown(a).is_some_and(|t| prompt.contains(&t)));
    match (fit.next(), fit.next()) {
        (Some(one), None) => Some(one.clone()),
        _ => None,
    }
}

/// The permission prompt's own text, from the rule above it down to its first choice, without
/// any whitespace (wrapped lines, indents): the history above may show other commands.
fn prompt_text(screen: &[mau_core::proto::Line]) -> Option<String> {
    let lines: Vec<String> = screen.iter().map(|l| l.text()).collect();
    let first_choice = lines.iter().rposition(|l| l.trim_start_matches([' ', '│', '❯']).starts_with("1. "))?;
    let rule = |l: &str| {
        let t = l.trim();
        t.starts_with('╭') || (t.chars().count() >= 10 && t.chars().all(|c| c == '─'))
    };
    let top = lines[..first_choice].iter().rposition(|l| rule(l))?;
    Some(lines[top + 1..first_choice].concat().chars().filter(|c| !c.is_whitespace()).collect())
}

/// Gives the waiting hook the phone's answer; `false` if it did not take it in `limit` (it
/// had gone: the prompt was answered at the Mac meanwhile).
pub async fn answer(session: &str, ask: &Ask, allow: bool, limit: Duration) -> bool {
    answer_in(&dir(), session, ask, allow, limit).await
}

async fn answer_in(dir: &Path, session: &str, ask: &Ask, allow: bool, limit: Duration) -> bool {
    if !ask_file(dir, session, &ask.id, "ask").exists() || write(dir, &format!("{session}.{}.answer", ask.id), &Answer { allow }).is_err() {
        return false;
    }
    let started = std::time::Instant::now();
    while started.elapsed() < limit {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if std::fs::remove_file(ask_file(dir, session, &ask.id, "taken")).is_ok() {
            return true;
        }
    }
    let _ = std::fs::remove_file(ask_file(dir, session, &ask.id, "answer"));
    std::fs::remove_file(ask_file(dir, session, &ask.id, "taken")).is_ok()
}

/// The session's state from its hooks, if Claude runs them.
pub fn read(session: &str) -> Option<HookState> {
    read_in(&dir(), session)
}

fn read_in(dir: &Path, session: &str) -> Option<HookState> {
    serde_json::from_slice(&std::fs::read(file(dir, session)?).ok()?).ok()
}

/// Whether one of Claude's permission prompts in `session` still waits (its hook does).
pub fn asks_waiting(session: &str) -> bool {
    !pending_asks_in(&dir(), session, crate::sessions::now_ms()).is_empty()
}

/// How long a mark of Claude compacting counts: a long compaction takes minutes; one that
/// failed leaves the mark behind.
const COMPACTING_FOR_MS: i64 = 10 * 60 * 1000;

/// A Claude session's status in Herdr: Herdr's own, except that compacting while it waits for
/// you is not working (Herdr sees the spinner; no message comes of it). Waiting: the hooks
/// before the compaction said so, or you stopped Claude since (`interrupted_ms`, as `status`).
/// The mark stays after the compaction until the next event: Herdr may say "working" a moment
/// longer.
pub fn herdr_status(herdr: Status, hook: Option<&HookState>, interrupted_ms: i64, now: i64) -> Status {
    let idle_compaction = |h: &HookState| {
        h.compacting_ms > 0 && now - h.compacting_ms < COMPACTING_FOR_MS && status(h, Status::Idle, false, interrupted_ms, false) == Status::Idle
    };
    match herdr {
        Status::Working if hook.is_some_and(idle_compaction) => Status::Idle,
        s => s,
    }
}

/// A session's status, from its hooks where they speak and the screen and transcript where
/// they don't. `screen`: what the screen says (blocked only when it shows choices);
/// `interrupted_ms`: when you last stopped Claude (Escape fires no hook, the transcript
/// notes it). `screen_counts`: whether choices on screen are a prompt whatever the last hook
/// said. For Codex they are (it skips hooks you haven't trusted). For Claude only while one
/// of its permission prompts waits (`asks_waiting`; a parallel tool call's hook may have said
/// "working" since): otherwise they are a command's output, and would ask for your answer in
/// a notification in words someone else chose.
pub fn status(hook: &HookState, screen: Status, screen_has_choices: bool, interrupted_ms: i64, screen_counts: bool) -> Status {
    if screen_counts && screen == Status::Blocked && screen_has_choices {
        return Status::Blocked;
    }
    match hook.status {
        Status::Working | Status::Blocked if interrupted_ms >= hook.at_ms => Status::Idle,
        s => s,
    }
}

// MARK: Installing

/// Ours: what `install` writes, for any place the binary has lived.
fn is_ours(hook: &Value) -> bool {
    hook.get("command").and_then(Value::as_str).is_some_and(|c| c.contains("mau-host") && [" hook", " hook codex"].iter().any(|end| c.trim_end().ends_with(end)))
}

/// Settings with our hooks taken out (other tools' hooks, and everything else, untouched).
fn without_ours(settings: &mut Value) {
    let Some(hooks) = settings.get_mut("hooks").and_then(Value::as_object_mut) else { return };
    for groups in hooks.values_mut() {
        if let Some(list) = groups.as_array_mut() {
            place(list, None);
        }
    }
    hooks.retain(|_, g| g.as_array().is_none_or(|l| !l.is_empty()));
    if hooks.is_empty() {
        settings.as_object_mut().map(|o| o.remove("hooks"));
    }
}

/// One event's hook groups with ours set to `ours` where it already is (or added at the end),
/// or taken out (`None`). Codex trusts a hook by its place in the list (event, group, hook):
/// so the others' hooks keep their places, and with them the trust you gave them.
fn place(list: &mut Vec<Value>, ours: Option<&Value>) {
    let mut placed = false;
    for group in list.iter_mut() {
        if let Some(hooks) = group.get_mut("hooks").and_then(Value::as_array_mut) {
            hooks.retain_mut(|h| {
                if !is_ours(h) {
                    return true;
                }
                match ours {
                    Some(o) if !placed => {
                        *h = o.clone();
                        placed = true;
                        true
                    }
                    _ => false,
                }
            });
        }
    }
    list.retain(|g| g.get("hooks").and_then(Value::as_array).is_none_or(|h| !h.is_empty()));
    if let Some(o) = ours.filter(|_| !placed) {
        list.push(json!({ "hooks": [o] }));
    }
}

fn with_ours(settings: &mut Value, exe: &Path, agent: Agent) -> Result<()> {
    let command = format!("'{}' {}", exe.display().to_string().replace('\'', r"'\''"), agent.args());
    let obj = settings.as_object_mut().context("the hooks file is not an object")?;
    let hooks = obj.entry("hooks").or_insert_with(|| json!({})).as_object_mut().context("hooks is not an object")?;
    // Events we no longer hook.
    for (event, groups) in hooks.iter_mut() {
        if let Some(list) = groups.as_array_mut().filter(|_| !agent.events().contains(&event.as_str())) {
            place(list, None);
        }
    }
    hooks.retain(|_, g| g.as_array().is_none_or(|l| !l.is_empty()));
    for event in agent.events() {
        let list = hooks.entry(*event).or_insert_with(|| json!([])).as_array_mut().context("a hook event is not a list")?;
        // Claude's permission request waits for your answer from the phone; the rest only
        // record. Codex allows its Interrupt and SessionEnd hooks 3 s at most.
        let timeout = match (agent, *event) {
            (Agent::Claude, "PermissionRequest") => PERMISSION_TIMEOUT_S,
            (Agent::Codex, "Interrupt" | "SessionEnd") => 3,
            _ => 5,
        };
        place(list, Some(&json!({ "type": "command", "command": command, "timeout": timeout })));
    }
    Ok(())
}

fn edit_settings(path: &Path, change: impl FnOnce(&mut Value) -> Result<()>) -> Result<()> {
    let mut settings = match std::fs::read(path) {
        Ok(b) if !b.iter().all(u8::is_ascii_whitespace) => {
            serde_json::from_slice(&b).with_context(|| format!("{} is not valid JSON; not changed", path.display()))?
        }
        _ => json!({}),
    };
    let before = settings.clone();
    change(&mut settings)?;
    if settings == before {
        return Ok(());
    }
    let mut bytes = serde_json::to_vec_pretty(&settings)?;
    bytes.push(b'\n');
    // Keep the file's mode: it is the user's, not one of ours.
    let tmp = path.with_extension("json.mau.tmp");
    let path = path.to_path_buf();
    std::fs::create_dir_all(path.parent().context("no parent")?)?;
    std::fs::write(&tmp, bytes)?;
    if let Ok(meta) = std::fs::metadata(&path) {
        let _ = std::fs::set_permissions(&tmp, meta.permissions());
    }
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

/// Adds our hooks to the agent's (replacing ours from before); `false`: the agent is not set
/// up here. Sessions started from now on report through them; Codex runs its new hooks once
/// you trust them in `/hooks`.
pub fn install(exe: &Path, agent: Agent) -> Result<bool> {
    let Some(path) = agent.hooks_file() else { return Ok(false) };
    edit_settings(&path, |s| with_ours(s, exe, agent))?;
    Ok(true)
}

pub fn uninstall(agent: Agent) -> Result<()> {
    let Some(path) = agent.hooks_file().filter(|p| p.exists()) else { return Ok(()) };
    edit_settings(&path, |s| {
        without_ours(s);
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(name: &str, tool: &str) -> Vec<u8> {
        serde_json::to_vec(&json!({"session_id": "0e41f6b4-90ae-485a-83ff-225660ff2b6d", "hook_event_name": name, "tool_name": tool})).unwrap()
    }

    #[test]
    fn events_become_states() {
        let dir = std::env::temp_dir().join(format!("mau-hooks-{}", std::process::id()));
        let id = "0e41f6b4-90ae-485a-83ff-225660ff2b6d";
        let at = |name: &str, tool: &str, now: i64| {
            record_in(&dir, &event(name, tool), now, true).unwrap();
            read_in(&dir, id)
        };
        assert_eq!(at("SessionStart", "", 1).unwrap().status, Status::Idle);
        assert_eq!(at("UserPromptSubmit", "", 2).unwrap().status, Status::Working);
        let asked = at("PermissionRequest", "Bash", 3).unwrap();
        assert_eq!((asked.status, asked.question.as_deref()), (Status::Blocked, Some("Allow Bash?")));
        assert_eq!(at("PostToolUse", "Bash", 4).unwrap().status, Status::Working);
        assert_eq!(at("PreToolUse", "AskUserQuestion", 5).unwrap().status, Status::Blocked);
        assert_eq!(at("PermissionRequest", "AskUserQuestion", 5).unwrap().question, None, "its question is in the transcript");
        // An event that says nothing about the state leaves it.
        assert_eq!(at("Notification", "", 6).unwrap().at_ms, 5);
        assert_eq!(at("Stop", "", 7).unwrap().status, Status::Idle);
        assert_eq!(at("SessionEnd", "", 8), None);
        // Not a session id: nothing is written outside the folder.
        let bad = serde_json::to_vec(&json!({"session_id": "../x", "hook_event_name": "Stop"})).unwrap();
        assert!(record_in(&dir, &bad, 9, true).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn compacting_while_waiting_is_not_working() {
        let dir = std::env::temp_dir().join(format!("mau-hooks-compact-{}", std::process::id()));
        let id = "0e41f6b4-90ae-485a-83ff-225660ff2b6d";
        let send = |e: Value, now: i64| {
            record_in(&dir, &serde_json::to_vec(&e).unwrap(), now, true).unwrap();
            read_in(&dir, id).unwrap()
        };
        let compact = |trigger: &str, now: i64| send(json!({"session_id": id, "hook_event_name": "PreCompact", "trigger": trigger}), now);
        let done = |now: i64| send(json!({"session_id": id, "hook_event_name": "SessionStart", "source": "compact"}), now);
        let at = |name: &str, now: i64| send(serde_json::from_slice(&event(name, "")).unwrap(), now);
        let herdr = |h: &HookState, interrupted: i64, now: i64| herdr_status(Status::Working, Some(h), interrupted, now);
        // Unknown state: no mark.
        let none = json!({"session_id": id, "hook_event_name": "PreCompact", "trigger": "auto"});
        record_in(&dir, &serde_json::to_vec(&none).unwrap(), 1, true).unwrap();
        assert_eq!(read_in(&dir, id), None);
        // An hour after the turn, Claude compacts on its own: still waiting for you.
        at("Stop", 10);
        let idle = compact("auto", 20);
        assert_eq!((idle.status, idle.at_ms, idle.compacting_ms), (Status::Idle, 10, 20));
        assert_eq!(herdr(&idle, 0, 30), Status::Idle);
        assert_eq!(herdr_status(Status::Blocked, Some(&idle), 0, 30), Status::Blocked);
        // Done, it starts over: that changes nothing, Herdr may still say working a moment.
        assert_eq!(done(40), idle);
        // A mark long gone stale (a compaction that failed) counts no more.
        assert_eq!(herdr(&idle, 0, 20 + COMPACTING_FOR_MS), Status::Working);
        // The next event takes the mark away.
        let turn = at("UserPromptSubmit", 50);
        assert_eq!(turn.compacting_ms, 0);
        assert_eq!(herdr(&turn, 0, 60), Status::Working);
        // Compacting in a turn is work, and starting over after it keeps the turn.
        let in_turn = compact("auto", 60);
        assert_eq!(herdr(&in_turn, 0, 70), Status::Working);
        assert_eq!(done(70).status, Status::Working);
        // ...unless you stopped Claude since (Escape fires no hook; the transcript says).
        assert_eq!(herdr(&in_turn, 55, 70), Status::Idle);
        // One you ask for is work, and takes an older mark away.
        at("Stop", 80);
        compact("auto", 90);
        assert_eq!(compact("manual", 100).compacting_ms, 0);
        assert_eq!(herdr_status(Status::Working, None, 0, 100), Status::Working);
        // What older hosts wrote still reads.
        let old: HookState = serde_json::from_str(r#"{"status":"Idle","at_ms":1}"#).unwrap();
        assert_eq!(old.compacting_ms, 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn permission(tool: &str, command: &str) -> Vec<u8> {
        serde_json::to_vec(&json!({"session_id": "0e41f6b4-90ae-485a-83ff-225660ff2b6d", "hook_event_name": "PermissionRequest", "tool_name": tool, "tool_input": {"command": command}})).unwrap()
    }

    fn screen(text: &str) -> Vec<mau_core::proto::Line> {
        text.lines().map(|t| mau_core::proto::Line { spans: vec![mau_core::proto::Span { text: t.to_string(), fg: None, bg: None, style: 0 }] }).collect()
    }

    #[tokio::test]
    async fn the_phone_answers_a_permission_prompt_through_its_waiting_hook() {
        let dir = std::env::temp_dir().join(format!("mau-asks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let id = "0e41f6b4-90ae-485a-83ff-225660ff2b6d";
        let (_, rm) = record_in(&dir, &permission("Bash", "rm -rf build"), 1, true).unwrap().unwrap();
        // Claude's own question is not a permission the hook answers.
        assert!(record_in(&dir, &permission("AskUserQuestion", ""), 2, true).unwrap().is_none());
        // Two prompts at once: each its own ask, the answer goes to the one on screen.
        let (_, push) = record_in(&dir, &permission("Bash", "git push --force"), 3, true).unwrap().unwrap();
        assert_ne!(rm.id, push.id);
        let on_screen = |text: &str| ask_on_screen_in(&dir, id, &screen(text), 4);
        const RULE: &str = "────────────────────────────────";
        let rm_prompt = format!("⏺ Bash(git push --force)\n{RULE}\n Bash command\n   rm -rf\n   build\n Do you want to proceed?\n ❯ 1. Yes\n   2. No");
        assert_eq!(on_screen(&rm_prompt), Some(rm.clone()), "the other command, in the history above, does not count");
        assert_eq!(on_screen(&format!("{RULE}\n Bash command\n   git push --force\n Do you want to proceed?\n   1. Yes\n ❯ 2. No")), Some(push.clone()));
        assert_eq!(on_screen(&format!("{RULE}\n Do you want to proceed?\n ❯ 1. Yes")), None, "not clear which: keys");
        assert_eq!(on_screen(" Bash command\n   rm -rf build\n Do you want to proceed?"), None, "no prompt: keys");
        // A waiting ask we can't recognise could be the one on screen: keys.
        let mcp = json!({"session_id": id, "hook_event_name": "PermissionRequest", "tool_name": "mcp__github__merge", "tool_input": {}});
        let (_, mcp) = record_in(&dir, &serde_json::to_vec(&mcp).unwrap(), 33, true).unwrap().unwrap();
        assert_eq!(on_screen(&rm_prompt), None);
        remove_ask(&dir, id, &mcp.id);

        let (d, a) = (dir.clone(), push.clone());
        let hook = std::thread::spawn(move || wait_for_answer(&d, id, &a, Duration::from_millis(10), Duration::from_secs(5)));
        assert!(answer_in(&dir, id, &push, false, Duration::from_secs(2)).await);
        assert_eq!(hook.join().unwrap(), Some(false));
        assert_eq!(pending_asks_in(&dir, id, 4), vec![rm.clone()], "the other one still waits");
        // Nobody waits for that one any more: the answer is not taken.
        assert!(!answer_in(&dir, id, &push, true, Duration::from_millis(200)).await);

        // Answered at the Mac: the tool runs, its event takes the ask away, the hook goes.
        let (d, a) = (dir.clone(), rm.clone());
        let hook = std::thread::spawn(move || wait_for_answer(&d, id, &a, Duration::from_millis(10), Duration::from_secs(5)));
        let other = json!({"session_id": id, "hook_event_name": "PostToolUse", "tool_name": "Bash", "tool_input": {"command": "ls"}});
        record_in(&dir, &serde_json::to_vec(&other).unwrap(), 5, true).unwrap();
        assert_eq!(pending_asks_in(&dir, id, 5).len(), 1, "another call's result is not this prompt's");
        let ran = json!({"session_id": id, "hook_event_name": "PostToolUse", "tool_name": "Bash", "tool_input": {"command": "rm -rf build"}});
        record_in(&dir, &serde_json::to_vec(&ran).unwrap(), 6, true).unwrap();
        assert_eq!(hook.join().unwrap(), None);
        assert!(pending_asks_in(&dir, id, 6).is_empty());

        // Nobody answers: the hook gives up and takes its ask with it.
        let (_, ask) = record_in(&dir, &permission("Bash", "make"), 7, true).unwrap().unwrap();
        assert_eq!(wait_for_answer(&dir, id, &ask, Duration::from_millis(10), Duration::from_millis(50)), None);
        assert!(pending_asks_in(&dir, id, 7).is_empty());
        // An ask older than Claude lets a hook run is not waited on, whoever has its pid now.
        record_in(&dir, &permission("Bash", "make"), 8, true).unwrap();
        assert!(pending_asks_in(&dir, id, 8 + 601_000).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn decisions_claude_reads() {
        let allow: Value = serde_json::from_str(&decision(true)).unwrap();
        assert_eq!(allow["hookSpecificOutput"]["decision"]["behavior"], "allow");
        let deny: Value = serde_json::from_str(&decision(false)).unwrap();
        assert_eq!(deny["hookSpecificOutput"]["decision"]["behavior"], "deny");
        assert_eq!(deny["hookSpecificOutput"]["decision"]["interrupt"], true);
        assert_eq!(plain_answer("Yes"), Some(true));
        assert_eq!(plain_answer("No"), Some(false));
        assert_eq!(plain_answer("No, and tell Claude what to do differently (esc)"), Some(false));
        assert_eq!(plain_answer("Yes, and don't ask again for make commands"), None);
    }

    #[test]
    fn codex_reports_its_state_and_its_prompts_stay_keys() {
        let dir = std::env::temp_dir().join(format!("mau-codex-{}", std::process::id()));
        let id = "01a1d608-f491-7b61-8751-33b8089286e1";
        let at = |name: &str, tool: &str, now: i64| {
            let e = json!({"session_id": id, "hook_event_name": name, "tool_name": tool, "tool_input": {"command": "ls"}, "turn_id": "t"});
            let ask = record_in(&dir, &serde_json::to_vec(&e).unwrap(), now, false).unwrap();
            (read_in(&dir, id).unwrap().status, ask.is_some())
        };
        assert_eq!(at("UserPromptSubmit", "", 1), (Status::Working, false));
        assert_eq!(at("PermissionRequest", "Bash", 2), (Status::Blocked, false), "no ask: Codex's prompt is keys");
        assert!(asks_in(&dir, id).is_empty());
        assert_eq!(at("PostToolUse", "Bash", 3), (Status::Working, false));
        // You stopped it: Codex says so.
        assert_eq!(at("Interrupt", "", 4), (Status::Idle, false));
        // A new session clears what old ones left behind.
        sweep(&dir, Duration::ZERO);
        assert!(read_in(&dir, id).is_none());
        let _ = std::fs::remove_dir_all(dir);

        let mut s = json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "bash herdr.sh session"}]}]}});
        with_ours(&mut s, Path::new("/x/mau-host"), Agent::Codex).unwrap();
        with_ours(&mut s, Path::new("/x/mau-host"), Agent::Codex).unwrap();
        assert_eq!(s["hooks"]["Stop"].as_array().unwrap().len(), 2);
        assert_eq!(s["hooks"]["Interrupt"][0]["hooks"][0], json!({"type": "command", "command": "'/x/mau-host' hook codex", "timeout": 3}));
        assert_eq!(s["hooks"]["PermissionRequest"][0]["hooks"][0]["timeout"], 5);
        // Another tool's hook added after ours, then Mau again from elsewhere: every hook keeps
        // its place (Codex's trust goes by it).
        s["hooks"]["Stop"].as_array_mut().unwrap().push(json!({"hooks": [{"type": "command", "command": "later-tool"}]}));
        with_ours(&mut s, Path::new("/y/mau-host"), Agent::Codex).unwrap();
        let stop: Vec<_> = s["hooks"]["Stop"].as_array().unwrap().iter().map(|g| g["hooks"][0]["command"].as_str().unwrap().to_string()).collect();
        assert_eq!(stop, ["bash herdr.sh session", "'/y/mau-host' hook codex", "later-tool"]);
        s["hooks"]["Stop"].as_array_mut().unwrap().pop();
        without_ours(&mut s);
        assert_eq!(s, json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "bash herdr.sh session"}]}]}}));
    }

    #[test]
    fn hooks_decide_unless_codex_shows_a_prompt() {
        let working = HookState { status: Status::Working, at_ms: 100, question: None, compacting_ms: 0 };
        for counts in [true, false] {
            assert_eq!(status(&working, Status::Idle, false, 0, counts), Status::Working);
            // Escape fires no hook: the transcript's note of it ends the turn.
            assert_eq!(status(&working, Status::Idle, false, 150, counts), Status::Idle);
            let idle = HookState { status: Status::Idle, ..working.clone() };
            assert_eq!(status(&idle, Status::Working, false, 0, counts), Status::Idle);
            assert_eq!(status(&idle, Status::Blocked, false, 0, counts), Status::Idle);
            let asking = HookState { status: Status::Blocked, ..working.clone() };
            assert_eq!(status(&asking, Status::Blocked, true, 0, counts), Status::Blocked);
        }
        // Choices on a screen that counts (Codex's, Claude's while a prompt waits): waiting
        // for you, whatever the hook said.
        assert_eq!(status(&working, Status::Blocked, true, 0, true), Status::Blocked);
        // On Claude's with no prompt waiting: a command's output, not a question.
        assert_eq!(status(&working, Status::Blocked, true, 0, false), Status::Working);
        let idle = HookState { status: Status::Idle, ..working.clone() };
        assert_eq!(status(&idle, Status::Blocked, true, 0, false), Status::Idle);
    }

    #[test]
    fn install_keeps_other_hooks_and_replaces_ours() {
        let mut s = json!({
            "statusLine": {"type": "command", "command": "x"},
            "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "other-tool stop"}]}]}
        });
        with_ours(&mut s, Path::new("/old/mau-host"), Agent::Claude).unwrap();
        with_ours(&mut s, Path::new("/Users/a b/.local/bin/mau-host"), Agent::Claude).unwrap();
        let stop = s["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stop.len(), 2, "{stop:?}");
        assert_eq!(stop[0]["hooks"][0]["command"], "other-tool stop");
        assert_eq!(stop[1]["hooks"][0]["command"], "'/Users/a b/.local/bin/mau-host' hook");
        assert_eq!(s["hooks"]["PreToolUse"].as_array().unwrap().len(), 1);
        // The keys stay where they were.
        assert_eq!(s.as_object().unwrap().keys().next().unwrap(), "statusLine");
        without_ours(&mut s);
        assert_eq!(s, json!({
            "statusLine": {"type": "command", "command": "x"},
            "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "other-tool stop"}]}]}
        }));
    }
}
