//! Codex's shared app-server. Newer Codex CLIs run every thread in one background server
//! (`codex app-server daemon`), and the `codex` in a pane is only its client. That server, not
//! the pane's process, holds the rollout open, so the pane's open files don't name its thread.
//! The server lists the threads it has loaded, with their folders, names and rollouts. Each pane
//! is matched to one of them here.
//!
//! Only `initialize`, `thread/loaded/list` and `thread/read` are sent. Mau never subscribes to a
//! thread, so the server sends it no requests and its clients see nothing of Mau.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::UnixStream;
use tokio_tungstenite::{WebSocketStream, client_async, tungstenite::Message};

/// How long one look at the server may take, connection included.
const LOOK_TIMEOUT: Duration = Duration::from_secs(5);

/// How long after its `codex` started a thread counts as the one it created (Codex makes it at
/// once, or once you answer its first questions: the folder's trust).
const CREATED_WITHIN_MS: i64 = 120_000;

/// A thread the shared server has loaded.
#[derive(Clone, Debug, PartialEq)]
pub struct Thread {
    pub id: String,
    pub cwd: String,
    /// The name Codex gave it (or you did); its TUI shows the same as the terminal's title.
    pub name: Option<String>,
    /// Its first message.
    pub preview: Option<String>,
    pub path: PathBuf,
    pub created_ms: i64,
}

/// A pane whose `codex` holds no rollout itself: a client of the shared server.
#[derive(Clone, Debug)]
pub struct Pane {
    /// The session's id.
    pub key: String,
    pub cwd: String,
    pub title: Option<String>,
    /// When its `codex` started (unix ms; 0: unknown).
    pub started_ms: i64,
    /// The thread named on its command line (`codex resume <id>`).
    pub resume: Option<String>,
    /// Started to resume a thread (from the picker too): it did not create one as it started.
    pub resumed: bool,
    /// What its screen shows.
    pub screen: String,
}

/// The server's control socket.
pub fn socket() -> PathBuf {
    std::env::var_os("MAU_CODEX_DAEMON_SOCKET")
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::paths::codex_home().join("app-server-control/app-server-control.sock"))
}

/// Whether the shared server runs (Codex removes its socket when it stops).
pub fn running() -> bool {
    socket().exists()
}

type Socket = WebSocketStream<UnixStream>;

/// The threads the shared server has loaded, sub-agents left out. One short connection.
pub async fn loaded_threads() -> Result<Vec<Thread>> {
    loaded_threads_at(&socket()).await
}

async fn loaded_threads_at(socket: &Path) -> Result<Vec<Thread>> {
    tokio::time::timeout(LOOK_TIMEOUT, async {
        let stream = UnixStream::connect(socket).await.context("Codex's shared server does not answer")?;
        let (mut ws, _) = client_async("ws://localhost/", stream).await.context("Codex's shared server: handshake")?;
        let mut next = 0u64;
        let info = json!({"clientInfo": {"name": "mau-host", "title": "Mau", "version": env!("CARGO_PKG_VERSION")}});
        rpc(&mut ws, &mut next, "initialize", info).await?;
        ws.send(Message::text(json!({"jsonrpc": "2.0", "method": "initialized"}).to_string())).await?;
        let mut ids = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let page = rpc(&mut ws, &mut next, "thread/loaded/list", json!({"cursor": cursor})).await?;
            ids.extend(page.get("data").and_then(Value::as_array).into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)));
            cursor = page.get("nextCursor").and_then(Value::as_str).map(str::to_string);
            if cursor.is_none() || ids.len() > 1000 {
                break;
            }
        }
        let mut threads = Vec::new();
        for id in ids {
            // A thread unloaded meanwhile is simply not there.
            if let Ok(read) = rpc(&mut ws, &mut next, "thread/read", json!({"threadId": id, "includeTurns": false})).await
                && let Some(thread) = read.get("thread").and_then(thread_of)
            {
                threads.push(thread);
            }
        }
        let _ = ws.close(None).await;
        Ok(threads)
    })
    .await
    .context("Codex's shared server: timed out")?
}

/// Sends one request and waits for its answer, passing over notifications.
async fn rpc(ws: &mut Socket, next: &mut u64, method: &str, params: Value) -> Result<Value> {
    *next += 1;
    let id = *next;
    ws.send(Message::text(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string())).await?;
    while let Some(frame) = ws.next().await {
        let text = match frame? {
            Message::Text(t) => t.to_string(),
            Message::Close(_) => break,
            _ => continue,
        };
        let Ok(msg) = serde_json::from_str::<Value>(&text) else { continue };
        if msg.get("id").and_then(Value::as_u64) != Some(id) || msg.get("method").is_some() {
            continue;
        }
        if let Some(e) = msg.get("error") {
            bail!("Codex's shared server: {method}: {}", e.get("message").and_then(Value::as_str).unwrap_or("error"));
        }
        return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
    }
    bail!("Codex's shared server closed the connection")
}

/// A thread as `thread/read` gives it; `None` for a sub-agent's or one without a rollout.
fn thread_of(v: &Value) -> Option<Thread> {
    // Sub-agents' threads, and the short-lived ones Codex makes to name a thread.
    let sub_agent = v.get("parentThreadId").is_some_and(|p| !p.is_null()) || v.pointer("/source/subAgent").is_some();
    if sub_agent || v.get("ephemeral").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let id = v.get("id")?.as_str()?;
    let created = v.get("createdAt").and_then(Value::as_i64).unwrap_or(0);
    Some(Thread {
        id: id.to_string(),
        cwd: v.get("cwd").and_then(Value::as_str).unwrap_or_default().to_string(),
        name: v.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()).map(str::to_string),
        preview: v.get("preview").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()).map(str::to_string),
        path: PathBuf::from(v.get("path")?.as_str().filter(|p| !p.is_empty())?),
        // The id's own time is to the millisecond; `createdAt` only to the second, and codex
        // in several panes answering one prompt create their threads within one second.
        created_ms: uuid_v7_ms(id).unwrap_or(if created.abs() < 1_000_000_000_000 { created.saturating_mul(1000) } else { created }),
    })
}

/// When a version 7 UUID was made (Codex's thread ids are): its first 48 bits, unix ms.
fn uuid_v7_ms(id: &str) -> Option<i64> {
    if !is_thread_id(id) || id.as_bytes().get(14) != Some(&b'7') {
        return None;
    }
    i64::from_str_radix(&format!("{}{}", &id[..8], &id[9..13]), 16).ok()
}

/// Whether a `codex` command line resumes a thread, and the one it names (`codex resume <id>`;
/// none for the picker or `--last`). Only `resume` as the subcommand counts, not in a prompt.
pub fn resumes(args: &[&str]) -> (bool, Option<String>) {
    // The arguments start after `codex` itself (or the script node runs for it).
    let Some(exe) = args.iter().take(3).rposition(|a| {
        let base = a.rsplit('/').next().unwrap_or(a);
        base == "codex" || base == "codex.js"
    }) else {
        return (false, None);
    };
    // Flags before the subcommand, with their values: `-m gpt resume <id>`.
    let mut at = exe + 1;
    while at < args.len() && args[at].starts_with('-') {
        at += if args[at].contains('=') || !args.get(at + 1).is_some_and(|v| !v.starts_with('-') && *v != "resume") { 1 } else { 2 };
    }
    if args.get(at) != Some(&"resume") {
        return (false, None);
    }
    (true, args[at + 1..].iter().find(|a| is_thread_id(a)).map(|a| a.to_string()))
}

/// The thread a pane's command line resumes when the shared server does not list it, so its
/// rollout is looked up on disk by that id. Seen with Codex 0.179 on Linux: tabs resumed with
/// `codex resume -c … <id>` wrote their rollouts while the server listed none of them.
pub fn unlisted_resume(args: &[&str], threads: &[Thread]) -> Option<String> {
    resumes(args).1.filter(|id| threads.iter().all(|t| t.id != *id))
}

/// The names in Codex's `session_index.jsonl`, by thread id: a line per naming, the last one counts.
pub fn names(index: &str) -> HashMap<String, String> {
    index
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| Some((v.get("id")?.as_str()?.to_string(), v.get("thread_name")?.as_str()?.trim().to_string())))
        .filter(|(_, name)| !name.is_empty())
        .collect()
}

/// The threads a pane may show by the name on its title, when that is not the one
/// its command line resumes: after `/new` the command line still names the old thread. On Linux
/// a `codex` with its own threads hides its open files (its /proc entry is root's), so its
/// title is what is left to tell. None when the server lists one of that name: `link` settles
/// those, or found them too alike.
pub fn moved_to(title: &str, resumed: Option<&str>, names: &HashMap<String, String>, listed: &[Thread]) -> Vec<String> {
    let found: Vec<String> = names.iter().filter(|(_, name)| name_matches(title, name)).map(|(id, _)| id.clone()).collect();
    if found.iter().any(|id| resumed == Some(id.as_str()) || listed.iter().any(|t| t.id == *id)) {
        return vec![];
    }
    found
}

fn is_thread_id(s: &str) -> bool {
    s.len() == 36 && s.bytes().filter(|b| *b == b'-').count() == 4 && s.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

/// Matches each pane to the thread it shows, by what tells them apart, surest first:
/// 1. the thread its command line resumes;
/// 2. the thread with its folder and the name its title shows, or whose first message its
///    screen shows;
/// 3. the thread a new `codex` created as it started: the only one in its folder made within
///    two minutes of that, which no other pane started around then could have made.
///
/// A pane that none of these settles gets nothing: no chat is better than another pane's. One
/// that waits for its first message settles once its screen shows it.
pub fn link(panes: &[Pane], threads: &[Thread]) -> HashMap<String, Thread> {
    let mut out: HashMap<String, Thread> = HashMap::new();
    let mut taken: HashSet<&str> = HashSet::new();
    let by_id: HashMap<&str, &Thread> = threads.iter().map(|t| (t.id.as_str(), t)).collect();
    // 1. Named on the command line.
    for p in panes {
        if let Some(t) = p.resume.as_deref().and_then(|id| by_id.get(id))
            && taken.insert(t.id.as_str())
        {
            out.insert(p.key.clone(), (*t).clone());
        }
    }
    // 2. Folder and name, when both are unique.
    for p in panes {
        let Some(title) = p.title.as_deref().filter(|_| !out.contains_key(&p.key)) else { continue };
        let same_title = panes.iter().filter(|q| q.cwd == p.cwd && q.title.as_deref().is_some_and(|t| t == title)).count();
        let found: Vec<&Thread> = threads
            .iter()
            .filter(|t| !taken.contains(t.id.as_str()) && t.cwd == p.cwd && t.name.as_deref().is_some_and(|n| name_matches(title, n)))
            .collect();
        if same_title == 1
            && let [t] = found[..]
        {
            taken.insert(t.id.as_str());
            out.insert(p.key.clone(), t.clone());
        }
    }
    // 2b. Its first message on the screen (until Codex names the thread, and while the first
    // turn runs).
    for p in panes {
        if out.contains_key(&p.key) {
            continue;
        }
        let shown = |q: &Pane, t: &Thread| t.preview.as_deref().and_then(said).is_some_and(|m| squeeze(&q.screen).contains(&m));
        let found: Vec<&Thread> = threads.iter().filter(|t| !taken.contains(t.id.as_str()) && t.cwd == p.cwd && shown(p, t)).collect();
        if let [t] = found[..]
            && panes.iter().filter(|q| q.cwd == p.cwd && !out.contains_key(&q.key) && shown(q, t)).count() == 1
        {
            taken.insert(t.id.as_str());
            out.insert(p.key.clone(), t.clone());
        }
    }
    // 3. Created as it started, when nothing else could have made it.
    let made_by = |p: &Pane, t: &Thread| {
        !p.resumed && p.started_ms > 0 && t.cwd == p.cwd && (p.started_ms - 2000..=p.started_ms + CREATED_WITHIN_MS).contains(&t.created_ms)
    };
    let rest: Vec<&Pane> = panes.iter().filter(|p| !out.contains_key(&p.key)).collect();
    let mut settled = Vec::new();
    for p in &rest {
        let mine: Vec<&Thread> = threads.iter().filter(|t| !taken.contains(t.id.as_str()) && made_by(p, t)).collect();
        if let [t] = mine[..]
            && rest.iter().filter(|q| made_by(q, t)).count() == 1
        {
            settled.push((p.key.clone(), t.clone()));
        }
    }
    out.extend(settled);
    out
}

/// The start of a first message, as a screen would show it: its first line, its spaces
/// squeezed, at most 40 characters (a longer one wraps); nothing for one too short to tell.
fn said(preview: &str) -> Option<String> {
    let line: String = squeeze(preview.lines().next()?).chars().take(40).collect();
    (line.chars().count() >= 6).then_some(line)
}

fn squeeze(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A terminal's title against the thread's name: equal, or the name cut short with an ellipsis.
/// Codex adds the folder to the title: "<name> | <folder>".
fn name_matches(title: &str, name: &str) -> bool {
    let title = title.split(" | ").next().unwrap_or(title);
    let (title, name) = (title.trim(), name.trim());
    if title == name {
        return true;
    }
    let cut = title.trim_end_matches('…').trim_end_matches("...").trim_end();
    cut.len() < title.len() && cut.chars().count() >= 8 && name.starts_with(cut)
}

/// When each process started, unix ms, from `ps`'s elapsed time.
pub async fn started_ms(pids: &[u32]) -> HashMap<u32, i64> {
    if pids.is_empty() {
        return HashMap::new();
    }
    let list = pids.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
    let Ok(out) = tokio::process::Command::new("ps").args(["-o", "pid=,etime=", "-p", &list]).output().await else { return HashMap::new() };
    let now = crate::sessions::now_ms();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let pid = it.next()?.parse().ok()?;
            Some((pid, now - elapsed_secs(it.next()?)? * 1000))
        })
        .collect()
}

/// `ps`'s etime: `[[dd-]hh:]mm:ss`.
fn elapsed_secs(etime: &str) -> Option<i64> {
    let (days, rest) = match etime.split_once('-') {
        Some((d, r)) => (d.parse::<i64>().ok()?, r),
        None => (0, etime),
    };
    let parts: Vec<i64> = rest.split(':').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let (h, m, s) = match parts[..] {
        [m, s] => (0, m, s),
        [h, m, s] => (h, m, s),
        _ => return None,
    };
    Some(((days * 24 + h) * 60 + m) * 60 + s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread(id: &str, cwd: &str, name: Option<&str>, created_ms: i64) -> Thread {
        Thread { id: id.into(), cwd: cwd.into(), name: name.map(Into::into), preview: None, path: PathBuf::from(format!("/r/{id}.jsonl")), created_ms }
    }

    fn pane(key: &str, cwd: &str, title: Option<&str>, started_ms: i64) -> Pane {
        Pane { key: key.into(), cwd: cwd.into(), title: title.map(Into::into), started_ms, resume: None, resumed: false, screen: String::new() }
    }

    fn linked(panes: &[Pane], threads: &[Thread]) -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = link(panes, threads).into_iter().map(|(k, t)| (k, t.id)).collect();
        v.sort();
        v
    }

    #[test]
    fn the_resumed_thread_wins() {
        let mut p = pane("a", "/p", Some("Other"), 1_000);
        p.resume = Some("t2".into());
        p.resumed = true;
        let threads = [thread("t1", "/p", Some("Other"), 2_000), thread("t2", "/p", None, 10)];
        assert_eq!(linked(&[p], &threads), vec![("a".into(), "t2".into())]);
    }

    #[test]
    fn folder_and_name_tell_panes_apart() {
        let panes = [pane("a", "/p", Some("Fix the build"), 0), pane("b", "/p", Some("Write docs"), 0)];
        let threads = [thread("t1", "/p", Some("Write docs"), 5), thread("t2", "/p", Some("Fix the build"), 9)];
        assert_eq!(linked(&panes, &threads), vec![("a".into(), "t2".into()), ("b".into(), "t1".into())]);
    }

    #[test]
    fn the_title_carries_the_folder() {
        let panes = [pane("a", "/p", Some("Reply with alpha | p"), 0), pane("b", "/p", Some("Reply with beta | p"), 0)];
        let threads = [thread("t1", "/p", Some("Reply with beta"), 5), thread("t2", "/p", Some("Reply with alpha"), 9)];
        assert_eq!(linked(&panes, &threads), vec![("a".into(), "t2".into()), ("b".into(), "t1".into())]);
    }

    #[test]
    fn the_first_message_on_screen_beats_the_order() {
        // The threads were made in the other order than the panes started (seen live).
        let mut a = pane("a", "/p", None, 17_000);
        let mut b = pane("b", "/p", None, 21_000);
        a.screen = "› Reply with the single word alpha\n\n• alpha".into();
        b.screen = "› Reply with the single   word beta".into();
        let mut ta = thread("ta", "/p", None, 35_000);
        let mut tb = thread("tb", "/p", None, 34_000);
        ta.preview = Some("Reply with the single word alpha".into());
        tb.preview = Some("Reply with the single word beta".into());
        assert_eq!(linked(&[a, b], &[ta, tb]), vec![("a".into(), "ta".into()), ("b".into(), "tb".into())]);
    }

    #[test]
    fn a_message_on_two_screens_tells_nothing() {
        let mut a = pane("a", "/p", None, 0);
        let mut b = pane("b", "/p", None, 0);
        a.screen = "› run the tests".into();
        b.screen = "› run the tests".into();
        let mut t1 = thread("t1", "/p", None, 1);
        t1.preview = Some("run the tests".into());
        assert!(link(&[a, b], &[t1, thread("t2", "/p", None, 2)]).is_empty());
    }

    #[test]
    fn a_shortened_title_still_names_its_thread() {
        let panes = [pane("a", "/p", Some("Investigate the flaky…"), 0), pane("b", "/p", Some("x"), 0)];
        let threads = [thread("t1", "/p", Some("Investigate the flaky upload test"), 5), thread("t2", "/p", Some("y"), 5)];
        assert_eq!(link(&panes, &threads).get("a").map(|t| t.id.as_str()), Some("t1"));
    }

    #[test]
    fn the_same_name_twice_settles_nothing_by_name() {
        let panes = [pane("a", "/p", Some("Same"), 0), pane("b", "/p", Some("Same"), 0)];
        let threads = [thread("t1", "/p", Some("Same"), 5), thread("t2", "/p", Some("Same"), 9)];
        assert!(link(&panes, &threads).is_empty());
    }

    #[test]
    fn each_new_codex_takes_the_thread_it_created() {
        // Nine panes in one folder at the friend's, each thread made a second or two after its
        // codex started: the start times sort them out.
        let panes = [pane("a", "/p", None, 1_000_000), pane("b", "/p", None, 2_000_000), pane("c", "/q", None, 1_500_000)];
        let threads = [
            thread("old", "/p", None, 500_000),
            thread("ta", "/p", None, 1_002_000),
            thread("tb", "/p", None, 2_001_000),
            thread("tc", "/q", None, 1_501_000),
        ];
        assert_eq!(linked(&panes, &threads), vec![("a".into(), "ta".into()), ("b".into(), "tb".into()), ("c".into(), "tc".into())]);
    }

    #[test]
    fn threads_made_while_both_panes_waited_are_not_guessed() {
        // Seen live: two codex started 4 s apart waited at the folder's trust question, and the
        // second one's thread was made first. Nothing tells them apart until a first message.
        let panes = [pane("s2", "/a", None, 21_000), pane("s1", "/a", None, 17_000), pane("s3", "/b", None, 25_000)];
        let threads = [thread("t2", "/a", None, 34_871), thread("t1", "/a", None, 35_037), thread("t3", "/b", None, 36_045)];
        assert_eq!(linked(&panes, &threads), vec![("s3".into(), "t3".into())]);
    }

    #[test]
    fn a_resumed_pane_waits_for_its_name() {
        // `codex resume` from the picker: an old thread, settled by the name on its title, never
        // by being the one left; and it does not take a new pane's thread.
        let mut old = pane("old", "/p", None, 1_000_000);
        old.resumed = true;
        let threads = [thread("t-old", "/p", Some("Earlier work"), 10), thread("t-new", "/p", None, 2_001_000)];
        assert_eq!(linked(&[old.clone(), pane("new", "/p", None, 2_000_000)], &threads), vec![("new".into(), "t-new".into())]);
        old.title = Some("Earlier work | p".into());
        assert_eq!(linked(&[old], &threads), vec![("old".into(), "t-old".into())]);
    }

    #[test]
    fn a_thread_left_over_is_nobody_s() {
        // A closed pane's thread the server keeps, an old one after /resume, `codex exec`'s:
        // a new pane that has said nothing yet takes none of them.
        let panes = [pane("a", "/p", None, 9_000_000)];
        assert!(link(&panes, &[thread("t", "/p", None, 10)]).is_empty());
        assert!(link(&panes, &[thread("t", "/p", None, 9_000_000 + CREATED_WITHIN_MS + 1)]).is_empty(), "made long after it started");
    }

    #[test]
    fn another_folder_is_never_taken() {
        assert!(link(&[pane("a", "/p", Some("N"), 1)], &[thread("t", "/q", Some("N"), 5)]).is_empty());
    }

    #[test]
    fn a_resumed_thread_the_server_does_not_list_is_found_by_its_id() {
        let id = "01a298e6-d963-7e33-9474-ebf1cc7347a9";
        let args = ["/home/me/.local/bin/codex", "resume", "-c", "check_for_update_on_startup=false", id];
        assert_eq!(unlisted_resume(&args, &[thread("other", "/p", None, 1)]), Some(id.into()));
        assert_eq!(unlisted_resume(&args, &[thread(id, "/p", None, 1)]), None, "the server's own link wins");
        assert_eq!(unlisted_resume(&["codex", "--yolo"], &[]), None, "a new codex resumes nothing");
    }

    #[test]
    fn a_pane_that_moved_on_is_found_by_the_name_on_its_title() {
        let (old, new) = ("01a298e6-d963-7e33-9474-ebf1cc7347a9", "01a2a289-b0d5-77d0-9caa-bc8c31c964e3");
        let line = |id: &str, name: &str| format!("{}\n", json!({"id": id, "thread_name": name, "updated_at": "2026-12-23T10:55:03Z"}));
        let index = line(old, "Port the map") + &line(new, "Draft") + "cut sho\n" + &line(new, "Go on with the game");
        let names = names(&index);
        let title = "Go on with the game | p";
        assert_eq!(moved_to(title, Some(old), &names, &[]), vec![new], "the last name counts");
        assert!(moved_to("Port the map | p", Some(old), &names, &[]).is_empty(), "still the one it resumed");
        assert!(moved_to("Something else | p", Some(old), &names, &[]).is_empty());
        assert!(moved_to(title, Some(old), &names, &[thread(new, "/p", None, 1)]).is_empty(), "the server's own");
        let again = super::names(&(index + &line("01a2a3ff-0000-7000-8000-000000000000", "Go on with the game")));
        assert_eq!(moved_to(title, Some(old), &again, &[]).len(), 2, "their folders tell them apart");
        assert!(moved_to(title, Some(old), &again, &[thread(new, "/p", None, 1)]).is_empty(), "an older one never stands in for the server's");
        assert!(moved_to(title, Some(new), &again, &[]).is_empty(), "the resumed one, though a newer has its name");
    }

    #[test]
    fn command_lines() {
        let id = "01a2518b-bb63-7861-8370-b74fbe68db0a";
        assert_eq!(resumes(&["codex", "resume", id]), (true, Some(id.into())));
        assert_eq!(resumes(&["/opt/bin/codex", "resume", "--yolo", id]), (true, Some(id.into())));
        assert_eq!(resumes(&["codex", "-m", "gpt-6", "resume", id]), (true, Some(id.into())));
        assert_eq!(resumes(&["node", "/lib/codex/bin/codex.js", "--yolo", "resume", "--last"]), (true, None));
        assert_eq!(resumes(&["codex", id]), (false, None));
        assert!(resumes(&["codex", "resume", "the", "refactor"]).0, "the subcommand");
        assert_eq!(resumes(&["codex", "please", "resume", "the", "refactor"]), (false, None), "a word of the prompt");
        let bauman = ["/home/me/.local/bin/codex", "resume", "-c", "check_for_update_on_startup=false", id];
        assert_eq!(resumes(&bauman), (true, Some(id.into())), "a config flag after resume");
    }

    #[test]
    fn elapsed_times() {
        assert_eq!(elapsed_secs("05:07"), Some(307));
        assert_eq!(elapsed_secs("01:00:00"), Some(3600));
        assert_eq!(elapsed_secs("2-03:04:05"), Some(2 * 86400 + 3 * 3600 + 4 * 60 + 5));
        assert_eq!(elapsed_secs("x"), None);
    }

    #[test]
    fn threads_as_read() {
        let v = json!({"id": "t", "cwd": "/p", "name": " Fix it ", "path": "/r/t.jsonl", "createdAt": 1_796_664_441, "source": "vscode"});
        let t = thread_of(&v).unwrap();
        assert_eq!((t.name.as_deref(), t.created_ms), (Some("Fix it"), 1_796_664_441_000));
        assert!(thread_of(&json!({"id": "s", "cwd": "/p", "path": "/r/s.jsonl", "parentThreadId": "t"})).is_none(), "sub-agent");
        assert!(thread_of(&json!({"id": "s", "path": "/r/s.jsonl", "source": {"subAgent": {"thread_spawn": {}}}})).is_none(), "sub-agent");
        assert!(thread_of(&json!({"id": "e", "cwd": "/p", "path": null})).is_none(), "no rollout");
        assert!(thread_of(&json!({"id": "e", "cwd": "/p", "path": "/r/e.jsonl", "ephemeral": true})).is_none(), "naming a thread");
        let v7 = json!({"id": "01a251cc-ef77-7000-8000-000000000000", "cwd": "/p", "path": "/r/x.jsonl", "createdAt": 1_796_668_726});
        assert_eq!(thread_of(&v7).unwrap().created_ms, 0x01a2_51cc_ef77, "to the millisecond");
    }

    /// A stand-in for Codex's shared server on a unix socket, answering as the real one did.
    #[tokio::test]
    async fn reads_the_loaded_threads_from_the_socket() {
        let path = std::env::temp_dir().join(format!("mau-cd-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            while let Some(Ok(Message::Text(text))) = ws.next().await {
                let req: Value = serde_json::from_str(&text).unwrap();
                let Some(id) = req.get("id").cloned() else { continue };
                // Notifications in between are passed over.
                ws.send(Message::text(json!({"jsonrpc": "2.0", "method": "remoteControl/status/changed", "params": {}}).to_string())).await.unwrap();
                let result = match req["method"].as_str().unwrap() {
                    "initialize" => json!({"userAgent": "codex"}),
                    "thread/loaded/list" => json!({"data": ["t1", "sub", "gone"], "nextCursor": null}),
                    "thread/read" => match req["params"]["threadId"].as_str().unwrap() {
                        "t1" => json!({"thread": {"id": "t1", "cwd": "/p", "name": "Reply ok", "path": "/r/t1.jsonl", "createdAt": 5}}),
                        "sub" => json!({"thread": {"id": "sub", "cwd": "/p", "path": "/r/sub.jsonl", "parentThreadId": "t1"}}),
                        _ => {
                            ws.send(Message::text(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -1, "message": "thread not found"}}).to_string())).await.unwrap();
                            continue;
                        }
                    },
                    _ => json!({}),
                };
                ws.send(Message::text(json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string())).await.unwrap();
            }
        });
        let threads = loaded_threads_at(&path).await.unwrap();
        assert_eq!(threads, vec![thread("t1", "/p", Some("Reply ok"), 5000)]);
        let _ = std::fs::remove_file(&path);
    }
}
