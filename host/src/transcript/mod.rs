//! Agents' own transcript files → chat items. Each agent's format has a module of its own
//! (`claude`, `codex`, `omp`, `agy`) that turns a line into items (`P`) and reads what else it says
//! into `TailMeta`; `discovery` finds the files, `tail` reads one as it grows. The files are
//! append-only, so an item's index in the parsed sequence is stable and the phone can resume
//! from it.

mod agy;
mod claude;
pub mod codex;
mod discovery;
mod omp;
mod tail;

use mau_core::proto::{BgTask, FormOption, FormQuestion, Limit, PlanStep, QuestionForm, Role, StepState, Tool, ToolState};
use serde_json::Value;

pub use discovery::*;
pub use tail::{Tail, Transcripts, subagent_working, tail_meta};

/// A transcript's format: which agent wrote it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Claude,
    Codex,
    /// Oh My Pi (`omp`).
    Omp,
    /// Antigravity CLI.
    Agy,
}

impl Kind {
    /// The format of an agent's transcripts, for the agents we read.
    pub fn of(agent: &str) -> Option<Kind> {
        match agent {
            "claude" => Some(Kind::Claude),
            "codex" => Some(Kind::Codex),
            "omp" => Some(Kind::Omp),
            "agy" => Some(Kind::Agy),
            _ => None,
        }
    }

    /// One transcript line as items (and results of earlier tool calls). `sub`: the line is
    /// from a subagent's own transcript.
    fn items(self, v: &Value, sub: bool) -> Vec<P> {
        match self {
            Kind::Claude => claude::items(v, sub),
            Kind::Codex => codex::items(v),
            Kind::Omp => omp::items(v),
            Kind::Agy => agy::items(v),
        }
    }
}

/// What the transcript says about the session besides its messages.
#[derive(Default, Clone, Debug, PartialEq)]
pub struct TailMeta {
    pub model: Option<String>,
    /// Tokens in the context after the last model call.
    pub context: Option<u64>,
    /// The context window, when the transcript names it (Codex).
    pub window: Option<u64>,
    /// Subscription limits, when the transcript has them (Codex).
    pub limits: Vec<Limit>,
    /// Steps with their task id (Claude's TaskUpdate refers to it).
    pub plan: Vec<(String, PlanStep)>,
    /// The agent's question form still waiting for its answer, with its call id.
    pub ask: Option<(String, QuestionForm)>,
    /// Whether a turn runs, when the transcript says (Codex): a subagent's status.
    pub working: Option<bool>,
    /// When the last turn ended, done or stopped (Codex), unix ms: a turn that ended without
    /// its Stop hook (an error) does not stay working.
    pub ended_ms: i64,
    /// Calls that may go to the background (Bash, Monitor, Agent), until their result says.
    launches: std::collections::HashMap<String, (String, &'static str, Option<String>)>,
    /// What runs in the background now, by the call that started it.
    pub background: Vec<(String, BgTask)>,
    /// Background task id → the call that started it (TaskStop names the task).
    task_ids: std::collections::HashMap<String, String>,
}

/// AskUserQuestion's input as a form.
fn form_of(input: &Value) -> Option<QuestionForm> {
    let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let questions: Vec<FormQuestion> = input
        .get("questions")?
        .as_array()?
        .iter()
        .map(|q| FormQuestion {
            question: s(q, "question"),
            header: s(q, "header"),
            multi: q.get("multiSelect").and_then(Value::as_bool).unwrap_or(false),
            options: q
                .get("options")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|o| FormOption { label: s(o, "label"), description: s(o, "description") })
                .collect(),
        })
        .collect();
    (!questions.is_empty()).then_some(QuestionForm { questions, request_id: None })
}

/// Tools that only keep the plan: shown as the plan, not as steps.
const PLAN_TOOLS: &[&str] = &["TodoWrite", "TaskCreate", "TaskUpdate", "TaskList", "TaskGet"];

fn step_state(s: &str) -> StepState {
    match s {
        "completed" | "done" => StepState::Done,
        "in_progress" | "active" => StepState::Active,
        _ => StepState::Pending,
    }
}

/// One parsed transcript entry: a chat item, or the result of an earlier tool call.
#[derive(Debug)]
struct P {
    role: Role,
    text: String,
    detail: Option<String>,
    at: i64,
    tool: Option<Tool>,
    /// The tool call's id, to match its result later.
    key: Option<String>,
    /// A tool result for `key`: (failed, output). Not an item of its own.
    result: Option<(bool, String)>,
}

impl P {
    fn new(role: Role, text: String, detail: Option<String>, at: i64) -> Self {
        P { role, text, detail, at, tool: None, key: None, result: None }
    }

    fn tool(text: String, detail: Option<String>, at: i64, name: &str, key: Option<String>, state: ToolState, output: Option<String>) -> Self {
        P { tool: Some(Tool { name: name.into(), state, output, agent: None, files: vec![] }), key, ..P::new(Role::Tool, text, detail, at) }
    }

    fn result(key: String, failed: bool, output: String, at: i64) -> Self {
        P { key: Some(key), result: Some((failed, output)), ..P::new(Role::Note, String::new(), None, at) }
    }
}

fn ts(v: &Value) -> i64 {
    v.get("timestamp")
        .and_then(Value::as_str)
        .and_then(chrono_like_ms)
        .unwrap_or(0)
}

/// "2026-11-05T09:15:09.028Z" → unix ms, without a date crate.
fn chrono_like_ms(s: &str) -> Option<i64> {
    let (date, time) = s.split_once('T')?;
    let mut d = date.split('-').map(|x| x.parse::<i64>());
    let (y, m, day) = (d.next()?.ok()?, d.next()?.ok()?, d.next()?.ok()?);
    let time = time.trim_end_matches('Z');
    let (hms, frac) = time.split_once('.').unwrap_or((time, "0"));
    let mut t = hms.split(':').map(|x| x.parse::<i64>());
    let (hh, mm, ss) = (t.next()?.ok()?, t.next()?.ok()?, t.next()?.ok()?);
    let ms: i64 = format!("{:0<3}", &frac[..frac.len().min(3)]).parse().ok()?;
    // Days from civil (Howard Hinnant).
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(((days * 24 + hh) * 60 + mm) * 60_000 + ss * 1000 + ms)
}

/// User text, minus Claude Code's wrappers. Harness messages become notes or are dropped.
fn push_user(out: &mut Vec<P>, s: &str, human: bool, at: i64) {
    let s = s.trim();
    if s.is_empty() || s.starts_with("<local-command") || s.starts_with("<system-reminder") || s.starts_with("Caveat:") {
        return;
    }
    // A background task, subagent or monitor reporting back.
    if s.starts_with("<task-notification>") {
        if let Some(summary) = between(s, "<summary>", "</summary>") {
            out.push(P::new(Role::Note, first_line(summary, 160), None, at));
        }
        return;
    }
    if !human {
        return;
    }
    if s.starts_with("[Request interrupted by user") {
        out.push(P::new(Role::Note, "Interrupted".into(), None, at));
        return;
    }
    if let Some(cmd) = between(s, "<command-name>", "</command-name>") {
        let args = between(s, "<command-args>", "</command-args>").unwrap_or_default();
        out.push(P::new(Role::User, format!("{cmd} {args}").trim().to_string(), None, at));
        return;
    }
    // `! command` typed in Claude Code, and its output.
    if let Some(cmd) = between(s, "<bash-input>", "</bash-input>") {
        out.push(P::new(Role::User, format!("! {cmd}"), None, at));
        return;
    }
    if s.starts_with("<bash-stdout>") || s.starts_with("<bash-stderr>") {
        let stdout = between(s, "<bash-stdout>", "</bash-stdout>").unwrap_or_default();
        let stderr = between(s, "<bash-stderr>", "</bash-stderr>").unwrap_or_default();
        let all = [stdout, stderr].iter().filter(|t| !t.is_empty()).copied().collect::<Vec<_>>().join("\n");
        if !all.is_empty() {
            out.push(P::tool(first_line(&all, 120), None, at, "Shell", None, ToolState::Done, Some(clip_output(&all))));
        }
        return;
    }
    // Pasted text is the person's own; drop the wrapper tags.
    let text = strip_tags(s, "pasted_content");
    if !text.is_empty() {
        out.push(P::new(Role::User, text, None, at));
    }
}

/// Removes `<tag …>` and `</tag>` markers, keeping what is between them.
fn strip_tags(s: &str, tag: &str) -> String {
    let (open, close) = (format!("<{tag}"), format!("</{tag}>"));
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find(&open) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        rest = rest.find('>').map_or("", |j| &rest[j + 1..]);
    }
    out.push_str(rest);
    out.replace(&close, "").trim().to_string()
}

fn between<'a>(s: &'a str, a: &str, b: &str) -> Option<&'a str> {
    let i = s.find(a)? + a.len();
    let j = s[i..].find(b)? + i;
    Some(s[i..j].trim())
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

fn first_line(s: &str, max: usize) -> String {
    let l = s.lines().next().unwrap_or_default();
    if l.chars().count() > max { format!("{}…", l.chars().take(max).collect::<String>()) } else { l.to_string() }
}

/// Tool output for the phone: the start and the end of long output.
fn clip_output(s: &str) -> String {
    const HEAD: usize = 2500;
    const TAIL: usize = 1500;
    let s = s.trim_end();
    let n = s.chars().count();
    if n <= HEAD + TAIL + 100 {
        return s.to_string();
    }
    let head: String = s.chars().take(HEAD).collect();
    let tail: String = s.chars().skip(n - TAIL).collect();
    format!("{head}\n…\n{tail}")
}

/// What a tool card shows when opened: the command, or a small diff for edits.
fn tool_detail(name: &str, input: &Value) -> String {
    let s = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or_default();
    match name {
        "Bash" => s("command").to_string(),
        "Edit" => mini_diff(s("old_string"), s("new_string")),
        "MultiEdit" => input
            .get("edits")
            .and_then(Value::as_array)
            .map(|edits| {
                edits
                    .iter()
                    .map(|e| mini_diff(e.get("old_string").and_then(Value::as_str).unwrap_or_default(), e.get("new_string").and_then(Value::as_str).unwrap_or_default()))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default(),
        "Write" => mini_diff("", s("content")),
        _ => pretty(input),
    }
}

/// "- old" / "+ new" lines, at most 40 of each.
fn mini_diff(old: &str, new: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for (sign, text) in [("-", old), ("+", new)] {
        let lines: Vec<&str> = text.lines().collect();
        out.extend(lines.iter().take(40).map(|l| format!("{sign} {l}")));
        if lines.len() > 40 {
            out.push(format!("{sign} … {} more lines", lines.len() - 40));
        }
    }
    out.join("\n")
}

/// Codex file changes: one card listing the files, the unified diffs as detail.
/// The file an editing tool call changes.
fn edited_file(name: &str, input: &Value) -> Option<String> {
    matches!(name, "Edit" | "MultiEdit" | "Write" | "NotebookEdit")
        .then(|| input.get("file_path").or_else(|| input.get("notebook_path")).and_then(Value::as_str).map(String::from))
        .flatten()
}

fn tool_summary(name: &str, input: &Value) -> String {
    let s = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or_default();
    let short = |p: &str| p.rsplit('/').next().unwrap_or(p).to_string();
    match name {
        // Claude writes a plain-words description for each command; it reads better.
        "Bash" if !s("description").trim().is_empty() => first_line(s("description"), 120),
        "Bash" => format!("$ {}", first_line(s("command"), 120)),
        "Read" | "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => format!("{name} {}", short(s("file_path"))),
        "Grep" | "Glob" => format!("{name} {}", first_line(s("pattern"), 80)),
        "WebFetch" => format!("Fetch {}", s("url")),
        "WebSearch" => format!("Search {}", s("query")),
        "Agent" | "Task" => format!("Agent: {}", first_line(s("description"), 80)),
        "AskUserQuestion" => input
            .pointer("/questions/0/question")
            .and_then(Value::as_str)
            .map(|q| first_line(q, 120))
            .unwrap_or_else(|| name.to_string()),
        _ => {
            let arg = input.as_object().and_then(|o| o.values().find_map(Value::as_str)).map(|a| first_line(a, 80));
            match arg {
                Some(a) => format!("{name} {a}"),
                None => name.to_string(),
            }
        }
    }
}

impl TailMeta {
    fn read(&mut self, kind: Kind, v: &Value) {
        match kind {
            Kind::Claude => self.claude(v),
            Kind::Codex => self.codex(v),
            Kind::Omp => self.omp(v),
            Kind::Agy => self.agy(v),
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn time_parse() {
        assert_eq!(chrono_like_ms("1970-01-01T00:00:01.5Z"), Some(1500));
        assert_eq!(chrono_like_ms("2026-11-05T09:15:09.028Z"), Some(1793870109028));
    }

    #[test]
    fn edit_detail_is_a_diff() {
        let d = tool_detail("Edit", &json!({"file_path":"/a/b.rs","old_string":"x = 1","new_string":"x = 2\ny = 3"}));
        assert_eq!(d, "- x = 1\n+ x = 2\n+ y = 3");
    }
}
