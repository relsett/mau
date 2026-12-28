//! The accounts' limits and tokens, for the top of the phone's list. Each agent is asked with
//! its own command (`SOURCES`), every few minutes while a phone listens, and its last answer
//! stays until the next good one. The files its sessions leave behind only fill in until then:
//! they are as old as the last session, and some have no limits at all.
//!
//! The phone draws what comes, so a new agent or kind of limit is a change here only: a new
//! `Source`, its words in capabilities.rs.

use std::collections::HashMap;
use std::io::{BufRead, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use mau_core::proto::{AgentUsage, Limit, UsageCount};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

use crate::sessions::now_ms;
use crate::transcript::{Kind, chrono_like_ms};

/// How long an answer is good for.
const FRESH: Duration = Duration::from_secs(180);
/// How long until an agent that did not answer is asked again: soon at first (the network may
/// not be up yet), later when it keeps silent (not installed, signed out).
const RETRY: Duration = Duration::from_secs(45);
const RETRY_LATER: Duration = Duration::from_secs(600);
const EARLY_TRIES: u32 = 3;
/// How long the last answer stands in for one that does not come.
const KEEP: Duration = Duration::from_secs(3600);
const PATIENCE: Duration = Duration::from_secs(40);
const DAY_MS: i64 = 86_400_000;

type Answer = (Vec<Limit>, Vec<UsageCount>);

struct Source {
    agent: &'static str,
    /// Run in the login shell, as the agents are.
    command: &'static str,
    /// Lines for its stdin; the command is done when each `id` in them is answered.
    asks: fn() -> Vec<Value>,
    parse: fn(&str) -> Answer,
    /// What its sessions left on disk, until the command has answered.
    files: fn() -> Vec<Limit>,
    kept: Mutex<Kept>,
    asking: AtomicBool,
}

struct Kept {
    /// When it was last asked, and how many times in a row it has not answered.
    asked: Option<(Instant, u32)>,
    answer: Option<(Instant, Answer)>,
}

/// In the order the phone shows them.
static SOURCES: [Source; 4] = [
    // Safe mode: without the user's hooks, plugins and MCP servers.
    Source::new("claude", "claude -p /usage --safe-mode --no-session-persistence --output-format json", no_asks, parse_claude, claude_files),
    Source::new("codex", "codex app-server", codex_asks, parse_codex, codex_files),
    Source::new("agy", "agy usage", no_asks, parse_agy, Vec::new),
    Source::new("omp", "omp usage --json --no-extensions", no_asks, parse_omp, Vec::new),
];

/// Every account's, as last known. Reads files (call it off the async runtime, inside one).
pub fn usage() -> Vec<AgentUsage> {
    SOURCES
        .iter()
        .filter_map(|s| {
            s.refresh();
            let kept = s.kept.lock().unwrap().answer.clone().filter(|(at, _)| at.elapsed() < KEEP);
            let now = now_ms();
            let (limits, counts) = match kept {
                Some((_, (limits, counts))) => (current(limits, now), counts),
                // Files may be days old: a window that has ended since says nothing of this one.
                None => ((s.files)().into_iter().filter(|l| l.resets_ms == 0 || l.resets_ms > now).collect(), vec![]),
            };
            (!limits.is_empty()).then(|| AgentUsage { agent: s.agent.into(), limits, name: None, counts })
        })
        .collect()
}

/// A window that reset since the last answer has started over.
fn current(mut limits: Vec<Limit>, now: i64) -> Vec<Limit> {
    for l in &mut limits {
        if l.resets_ms > 0 && l.resets_ms <= now {
            l.used_pct = 0.0;
            l.resets_ms = 0;
            l.left = None;
        }
    }
    limits
}

impl Source {
    const fn new(agent: &'static str, command: &'static str, asks: fn() -> Vec<Value>, parse: fn(&str) -> Answer, files: fn() -> Vec<Limit>) -> Self {
        let kept = Mutex::new(Kept { asked: None, answer: None });
        Self { agent, command, asks, parse, files, kept, asking: AtomicBool::new(false) }
    }

    /// Asks again in the background when the last answer is old.
    fn refresh(&'static self) {
        // Tests do not ask the real agents, but for `live`.
        if std::env::var_os("MAU_AGENT_COMMAND").is_some() || cfg!(test) && std::env::var_os("MAU_LIVE_LIMITS").is_none() {
            return;
        }
        let asked = self.kept.lock().unwrap().asked;
        if asked.is_some_and(|(at, misses)| at.elapsed() < wait(misses)) || self.asking.swap(true, Ordering::AcqRel) {
            return;
        }
        tokio::spawn(async move {
            let text = run(self.command, (self.asks)()).await.unwrap_or_default();
            let answer = tokio::task::spawn_blocking(move || (self.parse)(&text)).await.unwrap_or_default();
            let mut kept = self.kept.lock().unwrap();
            if answer.0.is_empty() {
                let misses = kept.asked.map_or(0, |(_, n)| n);
                kept.asked = Some((Instant::now(), misses + 1));
            } else {
                kept.asked = Some((Instant::now(), 0));
                kept.answer = Some((Instant::now(), answer));
            }
            self.asking.store(false, Ordering::Release);
        });
    }
}

/// Until an agent is asked again, after so many misses in a row.
fn wait(misses: u32) -> Duration {
    match misses {
        0 => FRESH,
        1..=EARLY_TRIES => RETRY,
        _ => RETRY_LATER,
    }
}

/// What `command` prints while our patience lasts; with `asks`, up to the answer to the last
/// of them.
async fn run(command: &str, asks: Vec<Value>) -> Option<String> {
    let mut child = tokio::process::Command::new(crate::launch::login_shell())
        .args(["-lic", command])
        .current_dir(std::env::temp_dir())
        .stdin(if asks.is_empty() { Stdio::null() } else { Stdio::piped() })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let mut waiting: Vec<i64> = asks.iter().filter_map(|a| a.get("id")?.as_i64()).collect();
    // Kept open until the answers are in: closing it ends the server.
    let mut stdin = child.stdin.take();
    if let Some(stdin) = &mut stdin {
        for ask in &asks {
            stdin.write_all(format!("{ask}\n").as_bytes()).await.ok()?;
        }
    }
    let mut stdout = tokio::io::BufReader::new(child.stdout.take()?);
    let mut out = String::new();
    let until = tokio::time::Instant::now() + PATIENCE;
    let mut bytes = Vec::new();
    // Something the shell's startup left running may hold the output open past the answer.
    while let Ok(Ok(1..)) = tokio::time::timeout_at(until, stdout.read_until(b'\n', &mut bytes)).await {
        let line = String::from_utf8_lossy(&bytes).into_owned();
        bytes.clear();
        out.push_str(&line);
        if !asks.is_empty() {
            if let Some(id) = serde_json::from_str::<Value>(&line).ok().and_then(|v| v.get("id")?.as_i64()) {
                waiting.retain(|w| *w != id);
            }
            if waiting.is_empty() {
                break;
            }
        }
    }
    drop(stdin);
    // It ends by itself, or is killed when dropped.
    tokio::time::timeout(Duration::from_secs(5), child.wait()).await.ok();
    Some(out)
}

fn no_asks() -> Vec<Value> {
    vec![]
}

/// "5h", "7d" for a window of so many minutes.
pub fn window(minutes: u64) -> String {
    match minutes {
        0 => String::new(),
        m if m % 1440 == 0 => format!("{}d", m / 1440),
        m if m % 60 == 0 => format!("{}h", m / 60),
        m => format!("{m}m"),
    }
}

/// A limit of the whole account.
pub fn limit(label: String, used_pct: f64, resets_ms: i64) -> Limit {
    let key = format!("limit.{label}");
    let name = crate::capabilities::has_words(&key).then_some(key);
    Limit { label, used_pct, resets_ms, name, scope: None, left: None }
}

/// A limit of a part of it. The label tells it from the agent's others.
fn part(scope: &str, label: &str, used_pct: f64, resets_ms: i64) -> Limit {
    let l = limit(label.into(), used_pct, resets_ms);
    Limit { label: format!("{scope} {label}"), scope: Some(scope.into()), name: l.name.or(Some(label.into())), ..l }
}

/// `today`: None when it is not known yet.
fn tokens(today: Option<u64>, week: u64) -> Vec<UsageCount> {
    let today = today.map(|value| UsageCount { name: "count.today".into(), value });
    today.into_iter().chain([UsageCount { name: "count.7d".into(), value: week }]).collect()
}

// Claude Code

fn claude_files() -> Vec<Limit> {
    crate::meta::claude_limits(&crate::meta::status_dir())
}

fn parse_claude(text: &str) -> Answer {
    let said = text.lines().find_map(|l| serde_json::from_str::<Value>(l).ok()?.get("result")?.as_str().map(str::to_string));
    let limits = claude_said(&said.unwrap_or_default(), now_ms());
    if limits.is_empty() {
        return (limits, vec![]);
    }
    let (today, week) = claude_tokens(&crate::paths::claude_home().join("projects"));
    (limits, tokens(Some(today), week))
}

/// "Current session: 2% used · 1h 12m of 5h · resets Dec 28 at 9:10am (Europe/Moscow)",
/// "Current week (all models): …", "Current week (Fable): …".
fn claude_said(text: &str, now: i64) -> Vec<Limit> {
    text.lines()
        .filter_map(|line| {
            let (what, rest) = line.trim().split_once(": ")?;
            let used: f64 = rest.split_once("% used")?.0.trim().parse().ok()?;
            let resets = rest.split_once("resets ").and_then(|(_, at)| said_time(at, now)).unwrap_or(0);
            if what == "Current session" {
                return Some(limit("5h".into(), used, resets));
            }
            match what.strip_prefix("Current week")?.trim().trim_matches(['(', ')']) {
                "" | "all models" => Some(limit("7d".into(), used, resets)),
                model => Some(part(model, "7d", used, resets)),
            }
        })
        .collect()
}

/// "Jan 4, 2027 at 1am (Europe/Moscow)", "Dec 28 at 9:10am (…)", "9:10am (…)": this
/// computer's own time, in Unix ms.
fn said_time(text: &str, now: i64) -> Option<i64> {
    let text = text.split(" (").next()?.trim();
    let (date, time) = text.split_once(" at ").map_or((None, text), |(d, t)| (Some(d), t));
    let time = time.to_ascii_lowercase();
    let (clock, pm) = time.strip_suffix("pm").map(|c| (c, true)).or_else(|| time.strip_suffix("am").map(|c| (c, false)))?;
    let (h, m) = clock.trim().split_once(':').unwrap_or((clock.trim(), "0"));
    let mut t = local(now);
    t.tm_hour = h.parse::<i32>().ok()? % 12 + if pm { 12 } else { 0 };
    t.tm_min = m.parse().ok()?;
    t.tm_sec = 0;
    t.tm_isdst = -1;
    let mut year_said = date.is_none();
    if let Some(date) = date {
        let (day, year) = date.split_once(", ").map_or((date, None), |(d, y)| (d, y.trim().parse::<i32>().ok()));
        let (month, day) = day.split_once(' ')?;
        t.tm_mon = "JanFebMarAprMayJunJulAugSepOctNovDec".find(month.get(..3)?)? as i32 / 3;
        t.tm_mday = day.trim().parse().ok()?;
        if let Some(y) = year {
            t.tm_year = y - 1900;
            year_said = true;
        }
    }
    let at = unix_ms(t);
    // No year, and long ago: it is next year's.
    if !year_said && at < now - 30 * DAY_MS {
        t.tm_year += 1;
        t.tm_isdst = -1;
        return Some(unix_ms(t));
    }
    // Only an hour, and past: tomorrow's.
    if date.is_none() && at < now {
        t.tm_mday += 1;
        t.tm_isdst = -1;
        return Some(unix_ms(t));
    }
    Some(at)
}

fn local(ms: i64) -> libc::tm {
    let secs = (ms / 1000) as libc::time_t;
    // SAFETY: both pointers are to locals that outlive the call; `tm` is plain data.
    unsafe {
        let mut t: libc::tm = std::mem::zeroed();
        libc::localtime_r(&secs, &mut t);
        t
    }
}

fn unix_ms(mut t: libc::tm) -> i64 {
    // SAFETY: `t` is a local.
    unsafe { libc::mktime(&mut t) as i64 * 1000 }
}

/// The start of the local day `ago` days before `now`.
fn midnight(now: i64, ago: i32) -> i64 {
    let mut t = local(now);
    (t.tm_hour, t.tm_min, t.tm_sec, t.tm_isdst) = (0, 0, 0, -1);
    t.tm_mday -= ago;
    unix_ms(t)
}

/// What Claude's transcripts were read for: each file once, then only what was added.
#[derive(Default)]
struct ClaudeTokens {
    read: HashMap<PathBuf, u64>,
    /// When each message was and its tokens, by message id: one is written in several lines,
    /// and again in each conversation that continues it.
    messages: HashMap<String, (i64, u64)>,
}

/// Claude Code's tokens on this computer, today and in the last 7 days (today one of them).
fn claude_tokens(projects: &Path) -> (u64, u64) {
    static SEEN: Mutex<Option<ClaudeTokens>> = Mutex::new(None);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    seen.get_or_insert_default().count(projects, now_ms())
}

impl ClaudeTokens {
    fn count(&mut self, projects: &Path, now: i64) -> (u64, u64) {
        let (today, week) = (midnight(now, 0), midnight(now, 6));
        let mut dirs = vec![projects.to_path_buf()];
        while let Some(dir) = dirs.pop() {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let Ok(kind) = e.file_type() else { continue };
                let path = e.path();
                if kind.is_dir() {
                    dirs.push(path);
                } else if kind.is_file() && path.extension().is_some_and(|x| x == "jsonl") {
                    let Ok(meta) = e.metadata() else { continue };
                    let written = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64);
                    if written >= week {
                        self.read(path, meta.len(), week);
                    }
                }
            }
        }
        self.messages.retain(|_, (at, _)| *at >= week);
        let sum = |from: i64| self.messages.values().filter(|(at, _)| *at >= from).map(|(_, n)| n).sum();
        (sum(today), sum(week))
    }

    fn read(&mut self, path: PathBuf, len: u64, week: i64) {
        let from = self.read.get(&path).copied().filter(|at| *at <= len).unwrap_or(0);
        if from == len {
            return;
        }
        let Ok(mut f) = std::fs::File::open(&path) else { return };
        if f.seek(SeekFrom::Start(from)).is_err() {
            return;
        }
        let mut f = std::io::BufReader::new(f);
        let (mut at, mut line) = (from, Vec::new());
        // A line still being written is read next time.
        while f.read_until(b'\n', &mut line).is_ok() && line.last() == Some(&b'\n') {
            at += line.len() as u64;
            if memchr::memmem::find(&line, b"\"usage\"").is_some()
                && let Some((id, sent, n)) = claude_message(&line)
                && sent >= week
            {
                self.messages.insert(id, (sent, n));
            }
            line.clear();
        }
        self.read.insert(path, at);
    }
}

fn claude_message(line: &[u8]) -> Option<(String, i64, u64)> {
    let v: Value = serde_json::from_slice(line).ok()?;
    let m = v.get("message")?;
    let u = m.get("usage")?;
    let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
    let total = n("input_tokens") + n("cache_creation_input_tokens") + n("cache_read_input_tokens") + n("output_tokens");
    Some((m.get("id")?.as_str()?.to_string(), chrono_like_ms(v.get("timestamp")?.as_str()?)?, total))
}

// Codex

fn codex_files() -> Vec<Limit> {
    crate::transcript::newest_codex().and_then(|p| crate::transcript::tail_meta(&p, Kind::Codex)).map(|m| m.limits).unwrap_or_default()
}

fn codex_asks() -> Vec<Value> {
    vec![
        json!({"id": 1, "method": "initialize", "params": {"clientInfo": {"name": "mau", "version": env!("CARGO_PKG_VERSION")}}}),
        json!({"method": "initialized"}),
        json!({"id": 2, "method": "account/rateLimits/read"}),
        json!({"id": 3, "method": "account/usage/read"}),
    ]
}

fn parse_codex(text: &str) -> Answer {
    let result = |id: i64| {
        text.lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .find(|v| v.get("id").and_then(Value::as_i64) == Some(id))
            .and_then(|v| v.get("result").cloned())
    };
    let limits = result(2).map(|r| crate::codex_app::parse_limits(&r)).unwrap_or_default();
    let now = now_ms();
    let counts = result(3).map(|r| codex_tokens(&r, &day(now, 0), &day(now, 6))).unwrap_or_default();
    (limits, counts)
}

/// "2026-12-28", `ago` days before `now`.
fn day(now: i64, ago: i32) -> String {
    // Noon: no clock change moves it to another day.
    let t = local(midnight(now, ago) + DAY_MS / 2);
    format!("{:04}-{:02}-{:02}", t.tm_year + 1900, t.tm_mon + 1, t.tm_mday)
}

fn codex_tokens(r: &Value, today: &str, week: &str) -> Vec<UsageCount> {
    let Some(days) = r.get("dailyUsageBuckets").and_then(Value::as_array) else { return vec![] };
    let days: Vec<(&str, u64)> = days.iter().filter_map(|d| Some((d.get("startDate")?.as_str()?, d.get("tokens")?.as_u64()?))).collect();
    // A day appears once it is counted: until then it is unknown, not zero.
    let counted = days.iter().find(|(d, _)| *d == today).map(|(_, n)| *n);
    tokens(counted, days.iter().filter(|(d, _)| *d >= week).map(|(_, n)| n).sum())
}

// Antigravity

/// "Gemini Models⇥Weekly Limit Remaining⇥94%⇥2026-12-29T20:39:37Z".
fn parse_agy(text: &str) -> Answer {
    let limits = text
        .lines()
        .filter_map(|line| {
            let mut cells = line.split('\t').map(str::trim);
            let (group, what, left) = (cells.next()?, cells.next()?, cells.next()?);
            let label = match what.strip_suffix(" Limit Remaining")? {
                "Weekly" => "7d",
                "Five Hour" => "5h",
                other => other,
            };
            let left: f64 = left.strip_suffix('%')?.parse().ok()?;
            let scope = group.trim_end_matches(" Models").trim_end_matches(" models").replace(" and ", "/");
            Some(part(&scope, label, 100.0 - left, cells.next().and_then(chrono_like_ms).unwrap_or(0)))
        })
        .collect();
    (limits, vec![])
}

// Oh My Pi: every provider it is signed in to

fn parse_omp(text: &str) -> Answer {
    let v = text.find('{').and_then(|at| serde_json::from_str::<Value>(&text[at..]).ok()).unwrap_or_default();
    let mut out: Vec<Limit> = vec![];
    for r in v.get("reports").and_then(Value::as_array).into_iter().flatten() {
        let provider = title(r.get("provider").and_then(Value::as_str).unwrap_or_default());
        for l in r.get("limits").and_then(Value::as_array).into_iter().flatten() {
            let Some(mut l) = omp_limit(&provider, l) else { continue };
            // A second account of the same provider.
            let (scope, label) = (l.scope.clone().unwrap_or_default(), l.label.clone());
            let mut n = 2;
            while out.iter().any(|o| o.label == l.label) {
                l.scope = Some(format!("{scope} {n}"));
                l.label = format!("{label} {n}");
                n += 1;
            }
            out.push(l);
        }
    }
    (out, vec![])
}

fn omp_limit(provider: &str, l: &Value) -> Option<Limit> {
    let amount = l.get("amount")?;
    let n = |k: &str| amount.get(k).and_then(Value::as_f64);
    let used = n("usedFraction")
        .or_else(|| n("remainingFraction").map(|r| 1.0 - r))
        .or_else(|| Some(n("used")? / n("limit").filter(|x| *x > 0.0)?))?;
    let of = |k: &str| l.pointer(k).and_then(Value::as_i64);
    let label = match of("/window/durationMs").map(|ms| window(ms as u64 / 60_000)).filter(|w| crate::capabilities::has_words(&format!("limit.{w}"))) {
        Some(w) => w,
        None => l.get("label").and_then(Value::as_str)?.to_string(),
    };
    let scope = match l.pointer("/scope/tier").and_then(Value::as_str) {
        Some(tier) => format!("{provider} {tier}"),
        None => provider.to_string(),
    };
    let mut out = part(&scope, &label, used * 100.0, of("/window/resetsAt").unwrap_or(0));
    if amount.get("unit").and_then(Value::as_str) == Some("usd") {
        out.left = n("remaining").or_else(|| Some(n("limit")? - n("used")?)).map(|d| format!("${:.0}", d.max(0.0)));
    }
    Some(out)
}

/// "kimi-code" → "Kimi Code".
fn title(id: &str) -> String {
    id.split('-')
        .map(|w| w.chars().take(1).flat_map(char::to_uppercase).chain(w.chars().skip(1)).collect::<String>())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(l: &[Limit]) -> Vec<(&str, Option<&str>, f64)> {
        l.iter().map(|l| (l.name.as_deref().unwrap_or(&l.label), l.scope.as_deref(), l.used_pct)).collect()
    }

    /// Asks the agents on this computer: `MAU_LIVE_LIMITS=1 cargo test -p mau-host limits::tests::live -- --ignored --nocapture`.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn live() {
        let started = Instant::now();
        let done = |s: &Source| s.kept.lock().unwrap().asked.is_some();
        while !SOURCES.iter().all(done) && started.elapsed() < Duration::from_secs(55) {
            tokio::task::spawn_blocking(usage).await.unwrap();
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        println!("{:#?} in {:?}", usage(), started.elapsed());
        assert!(SOURCES.iter().all(done));
    }

    #[test]
    fn claude_usage_in_words() {
        let now = unix_ms(date(2026, 12, 28, 5, 22));
        let l = claude_said(
            "You are currently using your subscription\n\nCurrent session: 2% used · 1h 12m of 5h · resets Dec 28 at 9:10am (Europe/Moscow)\n\
             Current week (all models): 40% used · day 1 of 7 · resets Jan 4, 2027 at 1am (Europe/Moscow)\nCurrent week (Fable): 7% used · resets Jan 4 at 12:30pm (Europe/Moscow)\n\n\
             Last 24h · 1241 requests\n  81%  Run fewer sessions at once",
            now,
        );
        assert_eq!(shown(&l), [("limit.5h", None, 2.0), ("limit.7d", None, 40.0), ("limit.7d", Some("Fable"), 7.0)]);
        assert_eq!(l[0].resets_ms, unix_ms(date(2026, 12, 28, 9, 10)));
        assert_eq!(l[1].resets_ms, unix_ms(date(2027, 1, 4, 1, 0)));
        assert_eq!(l[2].resets_ms, unix_ms(date(2027, 1, 4, 12, 30)), "no year said: the next January");
        assert!(claude_said("Please run /login", now).is_empty());
        let late = unix_ms(date(2026, 12, 31, 23, 0));
        assert_eq!(said_time("1am (Europe/Moscow)", late), Some(unix_ms(date(2027, 1, 1, 1, 0))), "an hour alone is the next one");
    }

    fn date(y: i32, m: i32, d: i32, h: i32, min: i32) -> libc::tm {
        let mut t = local(0);
        (t.tm_year, t.tm_mon, t.tm_mday, t.tm_hour, t.tm_min, t.tm_sec, t.tm_isdst) = (y - 1900, m - 1, d, h, min, 0, -1);
        t
    }

    #[test]
    fn codex_answers() {
        let text = r#"noise from the shell
{"id":1,"result":{}}
{"id":3,"result":{"dailyUsageBuckets":[{"startDate":"2020-01-01","tokens":5}]}}
{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":11,"windowDurationMins":10080,"resetsAt":1799020943},"secondary":null}}}"#;
        let (l, c) = parse_codex(text);
        assert_eq!(shown(&l), [("limit.7d", None, 11.0)]);
        assert_eq!(l[0].resets_ms, 1_799_020_943_000);
        assert_eq!(c.iter().map(|c| (c.name.as_str(), c.value)).collect::<Vec<_>>(), [("count.7d", 0)], "today is not counted yet");
        assert_eq!(parse_codex(r#"{"id":2,"error":{"message":"signed out"}}"#), (vec![], vec![]));
        let days = json!({"dailyUsageBuckets":[{"startDate":"2026-12-21","tokens":1},{"startDate":"2026-12-22","tokens":10},{"startDate":"2026-12-28","tokens":100}]});
        assert_eq!(codex_tokens(&days, "2026-12-28", "2026-12-22").iter().map(|c| c.value).collect::<Vec<_>>(), [100, 110]);
    }

    #[test]
    fn agy_says_what_is_left() {
        let (l, _) = parse_agy(
            "Gemini Models\tWeekly Limit Remaining\t94%\t2026-12-29T20:39:37Z\nClaude and GPT models\tFive Hour Limit Remaining\t100%\t\nSign in first",
        );
        assert_eq!(shown(&l), [("limit.7d", Some("Gemini"), 6.0), ("limit.5h", Some("Claude/GPT"), 0.0)]);
        assert_eq!((l[0].resets_ms, l[1].resets_ms), (1_798_576_777_000, 0));
    }

    #[test]
    fn omp_reports_any_provider() {
        let (l, _) = parse_omp(
            r#"{"reports":[{"provider":"kimi-code","limits":[
                {"id":"a","label":"Weekly","window":{"durationMs":604800000,"resetsAt":5},"amount":{"usedFraction":0.25,"unit":"percent"}},
                {"id":"b","label":"Monthly total","amount":{"used":94,"limit":100,"unit":"usd"}},
                {"id":"c","label":"No numbers","amount":{"unit":"unknown"}}]},
               {"provider":"kimi-code","limits":[{"id":"a","label":"Weekly","window":{"durationMs":604800000},"amount":{"remainingFraction":0.5,"unit":"percent"}}]}]}"#,
        );
        assert_eq!(shown(&l), [("limit.7d", Some("Kimi Code"), 25.0), ("Monthly total", Some("Kimi Code"), 94.0), ("limit.7d", Some("Kimi Code 2"), 50.0)]);
        assert_eq!(l[1].left.as_deref(), Some("$6"));
        assert_ne!(l[0].label, l[2].label);
        assert!(parse_omp(r#"{"reports":[]}"#).0.is_empty());
    }

    #[tokio::test]
    async fn what_is_printed_is_kept_whatever_it_is() {
        let out = run("printf 'a\\377b\\nGemini\\n'", vec![]).await.unwrap();
        assert!(out.lines().any(|l| l == "Gemini"), "{out:?}");
        let echo = run("cat", vec![json!({"id": 1}), json!({"id": 2})]).await.unwrap();
        assert!(echo.contains(r#"{"id":2}"#), "a server is left once it has answered");
        assert_eq!([wait(0), wait(1), wait(3), wait(4)], [FRESH, RETRY, RETRY, RETRY_LATER]);
    }

    #[test]
    fn a_window_past_its_reset_is_full_again() {
        let l = current(vec![limit("7d".into(), 45.0, 100), limit("5h".into(), 3.0, 0), limit("1d".into(), 9.0, 300)], 200);
        assert_eq!(l.iter().map(|l| l.used_pct).collect::<Vec<_>>(), [0.0, 3.0, 9.0]);
    }

    #[test]
    fn claude_tokens_count_a_message_once() {
        let dir = std::env::temp_dir().join(format!("mau-tokens-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("p/s/subagents")).unwrap();
        let now = chrono_like_ms("2026-12-28T12:00:00.000Z").unwrap();
        let line = |id: &str, at: &str, n: u64| format!(r#"{{"timestamp":"{at}","message":{{"id":"{id}","usage":{{"input_tokens":{n},"output_tokens":1}}}}}}"#) + "\n";
        let today = line("a", "2026-12-28T12:00:00.000Z", 9);
        std::fs::write(dir.join("p/one.jsonl"), line("a", "2026-12-28T12:00:00.000Z", 4) + &today + &line("old", "2026-12-01T00:00:00.000Z", 999)).unwrap();
        std::fs::write(dir.join("p/two.jsonl"), today + &line("b", "2026-12-25T12:00:00.000Z", 99)).unwrap();
        let agent = dir.join("p/s/subagents/x.jsonl");
        let added = line("c", "2026-12-28T12:00:00.000Z", 1);
        std::fs::write(&agent, &added[..20]).unwrap();
        let mut t = ClaudeTokens::default();
        assert_eq!(t.count(&dir, now), (10, 110));
        std::fs::write(&agent, &added).unwrap();
        assert_eq!(t.count(&dir, now), (12, 112), "a half-written line counts once it is whole");
        std::fs::remove_dir_all(dir).ok();
    }
}
