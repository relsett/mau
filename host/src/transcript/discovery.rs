//! Where the agents keep their transcripts, and finding a session's among them.

use std::{
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

use mau_core::proto::Role;
use serde_json::Value;

use super::{Kind, first_line};

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
}

pub fn claude_projects() -> PathBuf {
    std::env::var("MAU_CLAUDE_PROJECTS").map(PathBuf::from).unwrap_or_else(|_| home().join(".claude/projects"))
}

pub fn omp_sessions() -> PathBuf {
    std::env::var("MAU_OMP_SESSIONS").map(PathBuf::from).unwrap_or_else(|_| home().join(".omp/agent/sessions"))
}

/// Oh My Pi's session folder: ~/.omp/agent/sessions/-<path under home> for folders in home,
/// --<full path>-- elsewhere, '/' → '-'.
pub fn omp_dir(cwd: &str) -> PathBuf {
    let h = home();
    let slug = match Path::new(cwd).strip_prefix(&h) {
        Ok(r) => format!("-{}", r.display()).replace('/', "-"),
        Err(_) => format!("--{}--", cwd.trim_start_matches('/').replace('/', "-")),
    };
    omp_sessions().join(slug)
}

/// Oh My Pi's session for a pane: <time>_<id>.jsonl in the folder's session dir, whose first
/// lines carry the title and the cwd. Panes are told apart by the terminal title (omp shows
/// "π > <title>"). A new session shows the folder name until it gets a title, and its file
/// appears only with the first message (still untitled then); it never takes an older,
/// titled session. `taken`: files other panes already show.
pub fn find_omp(cwd: &str, title: &str, taken: &[PathBuf]) -> Option<PathBuf> {
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(omp_dir(cwd))
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl") && !taken.contains(p))
        .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p)))
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    let want = title.trim().trim_start_matches("π").trim_start().trim_start_matches('>').trim();
    let folder = Path::new(cwd).file_name().and_then(|s| s.to_str()).unwrap_or_default();
    let untitled = want.is_empty() || want == folder;
    let head = |p: &Path| -> (String, String) {
        let Ok(f) = std::fs::File::open(p) else { return Default::default() };
        let mut title = String::new();
        let mut dir = String::new();
        for line in std::io::BufRead::lines(std::io::BufReader::new(f)).take(4).map_while(Result::ok) {
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            if let Some(t) = v.get("title").and_then(Value::as_str) {
                title = t.to_string();
            }
            if let Some(c) = v.get("cwd").and_then(Value::as_str) {
                dir = c.to_string();
            }
        }
        (title, dir)
    };
    let candidates: Vec<(PathBuf, String)> = files
        .into_iter()
        .take(30)
        .filter_map(|(_, p)| {
            let (t, dir) = head(&p);
            (dir.is_empty() || dir == cwd).then_some((p, t.trim().to_string()))
        })
        .collect();
    if untitled {
        return candidates.into_iter().find(|(_, t)| t.is_empty()).map(|(p, _)| p);
    }
    // The terminal may cut a long title short.
    candidates
        .iter()
        .find(|(_, t)| t == want)
        .or_else(|| candidates.iter().find(|(_, t)| t.starts_with(want.trim_end_matches('…')) && !t.is_empty()))
        .map(|(p, _)| p.clone())
}

pub fn codex_sessions() -> PathBuf {
    std::env::var("MAU_CODEX_SESSIONS").map(PathBuf::from).unwrap_or_else(|_| home().join(".codex/sessions"))
}

/// Claude's directory name for a project: every non-alphanumeric character becomes '-'.
pub fn claude_slug(cwd: &str) -> String {
    cwd.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

pub fn find_claude(session: &str, cwd: &str) -> Option<PathBuf> {
    let name = format!("{session}.jsonl");
    let direct = claude_projects().join(claude_slug(cwd)).join(&name);
    if direct.exists() {
        return Some(direct);
    }
    std::fs::read_dir(claude_projects()).ok()?.flatten().map(|d| d.path().join(&name)).find(|p| p.exists())
}

/// Newest day directories first; a thread's file is usually in the last few days.
pub fn find_codex(thread: &str) -> Option<PathBuf> {
    let suffix = format!("{thread}.jsonl");
    let days = codex_days();
    days.iter().rev().find_map(|d| {
        std::fs::read_dir(d).ok()?.flatten().map(|e| e.path()).find(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with(&suffix)))
    })
}

/// A subagent's transcript. Claude keeps it in <session>/subagents/agent-<n>.jsonl, next to a
/// .meta.json naming the call that started it (`agent` is that call's id); Codex in the
/// rollout of the agent's own thread (`agent` is the thread id).
pub fn find_subagent(main: &Path, kind: Kind, agent: &str) -> Option<PathBuf> {
    match kind {
        Kind::Codex => find_codex(agent),
        Kind::Claude => {
            let dir = main.with_extension("").join("subagents");
            std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find_map(|p| {
                let name = p.file_name()?.to_str()?.strip_suffix(".meta.json")?.to_string();
                let meta: Value = serde_json::from_slice(&std::fs::read(&p).ok()?).ok()?;
                (meta.get("toolUseId").and_then(Value::as_str) == Some(agent)).then(|| p.with_file_name(format!("{name}.jsonl")))
            })
        }
        Kind::Omp | Kind::Agy => None,
    }
}

/// Codex's day folders (YYYY/MM/DD), oldest first.
pub fn codex_days() -> Vec<PathBuf> {
    let mut days: Vec<PathBuf> = Vec::new();
    for y in sorted_dirs(&codex_sessions()) {
        for m in sorted_dirs(&y) {
            days.extend(sorted_dirs(&m));
        }
    }
    days
}

fn sorted_dirs(p: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> =
        std::fs::read_dir(p).map(|r| r.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()).unwrap_or_default();
    v.sort();
    v
}

/// The latest "ai-title" Claude wrote into a transcript (looked for near its end).
fn ai_title(path: &Path) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(256 * 1024))).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    buf.split(|&b| b == b'\n')
        .rev()
        .filter(|l| l.windows(10).any(|w| w == b"\"ai-title\""))
        .find_map(|l| serde_json::from_slice::<Value>(l).ok()?.get("aiTitle")?.as_str().map(String::from))
}

/// The CLI puts the workspace in its input history, not in the transcript. The first
/// entry can lack a conversation id. Never pair it with the next entry by proximity.
fn agy_workspaces(history: &str) -> std::collections::HashMap<String, String> {
    let mut workspaces = std::collections::HashMap::new();
    for line in history.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        if let (Some(id), Some(cwd)) = (v["conversationId"].as_str(), v["workspace"].as_str())
            && crate::agent::is_uuid(id) && Path::new(cwd).is_absolute()
        {
            workspaces.insert(id.to_string(), cwd.to_string());
        }
    }
    workspaces
}

/// `agy conversations clean` leaves the history and transcript behind.
fn agy_saved(home: &Path, id: &str) -> Option<PathBuf> {
    let path = crate::sessions::agy_log(home, id)?;
    home.join("conversations").join(format!("{id}.db")).is_file().then_some(path)
}

/// Past conversations, newest first: transcripts written in the
/// last 30 days, with their folder and first message. Subagents' own files are left out.
pub fn recent(limit: usize, desktop_enabled: bool) -> Vec<mau_core::proto::PastSession> {
    use mau_core::proto::PastSession;
    let month = std::time::SystemTime::now() - std::time::Duration::from_secs(30 * 86_400);
    let mtime = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let mut files: Vec<(std::time::SystemTime, PathBuf, Kind)> = Vec::new();
    for d in std::fs::read_dir(claude_projects()).into_iter().flatten().flatten() {
        for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
            let p = f.path();
            if p.extension().is_some_and(|x| x == "jsonl")
                && let Some(t) = mtime(&p).filter(|t| *t > month)
            {
                files.push((t, p, Kind::Claude));
            }
        }
    }
    let days = codex_days();
    for d in days.iter().rev().take(30) {
        for f in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = f.path();
            if let Some(t) = mtime(&p).filter(|t| *t > month) {
                files.push((t, p, Kind::Codex));
            }
        }
    }
    let home = crate::sessions::agy_home();
    let mut agy = std::collections::HashMap::new();
    if let Ok(history) = crate::meta::tail_text(&home.join("history.jsonl"), 2 << 20) {
        for (id, cwd) in agy_workspaces(&history) {
            if let Some(path) = agy_saved(&home, &id)
                && let Some(t) = mtime(&path).filter(|t| *t > month)
            {
                agy.insert(path.clone(), (id, cwd));
                files.push((t, path, Kind::Agy));
            }
        }
    }
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    let mut out = Vec::new();
    for (t, p, kind) in files {
        if out.len() >= limit {
            break;
        }
        let Ok(f) = std::fs::File::open(&p) else { continue };
        let (mut cwd, mut id, mut title, mut sub) = (String::new(), String::new(), String::new(), false);
        let mut desktop = false;
        if let Some(workspace) = agy.remove(&p) {
            (id, cwd) = workspace;
        }
        for line in std::io::BufRead::lines(std::io::BufReader::new(f)).take(400).map_while(Result::ok) {
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            match kind {
                Kind::Claude => {
                    if cwd.is_empty()
                        && let Some(c) = v.get("cwd").and_then(Value::as_str)
                    {
                        cwd = c.to_string();
                    }
                }
                Kind::Agy | Kind::Omp => {}
                Kind::Codex => {
                    if v.get("type").and_then(Value::as_str) == Some("session_meta") && id.is_empty() {
                        let pl = v.get("payload").unwrap_or(&Value::Null);
                        id = pl.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
                        cwd = pl.get("cwd").and_then(Value::as_str).unwrap_or_default().to_string();
                        sub = pl.get("thread_source").and_then(Value::as_str) == Some("subagent");
                        desktop = desktop_enabled && desktop_rollout(pl);
                    }
                }
            }
            if title.is_empty() {
                let items = kind.items(&v, false);
                if let Some(u) = items.into_iter().find(|i| i.role == Role::User) {
                    title = first_line(&u.text, 90);
                }
            }
            if !cwd.is_empty() && !title.is_empty() && (kind == Kind::Claude || !id.is_empty()) {
                break;
            }
        }
        if kind == Kind::Claude {
            id = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            // Claude's own short name for the conversation, when it made one (the latest).
            if let Some(t) = ai_title(&p) {
                title = t;
            }
        }
        if sub || title.is_empty() || cwd.is_empty() || id.is_empty() {
            continue;
        }
        let last_ms = t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
        let agent = match kind {
            Kind::Claude => "claude",
            Kind::Codex if desktop => "codex-app",
            Kind::Codex => "codex",
            Kind::Agy => "agy",
            Kind::Omp => continue,
        };
        out.push(PastSession { agent: agent.into(), id, cwd, title, last_ms });
    }
    out
}

// Shared-server terminal sessions can also have source "vscode".
fn desktop_rollout(meta: &Value) -> bool {
    matches!(meta["originator"].as_str(), Some("Codex Desktop" | "codex_desktop" | "mau-app"))
}

/// The Codex rollout written most recently (today's or yesterday's).
pub fn newest_codex() -> Option<PathBuf> {
    let days = codex_days();
    days.iter()
        .rev()
        .take(2)
        .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten())
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .max_by_key(|(t, _)| *t)
        .map(|(_, p)| p)
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleaned_agy_conversations_are_not_resumable() {
        let root = std::env::temp_dir().join(format!("mau-agy-recent-{}", std::process::id()));
        let id = "00000000-0000-4000-8000-000000000001";
        let log = root.join("brain").join(id).join(".system_generated/logs/transcript_full.jsonl");
        std::fs::create_dir_all(log.parent().unwrap()).unwrap();
        std::fs::write(&log, "").unwrap();
        assert_eq!(agy_saved(&root, id), None);
        std::fs::create_dir_all(root.join("conversations")).unwrap();
        std::fs::write(root.join("conversations").join(format!("{id}.db")), "").unwrap();
        assert_eq!(agy_saved(&root, id), Some(log));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn agy_history_needs_an_explicit_workspace_and_id() {
        let id = "00000000-0000-4000-8000-000000000001";
        let history = format!(r#"{{"workspace":"/wrong"}}
{{"conversationId":"--flag","workspace":"/wrong"}}
{{"conversationId":"{id}","workspace":"/project"}}
{{"conversationId":"{id}","workspace":"relative"}}
{{"conversationId":"{id}","workspace":"/project"}}
unfinished"#);
        let workspaces = agy_workspaces(&history);
        assert_eq!(workspaces.len(), 1);
        assert_eq!(workspaces[id], "/project");
    }

    #[test]
    fn desktop_history_does_not_include_terminal_threads() {
        for (originator, expected) in [("Codex Desktop", true), ("mau-app", true), ("codex-tui", false), ("", false)] {
            assert_eq!(desktop_rollout(&serde_json::json!({"originator":originator, "source":"vscode"})), expected);
        }
    }

    #[test]
    fn omp_new_session_does_not_take_an_old_one() {
        let root = std::env::temp_dir().join(format!("mau-omp-{}", std::process::id()));
        let cwd = "/opt/work/proj";
        let dir = root.join("--opt-work-proj--");
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str, title: &str| {
            let p = dir.join(name);
            std::fs::write(&p, format!("{{\"type\":\"title\",\"title\":\"{title}\"}}\n{{\"type\":\"session\",\"cwd\":\"{cwd}\"}}\n")).unwrap();
            p
        };
        let old = file("1_old.jsonl", "🧲 Old work");
        // SAFETY: tests in this module read MAU_OMP_SESSIONS only here.
        unsafe { std::env::set_var("MAU_OMP_SESSIONS", &root) };
        assert_eq!(find_omp(cwd, "π > 🧲 Old work", &[]), Some(old.clone()));
        assert_eq!(find_omp(cwd, "π > proj", &[]), None, "a fresh pane shows the folder name");
        let new = file("2_new.jsonl", "");
        assert_eq!(find_omp(cwd, "π > proj", &[]), Some(new.clone()));
        assert_eq!(find_omp(cwd, "π > proj", &[new]), None, "another pane already shows it");
        assert_eq!(find_omp(cwd, "π > 🧲 Old wo…", &[]), Some(old));
        unsafe { std::env::remove_var("MAU_OMP_SESSIONS") };
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    #[ignore]
    fn real_recent() {
        for p in recent(12, true) {
            eprintln!("{} {} {} | {}", p.agent, &p.id[..8.min(p.id.len())], p.cwd, p.title);
        }
    }
}
