//! A session's model, context use, subscription limits and plan, for the phone's header.
//!
//! Codex writes all of it to its transcript. Claude writes the model and token counts there,
//! but its limits only reach the status line: a status-line script that saves its input to
//! ~/.config/mau/claude-status/<session id>.json lets us show the same numbers.

use std::path::{Path, PathBuf};

use mau_core::proto::{AgentUsage, Limit, Meta};
use serde_json::Value;

use crate::transcript::{Kind, TailMeta};

/// Where the status-line script drops Claude's status (one file per session).
pub fn status_dir() -> PathBuf {
    crate::paths::status_dir()
}

fn read_json(p: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(p).ok()?).ok()
}

/// Claude's limits are per account: take them from the freshest status any session wrote
/// in the last day.
fn claude_limits(dir: &Path) -> Vec<Limit> {
    let day_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(86_400);
    let newest = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .filter(|(t, _)| *t > day_ago)
        .max_by_key(|(t, _)| *t);
    let Some(v) = newest.and_then(|(_, p)| read_json(&p)) else { return vec![] };
    let Some(r) = v.get("rate_limits") else { return vec![] };
    [("five_hour", "5h"), ("seven_day", "7d")]
        .iter()
        .filter_map(|(k, label)| {
            let w = r.get(*k)?;
            let used = w.get("used_percentage").and_then(Value::as_f64)?;
            let resets = w.get("resets_at").and_then(Value::as_f64).map(|s| (s * 1000.0) as i64).unwrap_or(0);
            Some(Limit { label: label.to_string(), used_pct: used, resets_ms: resets })
        })
        .collect()
}

/// The accounts' limits: Claude's from its status line, Codex's from its newest rollout.
/// Reads files (call it off the async runtime); worked out at most every few seconds.
pub fn usage() -> Vec<AgentUsage> {
    static CACHE: std::sync::Mutex<Option<(std::time::Instant, Vec<AgentUsage>)>> = std::sync::Mutex::new(None);
    if let Some((at, u)) = CACHE.lock().unwrap().as_ref()
        && at.elapsed() < std::time::Duration::from_secs(5)
    {
        return u.clone();
    }
    let u = usage_now();
    *CACHE.lock().unwrap() = Some((std::time::Instant::now(), u.clone()));
    u
}

fn usage_now() -> Vec<AgentUsage> {
    let mut out = Vec::new();
    let claude = claude_limits(&status_dir());
    if !claude.is_empty() {
        out.push(AgentUsage { agent: "claude".into(), limits: claude });
    }
    let codex = crate::transcript::newest_codex()
        .and_then(|p| crate::transcript::tail_meta(&p, Kind::Codex))
        .map(|m| m.limits)
        .unwrap_or_default();
    if !codex.is_empty() {
        out.push(AgentUsage { agent: "codex".into(), limits: codex });
    }
    out
}

/// "claude-opus-5-5" → "Opus 5.5", "claude-sonnet-4-5-20250929" → "Sonnet 4.5"; others as is.
pub fn pretty_model(id: &str) -> String {
    let Some(rest) = id.strip_prefix("claude-") else { return id.to_string() };
    let mut parts = rest.split('-').filter(|p| !(p.len() == 8 && p.chars().all(|c| c.is_ascii_digit())));
    let Some(family) = parts.next() else { return id.to_string() };
    let version: Vec<&str> = parts.take_while(|p| p.chars().all(|c| c.is_ascii_digit())).collect();
    let mut name: String = family.chars().take(1).flat_map(char::to_uppercase).chain(family.chars().skip(1)).collect();
    if !version.is_empty() {
        name = format!("{name} {}", version.join("."));
    }
    name
}

/// Claude Code's temp folder for this user: /private/tmp/claude-<uid> on the Mac,
/// /tmp/claude-<uid> on Linux (`MAU_CLAUDE_TMP` for tests).
pub fn claude_tmp() -> PathBuf {
    let tmp = if cfg!(target_os = "macos") { "/private/tmp" } else { "/tmp" };
    std::env::var("MAU_CLAUDE_TMP").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(format!("{tmp}/claude-{}", crate::uid())))
}

/// Claude Code's folder for a session's background task output:
/// <claude tmp>/<project>/<session id>/tasks.
fn tasks_dir(session: &str) -> Option<PathBuf> {
    if session.is_empty() {
        return None;
    }
    std::fs::read_dir(claude_tmp()).ok()?.flatten().map(|p| p.path().join(session).join("tasks")).find(|d| d.is_dir())
}

/// A background task's output file that the phone may read: Claude Code's own, nothing else.
/// The path is resolved first (symlinks too), so a link planted in /tmp leads nowhere; the
/// file must be this user's. Touches the file system.
pub fn task_output_path(path: &str) -> Option<PathBuf> {
    task_output_in(&claude_tmp(), path)
}

fn task_output_in(root: &Path, path: &str) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let named = PathBuf::from(path);
    let shape = |p: &Path| p.parent().is_some_and(|d| d.ends_with("tasks")) && p.extension().is_some_and(|e| e == "output");
    if !named.is_absolute() || !shape(&named) {
        return None;
    }
    let root = root.canonicalize().ok()?;
    let real = named.canonicalize().ok()?;
    let meta = std::fs::metadata(&real).ok()?;
    (real.starts_with(&root) && shape(&real) && meta.is_file() && meta.uid() == crate::uid()).then_some(real)
}

/// The last `max` bytes of a file, cut at a line start.
pub fn tail_text(path: &Path, max: u64) -> std::io::Result<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path)?;
    let len = f.metadata()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(max)))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    let mut text = String::from_utf8_lossy(&buf).into_owned();
    if len > max
        && let Some(i) = text.find('\n')
    {
        text.drain(..=i);
    }
    Ok(text)
}

/// `session` is the transcript's file stem (Claude's session id).
pub fn meta(kind: Kind, session: &str, t: &TailMeta) -> Meta {
    let mut m = Meta {
        model: t.model.as_deref().map(pretty_model),
        context_pct: None,
        limits: t.limits.clone(),
        plan: t.plan.iter().map(|(_, s)| s.clone()).collect(),
        mode: None,
        // A day-old task is one whose end we missed.
        background: t
            .background
            .iter()
            .map(|(_, b)| b.clone())
            .filter(|b| b.since_ms > crate::sessions::now_ms() - 86_400_000)
            .map(|mut b| {
                // A watcher's output sits in the session's task folder, named by its task id.
                if let Some(task) = b.output.as_deref().and_then(|o| o.strip_prefix("task:")) {
                    b.output = tasks_dir(session).map(|d| d.join(format!("{task}.output")).to_string_lossy().into_owned());
                }
                b
            })
            .collect(),
    };
    let mut window = t.window;
    if kind == Kind::Claude {
        let dir = status_dir();
        if let Some(s) = read_json(&dir.join(format!("{session}.json"))) {
            if let Some(name) = s.pointer("/model/display_name").and_then(Value::as_str).filter(|n| !n.is_empty()) {
                m.model = Some(name.to_string());
            }
            window = s.pointer("/context_window/context_window_size").and_then(Value::as_u64).or(window);
            if t.context.is_none() {
                m.context_pct = s.pointer("/context_window/used_percentage").and_then(Value::as_f64);
            }
        }
        m.limits = claude_limits(&dir);
        // Without a status line: the usual window, or the long one once past it.
        if window.is_none() {
            let long = t.model.as_deref().is_some_and(|x| x.contains("[1m]")) || t.context.is_some_and(|c| c > 200_000);
            window = Some(if long { 1_000_000 } else { 200_000 });
        }
    }
    if let (Some(c), Some(w)) = (t.context, window.filter(|w| *w > 0)) {
        m.context_pct = Some((c as f64 * 100.0 / w as f64).min(100.0));
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_output_only_claudes_own() {
        let root = std::env::temp_dir().join(format!("mau-claude-tmp-{}", std::process::id()));
        let tasks = root.join("proj/sess/tasks");
        std::fs::create_dir_all(&tasks).unwrap();
        let good = tasks.join("b1.output");
        std::fs::write(&good, "x").unwrap();
        assert_eq!(task_output_in(&root, good.to_str().unwrap()), Some(good.canonicalize().unwrap()));
        // A link with the right name that points elsewhere is refused.
        let secret = std::env::temp_dir().join(format!("mau-secret-{}.txt", std::process::id()));
        std::fs::write(&secret, "key").unwrap();
        let link = tasks.join("evil.output");
        std::os::unix::fs::symlink(&secret, &link).unwrap();
        assert_eq!(task_output_in(&root, link.to_str().unwrap()), None);
        // So is a folder link out of Claude's temp folder.
        let outside = std::env::temp_dir().join(format!("mau-outside-{}/tasks", std::process::id()));
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("x.output"), "x").unwrap();
        std::os::unix::fs::symlink(outside.parent().unwrap(), root.join("proj/link")).unwrap();
        assert_eq!(task_output_in(&root, &format!("{}/proj/link/tasks/x.output", root.display())), None);
        assert!(task_output_in(&root, "/etc/hosts").is_none());
        std::fs::remove_dir_all(root).ok();
        std::fs::remove_dir_all(outside.parent().unwrap()).ok();
        std::fs::remove_file(secret).ok();
    }

    #[test]
    fn model_names() {
        assert_eq!(pretty_model("claude-opus-5-5"), "Opus 5.5");
        assert_eq!(pretty_model("claude-sonnet-4-5-20250929"), "Sonnet 4.5");
        assert_eq!(pretty_model("claude-haiku-5-5"), "Haiku 5.5");
        assert_eq!(pretty_model("gpt-6-astra"), "gpt-6-astra");
    }
}
