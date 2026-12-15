//! A transcript read as it grows, once per file for everyone who needs it: the session list
//! (its times, the question it waits on), every phone watching the chat, the pushes.

use std::{
    collections::{HashMap, HashSet},
    io::{BufRead, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use mau_core::proto::{ChatItem, QuestionForm, Role, ToolState};
use serde_json::Value;

use super::{Kind, TailMeta};

/// Long tool input and output stay on the Mac until asked for (`Tail::full`): most of it is
/// never opened, and it is most of the bytes.
const CLIP: usize = 600;
/// Read at most this much at a time: a huge transcript is never in memory whole.
const CHUNK: u64 = 4 << 20;
/// A transcript nobody has looked at for this long is dropped from memory.
const IDLE: Duration = Duration::from_secs(300);

/// Where an item came from, to read it again unclipped: its line, which item of that line
/// it is, and the line with its tool result.
#[derive(Clone, Copy, Debug, Default)]
struct Origin {
    line: u64,
    nth: u32,
    result: Option<u64>,
}

/// One transcript, read up to `offset`.
pub struct Tail {
    pub path: PathBuf,
    kind: Kind,
    /// A subagent's transcript: Claude marks all of it as a side chain.
    sub: bool,
    offset: u64,
    /// A failed read must not look like the first, empty snapshot of a chat.
    pub readable: bool,
    /// The start of a line not finished yet.
    partial: Vec<u8>,
    /// Every item so far, clipped; `items[i].idx == i`.
    items: Vec<ChatItem>,
    origins: Vec<Origin>,
    /// When each item last changed, counted by `stamp` (see `since`).
    stamps: Vec<u64>,
    stamp: u64,
    /// Tool calls waiting for their result: call id → item.
    pending: HashMap<String, usize>,
    /// Model, context use, limits, plan, the open question, as of the last line read.
    pub meta: TailMeta,
    /// Counts rewrites (the file got shorter): items are numbered from 0 again after each.
    pub generation: u32,
    /// (last message of either side, last agent message), unix ms; 0 when none.
    pub times: (i64, i64),
    /// The file's modification time, unix ms.
    pub modified_ms: i64,
    /// When you last stopped the agent (Escape), unix ms; 0 when never.
    pub interrupted_ms: i64,
}

impl Tail {
    pub fn new(path: PathBuf, kind: Kind, sub: bool) -> Self {
        Tail {
            path,
            kind,
            sub,
            offset: 0,
            readable: false,
            partial: Vec::new(),
            items: Vec::new(),
            origins: Vec::new(),
            stamps: Vec::new(),
            stamp: 0,
            pending: HashMap::new(),
            meta: TailMeta::default(),
            generation: 0,
            times: (0, 0),
            modified_ms: 0,
            interrupted_ms: 0,
        }
    }

    /// Reads what was added to the file since the last call.
    pub fn advance(&mut self) {
        self.readable = false;
        let Ok(mut f) = std::fs::File::open(&self.path) else { return };
        let Ok(meta) = f.metadata() else { return };
        let len = meta.len();
        if len < self.offset {
            // Rewritten: start over, as a new transcript.
            let generation = self.generation + 1;
            *self = Tail { generation, ..Tail::new(self.path.clone(), self.kind, self.sub) };
        }
        self.modified_ms = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64);
        if len == self.offset {
            self.readable = true;
            return;
        }
        if f.seek(SeekFrom::Start(self.offset)).is_err() {
            return;
        }
        loop {
            let mut buf = std::mem::take(&mut self.partial);
            let start = self.offset - buf.len() as u64;
            match (&mut f).take(CHUNK).read_to_end(&mut buf) {
                Ok(n) if n > 0 => self.offset += n as u64,
                Ok(_) => {
                    self.partial = buf;
                    self.readable = self.offset >= len;
                    break;
                }
                Err(_) => {
                    // Retry at the same offset, including any previous partial line.
                    buf.truncate((self.offset - start) as usize);
                    self.partial = buf;
                    return;
                }
            }
            let Some(end) = buf.iter().rposition(|&b| b == b'\n') else {
                self.partial = buf;
                continue;
            };
            let mut at = start;
            for line in buf[..end].split(|&b| b == b'\n') {
                self.line(at, line);
                at += line.len() as u64 + 1;
            }
            self.partial = buf[end + 1..].to_vec();
        }
        // Calls whose result never came (long ago): no longer shown as running.
        if self.pending.len() > 200 {
            let oldest = self.items.len().saturating_sub(300);
            let stale: Vec<String> = self.pending.iter().filter(|(_, i)| **i < oldest).map(|(k, _)| k.clone()).collect();
            for k in stale {
                let i = self.pending.remove(&k).unwrap();
                self.finish(i, ToolState::Done);
            }
        }
    }

    fn line(&mut self, at: u64, bytes: &[u8]) {
        let Ok(v) = serde_json::from_slice::<Value>(bytes) else { return };
        self.meta.read(self.kind, &v);
        let mut nth = 0;
        for p in self.kind.items(&v, self.sub) {
            if let Some((failed, output)) = p.result {
                let Some(i) = p.key.and_then(|k| self.pending.remove(&k)) else { continue };
                if let Some(t) = self.items[i].tool.as_mut()
                    && let Some(o) = result_output(&t.name, failed, output)
                {
                    t.output = o;
                }
                self.origins[i].result = Some(at);
                self.finish(i, if failed { ToolState::Failed } else { ToolState::Done });
                continue;
            }
            match p.role {
                Role::User => self.times.0 = self.times.0.max(p.at),
                Role::Assistant => self.times = (self.times.0.max(p.at), self.times.1.max(p.at)),
                _ => {}
            }
            let interrupted = p.role == Role::Note && p.text == "Interrupted";
            if interrupted {
                self.interrupted_ms = self.interrupted_ms.max(p.at);
            }
            let i = self.items.len();
            let running = p.tool.as_ref().is_some_and(|t| t.state == ToolState::Running);
            if let Some(key) = p.key.filter(|_| running) {
                self.pending.insert(key, i);
            }
            let mut item = ChatItem { idx: i as u64, role: p.role, text: p.text, detail: p.detail, at_ms: p.at, tool: p.tool, clipped: false };
            clip(&mut item);
            self.items.push(item);
            self.origins.push(Origin { line: at, nth, result: None });
            self.stamps.push(0);
            self.touch(i);
            nth += 1;
            // Calls cut off by an interrupt never get a result.
            if interrupted {
                for (_, i) in std::mem::take(&mut self.pending) {
                    self.finish(i, ToolState::Failed);
                }
            }
        }
    }

    /// A tool call's final state.
    fn finish(&mut self, i: usize, state: ToolState) {
        let item = &mut self.items[i];
        if let Some(t) = item.tool.as_mut() {
            t.state = state;
        }
        clip(item);
        self.touch(i);
    }

    fn touch(&mut self, i: usize) {
        self.stamp += 1;
        self.stamps[i] = self.stamp;
    }

    /// The last change so far (see `since`).
    pub fn stamp(&self) -> u64 {
        self.stamp
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Items from index `from` on that changed after `stamp`: new ones and calls that got
    /// their result.
    pub fn since(&self, from: u64, stamp: u64) -> Vec<ChatItem> {
        let from = (from as usize).min(self.items.len());
        self.items[from..].iter().zip(&self.stamps[from..]).filter(|(_, s)| **s > stamp).map(|(i, _)| i.clone()).collect()
    }

    /// An item as the transcript has it, unclipped: read again from the file.
    pub fn full(&self, idx: u64) -> Option<ChatItem> {
        let mut item = self.items.get(idx as usize)?.clone();
        if !item.clipped {
            return Some(item);
        }
        let o = self.origins[idx as usize];
        let call = self.parse_at(o.line)?.into_iter().filter(|p| p.result.is_none()).nth(o.nth as usize)?;
        item.detail = call.detail;
        if let Some(t) = item.tool.as_mut() {
            t.output = call.tool.and_then(|t| t.output);
            let result = o.result.and_then(|at| self.parse_at(at)).and_then(|ps| ps.into_iter().find(|r| r.key.is_some() && r.key == call.key));
            if let Some((failed, out)) = result.and_then(|r| r.result)
                && let Some(o) = result_output(&t.name, failed, out)
            {
                t.output = o;
            }
        }
        item.clipped = false;
        Some(item)
    }

    /// The items of the line at byte `at`.
    fn parse_at(&self, at: u64) -> Option<Vec<super::P>> {
        let mut f = std::io::BufReader::new(std::fs::File::open(&self.path).ok()?);
        f.seek(SeekFrom::Start(at)).ok()?;
        let mut line = Vec::new();
        f.read_until(b'\n', &mut line).ok()?;
        let v: Value = serde_json::from_slice(&line).ok()?;
        Some(self.kind.items(&v, self.sub))
    }

    /// The agent's last message.
    pub fn last_reply(&self) -> Option<&str> {
        self.items.iter().rev().find(|i| i.role == Role::Assistant).map(|i| i.text.as_str())
    }

    /// Claude's question form still waiting for its answer.
    pub fn ask(&self) -> Option<&QuestionForm> {
        self.meta.ask.as_ref().map(|(_, f)| f)
    }
}

/// What a call's result leaves as its output: an edit's is just "file updated", kept only
/// when it failed. None: the output stays as it was.
fn result_output(tool: &str, failed: bool, output: String) -> Option<Option<String>> {
    (failed || !matches!(tool, "Edit" | "MultiEdit" | "Write")).then(|| Some(output).filter(|o| !o.is_empty()))
}

/// Cuts long detail and output to `CLIP` characters (`Tail::full` has them whole).
fn clip(item: &mut ChatItem) {
    fn cut(s: &mut String) -> bool {
        match s.char_indices().nth(CLIP) {
            Some((i, _)) => {
                s.truncate(i);
                true
            }
            None => false,
        }
    }
    let mut clipped = item.detail.as_mut().is_some_and(cut);
    if let Some(o) = item.tool.as_mut().and_then(|t| t.output.as_mut()) {
        clipped |= cut(o);
    }
    item.clipped |= clipped;
}

type Shared = Arc<Mutex<Tail>>;

/// The transcripts in use, one `Tail` per file.
#[derive(Default)]
pub struct Transcripts {
    open: Mutex<HashMap<PathBuf, (Shared, Instant)>>,
}

impl Transcripts {
    fn entry(&self, path: &Path, kind: Kind, sub: bool) -> Shared {
        let mut open = self.open.lock().unwrap();
        let e = open.entry(path.to_path_buf()).or_insert_with(|| (Arc::new(Mutex::new(Tail::new(path.to_path_buf(), kind, sub))), Instant::now()));
        e.1 = Instant::now();
        e.0.clone()
    }

    /// Brings the transcript up to date and looks at it with `f`, off the async runtime.
    pub fn spawn_read<R: Send + 'static>(&self, path: &Path, kind: Kind, sub: bool, f: impl FnOnce(&Tail) -> R + Send + 'static) -> tokio::task::JoinHandle<R> {
        let t = self.entry(path, kind, sub);
        tokio::task::spawn_blocking(move || {
            let mut t = t.lock().unwrap_or_else(|e| e.into_inner());
            t.advance();
            f(&t)
        })
    }

    pub async fn read<R: Send + 'static>(&self, path: &Path, kind: Kind, sub: bool, f: impl FnOnce(&Tail) -> R + Send + 'static) -> R {
        match self.spawn_read(path, kind, sub, f).await {
            Ok(r) => r,
            Err(e) => std::panic::resume_unwind(e.into_panic()),
        }
    }

    /// Drops the transcripts that are not in `keep` and nobody read for a while.
    pub fn evict(&self, keep: &HashSet<&Path>) {
        self.open.lock().unwrap().retain(|p, (_, used)| keep.contains(p.as_path()) || used.elapsed() < IDLE);
    }
}

/// What the end of a transcript says (its last half megabyte), for a file no session shows.
pub fn tail_meta(path: &Path, kind: Kind) -> Option<TailMeta> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(512 * 1024))).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    let mut m = TailMeta::default();
    for line in buf.split(|&b| b == b'\n') {
        if let Ok(v) = serde_json::from_slice::<Value>(line) {
            m.read(kind, &v);
        }
    }
    Some(m)
}

/// Whether a subagent still works: what its transcript says (Codex), or its meta file
/// (Claude); otherwise whether it wrote anything in the last minute. Reads files.
pub fn subagent_working(t: &Tail) -> bool {
    if let Some(w) = t.meta.working {
        return w;
    }
    let side = t.path.with_extension("meta.json");
    if let Some(done) = std::fs::read(&side).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|v| v.get("finished").and_then(Value::as_bool)) {
        return !done;
    }
    std::fs::metadata(&t.path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d.as_secs() < 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    /// Everything new since `stamp`, and the stamp to ask from next.
    fn poll(t: &mut Tail, stamp: &mut u64) -> Vec<ChatItem> {
        t.advance();
        let items = t.since(0, *stamp);
        *stamp = t.stamp();
        items
    }

    #[test]
    fn claude_tail_incremental() {
        let dir = std::env::temp_dir().join(format!("mau-tr-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("s.jsonl");
        let mut f = std::fs::File::create(&p).unwrap();
        writeln!(f, r#"{{"type":"user","message":{{"role":"user","content":"hello"}},"timestamp":"2026-11-05T09:15:09.028Z"}}"#).unwrap();
        writeln!(f, r#"{{"type":"assistant","message":{{"content":[{{"type":"thinking","thinking":""}},{{"type":"text","text":"Hi!"}},{{"type":"tool_use","name":"Bash","input":{{"command":"ls -la\nmore"}}}}]}}}}"#).unwrap();
        write!(f, r#"{{"type":"user","message":{{"content":"<command-name>/clear</command-name><command-args></command-args>"}}"#).unwrap();
        f.flush().unwrap();
        let mut t = Tail::new(p.clone(), Kind::Claude, false);
        let mut stamp = 0;
        let items = poll(&mut t, &mut stamp);
        assert_eq!(items.iter().map(|i| (i.idx, i.role, i.text.as_str())).collect::<Vec<_>>(), vec![
            (0, Role::User, "hello"),
            (1, Role::Assistant, "Hi!"),
            (2, Role::Tool, "$ ls -la")
        ]);
        writeln!(f, "}}").unwrap();
        let items = poll(&mut t, &mut stamp);
        assert_eq!(items.len(), 1);
        assert_eq!((items[0].idx, items[0].text.as_str()), (3, "/clear"));
        assert!(poll(&mut t, &mut stamp).is_empty());
        assert_eq!(t.last_reply(), Some("Hi!"));
        assert_eq!(t.times, (1793870109028, 0));
        // Cut short and written anew: a new transcript, numbered from 0.
        std::fs::write(&p, "{\"type\":\"user\",\"message\":{\"content\":\"again\"}}\n").unwrap();
        t.advance();
        assert_eq!(t.generation, 1);
        assert_eq!(t.since(0, 0).iter().map(|i| (i.idx, i.text.as_str())).collect::<Vec<_>>(), [(0, "again")]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn real_transcripts_parse_if_present() {
        // Smoke test over the user's own newest files, when they exist.
        if let Ok(rd) = std::fs::read_dir(super::super::claude_projects())
            && let Some(file) = rd.flatten().filter_map(|d| std::fs::read_dir(d.path()).ok()).flatten().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "jsonl"))
        {
            Tail::new(file, Kind::Claude, false).advance();
        }
    }

    #[test]
    fn tool_results_update_in_place() {
        let dir = std::env::temp_dir().join(format!("mau-tail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.jsonl");
        let long = "x".repeat(2000);
        let call = json!({"type":"assistant","message":{"content":[
            {"type":"text","text":"Running it"},
            {"type":"tool_use","id":"t1","name":"Bash","input":{"command":format!("ls -la {long}")}}]}});
        std::fs::write(&path, format!("{call}\n")).unwrap();
        let mut tail = Tail::new(path.clone(), Kind::Claude, false);
        let mut stamp = 0;
        let first = poll(&mut tail, &mut stamp);
        assert_eq!(first.len(), 2);
        assert_eq!(first[1].tool.as_ref().unwrap().state, ToolState::Running);
        assert_eq!(first[1].detail.as_ref().unwrap().chars().count(), CLIP);
        assert!(first[1].clipped);
        let result = json!({"type":"user","message":{"content":[
            {"type":"tool_result","tool_use_id":"t1","content":format!("a\nb{long}"),"is_error":true}]}});
        let mut f = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(f, "{result}").unwrap();
        let second = poll(&mut tail, &mut stamp);
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].idx, 1);
        let t = second[0].tool.as_ref().unwrap();
        assert_eq!(t.state, ToolState::Failed);
        assert!(t.output.as_deref().unwrap().starts_with("a\nb"));
        // Asked for in full: read again from the file, unclipped.
        let full = tail.full(1).unwrap();
        assert!(!full.clipped);
        assert_eq!(full.detail.as_deref(), Some(format!("ls -la {long}").as_str()));
        assert_eq!(full.tool.as_ref().unwrap().output.as_deref(), Some(format!("a\nb{long}").as_str()));
        assert_eq!(full.tool.as_ref().unwrap().state, ToolState::Failed);

        // Read from the start: the call arrives already finished, once.
        let mut all = Tail::new(path, Kind::Claude, false);
        all.advance();
        let all = all.since(0, 0);
        assert_eq!(all.len(), 2);
        assert_eq!(all[1].tool.as_ref().unwrap().state, ToolState::Failed);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// MAU_REAL_MAIN=<transcript>: what runs in the background now.
    #[test]
    #[ignore]
    fn real_background() {
        let main = PathBuf::from(std::env::var("MAU_REAL_MAIN").unwrap());
        let mut t = Tail::new(main, Kind::Claude, false);
        t.advance();
        for (id, b) in &t.meta.background {
            eprintln!("bg {id} {} {} since {}", b.kind, b.text, b.since_ms);
        }
    }

    /// MAU_REAL_MAIN=<transcript> MAU_REAL_KIND=claude|codex: every subagent step opens its chat.
    #[test]
    #[ignore]
    fn real_subagents() {
        let main = PathBuf::from(std::env::var("MAU_REAL_MAIN").unwrap());
        let kind = if std::env::var("MAU_REAL_KIND").as_deref() == Ok("codex") { Kind::Codex } else { Kind::Claude };
        let mut t = Tail::new(main.clone(), kind, false);
        t.advance();
        let agents: Vec<_> = t.since(0, 0).iter().filter_map(|i| Some((i.text.clone(), i.tool.as_ref()?.agent.clone()?))).collect();
        assert!(!agents.is_empty(), "no subagent steps");
        for (text, agent) in agents {
            let sub = super::super::find_subagent(&main, kind, &agent).map(|p| {
                let mut t = Tail::new(p, kind, true);
                t.advance();
                t.since(0, 0)
            });
            let sub = sub.unwrap_or_default();
            let last = sub.iter().rev().find(|i| i.role == Role::Assistant).map(|i| i.text.chars().take(60).collect::<String>());
            eprintln!("{text} → {} items, last: {last:?}", sub.len());
        }
    }

    #[test]
    fn codex_subagent() {
        let dir = std::env::temp_dir().join(format!("mau-codex-sub-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // The parent: a SubAgentActivity names the child's thread.
        let parent = dir.join("parent.jsonl");
        let started = json!({"timestamp":"2026-11-03T09:16:00.161Z","type":"event_msg","payload":{"type":"item_completed","item":{"type":"SubAgentActivity","id":"call_1","kind":"started","agent_thread_id":"01a1-child","agent_path":"/root/projects"}}});
        let again = json!({"timestamp":"2026-11-03T09:18:00.161Z","type":"event_msg","payload":{"type":"item_completed","item":{"type":"SubAgentActivity","id":"call_2","kind":"interacted","agent_thread_id":"01a1-child","agent_path":"/root/projects"}}});
        std::fs::write(&parent, format!("{started}\n{again}\n")).unwrap();
        let mut t = Tail::new(parent, Kind::Codex, false);
        t.advance();
        let items = t.since(0, 0);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].text, "Agent: projects");
        assert_eq!(items[0].tool.as_ref().unwrap().agent.as_deref(), Some("01a1-child"));
        // The child: the parent's history it was forked with is not its chat; its turn state is.
        let child = dir.join("child.jsonl");
        let lines = [
            json!({"timestamp":"2026-11-03T09:15:00.000Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"parent prompt"}]}}),
            json!({"timestamp":"2026-11-03T09:16:01.000Z","type":"event_msg","payload":{"type":"task_started"}}),
            json!({"timestamp":"2026-11-03T09:16:02.000Z","type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage","content":[{"type":"output_text","text":"child reply"}]}}}),
        ];
        std::fs::write(&child, lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
        let mut t = Tail::new(child.clone(), Kind::Codex, true);
        t.advance();
        assert_eq!(t.since(0, 0).iter().map(|i| i.text.as_str()).collect::<Vec<_>>(), ["child reply"]);
        assert!(subagent_working(&t));
        std::fs::write(&child, format!("{}\n", json!({"type":"event_msg","payload":{"type":"task_complete"}}))).unwrap();
        let mut t = Tail::new(child.clone(), Kind::Codex, true);
        t.advance();
        assert!(!subagent_working(&t));
        std::fs::remove_dir_all(dir).ok();
    }
}
