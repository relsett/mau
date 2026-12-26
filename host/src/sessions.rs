//! The list of agent sessions across tmux, Herdr TUI and Herdr's desktop app, refreshed every second, with statuses
//! and transcript paths. Status changes feed push notifications.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Result, anyhow};
use mau_core::proto::{SessionInfo, Status};
use serde_json::Value;
use tokio::{process::Command, sync::watch};

use crate::{
    herdr::Herdr,
    herdr_core::HerdrCore,
    screen,
    tmux::Tmux,
    transcript::{self, Kind, Transcripts},
};

/// Scans (about a second each) that a Herdr not answering keeps its sessions listed.
const HERDR_GRACE_SCANS: u32 = 10;

pub const KNOWN_AGENTS: &[&str] = &["claude", "codex", "codex-app", "opencode", "gemini", "agy", "omp", "pi", "amp", "cursor-agent", "aider", "goose", "droid"];

/// Where a session's pane lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Tmux,
    /// Herdr TUI.
    Herdr,
    /// Herdr's desktop app (its terminals run in herdr-core).
    HerdrGui,
    CodexApp,
    External,
}

impl Backend {
    /// Its name on the wire (`SessionInfo::backend`).
    pub fn name(self) -> &'static str {
        match self {
            Backend::Tmux => "tmux",
            Backend::Herdr => "herdr",
            Backend::HerdrGui => "herdr-gui",
            Backend::CodexApp => "codex-app",
            Backend::External => "external",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub info: SessionInfo,
    pub backend: Backend,
    /// Pane id inside the backend.
    pub pane: String,
    /// Herdr's tab of the pane ("" in tmux): its label is the session's name there.
    pub tab: String,
    /// The title the agent gave its terminal: `info.title` may be the name you gave the tab.
    pub agent_title: Option<String>,
    pub transcript: Option<(PathBuf, Kind)>,
    /// Question shown with the choices, for pushes.
    pub question: Option<String>,
    /// The choices while blocked, for pushes.
    pub choices: Vec<mau_core::proto::Choice>,
    /// Server-driven form or a pending agy request confirmed on its screen.
    pub form: Option<mau_core::proto::QuestionForm>,
    /// A server-driven activity line; terminal sessions read theirs from the screen.
    pub activity: Option<String>,
    /// In front of you at the Mac now: its pane shows and you used the Mac lately.
    pub in_front: bool,
    /// Since when the backend has said "working" (0: it does not).
    pub working_since: i64,
    /// Its status is read off the screen (tmux, or a Herdr GUI program that reports none), so
    /// the agent's hooks have the last word on it.
    pub reads_screen: bool,
    /// The process the pane runs, where the backend says it and `instance` does not (Herdr GUI).
    pub root_pid: Option<u32>,
}

#[derive(Clone)]
pub struct Backends {
    pub tmux: Tmux,
    pub herdr: Option<Herdr>,
    pub herdr_gui: Option<HerdrCore>,
    pub(crate) codex_app: Option<Arc<crate::codex_app::CodexApp>>,
    pub(crate) external: Option<Arc<crate::external::External>>,
}

/// What can be done to a session's pane, whichever backend has it.
impl Backends {
    fn herdr(&self) -> Result<&Herdr> {
        self.herdr.as_ref().ok_or_else(|| anyhow!("no herdr"))
    }

    fn herdr_gui(&self) -> Result<&HerdrCore> {
        self.herdr_gui.as_ref().ok_or_else(|| anyhow!("no herdr-core"))
    }

    fn codex_app(&self) -> Result<&Arc<crate::codex_app::CodexApp>> {
        self.codex_app
            .as_ref()
            .ok_or_else(|| anyhow!("Codex app is not connected"))
    }

    fn external(&self) -> Result<&Arc<crate::external::External>> {
        self.external
            .as_ref()
            .ok_or_else(|| anyhow!("external backend is not configured"))
    }

    /// The pane's text with the last `lines` lines above the screen.
    pub async fn screen(&self, s: &Session, lines: u32) -> Result<String> {
        match s.backend {
            Backend::Herdr => self.herdr()?.read(&s.pane, lines, false).await,
            Backend::HerdrGui => self.herdr_gui()?.read(&s.pane, lines).await,
            Backend::Tmux => self.tmux.capture(&s.pane, lines).await,
            Backend::CodexApp | Backend::External => Ok(String::new()),
        }
    }

    /// Pastes text into the pane, whatever it shows.
    pub async fn send_text(&self, s: &Session, text: &str, submit: bool) -> Result<()> {
        match s.backend {
            Backend::Herdr => self.herdr()?.send_text(&s.pane, text, submit).await,
            Backend::HerdrGui => self.herdr_gui()?.send_text(&s.pane, text, submit).await,
            Backend::Tmux => self.tmux.send_text(&s.pane, text, submit).await,
            Backend::CodexApp => self.codex_app()?.send(&s.pane, text).await,
            Backend::External => self.external()?.send(&s.pane, text).await,
        }
    }

    /// Text and Enter into the pane, as typed (no agent-aware prompt).
    pub async fn type_in(&self, s: &Session, text: &str) -> Result<()> {
        match s.backend {
            Backend::Herdr => self.herdr()?.type_in(&s.pane, text).await,
            Backend::HerdrGui => self.herdr_gui()?.type_in(&s.pane, text).await,
            Backend::Tmux => self.tmux.send_text(&s.pane, text, true).await,
            Backend::CodexApp => self.codex_app()?.send(&s.pane, text).await,
            Backend::External => self.external()?.send(&s.pane, text).await,
        }
    }

    /// Ctrl+U `times` over, at once: each deletes back to the start of the row it is on.
    pub async fn kill_rows(&self, s: &Session, times: usize) -> Result<()> {
        match s.backend {
            Backend::Herdr => self.herdr()?.kill_rows(&s.pane, times).await,
            Backend::HerdrGui => self.herdr_gui()?.kill_rows(&s.pane, times).await,
            Backend::Tmux => self.tmux.kill_rows(&s.pane, times).await,
            Backend::CodexApp | Backend::External => Ok(()),
        }
    }

    pub async fn key(&self, s: &Session, key: &str) -> Result<()> {
        match s.backend {
            Backend::Herdr => self.herdr()?.key(&s.pane, key).await,
            Backend::HerdrGui => self.herdr_gui()?.key(&s.pane, key).await,
            Backend::Tmux => self.tmux.key(&s.pane, key).await,
            Backend::CodexApp if key == "Escape" => self.codex_app()?.stop(&s.pane).await,
            Backend::CodexApp => anyhow::bail!("This key is not available in Codex app"),
            Backend::External => anyhow::bail!("Keys are not supported for external chat sessions"),
        }
    }

    pub async fn close(&self, s: &Session) -> Result<()> {
        match s.backend {
            Backend::Herdr => self.herdr()?.close(&s.pane).await,
            Backend::HerdrGui => self.herdr_gui()?.close(&s.pane).await,
            Backend::Tmux => self.tmux.close(&s.pane).await,
            Backend::CodexApp => self.codex_app()?.archive(&s.pane).await,
            Backend::External => anyhow::bail!("External chat sessions are managed by their own daemon"),
        }
    }
}

pub struct Registry {
    pub backends: Backends,
    pub list: watch::Sender<Vec<Session>>,
    /// The sessions' transcripts, each read once for everyone.
    pub transcripts: Arc<Transcripts>,
    /// Names given on the phone, by `name_key`.
    names: std::sync::Mutex<HashMap<String, String>>,
    /// Set once the first scan is in: until then the list is empty because nothing was
    /// looked at, not because nothing runs, and the phone must not take it as "all gone".
    pub scanned: watch::Sender<bool>,
    /// Scans in a row that Herdr did not answer.
    herdr_misses: AtomicU32,
    /// The same for herdr-core.
    herdr_gui_misses: AtomicU32,
    /// Herdr tabs a name failed to move to: not tried again every second.
    rename_failed: std::sync::Mutex<HashSet<String>>,
    /// Up to when each conversation's replies were seen, kept across restarts.
    seen: std::sync::Mutex<SeenMarks>,
}

fn names_file() -> PathBuf {
    crate::paths::config_dir().join("names.json")
}

/// Your names for sessions (often what they are about): kept private like the rest.
fn save_names(names: &HashMap<String, String>) {
    if let Ok(b) = serde_json::to_vec_pretty(names)
        && let Err(e) = crate::write_private(&names_file(), &b)
    {
        eprintln!("names: {e:#}");
    }
}

/// Antigravity names every transcript alike. Keep chats and names apart by the conversation
/// folder, leaving the other agents' existing keys alone.
pub fn transcript_stem(path: &Path) -> String {
    if path.ends_with(AGY_LOG)
        && let Some(id) = path.ancestors().nth(3).and_then(Path::file_name).and_then(|s| s.to_str())
        && crate::agent::is_uuid(id)
    {
        return format!("agy-{id}");
    }
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

/// A name sticks to the conversation (its transcript) when there is one: pane ids get reused.
fn name_key(s: &Session) -> String {
    match &s.transcript {
        Some((p, _)) => transcript_stem(p),
        None => s.info.id.clone(),
    }
}

impl Registry {
    /// Seen marks live in memory only: for `mau list` and the like, which must not write them.
    pub fn new(backends: Backends) -> Arc<Self> {
        Self::with_seen(backends, SeenMarks::load(None))
    }

    /// The host's own registry: what was seen is kept in `config`/seen.json.
    pub fn keeping_seen(backends: Backends, config: &Path) -> Arc<Self> {
        Self::with_seen(backends, SeenMarks::load(Some(config.join(SEEN_FILE))))
    }

    fn with_seen(backends: Backends, seen: SeenMarks) -> Arc<Self> {
        let names = std::fs::read(names_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Arc::new(Registry {
            backends,
            list: watch::channel(vec![]).0,
            transcripts: Default::default(),
            names: std::sync::Mutex::new(names),
            scanned: watch::channel(false).0,
            herdr_misses: AtomicU32::new(0),
            herdr_gui_misses: AtomicU32::new(0),
            rename_failed: Default::default(),
            seen: std::sync::Mutex::new(seen),
        })
    }

    /// A phone saw session `id`'s replies up to `ms`: every phone counts them seen from the
    /// next scan. Not when the id is another session's now (`instance`), and never past the
    /// session's own last reply.
    pub fn seen_on_phone(&self, id: &str, ms: i64, instance: Option<&str>) {
        let Some(s) = self.get(id) else { return };
        if instance.is_some() && s.info.instance.as_deref() != instance {
            return;
        }
        let ms = ms.min(s.info.last_reply_ms);
        if ms > 0 {
            self.seen.lock().unwrap().advance(&name_key(&s), ms, now_ms());
        }
    }

    /// Writes the seen marks now if any moved (the host is stopping).
    pub fn save_seen(&self) {
        self.seen.lock().unwrap().save();
    }

    /// Your own name for a session; empty goes back to the agent's title.
    pub fn rename(&self, s: &Session, title: &str) {
        let title = title.trim();
        let mut names = self.names.lock().unwrap();
        if title.is_empty() {
            names.remove(&name_key(s));
        } else {
            names.insert(name_key(s), title.chars().take(120).collect());
        }
        save_names(&names);
        drop(names);
        // Show it now rather than on the next scan.
        let mut list = self.list.borrow().clone();
        self.apply_names(&mut list);
        self.list.send_replace(list);
    }

    /// A Herdr session's name lives on its tab, so it reads the same at the desk: names
    /// given in Mau before that move there once (and stay here until the tab has them).
    async fn adopt_names(&self, list: &[Session]) {
        let Some(h) = &self.backends.herdr else { return };
        let todo: Vec<(String, String, String)> = {
            let names = self.names.lock().unwrap();
            let failed = self.rename_failed.lock().unwrap();
            list.iter()
                .filter(|s| !s.tab.is_empty() && !failed.contains(&s.tab))
                .filter_map(|s| Some((name_key(s), names.get(&name_key(s))?.clone(), s.tab.clone())))                .collect()
        };
        for (key, name, tab) in todo {
            if h.rename_tab(&tab, &name).await.is_ok() {
                let mut names = self.names.lock().unwrap();
                names.remove(&key);
                save_names(&names);
            } else {
                // The name still shows (from here); the tab gets it on the next run of the host.
                self.rename_failed.lock().unwrap().insert(tab);
            }
        }
    }

    fn apply_names(&self, list: &mut [Session]) {
        let names = self.names.lock().unwrap();
        for s in list {
            if let Some(n) = names.get(&name_key(s)) {
                s.info.title.clone_from(n);
            }
        }
    }

    pub fn get(&self, id: &str) -> Option<Session> {
        self.list.borrow().iter().find(|s| s.info.id == id).cloned()
    }

    /// Refreshes forever; `on_change(old, new)` sees every status transition.
    pub async fn run(self: Arc<Self>, on_change: impl Fn(&Session, Status) + Send + 'static) {
        let mut ids = IdCache::default();
        loop {
            let started = Instant::now();
            let mut new = self.scan(&mut ids).await;
            self.adopt_names(&new).await;
            self.apply_names(&mut new);
            let old = self.list.borrow().clone();
            for s in &new {
                if let Some(prev) = old.iter().find(|o| o.info.id == s.info.id)
                    && (prev.info.status != s.info.status || (s.info.agent == "agy" && s.info.status == Status::Blocked
                        && s.form.is_some() && prev.form != s.form))
                {
                    on_change(s, prev.info.status);
                }
            }
            // Anything that changed, not just what the list shows: `get` hands out the
            // question, the choices and the transcript too.
            if new != old {
                self.list.send_replace(new);
            }
            self.scanned.send_if_modified(|done| !std::mem::replace(done, true));
            self.seen.lock().unwrap().save_due();
            tokio::time::sleep(Duration::from_millis(1000).saturating_sub(started.elapsed())).await;
        }
    }

    pub async fn scan(&self, ids: &mut IdCache) -> Vec<Session> {
        let (panes, procs, active) = tokio::join!(self.backends.tmux.panes(), procs(), user_active());
        if std::env::var_os("MAU_DEBUG").is_some() {
            eprintln!("scan: {} tmux panes, {} procs", panes.len(), procs.len());
        }
        // Each session, with whether you look at it now (its replies so far count as seen).
        let mut found: Vec<(Session, bool)> = Vec::new();
        let pids = self.scan_tmux(panes, &procs, active, ids, &mut found).await;
        if let Some(herdr) = &self.backends.herdr {
            self.scan_herdr(herdr, &procs, active, ids, &mut found).await;
        }
        if let Some(core) = &self.backends.herdr_gui {
            self.scan_herdr_gui(core, &procs, active, ids, &mut found).await;
        }
        if crate::codex_daemon::running() {
            self.link_daemon_threads(&mut found, &procs, ids).await;
        }
        if let Some(app) = &self.backends.codex_app {
            found.extend(
                app.threads()
                    .into_iter()
                    .map(|thread| (codex_app_session(thread), false)),
            );
        }
        if let Some(ext) = &self.backends.external {
            for s in ext.scan().await {
                found.push((s, false));
            }
        }
        let (mut out, looking): (Vec<Session>, Vec<bool>) = found.into_iter().unzip();
        self.add_transcripts(&mut out, &looking).await;
        ids.prune(&out, &pids);
        out
    }

    /// Codex in panes whose `codex` is a client of Codex's shared server: the server holds the
    /// rollout, so the pane gets the thread it is matched to among the server's (see
    /// `codex_daemon::link`). Herdr's word on these panes is not taken: Codex runs their hooks
    /// in the server, with the surroundings of whichever pane started it.
    async fn link_daemon_threads(&self, found: &mut [(Session, bool)], procs: &[Proc], ids: &mut IdCache) {
        let prev = self.list.borrow().clone();
        let mut clients: Vec<(usize, u32)> = Vec::new();
        for (i, (s, _)) in found.iter_mut().enumerate() {
            if Kind::of(&s.info.agent) != Some(Kind::Codex) {
                continue;
            }
            let shell = match (&s.backend, &self.backends.herdr) {
                (Backend::Tmux, _) => s.info.instance.as_deref().and_then(|p| p.parse().ok()),
                (Backend::Herdr, Some(herdr)) => ids.herdr_shell(herdr, &s.pane).await,
                (Backend::HerdrGui, _) => s.root_pid,
                _ => None,
            };
            let Some((_, pid)) = shell.and_then(|shell| agent_in(procs, shell)) else {
                // Its process unknown for now (Herdr busy): what the last scan found, not Herdr's word.
                s.transcript = prev.iter().find(|p| p.info.id == s.info.id).and_then(|p| p.transcript.clone());
                continue;
            };
            if let Some(thread) = ids.codex_thread(pid, procs).await {
                // Its own rollout: not the server's client, and surer than what Herdr says.
                if let Some(path) = ids.codex_file(&thread).await {
                    s.transcript = Some((path, Kind::Codex));
                }
                continue;
            }
            s.transcript = None;
            clients.push((i, pid));
        }
        if clients.is_empty() {
            return;
        }
        let (threads, generation) = ids.daemon_threads().await;
        let keys: Vec<(String, u32)> = clients.iter().map(|(i, pid)| (found[*i].0.info.id.clone(), *pid)).collect();
        // Matched again only when the server has said something new or the panes changed: the
        // screens and start times are read for that alone.
        let fresh = ids.daemon_links.0 == generation && keys.iter().all(|(k, pid)| ids.daemon_links.1.get(k).is_some_and(|(p, _)| p == pid));
        if !fresh {
            let started = crate::codex_daemon::started_ms(&clients.iter().map(|(_, pid)| *pid).collect::<Vec<_>>()).await;
            let mut panes = Vec::with_capacity(clients.len());
            for (i, pid) in &clients {
                let s = &found[*i].0;
                let args: Vec<&str> = procs.iter().find(|p| p.pid == *pid).map(|p| p.args.split_whitespace().collect()).unwrap_or_default();
                let (resumed, resume) = crate::codex_daemon::resumes(&args);
                // A pane its command line settles needs no screen.
                let screen = if resume.is_some() { String::new() } else { self.backends.screen(s, 60).await.unwrap_or_default() };
                panes.push(crate::codex_daemon::Pane {
                    key: s.info.id.clone(),
                    cwd: s.info.cwd.clone(),
                    title: s.agent_title.clone().filter(|t| *t != folder(&s.info.cwd)),
                    started_ms: started.get(pid).copied().unwrap_or(0),
                    resume,
                    resumed,
                    screen,
                });
            }
            let mut links = crate::codex_daemon::link(&panes, &threads);
            let map = keys.iter().map(|(k, pid)| (k.clone(), (*pid, links.remove(k)))).collect();
            ids.daemon_links = (generation, map);
        }
        // Threads of the server that no pane holds: a pane that moved on in its TUI (/new) has
        // one, and then the thread its command line resumes is no longer what it shows.
        let held: HashSet<String> = ids.daemon_links.1.values().filter_map(|(_, t)| t.as_ref().map(|t| t.id.clone())).collect();
        let free_cwds: HashSet<String> = threads.iter().filter(|t| !held.contains(&t.id)).map(|t| t.cwd.clone()).collect();
        // Panes with their own rollout count too: a title two of them show tells nothing.
        let titles: Vec<String> = found.iter().filter(|(s, _)| s.info.agent == "codex").filter_map(|(s, _)| s.agent_title.clone()).collect();
        let mut taken: HashSet<PathBuf> = found.iter().filter_map(|(s, _)| s.transcript.as_ref().map(|(p, _)| p.clone())).collect();
        taken.extend(ids.daemon_links.1.values().filter_map(|(_, t)| t.as_ref().map(|t| t.path.clone())));
        for (i, pid) in &clients {
            let s = &mut found[*i].0;
            match ids.daemon_links.1.get(&s.info.id).and_then(|(_, t)| t.clone()) {
                Some(t) => s.transcript = Some((t.path, Kind::Codex)),
                None => {
                    let args: Vec<&str> = procs.iter().find(|p| p.pid == *pid).map(|p| p.args.split_whitespace().collect()).unwrap_or_default();
                    // It moved on to another thread the server does not list either: the name on
                    // its title says which, unless two panes show the same.
                    if let Some(title) = s.agent_title.as_deref().filter(|t| *t != folder(&s.info.cwd))
                        && titles.iter().filter(|t| *t == title).count() == 1
                    {
                        let resumed = crate::codex_daemon::resumes(&args).1;
                        let named = crate::codex_daemon::moved_to(title, resumed.as_deref(), ids.codex_names().await, &threads);
                        if let Some(path) = ids.named_codex_file(named, &s.info.cwd).await
                            && taken.insert(path.clone())
                        {
                            s.transcript = Some((path, Kind::Codex));
                            continue;
                        }
                    }
                    // Resumed, but not among the server's threads: its rollout by the id its
                    // command line names (`codex_daemon::unlisted_resume`), unless the server has
                    // a thread in its folder that no pane holds (it may have moved on to that).
                    if !free_cwds.contains(&s.info.cwd)
                        && let Some(id) = crate::codex_daemon::unlisted_resume(&args, &threads)
                        && let Some(path) = ids.resumed_codex_file(&id).await
                    {
                        s.transcript = Some((path, Kind::Codex));
                        continue;
                    }
                    if ids.said.insert(format!("unlinked:{}", s.info.id)) {
                        eprintln!("codex: no thread of Codex's shared server matches {} yet", s.info.id);
                    }
                }
            }
        }
    }

    /// The agents running in tmux panes, their state read off the screen; returns their pids.
    async fn scan_tmux(&self, panes: Vec<crate::tmux::Pane>, procs: &[Proc], active: bool, ids: &mut IdCache, found: &mut Vec<(Session, bool)>) -> Vec<u32> {
        let mut pids = Vec::new();
        for pane in panes {
            let Some((agent, pid)) = agent_in(procs, pane.pid) else { continue };
            pids.push(pid);
            let screen_text = self.backends.tmux.screen(&pane.id).await.unwrap_or_default();
            let reading = screen::read_agent(&screen::parse(&screen_text), &pane.title, &agent);
            let transcript = ids.transcript_for_pid(&agent, pid, &pane.cwd, &pane.title, procs).await;
            let in_front = pane.visible && active;
            let agent_title = clean_title(&pane.title);
            let session = Session {
                info: SessionInfo {
                    id: format!("tmux:{}", pane.id),
                    backend: Backend::Tmux.name().into(),
                    agent,
                    title: agent_title.clone().unwrap_or_else(|| folder(&pane.cwd)),
                    group: folder(&pane.cwd),
                    cwd: pane.cwd,
                    status: reading.status,
                    // tmux counts a spinner as activity: 15 s steps keep that from changing
                    // the list every second.
                    activity_ms: pane.activity / 15 * 15_000,
                    has_chat: false,
                    last_message_ms: 0,
                    last_reply_ms: 0,
                    seen_ms: 0,
                    space: None,
                    space_order: pane.session_order,
                    holder_group: Some(pane.session.clone()),
                    // The pane's own process: an agent quit and started again in it is the same
                    // session; tmux gives the pane id out again only after it restarts.
                    instance: Some(pane.pid.to_string()),
                },
                backend: Backend::Tmux,
                pane: pane.id,
                tab: String::new(),
                agent_title,
                transcript,
                question: reading.question,
                choices: if reading.status == Status::Blocked { reading.choices } else { vec![] },
                form: None,
                activity: None,
                in_front,
                working_since: 0,
                reads_screen: true,
                root_pid: None,
            };
            found.push((session, in_front));
        }
        pids
    }

    /// The agents Herdr runs, with the state it tells.
    async fn scan_herdr(&self, herdr: &Herdr, procs: &[Proc], active: bool, ids: &mut IdCache, found: &mut Vec<(Session, bool)>) {
        let prev = self.list.borrow().clone();
        let agents = match herdr.agents().await {
            Ok(agents) => {
                self.herdr_misses.store(0, Ordering::Relaxed);
                agents
            }
            Err(e) => {
                // A Herdr slow to answer has not closed every session: keep what it said
                // last for a while, so they don't drop out of the list and come back.
                if self.herdr_misses.fetch_add(1, Ordering::Relaxed) < HERDR_GRACE_SCANS {
                    found.extend(prev.iter().filter(|s| s.backend == Backend::Herdr).map(|s| (s.clone(), s.in_front)));
                }
                if std::env::var_os("MAU_DEBUG").is_some() {
                    eprintln!("scan: herdr: {e:#}");
                }
                return;
            }
        };
        for a in agents {
            found.push(herdr_session(herdr, a, procs, &prev, active, ids).await);
        }
    }

    /// The agents in the terminals Herdr's desktop app shows, with the state they report.
    async fn scan_herdr_gui(&self, core: &HerdrCore, procs: &[Proc], active: bool, ids: &mut IdCache, found: &mut Vec<(Session, bool)>) {
        let prev = self.list.borrow().clone();
        let (terminals, answers, layout, focused) = tokio::join!(core.listed(), core.running(), core.layout(), core.focused());
        let terminals = match terminals {
            Ok(list) => {
                self.herdr_gui_misses.store(0, Ordering::Relaxed);
                list
            }
            Err(e) => {
                // Restarting, say: kept for a while, as for Herdr TUI. (A slow one is no error.)
                if prev.iter().any(|s| s.backend == Backend::HerdrGui) && self.herdr_gui_misses.fetch_add(1, Ordering::Relaxed) < HERDR_GRACE_SCANS {
                    found.extend(prev.iter().filter(|s| s.backend == Backend::HerdrGui).map(|s| (s.clone(), s.in_front)));
                }
                if std::env::var_os("MAU_DEBUG").is_some() {
                    eprintln!("scan: herdr-core: {e:#}");
                }
                return;
            }
        };
        let (terminals, now) = terminals;
        // It answers nothing at all: no use asking for each screen, and none read is not idle.
        if !answers {
            found.extend(prev.iter().filter(|s| s.backend == Backend::HerdrGui).map(|s| (s.clone(), s.in_front)));
            return;
        }
        for mut t in terminals {
            let Some((agent, pid)) = agent_in(procs, t.pid) else { continue };
            // "idle" says you looked at the turn: not at one that ended after an old list.
            if !now && t.state.as_deref() == Some("idle") {
                t.state = Some("done".into());
            }
            let in_front = active && focused.as_deref() == Some(t.address.as_str());
            found.push(herdr_gui_session(core, t, agent, pid, &layout, in_front, procs, &prev, ids).await);
        }
    }

    /// What the sessions' transcripts say: message times, how recent, and the question form
    /// Claude waits on. The transcript is the authority on that form: the screen of a form of
    /// several questions reads as neither a prompt nor a question, and Herdr may call it
    /// working. The files are read in parallel, off the async runtime.
    async fn add_transcripts(&self, out: &mut [Session], looking: &[bool]) {
        let reads: Vec<_> = out
            .iter()
            .map(|s| {
                let (path, kind) = s.transcript.as_ref()?;
                Some(self.transcripts.spawn_read(path, *kind, false, |t| {
                    (t.times, t.ask().cloned(), t.modified_ms, t.interrupted_ms.max(t.meta.ended_ms), (t.meta.working, t.meta.ended_ms))
                }))
            })
            .collect();
        for ((s, read), looking) in out.iter_mut().zip(reads).zip(looking) {
            let read = match read {
                Some(r) => r.await.ok(),
                None => None,
            };
            let ((message, reply), ask, modified, interrupted, (turn, ended)) = read.unwrap_or_default();
            // The transcript says the turn is over, after Herdr began to call it working: it is
            // done (Herdr went on saying "working" for minutes after Codex's short turns).
            if s.backend != Backend::CodexApp
                && s.info.status == Status::Working
                && s.working_since > 0
                && s.transcript.as_ref().is_some_and(|(_, k)| k.transcript_ends_turns())
                && turn == Some(false)
                && ended >= s.working_since
            {
                s.info.status = Status::Idle;
            }
            s.info.has_chat = s.transcript.is_some();
            // Read off the screen, the agent's own hooks say what it does (Herdr reads them itself).
            if s.reads_screen
                && let Some((path, kind)) = &s.transcript
                && let Some(id) = hook_session(path, *kind)
                && let Some(hook) = crate::hooks::read(&id)
            {
                let screen_counts = *kind != Kind::Claude || (!s.choices.is_empty() && crate::hooks::asks_waiting(&id));
                s.info.status = crate::hooks::status(&hook, s.info.status, !s.choices.is_empty(), interrupted, screen_counts);
                if s.info.status == Status::Blocked {
                    s.question = s.question.take().or(hook.question);
                } else {
                    s.question = None;
                    s.choices.clear();
                }
            }
            // Herdr reads Claude's state itself (Claude reports it to Herdr GUI), but calls its
            // compacting while it waits working.
            if matches!(s.backend, Backend::Herdr | Backend::HerdrGui)
                && !s.reads_screen
                && s.info.status == Status::Working
                && let Some((path, Kind::Claude)) = &s.transcript
                && let Some(id) = hook_session(path, Kind::Claude)
            {
                s.info.status = crate::hooks::herdr_status(s.info.status, crate::hooks::read(&id).as_ref(), interrupted, now_ms());
            }
            (s.info.last_message_ms, s.info.last_reply_ms) = (message, reply);
            // Codex Desktop says itself what you read in it.
            let seen = self.seen.lock().unwrap().mark(&name_key(s), *looking, reply, now_ms());
            s.info.seen_ms = s.info.seen_ms.max(seen);
            if s.info.agent == "agy" {
                // Both the terminal and the transcript must agree. Old, interrupted
                // transcripts can end on an unresolved call indefinitely.
                s.form = None;
                if let Some(form) = ask {
                    let text = self.backends.screen(s, 80).await.unwrap_or_default();
                    let lines = screen::parse(&text);
                    if crate::agy::ready(&lines, &form) || crate::agy::answering(&s.info.id) {
                        s.info.status = Status::Blocked;
                        s.question = form.questions.first().map(|q| q.question.clone());
                        s.choices.clear();
                        s.form = Some(form);
                    } else if crate::agy::asking(&lines) {
                        s.info.status = Status::Blocked;
                    }
                }
            } else if s.backend != Backend::CodexApp
                && let Some(q) = ask.and_then(|f| f.questions.into_iter().next())
            {
                s.info.status = Status::Blocked;
                s.question = Some(q.question);
            }
            s.info.activity_ms = s.info.activity_ms.max(modified);
            if matches!(s.backend, Backend::Herdr | Backend::HerdrGui) && s.info.status == Status::Working {
                // In 15 s steps: a working agent would otherwise change the list every
                // second, and the phone redraws everything that shows it.
                s.info.activity_ms = s.info.activity_ms.max(now_ms() / 15_000 * 15_000);
            }
        }
        let keep: HashSet<&Path> = out.iter().filter_map(|s| s.transcript.as_ref().map(|(p, _)| p.as_path())).collect();
        self.transcripts.evict(&keep);
    }
}

fn codex_app_session(thread: crate::codex_app::CodexThread) -> Session {
    Session {
        info: thread.info,
        backend: Backend::CodexApp,
        pane: thread.id,
        tab: String::new(),
        agent_title: None,
        transcript: thread.transcript.map(|path| (path, Kind::Codex)),
        question: thread.question,
        choices: thread.choices,
        form: thread.form,
        activity: thread.activity,
        in_front: false,
        working_since: thread.working_since,
        reads_screen: false,
        root_pid: None,
    }
}

/// One agent Herdr runs, as a session, and whether you look at it. `prev`: the last scan's.
async fn herdr_session(herdr: &Herdr, a: crate::herdr::Agent, procs: &[Proc], prev: &[Session], active: bool, ids: &mut IdCache) -> (Session, bool) {
    let id = format!("herdr:{}", a.pane_id);
    let transcript = match (Kind::of(&a.agent), &a.session) {
        (Some(Kind::Claude), Some(s)) => ids.claude_file(s, &a.cwd).await.map(|p| (p, Kind::Claude)),
        (Some(Kind::Agy), Some(s)) => agy_log(&agy_home(), s).map(|p| (p, Kind::Agy)),
        // Without a session id (e.g. Claude started without hooks), look at the process
        // as in tmux. A different agent running in the same pane is not this one.
        (Some(Kind::Claude | Kind::Agy), None) => match ids.herdr_shell(herdr, &a.pane_id).await.and_then(|shell| agent_in(procs, shell)) {
            Some((agent, pid)) if agent == a.agent => ids.transcript_for_pid(&agent, pid, &a.cwd, &a.title, procs).await,
            _ => None,
        },
        (Some(Kind::Codex), Some(t)) => ids.codex_file(t).await.map(|p| (p, Kind::Codex)),
        // Herdr names the session file of panes it started, even before omp writes it.
        (Some(Kind::Omp), Some(s)) if s.ends_with(".jsonl") => Some(PathBuf::from(s)).filter(|p| p.exists()).map(|p| (p, Kind::Omp)),
        (Some(Kind::Omp), _) => ids.omp_file(&id, &a.cwd, &a.title).await.map(|p| (p, Kind::Omp)),
        _ => None,
    };
    let in_front = a.focused && active;
    // Herdr says "done" until you look at a finished agent; "idle" once you have.
    let looking = a.status == "idle" || in_front;
    let mut status = match a.status.as_str() {
        "working" => Status::Working,
        "blocked" => Status::Blocked,
        "idle" | "done" => Status::Idle,
        _ => Status::Unknown,
    };
    let mut question = None;
    let mut choices = vec![];
    // Antigravity may ask to trust the folder before its first message.
    if status == Status::Blocked || (a.agent == "agy" && transcript.is_none()) {
        let text = herdr.read(&a.pane_id, 40, false).await.unwrap_or_default();
        let r = screen::read_agent(&screen::parse(&text), "", &a.agent);
        if r.status == Status::Blocked {
            status = Status::Blocked;
        } else if r.choices.is_empty() && r.status == Status::Working {
            status = Status::Working;
        }
        if status == Status::Blocked {
            question = r.question;
            choices = r.choices;
        }
    }
    let before = prev.iter().find(|s| s.info.id == id);
    let working_since = match before {
        _ if status != Status::Working => 0,
        Some(s) if s.working_since > 0 => s.working_since,
        _ => now_ms(),
    };
    let instance = herdr_instance(before, &transcript, &a.terminal);
    let title = herdr_title(&a.tab_label, &a.title, &a.cwd);
    let group = if a.space_label.is_empty() { folder(&a.cwd) } else { a.space_label.clone() };
    let session = Session {
        info: SessionInfo {
            id,
            backend: Backend::Herdr.name().into(),
            agent: a.agent,
            title,
            cwd: a.cwd,
            status,
            activity_ms: before.map_or(0, |s| s.info.activity_ms),
            has_chat: false,
            last_message_ms: 0,
            last_reply_ms: 0,
            seen_ms: 0,
            group,
            space: Some(a.space_id).filter(|s| !s.is_empty()),
            space_order: a.space_number,
            instance,
            holder_group: Some(a.space_label.clone()).filter(|l| !l.is_empty()),
        },
        backend: Backend::Herdr,
        pane: a.pane_id,
        tab: a.tab_id,
        agent_title: clean_title(&a.title),
        transcript,
        question,
        choices,
        form: None,
        activity: None,
        in_front,
        working_since,
        reads_screen: false,
        root_pid: None,
    };
    (session, looking)
}

/// One agent in a terminal of Herdr's desktop app, as a session, and whether you have looked at
/// its last turn. `pid`: the agent's process; `in_front`: the window shows it and you use the
/// Mac; `prev`: the last scan's sessions.
#[allow(clippy::too_many_arguments)]
async fn herdr_gui_session(core: &HerdrCore, t: crate::herdr_core::Terminal, agent: String, pid: u32, layout: &crate::herdr_core::Layout, in_front: bool, procs: &[Proc], prev: &[Session], ids: &mut IdCache) -> (Session, bool) {
    let id = format!("{}:{}", Backend::HerdrGui.name(), t.address);
    let transcript = ids.transcript_for_pid(&agent, pid, &t.cwd, &t.title, procs).await;
    // The program's own word for what it does ("done" until you look at a finished turn, as in
    // Herdr TUI); one that says nothing is read off the screen, as in tmux.
    let reported = t.state.as_deref().map(|state| match state {
        "working" => Status::Working,
        "blocked" => Status::Blocked,
        "idle" | "done" | "error" => Status::Idle,
        _ => Status::Unknown,
    });
    // The core keeps "done" while the window shows the terminal: the window says what it shows.
    let looking = t.state.as_deref() == Some("idle") || in_front;
    let reads_screen = reported.is_none();
    let (mut status, mut question, mut choices) = (reported.unwrap_or(Status::Unknown), None, vec![]);
    if reads_screen || status == Status::Blocked || (agent == "agy" && transcript.is_none()) {
        let text = core.read(&t.address, if reads_screen { 0 } else { 40 }).await.unwrap_or_default();
        let r = screen::read_agent(&screen::parse(&text), &t.title, &agent);
        question = r.question;
        choices = r.choices.clone();
        if reads_screen || r.status == Status::Blocked {
            status = r.status;
        } else if r.choices.is_empty() && r.status == Status::Working {
            status = Status::Working;
        }
    }
    if status != Status::Blocked {
        choices.clear();
    }
    let before = prev.iter().find(|s| s.info.id == id);
    let working_since = match before {
        _ if status != Status::Working => 0,
        Some(s) if s.working_since > 0 => s.working_since,
        _ => now_ms(),
    };
    let space = layout.space(&t.space);
    // The tab's name when you gave it one in the app, else the agent's title.
    let title = layout
        .tab_name(&t.space, &t.tab)
        .map(String::from)
        .or_else(|| clean_title(&t.title))
        .unwrap_or_else(|| folder(&t.cwd));
    let session = Session {
        info: SessionInfo {
            id,
            backend: Backend::HerdrGui.name().into(),
            agent,
            title,
            group: space.map(|(s, _)| s.name.clone()).unwrap_or_else(|| folder(&t.cwd)),
            cwd: t.cwd,
            status,
            activity_ms: before.map_or(0, |s| s.info.activity_ms),
            has_chat: false,
            last_message_ms: 0,
            last_reply_ms: 0,
            seen_ms: 0,
            space: Some(t.space.clone()),
            space_order: space.map_or(0, |(_, n)| n),
            // The core gives an address out again only after it restarts: its start time tells
            // the terminals apart.
            instance: Some(t.created_ms.to_string()),
            holder_group: space.map(|(s, _)| s.name.clone()),
        },
        backend: Backend::HerdrGui,
        pane: t.address,
        tab: String::new(),
        agent_title: clean_title(&t.title),
        transcript,
        question,
        choices,
        form: None,
        activity: None,
        in_front,
        working_since,
        reads_screen,
        root_pid: Some(t.pid),
    };
    (session, looking)
}

/// What tells a Herdr session from an earlier one under the same pane id: its terminal, which
/// Herdr never gives out again. But a restarted Herdr brings its panes back under their ids
/// with new terminals and the agents resumed: the same conversation in the same pane stays
/// the same session.
fn herdr_instance(before: Option<&Session>, transcript: &Option<(PathBuf, Kind)>, terminal: &str) -> Option<String> {
    match before {
        Some(b) if transcript.is_some() && b.transcript == *transcript => b.info.instance.clone(),
        _ => Some(terminal.to_string()).filter(|t| !t.is_empty()),
    }
}

/// A Herdr session's name: the tab's label when you gave it one, else the agent's title.
fn herdr_title(tab_label: &str, title: &str, cwd: &str) -> String {
    // Herdr can shorten a launch command to its flags and apply that label to
    // every pane of a split tab, including a different agent with its own title.
    let mut words = tab_label.split_whitespace();
    let flags = matches!(words.next(), Some("add-dir" | "--add-dir")) && words.all(|w| w == "--add-dir");
    if !herdr_default_label(tab_label) && !flags && clean_title(tab_label) != clean_title(title) {
        return clean_title(tab_label).unwrap_or_else(|| tab_label.to_string());
    }
    clean_title(title).unwrap_or_else(|| folder(cwd))
}

/// A label Herdr gave the tab itself, not a name you gave it. Herdr 0.9 labels a new tab with
/// its number ("1", "2"…) until it sees what runs there, then "Shell" for a bare shell and
/// "New thread" for an agent that has not named its conversation yet; after that the label
/// follows the agent's title. Renaming a tab to "" hands the label back to Herdr.
///
/// Herdr does not say which labels are its own, so a tab you name "7", "Shell" or "New thread"
/// (at the desk or on the phone) reads as unnamed here and shows the agent's title. Keeping
/// such names on the host instead would hide a later rename at the desk (KNOWN-ISSUES.md).
pub fn herdr_default_label(label: &str) -> bool {
    let l = label.trim();
    l.is_empty() || l.bytes().all(|b| b.is_ascii_digit()) || l == "Shell" || l == "New thread"
}

/// The session id the agent's hooks report for this transcript: Claude's file is named by it,
/// Codex's ends with it (`rollout-<time>-<id>.jsonl`).
fn hook_session(path: &std::path::Path, kind: Kind) -> Option<String> {
    let stem = path.file_stem()?.to_str()?;
    match kind {
        Kind::Claude => Some(stem.to_string()),
        Kind::Codex => stem.get(stem.len().checked_sub(36)?..).map(str::to_string),
        Kind::Omp | Kind::Agy | Kind::External => None,
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn mtime_ms(p: &std::path::Path) -> i64 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn folder(cwd: &str) -> String {
    std::path::Path::new(cwd).file_name().and_then(|s| s.to_str()).unwrap_or(cwd).to_string()
}

/// Terminal titles: drop Claude's status glyph; ignore titles that are just the host name.
fn clean_title(t: &str) -> Option<String> {
    // Before the agent names the session, the terminal shows how it was started
    // ("claude --model opus -- 'Fix the bug'"): the folder says more than that.
    if is_command(t) {
        return None;
    }
    // Oh My Pi: "π ⠋ 🅿️ PI: <name>", "π > ⏲️ SLEEP: <name>": its glyph, a spinner or "!" or
    // ">", an emoji and a tag in capitals before the name.
    let omp = t.trim_start().starts_with('π');
    let t = t.trim().strip_prefix('π').unwrap_or(t);
    let t = t.trim_start_matches(|c: char| !c.is_ascii_alphanumeric() && c != '/' && c != '~' && !(c.is_alphabetic() && !omp)).trim();
    let t = match t.split_once(": ") {
        Some((tag, rest)) if omp && tag.len() >= 2 && tag.chars().all(|c| c.is_ascii_uppercase()) => rest.trim(),
        _ => t,
    };
    // Codex: "Action Required | " while it asks.
    let t = t.strip_prefix("Action Required |").map(str::trim).unwrap_or(t);
    let host = hostname();
    if t.is_empty() || t == host || host.starts_with(t) {
        None
    } else {
        Some(t.to_string())
    }
}

/// A terminal title that is an agent's command line, not a name.
fn is_command(t: &str) -> bool {
    let t = t.trim();
    let first = t.split_whitespace().next().unwrap_or("");
    let program = first.rsplit('/').next().unwrap_or(first);
    ["claude", "codex", "omp", "agy"].contains(&program) && t.len() > program.len()
        || t.starts_with("--")
        || t.starts_with("model ") && t.contains(" -- ")
        || t.contains("--model ")
}

pub fn hostname() -> String {
    static H: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    H.get_or_init(|| {
        std::process::Command::new("hostname").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
    })
    .clone()
}

pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    pub args: String,
}

/// Someone used the Mac's keyboard or mouse in the last two minutes.
#[cfg(target_os = "macos")]
async fn user_active() -> bool {
    let Ok(out) = Command::new("ioreg").args(["-c", "IOHIDSystem", "-d", "4"]).output().await else { return false };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find(|l| l.contains("\"HIDIdleTime\""))
        .and_then(|l| l.rsplit('=').next()?.trim().parse::<u64>().ok())
        .is_some_and(|ns| ns < 120_000_000_000)
}

/// A Linux host is a server nobody sits at: no session is ever in front of anyone there.
#[cfg(not(target_os = "macos"))]
async fn user_active() -> bool {
    false
}

pub async fn procs() -> Vec<Proc> {
    let Ok(out) = Command::new("ps").args(["-A", "-o", "pid=,ppid=,args="]).output().await else { return vec![] };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let pid = it.next()?.parse().ok()?;
            let ppid = it.next()?.parse().ok()?;
            Some(Proc { pid, ppid, args: it.collect::<Vec<_>>().join(" ") })
        })
        .collect()
}

/// Agent name for a command line: the executable (or the script an interpreter runs).
pub fn agent_name(args: &str) -> Option<String> {
    let words: Vec<&str> = args.split_whitespace().collect();
    let exe = *words.first()?;
    let base = |w: &str| w.rsplit('/').next().unwrap_or(w).to_string();
    let mut name = base(exe);
    let lower = name.to_lowercase();
    // Where the agent's own arguments start.
    let mut at = 1;
    if matches!(lower.as_str(), "node" | "bun" | "bash" | "sh" | "zsh" | "deno") || lower.starts_with("python") {
        let script = words.iter().skip(1).position(|w| !w.starts_with('-'))? + 1;
        name = base(words[script]);
        at = script + 1;
    }
    // Claude Code's native binary lives at …/claude/versions/<version>.
    if exe.contains("/claude/versions/") {
        name = "claude".into();
    }
    // Headless helpers are not interactive sessions: a subcommand right after the program, or
    // the stream-json output flag. Only options count, up to "--" (a prompt follows it).
    let own: Vec<&str> = words[at.min(words.len())..].iter().copied().take_while(|w| *w != "--").collect();
    if name == "agy" {
        // agy models, acp, conversations etc. are separate programs, not a TUI. ps flattens
        // the interactive prompt into words too, so stop looking for options at that flag.
        if own.first().is_some_and(|s| !s.starts_with('-')) {
            return None;
        }
        for word in &own {
            match word.split('=').next()? {
                "-i" | "--prompt-interactive" => break,
                "-p" | "--print" | "--prompt" | "--output-format" | "-h" | "--help" | "--version" => return None,
                _ => {}
            }
        }
        return Some(name);
    }
    let subcommand = own.first().is_some_and(|w| matches!(*w, "mcp" | "app-server"));
    let stream = own.windows(2).any(|w| w == ["--output-format", "stream-json"]) || own.contains(&"--output-format=stream-json");
    if subcommand || stream {
        return None;
    }
    KNOWN_AGENTS.contains(&name.as_str()).then_some(name)
}

/// The agent running under a pane's shell (searching its descendants, nearest first).
fn agent_in(procs: &[Proc], root: u32) -> Option<(String, u32)> {
    let mut children: HashMap<u32, Vec<&Proc>> = HashMap::new();
    for p in procs {
        children.entry(p.ppid).or_default().push(p);
    }
    let mut queue = std::collections::VecDeque::from([root]);
    let mut seen = 0;
    while let Some(pid) = queue.pop_front() {
        seen += 1;
        if seen > 200 {
            break;
        }
        if let Some(p) = procs.iter().find(|p| p.pid == pid)
            && let Some(name) = agent_name(&p.args)
        {
            return Some((name, pid));
        }
        for c in children.get(&pid).into_iter().flatten() {
            queue.push_back(c.pid);
        }
    }
    None
}

const SEEN_FILE: &str = "seen.json";
/// A conversation no scan has listed for this long is forgotten.
const SEEN_KEPT_MS: i64 = 30 * 86_400_000;
/// And the most kept, the latest listed first.
const SEEN_MAX: usize = 2000;
/// Marks are written at most this often (the scan runs every second).
const SEEN_SAVE_EVERY: Duration = Duration::from_secs(5);
const DAY_MS: i64 = 86_400_000;

/// Up to when each conversation's replies were seen. A conversation is its transcript
/// (`name_key`), not its pane: pane ids are given out again, after a restart of tmux or Herdr
/// to other agents, so a mark by pane could land on another conversation. Kept in seen.json,
/// private like the rest: conversation ids and times, nothing else. A mark never goes back.
pub struct SeenMarks {
    path: Option<PathBuf>,
    /// Conversation → (seen up to, the day it was last listed), Unix ms.
    marks: HashMap<String, (i64, i64)>,
    dirty: bool,
    saved: Option<Instant>,
    /// Since when marks are kept (Unix ms): a conversation with no mark counts replies from
    /// before then as seen, since nothing kept what was read. Set by a first run, or one whose
    /// file could not be read, and kept in the file.
    since: i64,
}

/// seen.json.
#[derive(serde::Serialize, serde::Deserialize)]
struct SeenFile {
    since: i64,
    /// Conversation → (seen up to, the day it was last listed), Unix ms.
    marks: HashMap<String, (i64, i64)>,
}

impl SeenMarks {
    /// What `path` keeps; a missing file is a first run, one that cannot be read starts
    /// empty too (said once in the log).
    pub fn load(path: Option<PathBuf>) -> Self {
        let kept = match path.as_ref().map(std::fs::read) {
            None => Some(SeenFile { since: 0, marks: HashMap::new() }),
            Some(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => None,
            Some(read) => match read.map_err(anyhow::Error::from).and_then(|b| Ok(serde_json::from_slice::<SeenFile>(&b)?)) {
                Ok(kept) => Some(kept),
                Err(e) => {
                    eprintln!("seen: {} unreadable, starting empty: {e:#}", path.as_ref().unwrap().display());
                    None
                }
            },
        };
        // A first run writes when it started at once, so a restart does not move it.
        let (first, SeenFile { since, marks }) = match kept {
            Some(kept) => (false, kept),
            None => (true, SeenFile { since: now_ms(), marks: HashMap::new() }),
        };
        let mut m = SeenMarks { path, marks, dirty: first, saved: None, since };
        m.prune(now_ms());
        m
    }

    /// Up to when `key`'s replies were seen; `looking`: its last reply so far is seen now. A
    /// conversation that has one is listed today.
    pub fn mark(&mut self, key: &str, looking: bool, last_reply: i64, now: i64) -> i64 {
        if last_reply > 0 && (looking || (last_reply < self.since && !self.marks.contains_key(key))) {
            self.advance(key, last_reply, now);
        }
        let Some((seen, listed)) = self.marks.get_mut(key) else { return 0 };
        let today = now / DAY_MS * DAY_MS;
        if *listed < today {
            *listed = today;
            self.dirty = true;
        }
        *seen
    }

    /// Moves `key`'s mark up to `ms`, never back.
    pub fn advance(&mut self, key: &str, ms: i64, now: i64) {
        let today = now / DAY_MS * DAY_MS;
        let (seen, listed) = self.marks.entry(key.to_string()).or_insert((0, today));
        if ms > *seen {
            *seen = ms;
            *listed = (*listed).max(today);
            self.dirty = true;
        }
    }

    /// Forgets what has not been listed for `SEEN_KEPT_MS`, and the oldest past `SEEN_MAX`.
    fn prune(&mut self, now: i64) {
        let before = self.marks.len();
        self.marks.retain(|_, (_, listed)| *listed > now - SEEN_KEPT_MS);
        if self.marks.len() > SEEN_MAX {
            let mut by_age: Vec<(i64, i64, String)> = self.marks.drain().map(|(k, (s, l))| (l, s, k)).collect();
            by_age.sort_unstable_by(|a, b| b.cmp(a));
            self.marks = by_age.into_iter().take(SEEN_MAX).map(|(l, s, k)| (k, (s, l))).collect();
        }
        self.dirty |= self.marks.len() != before;
    }

    /// Writes the marks if any moved and the last write was `SEEN_SAVE_EVERY` ago.
    pub fn save_due(&mut self) {
        if self.dirty && self.saved.is_none_or(|t| t.elapsed() >= SEEN_SAVE_EVERY) {
            self.save();
        }
    }

    /// Writes the marks if any moved: whole, in place of the old file.
    pub fn save(&mut self) {
        if self.path.is_none() || !self.dirty {
            return;
        }
        self.prune(now_ms());
        let Some(path) = &self.path else { return };
        self.saved = Some(Instant::now());
        self.dirty = false;
        match serde_json::to_vec(&serde_json::json!({ "since": self.since, "marks": &self.marks })) {
            Ok(b) => {
                if let Err(e) = crate::write_private(path, &b) {
                    eprintln!("seen: {e:#}");
                }
            }
            Err(e) => eprintln!("seen: {e:#}"),
        }
    }
}

/// pid → transcript, cached; Claude via `claude agents --json`, Codex via its open files.
#[derive(Default)]
pub struct IdCache {
    claude_by_pid: HashMap<u32, String>,
    claude_checked: Option<Instant>,
    codex_by_pid: HashMap<u32, (Option<String>, Instant)>,
    /// What Codex's shared server last said it has loaded (see `daemon_threads`).
    daemon: Arc<std::sync::Mutex<DaemonLook>>,
    /// The panes matched to the server's threads at the look of that generation: session id →
    /// (its codex's pid, the thread).
    daemon_links: (u64, HashMap<String, (u32, Option<crate::codex_daemon::Thread>)>),
    /// Herdr pane → its shell's pid.
    herdr_shells: HashMap<String, (Option<u32>, Instant)>,
    /// What the log has said once already.
    said: HashSet<String>,
    files: HashMap<String, (Option<PathBuf>, Instant)>,
    /// The names Codex gave its threads, by id, and its index as it was when read.
    codex_names: (Option<(std::time::SystemTime, u64)>, HashMap<String, String>),
}

impl IdCache {
    /// Forgets sessions, processes and transcripts no longer around.
    fn prune(&mut self, live: &[Session], pids: &[u32]) {
        let paths: std::collections::HashSet<&PathBuf> = live.iter().filter_map(|s| s.transcript.as_ref().map(|(p, _)| p)).collect();
        // Herdr's agents are not among `pids`: their lookups go by age.
        self.codex_by_pid.retain(|pid, (_, t)| pids.contains(pid) || t.elapsed() < Duration::from_secs(30));
        self.herdr_shells.retain(|pane, _| live.iter().any(|s| s.backend == Backend::Herdr && s.pane == *pane));
        // Lookups stay a minute (a pane between two scans), the ones in use for good.
        self.files.retain(|_, (p, t)| p.as_ref().is_some_and(|p| paths.contains(p)) || t.elapsed() < Duration::from_secs(60));
    }

    async fn transcript_for_pid(&mut self, agent: &str, pid: u32, cwd: &str, title: &str, procs: &[Proc]) -> Option<(PathBuf, Kind)> {
        match Kind::of(agent)? {
            Kind::Claude => {
                let quick = std::env::var_os("MAU_CLAUDE_AGENTS_DIR").is_some();
                let older = |secs| self.claude_checked.is_none_or(|t| t.elapsed() > Duration::from_secs(secs));
                // A new Claude is looked for every 5 s; a known one's session again every 10 s
                // (`/clear` and `/resume` change it in the same process).
                if (!self.claude_by_pid.contains_key(&pid) && (quick || older(5))) || older(10) {
                    self.claude_checked = Some(Instant::now());
                    // A failed look keeps what the last one said.
                    if let Some(agents) = claude_agents().await {
                        self.claude_by_pid = agents;
                    }
                }
                let session = self.claude_by_pid.get(&pid)?.clone();
                self.claude_file(&session, cwd).await.map(|p| (p, Kind::Claude))
            }
            Kind::Codex => {
                let thread = self.codex_thread(pid, procs).await?;
                self.codex_file(&thread).await.map(|p| (p, Kind::Codex))
            }
            Kind::Agy => {
                // A new conversation can replace the old one in the same process. As with
                // omp, check again soon, but avoid running lsof every second for every pane.
                let key = format!("agy:{pid}");
                if let Some((p, at)) = self.files.get(&key)
                    && at.elapsed() < Duration::from_secs(2)
                {
                    return p.clone().map(|p| (p, Kind::Agy));
                }
                let home = agy_home();
                let file = agy_of_open_files(&home, &open_files(pid).await).and_then(|id| agy_log(&home, id));
                self.files.insert(key, (file.clone(), Instant::now()));
                file.map(|p| (p, Kind::Agy))
            }
            Kind::Omp => self.omp_file(&format!("pid:{pid}"), cwd, title).await.map(|p| (p, Kind::Omp)),
            Kind::External => None,
        }
    }

    /// The Codex thread whose rollout the process (or a child of it) holds open, looked at
    /// every 10 s. `None` for a client of Codex's shared server too: the server holds it.
    async fn codex_thread(&mut self, pid: u32, procs: &[Proc]) -> Option<String> {
        let fresh = self.codex_by_pid.get(&pid).is_some_and(|(_, t)| t.elapsed() < Duration::from_secs(10));
        if !fresh {
            let thread = codex_thread_of(&codex_processes(procs, pid)).await;
            self.codex_by_pid.insert(pid, (thread, Instant::now()));
        }
        self.codex_by_pid.get(&pid)?.0.clone()
    }

    /// The threads Codex's shared server has loaded, and the generation of that look. Looked at
    /// again every 3 s (10 s after a failed look) in the background, so a slow server never holds
    /// up the scan; only the very first look is waited for.
    async fn daemon_threads(&mut self) -> (Vec<crate::codex_daemon::Thread>, u64) {
        let (due, first) = {
            let mut look = self.daemon.lock().unwrap();
            let wait = if look.failed { Duration::from_secs(10) } else { Duration::from_secs(3) };
            let due = !look.busy && look.at.is_none_or(|t| t.elapsed() >= wait);
            if due {
                look.busy = true;
            }
            (due, look.at.is_none())
        };
        if due {
            let look = self.daemon.clone();
            let task = async move {
                let result = crate::codex_daemon::loaded_threads().await;
                let mut look = look.lock().unwrap();
                look.failed = result.is_err();
                match result {
                    Ok(threads) => look.threads = threads,
                    Err(e) => {
                        look.threads.clear();
                        if look.said.insert(format!("{e:#}")) {
                            eprintln!("codex: {e:#}");
                        }
                    }
                }
                look.at = Some(Instant::now());
                look.generation += 1;
                look.busy = false;
            };
            if first {
                task.await;
            } else {
                tokio::spawn(task);
            }
        }
        let look = self.daemon.lock().unwrap();
        (look.threads.clone(), look.generation)
    }

    /// The shell of a Herdr pane, looked up once a minute (it lives as long as the pane).
    async fn herdr_shell(&mut self, herdr: &Herdr, pane: &str) -> Option<u32> {
        if let Some((pid, t)) = self.herdr_shells.get(pane)
            && t.elapsed() < Duration::from_secs(60)
        {
            return *pid;
        }
        // A failed lookup (Herdr busy) is tried again at the next scan.
        let pid = herdr.shell_pid(pane).await.ok()?;
        self.herdr_shells.insert(pane.to_string(), (Some(pid), Instant::now()));
        Some(pid)
    }

    /// Per pane, looked up again every 2 s: a new session's file shows up after its first
    /// message, and other panes in the folder must not share it.
    async fn omp_file(&mut self, pane: &str, cwd: &str, title: &str) -> Option<PathBuf> {
        let key = format!("omp:{pane}:{title}");
        if let Some((p, t)) = self.files.get(&key)
            && t.elapsed() < Duration::from_secs(2)
        {
            return p.clone();
        }
        let taken: Vec<PathBuf> = self
            .files
            .iter()
            .filter(|(k, (_, t))| k.starts_with("omp:") && !k.starts_with(&format!("omp:{pane}:")) && t.elapsed() < Duration::from_secs(10))
            .filter_map(|(_, (p, _))| p.clone())
            .collect();
        let (cwd, title) = (cwd.to_string(), title.to_string());
        let p = find_off_runtime(move || crate::transcript::find_omp(&cwd, &title, &taken)).await;
        self.files.insert(key, (p.clone(), Instant::now()));
        p
    }

    async fn cached(&mut self, key: String, find: impl FnOnce() -> Option<PathBuf> + Send + 'static) -> Option<PathBuf> {
        // A new session's transcript appears with its first entry: look again soon.
        self.cached_for(key, Duration::from_secs(2), find).await
    }

    /// `cached`, a miss kept for `miss`.
    async fn cached_for(&mut self, key: String, miss: Duration, find: impl FnOnce() -> Option<PathBuf> + Send + 'static) -> Option<PathBuf> {
        if let Some((p, t)) = self.files.get(&key)
            && (p.is_some() || t.elapsed() < miss)
        {
            return p.clone();
        }
        let p = find_off_runtime(find).await;
        self.files.insert(key, (p.clone(), Instant::now()));
        p
    }

    async fn claude_file(&mut self, session: &str, cwd: &str) -> Option<PathBuf> {
        let (session, cwd) = (session.to_string(), cwd.to_string());
        self.cached(format!("c:{session}"), move || transcript::find_claude(&session, &cwd)).await
    }

    async fn codex_file(&mut self, thread: &str) -> Option<PathBuf> {
        let thread = thread.to_string();
        self.cached(format!("x:{thread}"), move || transcript::find_codex(&thread)).await
    }

    /// Codex's names for its threads, read again when its index changes.
    async fn codex_names(&mut self) -> &HashMap<String, String> {
        let index = crate::paths::codex_home().join("session_index.jsonl");
        let now = tokio::fs::metadata(&index).await.ok().and_then(|m| Some((m.modified().ok()?, m.len())));
        if self.codex_names.0 != now {
            let text = tokio::fs::read(&index).await.unwrap_or_default();
            self.codex_names = (now, crate::codex_daemon::names(&String::from_utf8_lossy(&text)));
        }
        &self.codex_names.1
    }

    /// The rollout of the one of `threads` started in `cwd`; none when several were.
    async fn named_codex_file(&mut self, threads: Vec<String>, cwd: &str) -> Option<PathBuf> {
        if threads.is_empty() {
            return None;
        }
        let key = format!("n:{cwd}:{}", threads.join(","));
        let cwd = cwd.to_string();
        // A miss walks Codex's folders for every thread of that name: not every scan.
        self.cached_for(key, Duration::from_secs(10), move || {
            let mut here = threads.iter().filter_map(|t| transcript::find_codex(t)).filter(|p| rollout_cwd(p).as_deref() == Some(cwd.as_str()));
            here.next().filter(|_| here.next().is_none())
        })
        .await
    }

    /// The rollout of a thread a pane resumes: an old one is on disk already, so a miss (an
    /// archived or mistyped id) is looked for again only after a minute, not every scan.
    async fn resumed_codex_file(&mut self, thread: &str) -> Option<PathBuf> {
        let thread = thread.to_string();
        self.cached_for(format!("x:{thread}"), Duration::from_secs(60), move || transcript::find_codex(&thread)).await
    }
}

/// A file lookup (folder listings) off the async runtime.
async fn find_off_runtime(find: impl FnOnce() -> Option<PathBuf> + Send + 'static) -> Option<PathBuf> {
    tokio::task::spawn_blocking(find).await.ok().flatten()
}

/// Claude Code's sessions by pid; `None` when `claude agents` failed or took over 3 s.
async fn claude_agents() -> Option<HashMap<u32, String>> {
    // Tests: stand-in agents register here instead of in Claude Code's own list.
    if let Ok(dir) = std::env::var("MAU_CLAUDE_AGENTS_DIR") {
        return Some(std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| serde_json::from_slice::<Value>(&std::fs::read(e.path()).ok()?).ok())
            .filter_map(|a| Some((a.get("pid")?.as_u64()? as u32, a.get("sessionId")?.as_str()?.to_string())))
            .collect());
    }
    let run = Command::new("claude").args(["agents", "--json"]).kill_on_drop(true).output();
    let out = tokio::time::timeout(Duration::from_secs(3), run).await.ok()?.ok().filter(|o| o.status.success())?;
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    Some(
        v.as_array()?
            .iter()
            .filter_map(|a| Some((a.get("pid")?.as_u64()? as u32, a.get("sessionId")?.as_str()?.to_string())))
            .collect(),
    )
}

/// The thread a Codex TUI works on: the oldest rollout file its processes hold open
/// (sub-agents' rollouts are created later).
async fn codex_thread_of(pids: &[u32]) -> Option<String> {
    let mut open = Vec::new();
    for pid in pids {
        open.extend(open_files(*pid).await);
    }
    thread_of_open_files(open)
}

/// The agent's process and the `codex` it runs, if it is a wrapper (an npm-installed `codex` is
/// node running the real one). Not its other children: a command reading rollouts, or the
/// shared server a `codex` started, would name another thread.
fn codex_processes(procs: &[Proc], pid: u32) -> Vec<u32> {
    let mut out = vec![pid];
    let mut at = 0;
    while at < out.len() && out.len() < 4 {
        let parent = out[at];
        out.extend(
            procs
                .iter()
                .filter(|p| p.ppid == parent && p.pid != parent && !p.args.contains(" app-server"))
                .filter(|p| p.args.split_whitespace().next().is_some_and(|exe| exe.rsplit('/').next() == Some("codex")))
                .map(|p| p.pid),
        );
        at += 1;
    }
    out
}

/// What Codex's shared server last said, shared with the look running in the background.
#[derive(Default)]
struct DaemonLook {
    threads: Vec<crate::codex_daemon::Thread>,
    at: Option<Instant>,
    busy: bool,
    failed: bool,
    generation: u64,
    /// Errors the log has shown once already.
    said: HashSet<String>,
}

/// The files a process holds open: lsof on the Mac, /proc on Linux (lsof is often missing there).
#[cfg(target_os = "macos")]
async fn open_files(pid: u32) -> Vec<String> {
    let Ok(out) = Command::new("lsof").args(["-p", &pid.to_string(), "-Fn"]).output().await else { return vec![] };
    String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| l.strip_prefix('n')).map(str::to_string).collect()
}

#[cfg(not(target_os = "macos"))]
async fn open_files(pid: u32) -> Vec<String> {
    let Ok(mut dir) = tokio::fs::read_dir(format!("/proc/{pid}/fd")).await else { return vec![] };
    let mut files = Vec::new();
    while let Ok(Some(e)) = dir.next_entry().await {
        if let Ok(target) = tokio::fs::read_link(e.path()).await {
            files.push(target.to_string_lossy().into_owned());
        }
    }
    files
}

const AGY_LOG: &str = ".system_generated/logs/transcript_full.jsonl";

pub fn agy_home() -> PathBuf {
    std::env::var_os("MAU_AGY_HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".gemini/antigravity-cli"))
}

pub(crate) fn agy_log(home: &Path, id: &str) -> Option<PathBuf> {
    if !crate::agent::is_uuid(id) {
        return None;
    }
    let file = home.join("brain").join(id).join(AGY_LOG);
    file.is_file().then_some(file)
}

/// Antigravity holds its own conversation's presence lock. It can open other conversations'
/// files too. If the lock is ambiguous, never guess from the folder or the newest transcript.
fn agy_of_open_files<'a>(home: &Path, open: &'a [String]) -> Option<&'a str> {
    let dir = home.join("presence");
    let mut ids = open.iter().filter_map(|file| {
        let path = Path::new(file);
        if path.parent()? != dir {
            return None;
        }
        path.file_name()?.to_str()?.strip_suffix(".lock").filter(|id| crate::agent::is_uuid(id))
    });
    let id = ids.next()?;
    ids.all(|other| other == id).then_some(id)
}

/// The Codex thread among a process's open files: its oldest rollout's id.
fn thread_of_open_files(open: Vec<String>) -> Option<String> {
    let mut files: Vec<String> = open
        .iter()
        .filter(|n| n.contains("/rollout-") && n.ends_with(".jsonl"))
        .map(|n| n.rsplit('/').next().unwrap_or(n).to_string())
        .collect();
    files.sort();
    let name = files.first()?.trim_end_matches(".jsonl").to_string();
    // rollout-2026-11-05T12-00-04-<uuid with 4 dashes>
    let parts: Vec<&str> = name.split('-').collect();
    (parts.len() >= 5).then(|| parts[parts.len() - 5..].join("-"))
}

/// The folder a Codex thread was started in: the first line of its rollout.
fn rollout_cwd(rollout: &Path) -> Option<String> {
    use std::io::BufRead;
    let mut line = String::new();
    std::io::BufReader::new(std::fs::File::open(rollout).ok()?).read_line(&mut line).ok()?;
    let v: Value = serde_json::from_str(&line).ok()?;
    Some(v.pointer("/payload/cwd")?.as_str()?.to_string())
}

/// Recent working folders, most recent first: live sessions (`live`: activity, folder), then
/// Codex and Claude history. Reads files.
pub fn folders(mut live: Vec<(i64, String)>) -> Vec<String> {
    // Live sessions first, whatever their folder; history only from real project folders.
    live.sort_by_key(|l| std::cmp::Reverse(l.0));
    let mut out: Vec<(i64, String)> = Vec::new();
    // Claude: project dirs are slugs; map them back through ~/.claude.json's project list.
    let home = std::env::var("HOME").unwrap_or_default();
    if let Ok(text) = std::fs::read_to_string(format!("{home}/.claude.json"))
        && let Ok(v) = serde_json::from_str::<Value>(&text)
        && let Some(projects) = v.get("projects").and_then(Value::as_object)
    {
        for path in projects.keys() {
            let dir = transcript::claude_projects().join(transcript::claude_slug(path));
            if let Ok(m) = std::fs::metadata(&dir) {
                out.push((m.modified().map(|t| t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)).unwrap_or(0), path.clone()));
            }
        }
    }
    // Codex: cwd from the first line of recent rollouts.
    let mut files: Vec<PathBuf> = Vec::new();
    for d in transcript::codex_days() {
        files.extend(std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()));
    }
    files.sort();
    for f in files.iter().rev().take(60) {
        if let Some(cwd) = rollout_cwd(f) {
            out.push((mtime_ms(f), cwd));
        }
    }
    out.sort_by_key(|o| std::cmp::Reverse(o.0));
    // Temp dirs and Codex Desktop's per-chat scratch folders (~/Documents/Codex/<date>/<chat>).
    let scratch = format!("{home}/Documents/Codex/");
    out.retain(|(_, p)| !p.contains("/tmp/") && !p.starts_with("/private/") && !p.starts_with("/var/") && !p.starts_with(&scratch));
    let mut seen = std::collections::HashSet::new();
    live.into_iter()
        .chain(out)
        .map(|(_, p)| p)
        .filter(|p| std::path::Path::new(p).is_dir())
        .filter(|p| seen.insert(p.clone()))
        .take(40)
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn hook_session_ids() {
        let codex = std::path::Path::new("/h/.codex/sessions/2026/11/13/rollout-2026-11-13T20-51-13-01a1d608-f491-7b61-8751-33b8089286e1.jsonl");
        assert_eq!(hook_session(codex, Kind::Codex).as_deref(), Some("01a1d608-f491-7b61-8751-33b8089286e1"));
        let claude = std::path::Path::new("/h/.claude/projects/x/0e41f6b4-90ae-485a-83ff-225660ff2b6d.jsonl");
        assert_eq!(hook_session(claude, Kind::Claude).as_deref(), Some("0e41f6b4-90ae-485a-83ff-225660ff2b6d"));
    }

    use super::*;

    fn seen_file(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mau-seen-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join(SEEN_FILE)
    }

    #[test]
    fn seen_marks_outlive_the_host_and_never_go_back() {
        use std::os::unix::fs::PermissionsExt;
        let path = seen_file("restart");
        let now = now_ms();
        let mut m = SeenMarks::load(Some(path.clone()));
        assert_eq!(m.mark("read", true, 1_000, now), 1_000, "looked at");
        assert_eq!(m.mark("unread", false, now + 2_000, now), 0, "never looked at");
        m.save();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        let kept = String::from_utf8(std::fs::read(&path).unwrap()).unwrap();
        assert!(!kept.contains("unread"), "only conversations with a mark: {kept}");

        // The next host: a reply newer than the mark is unread, older ones stay read.
        let mut m = SeenMarks::load(Some(path.clone()));
        assert_eq!(m.mark("read", false, 3_000, now), 1_000);
        // Never back: not by an older reply, a phone's older mark, or a reload.
        m.advance("read", 500, now);
        assert_eq!(m.mark("read", true, 800, now), 1_000);
        m.advance("read", 3_000, now);
        m.save();
        assert_eq!(SeenMarks::load(Some(path.clone())).mark("read", false, 3_000, now), 3_000);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// A session in Herdr pane `pane` with Claude's `transcript`.
    fn herdr_claude(pane: &str, transcript: &Path) -> Session {
        Session {
            info: SessionInfo {
                id: format!("herdr:{pane}"),
                backend: "herdr".into(),
                agent: "claude".into(),
                title: String::new(),
                cwd: "/x".into(),
                status: Status::Idle,
                activity_ms: 0,
                has_chat: true,
                last_message_ms: 0,
                last_reply_ms: 0,
                seen_ms: 0,
                group: String::new(),
                space: None,
                space_order: 0,
                instance: None,
                holder_group: None,
            },
            backend: Backend::Herdr,
            pane: pane.into(),
            tab: String::new(),
            agent_title: None,
            transcript: Some((transcript.to_path_buf(), Kind::Claude)),
            question: None,
            choices: vec![],
            form: None,
            activity: None,
            in_front: false,
            working_since: 0,
            reads_screen: false,
            root_pid: None,
        }
    }

    /// A Claude transcript whose one reply is at `at` (RFC 3339).
    fn claude_transcript(dir: &Path, id: &str, at: &str) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let path = dir.join(format!("{id}.jsonl"));
        let reply = serde_json::json!({"type":"assistant","timestamp":at,"message":{"content":[{"type":"text","text":"Done."}]}});
        std::fs::write(&path, format!("{reply}\n")).unwrap();
        path
    }

    #[tokio::test]
    async fn a_mark_follows_the_conversation_not_the_pane() {
        let dir = std::env::temp_dir().join(format!("mau-seen-pane-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let first = claude_transcript(&dir, "5e55a0e0-0000-4000-8000-00000000000a", "2026-12-01T10:00:00.000Z");
        let second = claude_transcript(&dir, "5e55a0e0-0000-4000-8000-00000000000b", "2026-12-01T11:00:00.000Z");
        let reg = Registry::new(Backends { tmux: Tmux { socket: None }, herdr: None, herdr_gui: None, codex_app: None, external: None });
        let scan = |s: Session, looking: bool| {
            let reg = reg.clone();
            async move {
                let mut list = [s];
                reg.add_transcripts(&mut list, &[looking]).await;
                let [s] = list;
                (s.info.last_reply_ms, s.info.seen_ms)
            }
        };
        let (reply, seen) = scan(herdr_claude("w1:p1", &first), true).await;
        assert!(reply > 0 && seen == reply, "looked at");
        // Herdr gave the pane to another conversation: its reply is not seen.
        let (reply2, seen2) = scan(herdr_claude("w1:p1", &second), false).await;
        assert!(reply2 > reply);
        assert_eq!(seen2, 0);
        // The first conversation in another pane (a restarted Herdr) keeps its mark.
        assert_eq!(scan(herdr_claude("w2:p5", &first), false).await, (reply, reply));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn what_one_phone_saw_counts_on_every_phone() {
        let dir = std::env::temp_dir().join(format!("mau-seen-phone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let first = claude_transcript(&dir, "5e55a0e0-0000-4000-8000-00000000000c", "2026-12-01T10:00:00.000Z");
        let second = claude_transcript(&dir, "5e55a0e0-0000-4000-8000-00000000000d", "2026-12-01T11:00:00.000Z");
        let reg = Registry::new(Backends { tmux: Tmux { socket: None }, herdr: None, herdr_gui: None, codex_app: None, external: None });
        let scan = |s: Session| {
            let reg = reg.clone();
            async move {
                let mut list = [s];
                reg.add_transcripts(&mut list, &[false]).await;
                let [s] = list;
                reg.list.send_replace(vec![s.clone()]);
                (s.info.last_reply_ms, s.info.seen_ms)
            }
        };
        let (reply, seen) = scan(herdr_claude("w1:p1", &first)).await;
        assert_eq!(seen, 0, "unread");
        // A phone saw it: the next scan says so to every phone.
        reg.seen_on_phone("herdr:w1:p1", reply, None);
        assert_eq!(scan(herdr_claude("w1:p1", &first)).await, (reply, reply));
        // Never back, never past the reply, nothing for a session not listed.
        reg.seen_on_phone("herdr:w1:p1", reply - 1, None);
        reg.seen_on_phone("herdr:w9:p9", reply + 1, None);
        assert_eq!(scan(herdr_claude("w1:p1", &first)).await, (reply, reply));
        // The pane went to a newer conversation before the phone's word came: none of its
        // replies is marked.
        let (reply2, _) = scan(herdr_claude("w1:p1", &second)).await;
        reg.seen_on_phone("herdr:w1:p1", reply, None);
        let (_, seen2) = scan(herdr_claude("w1:p1", &second)).await;
        assert!(seen2 < reply2);
        // Another session under the id now (its instance tells): nothing is marked.
        let mut other = herdr_claude("w1:p1", &second);
        other.info.instance = Some("t2".into());
        scan(other.clone()).await;
        reg.seen_on_phone("herdr:w1:p1", reply2, Some("t1"));
        assert!(scan(other.clone()).await.1 < reply2);
        reg.seen_on_phone("herdr:w1:p1", reply2 + 60_000, Some("t2"));
        assert_eq!(scan(other).await, (reply2, reply2), "capped at its last reply");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_first_run_counts_older_replies_as_seen() {
        let path = seen_file("first");
        let now = now_ms();
        let (old, new) = (now - 60_000, now + 60_000);
        let mut m = SeenMarks::load(Some(path.clone()));
        assert_eq!(m.mark("old", false, old, now), old, "replied before marks were kept");
        assert_eq!(m.mark("new", false, new, now), 0, "replied since");
        m.save();
        // A later run keeps the first one's start: an old conversation resumed is read, a
        // reply since is not, even with no mark of its own.
        let mut m = SeenMarks::load(Some(path.clone()));
        assert_eq!(m.mark("resumed", false, old, now), old);
        assert_eq!(m.mark("later", false, new, now), 0);
        assert_eq!(m.mark("new", false, new, now), 0);
        // A first run with nothing to mark still writes when it started.
        let quiet = seen_file("first-quiet");
        SeenMarks::load(Some(quiet.clone())).save_due();
        let kept = serde_json::from_slice::<SeenFile>(&std::fs::read(&quiet).unwrap()).unwrap();
        assert!(kept.since >= now && kept.marks.is_empty(), "a restart keeps this start");
        let _ = std::fs::remove_dir_all(quiet.parent().unwrap());
        std::fs::write(&path, b"{").unwrap();
        assert_eq!(SeenMarks::load(Some(path.clone())).mark("other", false, old, now), old, "an unreadable file is a first run too");
        assert_eq!(SeenMarks::load(None).mark("other", false, old, now), 0, "nothing kept, nothing assumed");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn seen_marks_are_written_at_most_every_few_seconds() {
        let path = seen_file("debounce");
        let now = now_ms();
        SeenMarks::load(Some(path.clone())).save_due();
        let mut m = SeenMarks::load(Some(path.clone()));
        std::fs::remove_file(&path).unwrap();
        m.save_due();
        assert!(!path.exists(), "nothing moved, nothing written");
        m.mark("a", true, 1_000, now);
        m.save_due();
        assert_eq!(SeenMarks::load(Some(path.clone())).mark("a", false, 0, now), 1_000, "the first mark at once");
        m.mark("a", true, 2_000, now);
        m.save_due();
        assert_eq!(SeenMarks::load(Some(path.clone())).mark("a", false, 0, now), 1_000, "the next one waits");
        m.save();
        assert_eq!(SeenMarks::load(Some(path.clone())).mark("a", false, 0, now), 2_000, "the host stopping writes it");
        // Without a file (`mau list`), nothing is written.
        let mut quiet = SeenMarks::load(None);
        quiet.mark("a", true, 1_000, now);
        quiet.save();
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_broken_seen_file_starts_empty() {
        let path = seen_file("broken");
        crate::write_private(&path, b"{not json").unwrap();
        let now = now_ms();
        let mut m = SeenMarks::load(Some(path.clone()));
        assert_eq!(m.mark("a", false, now + 1_000, now), 0);
        m.mark("a", true, now + 1_000, now);
        m.save();
        assert_eq!(SeenMarks::load(Some(path.clone())).mark("a", false, 0, now), now + 1_000, "written over");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn seen_marks_of_conversations_long_gone_are_forgotten() {
        let path = seen_file("prune");
        let now = now_ms();
        let mut old: HashMap<String, (i64, i64)> = HashMap::new();
        old.insert("gone".into(), (1_000, now - SEEN_KEPT_MS - DAY_MS));
        old.insert("listed".into(), (1_000, now - SEEN_KEPT_MS + DAY_MS));
        crate::write_private(&path, &serde_json::to_vec(&SeenFile { since: 0, marks: old }).unwrap()).unwrap();
        let mut m = SeenMarks::load(Some(path.clone()));
        assert_eq!(m.mark("gone", false, 2_000, now), 0);
        // Listed again today: kept for another 30 days, though its mark did not move.
        assert_eq!(m.mark("listed", false, 2_000, now), 1_000);
        m.save();
        let kept = serde_json::from_slice::<SeenFile>(&std::fs::read(&path).unwrap()).unwrap().marks;
        assert_eq!(kept.keys().collect::<Vec<_>>(), ["listed"]);
        assert_eq!(kept["listed"].1, now / DAY_MS * DAY_MS);
        // Never more than SEEN_MAX: the ones listed longest ago go.
        let mut many = SeenMarks::load(None);
        for i in 0..SEEN_MAX + 10 {
            many.advance(&format!("c{i}"), 1, now - (SEEN_MAX + 10 - i) as i64 * 60_000);
        }
        many.prune(now);
        assert_eq!(many.marks.len(), SEEN_MAX);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn codex_thread_is_its_oldest_open_rollout() {
        let d = "/h/.codex/sessions/2026/11/25";
        let open = vec![
            "/dev/pts/3".to_string(),
            format!("{d}/rollout-2026-11-25T10-05-00-01a1f000-0000-7000-8000-00000000000b.jsonl"),
            "socket:[12345]".to_string(),
            format!("{d}/rollout-2026-11-25T10-00-00-01a1f000-0000-7000-8000-00000000000a.jsonl"),
            "/h/.codex/log/codex-tui.log".to_string(),
        ];
        assert_eq!(thread_of_open_files(open).as_deref(), Some("01a1f000-0000-7000-8000-00000000000a"));
        assert_eq!(thread_of_open_files(vec!["/dev/null".into()]), None);
    }

    #[test]
    fn agy_follows_only_its_own_presence_lock() {
        let home = Path::new("/test/.gemini/antigravity-cli");
        let a = "00000000-0000-4000-8000-000000000001";
        let b = "00000000-0000-4000-8000-000000000002";
        let mut files = vec![
            format!("{}/brain/{b}/{AGY_LOG}", home.display()),
            format!("/elsewhere/presence/{b}.lock"),
            format!("{}/presence/invalid.lock", home.display()),
        ];
        assert_eq!(agy_of_open_files(home, &files), None);
        files.push(format!("{}/presence/{a}.lock", home.display()));
        assert_eq!(agy_of_open_files(home, &files), Some(a));
        files.push(format!("{}/presence/{b}.lock", home.display()));
        assert_eq!(agy_of_open_files(home, &files), None, "two different locks");
    }

    #[test]
    fn agy_chats_with_the_same_file_name_stay_apart() {
        let dir = std::env::temp_dir().join(format!("mau-agy-{}-{}", std::process::id(), now_ms()));
        std::fs::create_dir(&dir).unwrap();
        for n in 1..=2 {
            let id = format!("00000000-0000-4000-8000-00000000000{n}");
            let path = dir.join("brain").join(&id).join(".system_generated/logs/transcript_full.jsonl");
            assert!(agy_log(&dir, &id).is_none());
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "").unwrap();
            assert_eq!(agy_log(&dir, &id).as_ref(), Some(&path));
            assert_eq!(agy_log(&dir, &format!("../brain/{id}")), None);
            assert_eq!(transcript_stem(&path), format!("agy-{id}"));
            assert_eq!(hook_session(&path, Kind::Agy), None);
        }
        assert_eq!(transcript_stem(Path::new("/tmp/rollout-xyz.jsonl")), "rollout-xyz");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_interactive_agy_is_a_session() {
        for cmd in ["/home/me/.local/bin/agy", "agy -c", "agy --model g -i explain -p", "agy --prompt-interactive=explain --output-format stream-json"] {
            assert_eq!(agent_name(cmd).as_deref(), Some("agy"), "{cmd}");
        }
        for cmd in ["agy models", "agy acp", "agy conversations list", "agy --help", "agy --version", "agy --model g -p hi", "agy --print=hi", "agy --prompt hi"] {
            assert_eq!(agent_name(cmd), None, "{cmd}");
        }
        assert_eq!(clean_title("agy --prompt-interactive=hi"), None);
    }

    #[test]
    fn agent_names() {
        assert_eq!(agent_name("claude --resume x").as_deref(), Some("claude"));
        assert_eq!(agent_name("/Users/a/.local/share/claude/versions/2.1.318 --foo").as_deref(), Some("claude"));
        assert_eq!(agent_name("/opt/homebrew/lib/node_modules/@openai/codex/vendor/bin/codex --model x").as_deref(), Some("codex"));
        assert_eq!(agent_name("/bin/bash /Users/a/mau/scripts/fake-agent/claude").as_deref(), Some("claude"));
        assert_eq!(agent_name("node /opt/homebrew/bin/claude").as_deref(), Some("claude"));
        assert_eq!(
            agent_name("/opt/homebrew/Cellar/python@3.14/3.14.7/Frameworks/Python.framework/Versions/3.14/Resources/Python.app/Contents/MacOS/Python /Users/a/mau/scripts/fake-agent/claude").as_deref(),
            Some("claude")
        );
        assert_eq!(agent_name("codex app-server daemon pid-update-loop"), None);
        assert_eq!(agent_name("/Applications/x/claude --output-format stream-json --verbose"), None);
        assert_eq!(agent_name("-zsh"), None);
        assert_eq!(agent_name("vim file"), None);
    }

    #[test]
    fn headless_helpers_by_their_arguments_not_the_prompt() {
        assert_eq!(agent_name("claude mcp serve"), None);
        assert_eq!(agent_name("/opt/homebrew/bin/codex app-server --listen x"), None);
        assert_eq!(agent_name("node /opt/homebrew/bin/claude --output-format=stream-json -p hi"), None);
        // A prompt that mentions them is still a session.
        assert_eq!(agent_name("claude fix the mcp server").as_deref(), Some("claude"));
        assert_eq!(agent_name("codex explain app-server").as_deref(), Some("codex"));
        assert_eq!(agent_name("claude --model opus -- use --output-format stream-json").as_deref(), Some("claude"));
        assert_eq!(agent_name("codex -m gpt -- app-server").as_deref(), Some("codex"));
    }

    #[test]
    fn a_herdr_session_keeps_its_instance_across_a_herdr_restart() {
        let chat = Some((PathBuf::from("/c/a.jsonl"), Kind::Claude));
        let before = Session {
            info: SessionInfo {
                id: "herdr:w1:p1".into(),
                backend: "herdr".into(),
                agent: "claude".into(),
                title: String::new(),
                cwd: "/c".into(),
                status: Status::Idle,
                activity_ms: 0,
                has_chat: true,
                last_message_ms: 0,
                last_reply_ms: 0,
                seen_ms: 0,
                group: String::new(),
                space: None,
                space_order: 0,
                instance: Some("term_a".into()),
                holder_group: None,
            },
            backend: Backend::Herdr,
            pane: "w1:p1".into(),
            tab: String::new(),
            agent_title: None,
            transcript: chat.clone(),
            question: None,
            choices: vec![],
            form: None,
            activity: None,
            in_front: false,
            working_since: 0,
            reads_screen: false,
            root_pid: None,
        };
        // New terminal, same conversation: the same session.
        assert_eq!(herdr_instance(Some(&before), &chat, "term_b").as_deref(), Some("term_a"));
        // New terminal, another conversation (or none yet): another session.
        let other = Some((PathBuf::from("/c/b.jsonl"), Kind::Claude));
        assert_eq!(herdr_instance(Some(&before), &other, "term_b").as_deref(), Some("term_b"));
        assert_eq!(herdr_instance(Some(&before), &None, "term_b").as_deref(), Some("term_b"));
        assert_eq!(herdr_instance(None, &chat, "term_b").as_deref(), Some("term_b"));
        assert_eq!(herdr_instance(None, &None, ""), None);
    }

    #[test]
    fn herdr_labels() {
        // Herdr's own labels: the tab's number, then "Shell" or "New thread"; "" after a reset.
        for l in ["1", "2", "12", " 3 ", "", "Shell", "New thread"] {
            assert!(herdr_default_label(l), "{l:?}");
        }
        for l in ["Fix the bug", "КС: рейс", "1: build", "v2", "Release 1"] {
            assert!(!herdr_default_label(l), "{l:?}");
        }
        // A fresh tab: its number is not a name, the agent's title (or the folder) is.
        assert_eq!(herdr_title("1", "✳ Fix the login bug", "/src/app"), "Fix the login bug");
        assert_eq!(herdr_title("2", "", "/src/app"), "app");
        assert_eq!(herdr_title("New thread", "", "/src/app"), "app");
        assert_eq!(herdr_title("Shell", "", "/src/app"), "app");
        assert_eq!(herdr_title("", "Fix the login bug", "/src/app"), "Fix the login bug");
        // Herdr's label following the title is not a rename either.
        assert_eq!(herdr_title("✳ Fix the login bug", "✳ Fix the login bug", "/src/app"), "Fix the login bug");
        // A sibling agy pane launched with two extra folders.
        assert_eq!(herdr_title("add-dir --add-dir", "✳ Checkout", "/src/app"), "Checkout");
        assert_eq!(herdr_title("add-dir --add-dir", "agy --add-dir /src/lib --add-dir /src/api", "/src/app"), "app");
        assert_eq!(herdr_title("add-dir support", "✳ Checkout", "/src/app"), "add-dir support");
        // A name you gave the tab wins over the agent's title.
        assert_eq!(herdr_title("КС: рейс", "✳ Fix the login bug", "/src/app"), "КС: рейс");
        assert_eq!(herdr_title("1: build", "Fix the login bug", "/src/app"), "1: build");
    }

    #[test]
    fn titles() {
        assert_eq!(clean_title("✳ Fix the bug").as_deref(), Some("Fix the bug"));
        assert_eq!(clean_title("⠂ Работа").as_deref(), Some("Работа"));
        assert_eq!(clean_title(""), None);
        assert_eq!(clean_title("claude --model opus -- 'Reply with exactly: hi'"), None);
        assert_eq!(clean_title("model opus -- 'Reply with exactly: hi'"), None);
        assert_eq!(clean_title("/opt/homebrew/bin/codex -m gpt-5"), None);
        assert_eq!(clean_title("✳ Claude Code"), Some("Claude Code".into()));
        assert_eq!(clean_title("codex").as_deref(), Some("codex"));
        assert_eq!(clean_title("[ . ] Action Required | Create river notes").as_deref(), Some("Create river notes"));
        assert_eq!(clean_title("Action Required | Create river notes").as_deref(), Some("Create river notes"));
        assert_eq!(clean_title("π ⠋ 🅿️ PI: Reply pi ready").as_deref(), Some("Reply pi ready"));
        assert_eq!(clean_title("π ! 🅿️ PI: Reply pi ready").as_deref(), Some("Reply pi ready"));
        assert_eq!(clean_title("π > ⏲️ SLEEP: Run sleep 40 in shell").as_deref(), Some("Run sleep 40 in shell"));
        assert_eq!(clean_title("π > Fix the bug").as_deref(), Some("Fix the bug"));
        assert_eq!(clean_title("TODO: ship it").as_deref(), Some("TODO: ship it"), "only omp's own tag goes");
    }

    /// With no session id from Herdr, use the pane's processes.
    #[tokio::test]
    async fn herdr_agents_without_a_session_id_are_found_by_process() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let socket = std::env::temp_dir().join(format!("mau-herdr-safe-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&socket);
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (r, mut w) = stream.into_split();
                let mut line = String::new();
                BufReader::new(r).read_line(&mut line).await.unwrap();
                let req: Value = serde_json::from_str(&line).unwrap();
                let reply = match req["method"].as_str() {
                    Some("pane.process_info") => serde_json::json!({"result": {"process_info": {"shell_pid": 10}}}),
                    Some("pane.read") => serde_json::json!({"result": {"read": {"text":
                        "Accessing workspace:\n\n/opt/project\n\nDo you trust the contents of this project?\n\nAntigravity CLI requires permission to read, edit, and execute files here.\n\n> Yes, I trust this folder\n  No, exit\n\n  ↑/↓ Navigate · enter Confirm\n         Gemini 4 Neon · high"
                    }}}),
                    _ => serde_json::json!({"error": {"code": "unexpected", "message": "?"}}),
                };
                w.write_all(format!("{reply}\n").as_bytes()).await.unwrap();
            }
        });
        let mut herdr = Herdr::default();
        herdr.socket = socket.clone();
        let agent = |session: Option<&str>| crate::herdr::Agent {
            pane_id: "w1:p1".into(),
            terminal: "t1".into(),
            agent: "claude".into(),
            status: "idle".into(),
            cwd: "/x".into(),
            title: "Review".into(),
            session: session.map(String::from),
            focused: false,
            tab_id: "w1:t1".into(),
            tab_label: String::new(),
            space_id: "w1".into(),
            space_label: String::new(),
            space_number: 1,
        };
        let procs = [
            Proc { pid: 10, ppid: 1, args: "-zsh".into() },
            Proc { pid: 11, ppid: 10, args: "claude --name Review --safe-mode".into() },
        ];
        let file = PathBuf::from("/h/.claude/projects/-x/5e55a0e0-0000-4000-8000-000000000001.jsonl");
        let mut ids = IdCache::default();
        ids.claude_by_pid.insert(11, "5e55a0e0-0000-4000-8000-000000000001".into());
        ids.claude_checked = Some(Instant::now());
        ids.files.insert("c:5e55a0e0-0000-4000-8000-000000000001".into(), (Some(file.clone()), Instant::now()));

        let (s, _) = herdr_session(&herdr, agent(None), &procs, &[], false, &mut ids).await;
        assert_eq!(s.transcript, Some((file, Kind::Claude)));
        // A shell with no Claude under it has no transcript; nor one whose nearest agent is
        // another (Claude run by Oh My Pi): that one's file would be read as Claude's.
        let (s, _) = herdr_session(&herdr, agent(None), &procs[..1], &[], false, &mut ids).await;
        assert_eq!(s.transcript, None);
        let under_omp = [
            Proc { pid: 10, ppid: 1, args: "-zsh".into() },
            Proc { pid: 12, ppid: 10, args: "omp".into() },
            Proc { pid: 11, ppid: 12, args: "claude --safe-mode".into() },
        ];
        let (s, _) = herdr_session(&herdr, agent(None), &under_omp, &[], false, &mut ids).await;
        assert_eq!(s.transcript, None);
        // Before agy's first conversation, Herdr may still call a trust prompt idle.
        let mut agy = agent(None);
        agy.agent = "agy".into();
        let procs = [Proc { pid: 13, ppid: 10, args: "agy".into() }];
        ids.files.insert("agy:13".into(), (None, Instant::now()));
        let (s, _) = herdr_session(&herdr, agy.clone(), &procs, &[], false, &mut ids).await;
        assert_eq!(s.info.status, Status::Blocked);
        assert_eq!(s.choices.len(), 2);
        let file = PathBuf::from("/test/brain/00000000-0000-4000-8000-000000000001").join(AGY_LOG);
        ids.files.insert("agy:13".into(), (Some(file.clone()), Instant::now()));
        let (s, _) = herdr_session(&herdr, agy, &procs, &[], false, &mut ids).await;
        assert_eq!(s.transcript, Some((file, Kind::Agy)));
        assert_eq!(s.info.status, Status::Idle);
        let _ = std::fs::remove_file(&socket);
    }
}
