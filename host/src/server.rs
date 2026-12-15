//! Serves the phone: one task per request stream (see `mau_core::proto`).

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow};
use iroh::{
    Endpoint,
    endpoint::{Connection, RecvStream, SendStream},
    protocol::{AcceptError, ProtocolHandler},
};
use mau_core::proto::{self, ChatItem, Choice, Event, Line, Reply, Request, SessionInfo, Status};

use crate::{
    agent::FormInput,
    files,
    push::{Device, Push},
    screen::{self, ChoiceKey},
    sessions::{self, Registry, Session},
    transcript::{self, Kind, Tail, Transcripts},
};

/// Lines of the pane read for the agent's state (its screen and a little above).
const SCREEN: u32 = 80;
/// Chat items sent when a phone opens a session from scratch; older ones are skipped.
const CHAT_INITIAL: usize = 400;
const TICK: Duration = Duration::from_millis(200);
/// The largest first frame: `Request::Hello` with its secret is well under it. Read before
/// we know who calls, so nobody gets a big buffer out of us that way.
const HELLO_MAX: usize = 4 * 1024;
/// Handshakes of callers the Mac doesn't know (connections not yet admitted) at a time, of
/// any one caller at a time, and how long one may take. A paired phone's are not counted, and
/// it has longer: nobody can hold its place, and pairing a new phone waits at most a little.
const HANDSHAKES: usize = 16;
const HANDSHAKES_EACH: usize = 2;
const STRANGER_WAIT: Duration = Duration::from_secs(5);
const HELLO_WAIT: Duration = Duration::from_secs(10);
/// How often a connection looks whether its phone was forgotten while a stream stays open
/// (a new request looks at once).
const FORGOTTEN_CHECK: Duration = Duration::from_secs(1);
/// How often a connected phone's last-seen time is looked at (and written, if an hour old).
const SEEN_CHECK: Duration = Duration::from_secs(60);

/// What the host remembers across relays: a request retried on the new relay after a move
/// (its reply was cut off) must find the first try's outcome.
#[derive(Clone)]
pub struct Kept {
    /// Messages by the phone's id for them: a retry waits for the first try and is done
    /// when it was delivered; one that failed is tried again for real.
    sent: Arc<Attempts<()>>,
    /// Sessions started per phone token, so a retried request gets the same one (and waits
    /// for the first try rather than starting a second session). A start that failed is kept
    /// failed too: it may have opened a tab already, and the phone retries one that takes
    /// longer than its wait.
    created: Arc<Attempts<Result<String, String>>>,
    models: Arc<crate::models::Models>,
    /// The speech model for dictation, loaded or not.
    speech: Arc<crate::speech::Speech>,
    /// Who may start a handshake now: strangers cannot pile up handshakes.
    handshakes: Arc<Gate>,
}

impl Default for Kept {
    fn default() -> Self {
        Kept { sent: Default::default(), created: Default::default(), models: Default::default(), speech: Default::default(), handshakes: Arc::new(Gate::new(HANDSHAKES, HANDSHAKES_EACH)) }
    }
}

/// Handshakes under way. A caller the Mac doesn't know takes one of a few shared places and
/// may hold at most a couple at once, for `STRANGER_WAIT`; a paired phone takes none, so
/// strangers holding every place (anyone who knows the host's id can, through the relay)
/// never keep it out.
pub(crate) struct Gate {
    shared: Arc<tokio::sync::Semaphore>,
    each: usize,
    callers: Callers,
}

/// Handshakes under way per caller the Mac doesn't know.
type Callers = Arc<Mutex<std::collections::HashMap<iroh::EndpointId, usize>>>;

/// A handshake let in: its places are given back when it is dropped.
pub(crate) struct Pass {
    _shared: Option<tokio::sync::OwnedSemaphorePermit>,
    caller: Option<(iroh::EndpointId, Callers)>,
    /// How long the caller has for its `Hello`.
    pub wait: Duration,
}

impl Gate {
    pub(crate) fn new(shared: usize, each: usize) -> Gate {
        Gate { shared: Arc::new(tokio::sync::Semaphore::new(shared)), each, callers: Default::default() }
    }

    /// A pass for `caller` (`known`: a paired phone), or None when it has to wait its turn.
    pub(crate) fn enter(&self, caller: iroh::EndpointId, known: bool) -> Option<Pass> {
        if known {
            return Some(Pass { _shared: None, caller: None, wait: HELLO_WAIT });
        }
        let mut callers = self.callers.lock().unwrap();
        // Counted only once let in: a caller turned away leaves nothing behind.
        if callers.get(&caller).is_some_and(|n| *n >= self.each) {
            return None;
        }
        let permit = self.shared.clone().try_acquire_owned().ok()?;
        *callers.entry(caller).or_insert(0) += 1;
        Some(Pass { _shared: Some(permit), caller: Some((caller, self.callers.clone())), wait: STRANGER_WAIT })
    }
}

impl Drop for Pass {
    fn drop(&mut self) {
        if let Some((id, callers)) = &self.caller {
            let mut callers = callers.lock().unwrap();
            if let Some(n) = callers.get_mut(id) {
                *n -= 1;
                if *n == 0 {
                    callers.remove(id);
                }
            }
        }
    }
}

pub struct Server {
    pub endpoint: Endpoint,
    pub reg: Arc<Registry>,
    pub push: Arc<Push>,
    pub pairing: Arc<crate::pairing::Pairing>,
    sent: Arc<Attempts<()>>,
    created: Arc<Attempts<Result<String, String>>>,
    models: Arc<crate::models::Models>,
    speech: Arc<crate::speech::Speech>,
    handshakes: Arc<Gate>,
    /// The relay this endpoint listens on.
    relay: mau_core::Relay,
    /// Where the host listens: a new value moves it (see `crate::start`).
    moves: Arc<tokio::sync::watch::Sender<mau_core::Relay>>,
    /// Our relays.
    ours: crate::relay::Ours,
    /// The config folder (`relay.json`).
    config: std::path::PathBuf,
}

impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Server")
    }
}

#[derive(Debug, Clone)]
pub struct Handler(pub Arc<Server>);

impl Server {
    pub fn new(
        endpoint: Endpoint,
        reg: Arc<Registry>,
        push: Arc<Push>,
        pairing: Arc<crate::pairing::Pairing>,
        relay: mau_core::Relay,
        moves: Arc<tokio::sync::watch::Sender<mau_core::Relay>>,
        ours: crate::relay::Ours,
        config: std::path::PathBuf,
        kept: Kept,
    ) -> Arc<Self> {
        Arc::new(Server {
            relay,
            moves,
            ours,
            config,
            endpoint,
            reg,
            push,
            pairing,
            sent: kept.sent,
            created: kept.created,
            models: kept.models,
            speech: kept.speech,
            handshakes: kept.handshakes,
        })
    }
}

/// Requests the phone may send more than once (a retry after a lost reply), by their key:
/// each runs once to success. A retry while the first try runs waits for its outcome; after
/// a failure the next try runs for real.
type Attempts<T> = Mutex<VecDeque<(String, Arc<tokio::sync::OnceCell<T>>)>>;

/// Runs `f` for `key` unless a try for it already succeeded (then its value), waiting for a
/// try that runs now. Remembers the last `keep` keys.
async fn once<T: Clone, F: std::future::Future<Output = Result<T>>>(attempts: &Attempts<T>, key: String, keep: usize, f: impl FnOnce() -> F) -> Result<T> {
    let cell = {
        let mut list = attempts.lock().unwrap();
        match list.iter().find(|(k, _)| *k == key) {
            Some((_, c)) => c.clone(),
            None => {
                let c = Arc::new(tokio::sync::OnceCell::new());
                list.push_back((key, c.clone()));
                if list.len() > keep {
                    list.pop_front();
                }
                c
            }
        }
    };
    cell.get_or_try_init(f).await.cloned()
}

impl ProtocolHandler for Handler {
    async fn accept(&self, conn: Connection) -> Result<(), AcceptError> {
        let phone = conn.remote_id();
        let who = phone.fmt_short().to_string();
        // A phone the Mac knows, or one bringing the QR's secret; nobody else gets further.
        let known = self.0.pairing.is_paired(&phone);
        let Some(permit) = self.0.handshakes.enter(phone, known) else {
            eprintln!("[{who}] refused: too many handshakes");
            conn.close(2u32.into(), b"busy");
            return Ok(());
        };
        let hello = tokio::time::timeout(permit.wait, async {
            let (send, mut recv) = conn.accept_bi().await.ok()?;
            Some((send, read_hello(&mut recv).await))
        });
        let Ok(Some((send, hello))) = hello.await else {
            conn.close(1u32.into(), b"no hello");
            return Ok(());
        };
        let admitted = match hello {
            Ok(Request::Hello { secret }) => {
                let pairing = self.0.pairing.clone();
                blocking(move || pairing.admit(&phone, secret.as_deref())).await.unwrap_or(false)
            }
            _ => false,
        };
        let _ = reply(send, if admitted { Reply::Ok } else { Reply::Unpaired }).await;
        drop(permit);
        if !admitted {
            eprintln!("[{who}] refused: not paired");
            conn.close(1u32.into(), b"not paired");
            return Ok(());
        }
        eprintln!("[{who}] connected");
        crate::agent_models::warm();
        // Forgotten (`mau forget`) while a stream stays open: hang up. Still here: when it was
        // last seen is kept now and then (`Pairing::touch` writes at most hourly).
        {
            let (conn, pairing) = (conn.clone(), self.0.pairing.clone());
            tokio::spawn(async move {
                let mut touched: Option<std::time::Instant> = None;
                while conn.close_reason().is_none() {
                    if touched.is_none_or(|t| t.elapsed() >= SEEN_CHECK) {
                        touched = Some(std::time::Instant::now());
                        let pairing = pairing.clone();
                        let _ = blocking(move || pairing.touch(&phone)).await;
                    }
                    tokio::time::sleep(FORGOTTEN_CHECK).await;
                    if !pairing.is_paired(&phone) {
                        eprintln!("[{}] forgotten, closing", phone.fmt_short());
                        conn.close(1u32.into(), b"not paired");
                    }
                }
            });
        }
        mau_core::spawn_direct_path_keeper(self.0.endpoint.clone(), self.0.relay.clone(), conn.clone(), false);
        let id = phone;
        let phone = phone.to_string();
        while let Ok((send, recv)) = conn.accept_bi().await {
            // Forgotten since the last request: not one more.
            if !self.0.pairing.is_paired(&id) {
                eprintln!("[{who}] forgotten, closing");
                conn.close(1u32.into(), b"not paired");
                break;
            }
            let (server, phone) = (self.0.clone(), phone.clone());
            tokio::spawn(async move {
                if let Err(e) = handle(server, &phone, send, recv).await {
                    eprintln!("request failed: {e:#}");
                }
            });
        }
        eprintln!("[{who}] disconnected");
        Ok(())
    }
}

/// The first frame of a connection, read with a small limit (`HELLO_MAX`) rather than the
/// protocol's: the caller is not known yet.
async fn read_hello(r: &mut (impl tokio::io::AsyncRead + Unpin)) -> Result<Request> {
    use tokio::io::AsyncReadExt;
    let mut len = [0u8; 4];
    r.read_exact(&mut len).await?;
    let len = u32::from_be_bytes(len) as usize;
    anyhow::ensure!(len <= HELLO_MAX, "first frame too large: {len}");
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).await?;
    Ok(serde_json::from_slice(&body)?)
}

/// Where pictures for the phone may come from: the sessions' folders, uploads, and the
/// folders Claude and Codex keep their files and temporary files in. A picture elsewhere is
/// served only when a session's transcript names it (`image_path`).
fn image_roots(server: &Server) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = server.reg.list.borrow().iter().map(|s| PathBuf::from(&s.info.cwd)).collect();
    roots.extend([
        crate::paths::uploads_dir(),
        crate::paths::claude_home(),
        crate::paths::codex_home(),
        crate::meta::claude_tmp(),
        transcript::claude_projects(),
        transcript::codex_sessions(),
        std::env::temp_dir(),
    ]);
    // A session started at / would let everything through.
    roots.retain(|r| r.is_absolute() && r.parent().is_some());
    roots
}

/// The live sessions' transcripts.
fn live_transcripts(server: &Server) -> Vec<PathBuf> {
    server.reg.list.borrow().iter().filter_map(|s| s.transcript.as_ref().map(|(p, _)| p.clone())).collect()
}

/// A picture the phone may fetch (it asks for the ones an agent's message names): an
/// absolute path to an image file of a sensible size, under one of `roots` or named in one
/// of `transcripts`. Links are resolved first, and the file must look like a picture
/// inside too, so a link called "x.png" gets nothing else out. Touches the file system.
fn image_path(path: &str, roots: &[PathBuf], transcripts: &[PathBuf]) -> Result<PathBuf> {
    const EXT: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "heic"];
    let picture = |p: &Path| p.extension().and_then(|e| e.to_str()).is_some_and(|e| EXT.contains(&e.to_ascii_lowercase().as_str()));
    let named = PathBuf::from(path);
    anyhow::ensure!(named.is_absolute() && picture(&named), "not a picture: {path}");
    let real = named.canonicalize().map_err(|e| files::open_error(e, path))?;
    let meta = std::fs::metadata(&real).map_err(|e| files::open_error(e, path))?;
    anyhow::ensure!(picture(&real) && meta.is_file() && meta.len() <= 30 << 20, "not a picture: {path}");
    let under_root = roots.iter().filter_map(|r| r.canonicalize().ok()).any(|r| real.starts_with(r));
    anyhow::ensure!(under_root || transcripts.iter().any(|t| mentions(t, path)), "not a picture the agents showed: {path}");
    // A picture macOS keeps out (in Documents, say) is not to be taken for something else.
    drop(std::fs::File::open(&real).map_err(|e| files::open_error(e, path))?);
    anyhow::ensure!(looks_like_image(&real), "not a picture: {path}");
    Ok(real)
}

/// Whether the file starts the way PNG, JPEG, GIF, WebP and HEIC files do.
fn looks_like_image(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 12];
    let Ok(n) = std::fs::File::open(path).and_then(|mut f| f.read(&mut head)) else { return false };
    let head = &head[..n];
    head.starts_with(b"\x89PNG")
        || head.starts_with(&[0xff, 0xd8, 0xff])
        || head.starts_with(b"GIF8")
        || (head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP"))
        || head.get(4..8) == Some(b"ftyp")
}

/// Whether `file` has `text` in it anywhere (read a megabyte at a time).
pub(crate) fn mentions(file: &Path, text: &str) -> bool {
    use std::io::Read;
    let needle = text.as_bytes();
    let Ok(mut f) = std::fs::File::open(file) else { return false };
    if needle.is_empty() {
        return false;
    }
    let mut buf = vec![0u8; 1 << 20];
    // The end of the last read is kept, for a match across two reads.
    let mut kept = 0;
    loop {
        let Ok(n) = f.read(&mut buf[kept..]) else { return false };
        if n == 0 {
            return false;
        }
        let have = kept + n;
        if memchr::memmem::find(&buf[..have], needle).is_some() {
            return true;
        }
        kept = (needle.len() - 1).min(have);
        buf.copy_within(have - kept..have, 0);
    }
}

/// `Reply::Ok`, then the file's bytes from `offset` to the end of the stream.
async fn send_file(path: Result<std::path::PathBuf>, offset: u64, mut send: SendStream) -> Result<()> {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let file = match path {
        Ok(p) => tokio::fs::File::open(p).await.map_err(anyhow::Error::from),
        Err(e) => Err(e),
    };
    let mut file = match file {
        Ok(f) => f,
        Err(e) => return reply(send, Reply::Err { message: format!("{e:#}") }).await,
    };
    file.seek(std::io::SeekFrom::Start(offset)).await?;
    proto::write(&mut send, &Reply::Ok).await?;
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        send.write_all(&buf[..n]).await?;
    }
    send.finish()?;
    let _ = tokio::time::timeout(Duration::from_secs(30), send.stopped()).await;
    Ok(())
}

/// What session `id` (a subagent's: "<session>#<agent>") may hand out: files named in its
/// transcripts, relative ones in its folder. A session that is gone: absolute paths any live
/// session's transcript names.
async fn file_scope(server: &Server, id: &str) -> files::Scope {
    let (parent, agent) = match id.split_once('#') {
        Some((p, a)) => (p, Some(a)),
        None => (id, None),
    };
    let Some(s) = server.reg.get(parent) else { return files::Scope::new(None, live_transcripts(server)) };
    let mut transcripts: Vec<PathBuf> = s.transcript.map(|(p, _)| p).into_iter().collect();
    if let Some(agent) = agent
        && let Some((p, _)) = subagent_path(server, parent, agent).await
    {
        transcripts.push(p);
    }
    files::Scope::new(Some(PathBuf::from(s.info.cwd)), transcripts)
}

/// `Reply::File`, then the file's bytes unless the phone's copy is current (`have`). No more
/// than the size announced goes, should the file grow meanwhile.
async fn send_agent_file(found: Result<(PathBuf, proto::RemoteFile)>, have: Option<i64>, mut send: SendStream) -> Result<()> {
    use tokio::io::AsyncReadExt;
    let opened = match found {
        Ok((path, file)) => tokio::fs::File::open(&path).await.map(|f| (f, file)).map_err(|e| files::open_error(e, &path.to_string_lossy())),
        Err(e) => Err(e),
    };
    let (f, file) = match opened {
        Ok(x) => x,
        Err(e) => return reply(send, Reply::Err { message: format!("{e:#}") }).await,
    };
    let (size, current) = (file.size, have == Some(file.modified_ms));
    proto::write(&mut send, &Reply::File { file }).await?;
    if !current {
        let mut f = f.take(size);
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            let n = f.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            send.write_all(&buf[..n]).await?;
        }
    }
    send.finish()?;
    let _ = tokio::time::timeout(Duration::from_secs(30), send.stopped()).await;
    Ok(())
}

async fn reply(mut send: SendStream, r: Reply) -> Result<()> {
    proto::write(&mut send, &r).await?;
    send.finish()?;
    // Let the frame reach the phone before the stream is dropped.
    let _ = tokio::time::timeout(Duration::from_secs(5), send.stopped()).await;
    Ok(())
}

/// Runs blocking work (file reads) off the async runtime.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| anyhow!("{e}"))
}

/// One request from `phone` (its endpoint id): a stream of events, a file, or one reply.
async fn handle(server: Arc<Server>, phone: &str, send: SendStream, mut recv: RecvStream) -> Result<()> {
    let req: Request = proto::read(&mut recv).await?.ok_or_else(|| anyhow!("empty request"))?;
    match req {
        Request::WatchSessions => watch_sessions(server, send, recv).await,
        Request::Watch { id, chat_from, chat_key } => watch(server, id, chat_from, chat_key, send, recv).await,
        Request::ModelFile { name, path, offset } => send_file(server.models.checked(&name, &path).await, offset, send).await,
        Request::Image { path } => {
            let (roots, transcripts) = (image_roots(&server), live_transcripts(&server));
            send_file(blocking(move || image_path(&path, &roots, &transcripts)).await.and_then(|r| r), 0, send).await
        }
        Request::File { id, path, have } => {
            let scope = file_scope(&server, &id).await;
            send_agent_file(blocking(move || files::find(&path, &scope)).await.and_then(|r| r), have, send).await
        }
        Request::Transcribe { size, languages } => transcribe(&server, size, languages, send, recv).await,
        req => {
            let r = one_reply(&server, phone, req, &mut recv).await;
            reply(send, r).await
        }
    }
}

/// A request answered with one `Reply` (some read a file from the stream first).
async fn one_reply(server: &Server, phone: &str, req: Request, recv: &mut RecvStream) -> Reply {
    match req {
        Request::Ping => Reply::Pong,
        // Already admitted (see `accept`); a repeat is harmless.
        Request::Hello { .. } => Reply::Ok,
        Request::Model { name } => reply_with(server.models.info(&name), |info| Reply::Model { info }),
        Request::FileInfo { id, path } => {
            let scope = file_scope(server, &id).await;
            let found = blocking(move || files::find(&path, &scope)).await.and_then(|r| r);
            reply_with(found, |(_, file)| Reply::File { file })
        }
        Request::SetMode { id, mode } => to_reply(set_mode(server, &id, &mode).await),
        Request::SetRelay { relay } => to_reply(set_relay(&server, relay).await),
        Request::Complete { id, word } => reply_with(complete(server, &id, word).await, |items| Reply::Completions { items }),
        Request::TaskOutput { path } => reply_with(task_output(path).await, |text| Reply::Output { text }),
        Request::Item { id, idx } => match full_item(server, &id, idx).await {
            Some(item) => Reply::Item { item },
            None => Reply::Err { message: "no such item".into() },
        },
        // Typed long ago (offline, say): an old command must not land now. Refused before it
        // counts as delivered, so a retry is refused as well.
        Request::Send { age_ms, .. } if age_ms > proto::SEND_MAX_AGE_MS => {
            Reply::Err { message: "The message is too old to send".into() }
        }
        Request::Send { id, text, submit, msg_id, .. } => {
            // Counted as delivered only once it was, so a retry after a failure still sends.
            let deliver = || async {
                server.push.from_phone(&id);
                send_message(server, &id, &text, submit).await
            };
            to_reply(once(&server.sent, msg_id, 2000, deliver).await)
        }
        Request::Key { id, key } => {
            server.push.from_phone(&id);
            to_reply(press(server, &id, &key).await)
        }
        Request::Recent => Reply::Recent { list: recent(server).await },
        Request::AgentModels => Reply::AgentModels { list: crate::agent_models::list(Duration::from_secs(40), server.reg.backends.codex_app.is_some()).await },
        Request::Capabilities => Reply::Capabilities { capabilities: crate::capabilities::get(server.reg.backends.codex_app.is_some()).await },
        Request::NewSession { agent, cwd, prompt, resume, token, space, model, holder, space_name } => {
            // One start per token: a retry waits for the first try and gets its session.
            let creation = token.clone();
            let start = || new_session(server, &agent, &cwd, prompt.clone(), resume.clone(), space.clone(), model.clone(), creation.clone(), holder.clone(), space_name.clone());
            let r = match token {
                Some(t) => {
                    let kept = || async { Ok(start().await.map_err(|e| format!("{e:#}"))) };
                    once(&server.created, t, 32, kept).await.and_then(|r| r.map_err(|e| anyhow!(e)))
                }
                None => start().await,
            };
            // The token may refer to a previous attempt. Never confirm a Desktop ID
            // that cannot be watched or sent to, even on a retry after a lost reply.
            let r = r.and_then(|id| {
                if id.starts_with("codex-app:") && server.reg.backends.codex_app.as_ref().and_then(|app| app.thread(&id)).is_none() {
                    anyhow::bail!(crate::codex_app::UNCONFIRMED_START);
                }
                Ok(id)
            });
            reply_with(r, |id| {
                server.push.from_phone(&id);
                Reply::Created { id }
            })
        }
        Request::Folders => Reply::Folders { list: folders(server).await },
        Request::Spaces => {
            let (list, starts, makes) = places(server).await;
            Reply::Spaces { list, starts: Some(starts), makes: Some(makes) }
        }
        Request::Dir { path } => reply_with(blocking(move || list_dir(&path)).await.and_then(|r| r), |dir| Reply::Dir { dir }),
        Request::RegisterPush { token, env, key } => {
            server.push.register(Device { token, env, key, phone: Some(phone.to_string()) });
            Reply::Ok
        }
        Request::Leave => {
            // Only this phone: the one on this connection. Its pushes stop at the next one
            // (`Push` drops devices of phones no longer paired).
            match server.pairing.forget(&phone.to_string()) {
                Ok(gone) if !gone.is_empty() => {
                    eprintln!("[{}] left", &phone.to_string()[..10]);
                    Reply::Ok
                }
                Ok(_) => Reply::Ok,
                Err(e) => Reply::Err { message: format!("{e:#}") },
            }
        }
        Request::RegisterLive { token, env, start, key } => {
            server.push.register_live(Device { token, env, key, phone: Some(phone.to_string()) }, start);
            Reply::Ok
        }
        Request::Answer { id, key, question } => {
            server.push.from_phone(&id);
            to_reply(answer(server, &id, &key, question.as_deref()).await)
        }
        Request::AnswerForm { id, answers, request_id } => {
            server.push.from_phone(&id);
            to_reply(answer_form(server, &id, &answers, request_id.as_deref()).await)
        }
        Request::Rename { id, title } => to_reply(rename(server, &id, &title).await),
        Request::Close { id } => to_reply(async { server.reg.backends.close(&session(server, &id)?).await }.await),
        Request::Upload { name, size } => reply_with(upload(&name, size, recv).await, |path| Reply::Uploaded { path }),
        Request::Dictation { id, at, text, engine, size } => to_reply(keep_dictation(&id, at, &text, &engine, size, recv).await),
        // Answered in `handle`.
        Request::WatchSessions | Request::Watch { .. } | Request::ModelFile { .. } | Request::Image { .. } | Request::File { .. } | Request::Transcribe { .. } => {
            Reply::Err { message: "not a one-reply request".into() }
        }
    }
}

/// "/" suggests the agent's commands, "@" the project's files.
async fn complete(server: &Server, id: &str, word: String) -> Result<Vec<proto::Completion>> {
    let s = server.reg.get(id).ok_or_else(|| anyhow!("no such session"))?;
    let (agent, cwd, remote) = (s.info.agent, s.info.cwd, s.backend == sessions::Backend::CodexApp);
    let items = blocking(move || match word.chars().next() {
        Some('/') => crate::complete::slash(&agent, &cwd, &word[1..]),
        Some('@') => crate::complete::files(&cwd, &word[1..]),
        _ => vec![],
    })
    .await
    .unwrap_or_default();
    Ok(if remote {
        items.into_iter().filter(|c| c.insert.starts_with("/model")).collect()
    } else {
        items
    })
}

/// The end of a background task's output (Claude's own files only).
async fn task_output(path: String) -> Result<String> {
    blocking(move || match crate::meta::task_output_path(&path) {
        Some(p) => crate::meta::tail_text(&p, 24 * 1024).map_err(|e| anyhow!("{path}: {e}")),
        None => Err(anyhow!("not a task output: {path}")),
    })
    .await?
}

/// Past conversations to pick up. What runs now is not "past": the transcripts the panes have
/// open are left out.
async fn recent(server: &Server) -> Vec<proto::PastSession> {
    let open: std::collections::HashSet<String> = server
        .reg
        .list
        .borrow()
        .iter()
        .filter_map(|s| s.transcript.as_ref().map(|(p, _)| sessions::transcript_stem(p)))
        .collect();
    let desktop = server.reg.backends.codex_app.is_some();
    let list = blocking(move || transcript::recent(80, desktop)).await.unwrap_or_default();
    list.into_iter().filter(|p| !open.iter().any(|o| o.ends_with(&p.id))).take(40).collect()
}

/// Folders sessions ran in lately, the live ones first.
async fn folders(server: &Server) -> Vec<String> {
    let live: Vec<(i64, String)> = server.reg.list.borrow().iter().map(|s| (s.info.activity_ms, s.info.cwd.clone())).collect();
    blocking(move || sessions::folders(live)).await.unwrap_or_default()
}

/// Herdr TUI's spaces, then Herdr GUI's; none without either.
/// The spaces in sidebar order, Herdr TUI's then Herdr GUI's, and the holders a new session can
/// start in now (`Places::starts`).
async fn places(server: &Server) -> (Vec<proto::Space>, Vec<String>, Vec<String>) {
    let tmux_only = tmux_only();
    let (mut starts, mut makes) = (vec![], vec![]);
    let mut list = match &server.reg.backends.herdr {
        Some(h) if !tmux_only && h.running().await => {
            starts.push(sessions::Backend::Herdr.name().to_string());
            makes.push(sessions::Backend::Herdr.name().to_string());
            h.spaces().await
        }
        _ => vec![],
    };
    if let Some(core) = server.reg.backends.herdr_gui.as_ref().filter(|_| !tmux_only) {
        // Its last layout is kept while the core is away: ask the core itself first.
        if core.terminals().await.is_ok() {
            let after = list.iter().map(|s| s.number).max().unwrap_or(0);
            let gui = core.spaces(after).await;
            // Only its window makes a space; a tab in one it has needs the core alone.
            let window = core.window_open().await;
            if window {
                makes.push(sessions::Backend::HerdrGui.name().to_string());
            }
            if window || !gui.is_empty() {
                starts.push(sessions::Backend::HerdrGui.name().to_string());
                list.extend(gui);
            }
        }
    }
    if server.reg.backends.tmux.installed().await {
        starts.push(sessions::Backend::Tmux.name().to_string());
    }
    (list, starts, makes)
}

/// MAU_BACKEND=tmux: every session in tmux, Herdr left alone.
fn tmux_only() -> bool {
    std::env::var("MAU_BACKEND").as_deref() == Ok("tmux")
}

/// The Herdr GUI space a new session opens in, or None for Herdr TUI or tmux: the space asked
/// for when it is one of the app's; else the app's space that already works in `cwd`; else,
/// when Herdr TUI is not running, the app's first space.
async fn gui_space(server: &Server, space: Option<&str>, cwd: &str, tui_running: bool) -> Option<String> {
    let core = server.reg.backends.herdr_gui.as_ref()?;
    let spaces = core.layout().await.spaces;
    match space {
        Some(id) if spaces.iter().any(|s| s.id == id) => return Some(id.to_string()),
        // A Herdr TUI space, or a new one there.
        Some(_) if tui_running => return None,
        _ => {}
    }
    if let Some(found) = core.space_for(cwd).await.filter(|id| spaces.iter().any(|s| s.id == *id)) {
        return Some(found);
    }
    if tui_running { None } else { spaces.first().map(|s| s.id.clone()) }
}

fn reply_with<T>(r: Result<T>, ok: impl FnOnce(T) -> Reply) -> Reply {
    match r {
        Ok(v) => ok(v),
        Err(e) => Reply::Err { message: format!("{e:#}") },
    }
}

/// Moves the host to `relay` (`None`: ours) once it can reach it; it hangs up right after
/// answering (see `crate::start`). Ours: the first of our relays that lets it in, and a host on
/// any of them stays where it is.
async fn set_relay(server: &Server, relay: Option<mau_core::Relay>) -> Result<()> {
    let target = match &relay {
        Some(r) if !server.ours.contains(r) => mau_core::Relay { url: mau_core::relay_address(&r.url)?.to_string(), token: r.token.clone().filter(|t| !t.trim().is_empty()) },
        _ => server.ours.first(),
    };
    if server.ours.same_place(&target, &server.relay) {
        return Ok(());
    }
    let target = if server.ours.contains(&target) {
        crate::relay::first_reachable(server.ours.list()).await.context("the host cannot reach this relay")?
    } else {
        mau_core::check_relay(&target, mau_core::RELAY_CHECK).await.context("the host cannot reach this relay")?;
        target
    };
    let config = server.config.clone();
    let keep = (!server.ours.contains(&target)).then(|| target.clone());
    blocking(move || crate::relay::save(&config, keep.as_ref())).await??;
    eprintln!("a phone moved the host to the relay {}", crate::relay::describe(&target));
    server.moves.send_replace(target);
    Ok(())
}

fn to_reply(r: Result<()>) -> Reply {
    reply_with(r, |()| Reply::Ok)
}

fn session(server: &Server, id: &str) -> Result<Session> {
    server.reg.get(id).ok_or_else(|| anyhow!("session {id} not found"))
}

/// Your message to the agent.
async fn send_message(server: &Server, id: &str, text: &str, submit: bool) -> Result<()> {
    let s = session(server, id)?;
    if s.backend == sessions::Backend::CodexApp {
        return server.reg.backends.send_text(&s, text, submit).await;
    }
    // A paste followed by Enter would accept the selected trust choice.
    if s.info.agent == "agy" {
        let lines = screen::parse(&server.reg.backends.screen(&s, SCREEN).await?);
        anyhow::ensure!(!lines.is_empty(), "The agent is not ready");
        anyhow::ensure!(s.info.status != Status::Blocked && screen::read_agent(&lines, "", "agy").status != Status::Blocked,
            "The agent waits for an answer first");
    }
    // An agent that asked without stopping (Codex): your message is the answer it waits for.
    if kind_of(&s).is_some_and(Kind::message_answers_question) && submit && ask(server, &s).await.is_some() {
        return server.reg.backends.type_in(&s, text).await;
    }
    // A message typed while Claude's question form is open would land in the form's answer
    // field: close the form first, so the message reaches the agent as a message.
    if ask(server, &s).await.is_some() {
        press(server, id, "Escape").await?;
        let started = Instant::now();
        while ask(server, &s).await.is_some() {
            anyhow::ensure!(started.elapsed() < Duration::from_secs(4), "The agent still waits for answers to its questions");
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    // Only tidying: a box that could not be emptied still gets the message.
    if submit && let Err(e) = clear_input(server, &s).await {
        eprintln!("clear input: {e:#}");
    }
    send_text(server, id, text, submit).await
}

/// Empties the agent's input box, so your message goes as itself: after Stop, Claude Code puts
/// the stopped prompt back there (Oh My Pi the messages queued for the stopped turn), and what
/// is typed next would be joined to it. Text typed at the Mac goes too: Claude Code keeps the
/// presses together and gives it all back with Ctrl+Y.
async fn clear_input(server: &Server, s: &Session) -> Result<()> {
    let Some(marker) = kind_of(s).or_else(|| Kind::of(&s.info.agent)).and_then(Kind::input_box) else {
        return Ok(());
    };
    let screen = screen_now(server, s).await;
    // A dialog has the keys: no box to empty.
    if screen::read_agent(&screen, "", &s.info.agent).status == Status::Blocked {
        return Ok(());
    }
    let lines: Vec<String> = screen.iter().map(Line::text).collect();
    server.reg.backends.kill_rows(s, crate::agent::clear_input_keys(&lines, marker)).await?;
    // The keys before the text, as typed.
    tokio::time::sleep(Duration::from_millis(60)).await;
    Ok(())
}

/// The question form the session's transcript waits on (Claude's), as of now.
async fn ask(server: &Server, s: &Session) -> Option<proto::QuestionForm> {
    if s.backend == sessions::Backend::CodexApp {
        return s.form.clone();
    }
    let (path, kind) = s.transcript.as_ref()?;
    server.reg.transcripts.read(path, *kind, false, |t| t.ask().cloned()).await
}

/// What a pane's screen says right now.
async fn screen_now(server: &Server, s: &Session) -> Vec<Line> {
    screen::parse(&server.reg.backends.screen(s, SCREEN).await.unwrap_or_default())
}

/// Shift+Tab through Claude's permission modes until its footer shows `mode`.
async fn set_mode(server: &Server, id: &str, mode: &str) -> Result<()> {
    anyhow::ensure!(["default", "acceptEdits", "plan", "auto", "bypass"].contains(&mode), "unknown mode {mode}");
    let s = session(server, id)?;
    for _ in 0..6 {
        if screen::mode(&screen_now(server, &s).await).as_deref() == Some(mode) {
            return Ok(());
        }
        press(server, id, "BTab").await?;
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    anyhow::bail!("Claude does not offer this mode here")
}

/// Pastes text into the pane, whatever it shows.
async fn send_text(server: &Server, id: &str, text: &str, submit: bool) -> Result<()> {
    server.reg.backends.send_text(&session(server, id)?, text, submit).await
}

async fn press(server: &Server, id: &str, key: &str) -> Result<()> {
    server.reg.backends.key(&session(server, id)?, key).await
}

/// Presses `key` only while the agent still asks `question`: an answer tapped on an old
/// notification must not land on a newer question. Checked against the screen as it is now,
/// not as the last scan saw it.
async fn answer(server: &Server, id: &str, key: &str, question: Option<&str>) -> Result<()> {
    let s = session(server, id)?;
    anyhow::ensure!(s.info.status == Status::Blocked, "The agent no longer waits for an answer");
    if s.backend == sessions::Backend::CodexApp {
        let app = server.reg.backends.codex_app.as_ref().ok_or_else(|| anyhow!("Codex app is not connected"))?;
        return app.answer(&s.pane, key, question).await;
    }
    let mut lines = screen_now(server, &s).await;
    screen::drop_side_panel(&mut lines);
    let fresh = screen::read_agent(&lines, "", &s.info.agent);
    if s.info.agent == "agy" {
        anyhow::ensure!(!fresh.choices.is_empty() && question.is_some(), "The question has changed");
    }
    // The screen shows the choices; a form that only the transcript knows has none.
    anyhow::ensure!(!fresh.choices.is_empty() || s.choices.is_empty(), "The agent no longer waits for an answer");
    if let (Some(want), Some(now)) = (question, fresh.question.as_ref().or(s.question.as_ref())) {
        anyhow::ensure!(crate::push::norm(want) == crate::push::norm(now), "The question has changed");
    }
    let choices = fresh.choices;
    anyhow::ensure!(choices.is_empty() || choices.iter().any(|c| c.key == key), "No such choice");
    // One key cannot fill in a form of several questions.
    if let Some(form) = ask(server, &s).await {
        anyhow::ensure!(form.questions.len() == 1 && !form.questions[0].multi, "Answer this one in the app");
    }
    // A plain yes or no to a permission prompt goes to Claude through its waiting hook rather
    // than as keys, when the hook is the one for the prompt on screen; the other choices
    // (allow always, switch modes) are still keys.
    let claude = s.transcript.as_ref().filter(|(_, k)| *k == Kind::Claude).and_then(|(p, _)| p.file_stem()).map(|id| id.to_string_lossy().into_owned());
    let label = choices.iter().find(|c| c.key == key).map(|c| c.label.as_str());
    if let (Some(claude), Some(allow)) = (claude, label.and_then(crate::hooks::plain_answer))
        && let Some(pending) = crate::hooks::ask_on_screen(&claude, &lines)
    {
        // Not taken: the prompt was answered at the Mac meanwhile. No keys then: the screen
        // may show the next prompt by now.
        anyhow::ensure!(crate::hooks::answer(&claude, &pending, allow, Duration::from_secs(2)).await, "The agent no longer waits for an answer");
        return Ok(());
    }
    match ChoiceKey::parse(key) {
        // A picker without numbers: walk the cursor to the option, then Enter.
        Some(ChoiceKey::Cursor(n)) => {
            let (step, count) = cursor_walk(n, &choices)?;
            for _ in 0..count {
                press(server, id, step).await?;
                tokio::time::sleep(Duration::from_millis(120)).await;
            }
            if s.info.agent == "agy" && count > 0 {
                let check = screen::read_agent(&screen_now(server, &s).await, "", "agy");
                anyhow::ensure!(check.question == fresh.question && check.choices.iter().any(|c| c.selected && c.key == key), "The question has changed");
            }
            press(server, id, "Enter").await
        }
        _ => press(server, id, key).await,
    }
}

/// The longest picker walked without seeing its rows.
const CURSOR_MAX: usize = 9;

/// The key and the number of presses that take the cursor to row `n` (from 1) of a picker:
/// a row the screen shows, or one of the first `CURSOR_MAX` when it shows none.
fn cursor_walk(n: usize, choices: &[Choice]) -> Result<(&'static str, usize)> {
    let rows = if choices.is_empty() { CURSOR_MAX } else { choices.len() };
    anyhow::ensure!((1..=rows).contains(&n), "No such choice");
    let at = choices.iter().position(|c| c.selected).map_or(1, |i| i + 1);
    Ok((if n > at { "Down" } else { "Up" }, n.abs_diff(at)))
}

/// Drives Claude's question form the way you would: per question a digit picks an option
/// (and moves on), digits toggle options of a multiple-choice question and → moves on, own
/// text goes into "Type something"; then "1" on the review tab submits.
async fn answer_form(server: &Server, id: &str, answers: &[proto::FormAnswer], request_id: Option<&str>) -> Result<()> {
    let s = session(server, id)?;
    anyhow::ensure!(s.info.status == Status::Blocked, "The agent no longer waits for an answer");
    anyhow::ensure!(request_id.is_none() || s.info.agent == "agy", "The question has changed");
    if s.backend == sessions::Backend::CodexApp {
        let app = server.reg.backends.codex_app.as_ref().ok_or_else(|| anyhow!("Codex app is not connected"))?;
        return app.answer_form(&s.pane, answers).await;
    }
    let form = ask(server, &s).await.ok_or_else(|| anyhow!("The question has changed"))?;
    anyhow::ensure!(form.request_id.as_deref() == request_id, "The question has changed");
    anyhow::ensure!(answers.len() == form.questions.len(), "The question has changed");
    for (q, a) in form.questions.iter().zip(answers) {
        let n = q.options.len() as u32;
        let text = a.text.as_deref().map(str::trim).filter(|t| !t.is_empty());
        anyhow::ensure!(a.picks.iter().all(|p| (1..=n).contains(p)), "No such option");
        anyhow::ensure!(q.multi || text.is_some() || a.picks.len() == 1, "Pick one option");
        anyhow::ensure!(!q.multi || !a.picks.is_empty() || (s.info.agent == "agy" && text.is_some()), "Pick at least one option");
    }
    match kind_of(&s).map_or(FormInput::Keys, Kind::form_input) {
        FormInput::Agy => crate::agy::answer(&server.reg, &s, &form, answers).await,
        FormInput::Message => answer_by_message(server, &s, &form, answers).await,
        FormInput::Cursor => answer_by_cursor(server, id, &form, answers).await,
        FormInput::Keys => answer_by_keys(server, id, &form, answers).await,
    }
}

/// The agent that wrote the session's transcript, when we read one.
fn kind_of(s: &Session) -> Option<Kind> {
    s.transcript.as_ref().map(|(_, k)| *k)
}

/// Codex: the answers as the message it waits for.
async fn answer_by_message(server: &Server, s: &Session, form: &proto::QuestionForm, answers: &[proto::FormAnswer]) -> Result<()> {
    let said: Vec<String> = form
        .questions
        .iter()
        .zip(answers)
        .map(|(q, a)| {
            let mut parts: Vec<String> = a.picks.iter().filter_map(|p| q.options.get(*p as usize - 1)).map(|o| o.label.clone()).collect();
            if let Some(t) = a.text.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
                parts.push(t.to_string());
            }
            parts.join(", ")
        })
        .collect();
    server.reg.backends.type_in(s, &crate::transcript::codex::async_reply(form, &said)).await
}

/// Oh My Pi: one tab per question, each a list of its options and "Other" last. The cursor
/// starts on the recommended option, so each walk starts from the top. Enter picks an option
/// (and moves on), Space toggles one of a multiple choice and Enter there moves on, Enter on
/// "Other" asks for words. Several questions, or own words in a lone multiple choice, end on
/// a review tab that Enter submits.
async fn answer_by_cursor(server: &Server, id: &str, form: &proto::QuestionForm, answers: &[proto::FormAnswer]) -> Result<()> {
    let pause = || tokio::time::sleep(Duration::from_millis(350));
    let walk = |rows: usize, to: usize| async move {
        for _ in 0..rows {
            press(server, id, "Up").await?;
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
        for _ in 0..to {
            press(server, id, "Down").await?;
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
        Ok::<(), anyhow::Error>(())
    };
    let mut review = form.questions.len() > 1;
    for (q, a) in form.questions.iter().zip(answers) {
        let rows = q.options.len() + 1;
        let other = q.options.len();
        let text = a.text.as_deref().map(str::trim).filter(|t| !t.is_empty());
        if q.multi {
            for p in &a.picks {
                walk(rows, *p as usize - 1).await?;
                press(server, id, " ").await?;
                pause().await;
            }
        }
        match text {
            Some(t) => {
                walk(rows, other).await?;
                press(server, id, "Enter").await?;
                pause().await;
                send_text(server, id, t, false).await?;
                pause().await;
                press(server, id, "Enter").await?;
                review |= q.multi;
            }
            None if q.multi => {
                // Enter on an option (not "Other") moves on with what is ticked.
                walk(rows, 0).await?;
                press(server, id, "Enter").await?;
            }
            None => {
                walk(rows, a.picks[0] as usize - 1).await?;
                press(server, id, "Enter").await?;
            }
        }
        pause().await;
    }
    if review {
        press(server, id, "Enter").await?;
    }
    Ok(())
}

/// Claude Code: digits, own words in its last row, the review tab.
async fn answer_by_keys(server: &Server, id: &str, form: &proto::QuestionForm, answers: &[proto::FormAnswer]) -> Result<()> {
    let pause = || tokio::time::sleep(Duration::from_millis(350));
    for (q, a) in form.questions.iter().zip(answers) {
        let text = a.text.as_deref().map(str::trim).filter(|t| !t.is_empty());
        match (q.multi, text) {
            (false, Some(t)) => {
                press(server, id, &(q.options.len() + 1).to_string()).await?;
                pause().await;
                send_text(server, id, t, false).await?;
                pause().await;
                press(server, id, "Enter").await?;
            }
            (false, None) => press(server, id, &a.picks[0].to_string()).await?,
            (true, _) => {
                for p in &a.picks {
                    press(server, id, &p.to_string()).await?;
                    pause().await;
                }
                press(server, id, "Right").await?;
            }
        }
        pause().await;
    }
    // A form of several questions, or with a multiple-choice one, ends on a review tab.
    if form.questions.len() > 1 || form.questions.iter().any(|q| q.multi) {
        pause().await;
        press(server, id, "1").await?;
    }
    Ok(())
}

/// A folder only this user can read (0700), made when missing.
async fn private_dir(dir: &Path) -> Result<()> {
    tokio::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).await?;
    Ok(())
}

async fn upload(name: &str, size: u64, recv: &mut RecvStream) -> Result<String> {
    anyhow::ensure!(size <= proto::MAX_UPLOAD, "file too large");
    let dir = crate::paths::uploads_dir();
    private_dir(&dir).await?;
    let path = reserve_upload(&dir, name)?;
    if let Err(e) = receive(&path, size, recv).await {
        let _ = tokio::fs::remove_file(&path).await;
        return Err(e);
    }
    Ok(path.to_string_lossy().into_owned())
}

/// A new, empty file in `dir` for an upload called `name`: the time and a random part, so
/// two photos sent in the same second never land on one name. Made with `create_new`, so
/// nothing already there is overwritten. Touches the file system.
fn reserve_upload(dir: &Path, name: &str) -> Result<PathBuf> {
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    // Any kind of file; the extension only as letters and digits (and not ours for
    // unfinished ones).
    let ok = !ext.is_empty() && ext.len() <= 8 && ext != "part" && ext.chars().all(|c| c.is_ascii_alphanumeric());
    let ext = if ok { ext } else { "bin".into() };
    let stamp = local_stamp();
    for _ in 0..8 {
        let path = dir.join(format!("{stamp}-{}.{ext}", random_hex(4)?));
        match crate::paths::create_private(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    anyhow::bail!("no free name for the upload")
}

/// `bytes` random bytes as hex.
fn random_hex(bytes: usize) -> Result<String> {
    let mut buf = vec![0u8; bytes];
    crate::getrandom(&mut buf)?;
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
}

/// `size` bytes from the stream into `path`, which gets them only once they all arrived
/// (through "<path>.part", taken away when the transfer fails).
async fn receive(path: &Path, size: u64, recv: &mut RecvStream) -> Result<()> {
    use tokio::io::AsyncWriteExt;
    anyhow::ensure!(size <= proto::MAX_UPLOAD, "file too large");
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".part");
    let tmp = PathBuf::from(tmp);
    let copy = async {
        let mut out = tokio::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp).await?;
        let mut have = 0u64;
        while have < size {
            let Some(chunk) = recv.read_chunk(256 * 1024).await? else { break };
            have += chunk.len() as u64;
            anyhow::ensure!(have <= size, "more bytes than announced");
            out.write_all(&chunk).await?;
        }
        out.flush().await?;
        anyhow::ensure!(have == size, "upload cut short ({have} of {size} bytes)");
        tokio::fs::rename(&tmp, path).await?;
        Ok(())
    };
    let r = copy.await;
    if r.is_err() {
        let _ = tokio::fs::remove_file(&tmp).await;
    }
    r
}

/// How often a phone waiting for its text hears from us (`Reply::Preparing`,
/// `Reply::Transcribing`): well within its patience (`TRANSCRIBE_STALL` in the core).
const SPEECH_NEWS: Duration = Duration::from_secs(3);
/// The longest a take may stop arriving before it is given up.
const TAKE_STALL: Duration = Duration::from_secs(30);

/// A take turned into text (`Request::Transcribe`): read into memory, the model fetched if
/// need be and then run, with news for the phone every few seconds from the start. A phone
/// that goes away stops it. Nothing of the take or its text is written down or logged.
async fn transcribe(server: &Server, size: u64, languages: Vec<String>, mut send: SendStream, mut recv: RecvStream) -> Result<()> {
    use std::sync::atomic::Ordering;
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let work = async {
        // The whole take first: a phone cut off while it sends would think the host too old.
        let wav = with_news(&mut send, &stop, receive_take(size, &mut recv)).await?;
        if let Some(why) = crate::speech::unsupported() {
            anyhow::bail!("{why}");
        }
        let take = crate::speech::samples(&wav)?;
        drop(wav);
        let model = speech_model(server, &mut send).await?;
        proto::write(&mut send, &Reply::Transcribing).await?;
        with_news(&mut send, &stop, server.speech.transcribe(model, take, languages, stop.clone())).await
    };
    let r = work.await;
    // A take the phone gave up on is not answered (and not an error worth a line).
    if stop.load(Ordering::Relaxed) {
        return Ok(());
    }
    reply(send, reply_with(r, |heard| Reply::Heard { heard })).await
}

/// Runs `work`, telling the phone `Transcribing` every few seconds. A phone that no longer
/// listens sets `stop`, and `work` is dropped (a take that runs sees `stop` and ends).
async fn with_news<T>(send: &mut SendStream, stop: &std::sync::atomic::AtomicBool, work: impl std::future::Future<Output = Result<T>>) -> Result<T> {
    tokio::pin!(work);
    loop {
        tokio::select! {
            r = &mut work => return r,
            _ = tokio::time::sleep(SPEECH_NEWS) => {
                if proto::write(send, &Reply::Transcribing).await.is_err() {
                    stop.store(true, std::sync::atomic::Ordering::Relaxed);
                    anyhow::bail!("the phone went away");
                }
            }
        }
    }
}

/// The take's bytes, all of them (a few MB: 10 minutes are 19 MB). One that stops arriving
/// for `TAKE_STALL` is given up.
async fn receive_take(size: u64, recv: &mut (impl tokio::io::AsyncRead + Unpin)) -> Result<Vec<u8>> {
    use tokio::io::AsyncReadExt;
    anyhow::ensure!(size <= proto::MAX_TRANSCRIBE, "longer than 10 minutes");
    let mut wav = Vec::with_capacity(size as usize);
    // One byte more than announced, to tell a phone that sends too much.
    let mut body = recv.take(size + 1);
    loop {
        let Ok(read) = tokio::time::timeout(TAKE_STALL, body.read_buf(&mut wav)).await else {
            anyhow::bail!("take cut short ({} of {size} bytes)", wav.len());
        };
        if read? == 0 {
            break;
        }
    }
    anyhow::ensure!(wav.len() as u64 <= size, "more bytes than announced");
    anyhow::ensure!(wav.len() as u64 == size, "take cut short ({} of {size} bytes)", wav.len());
    Ok(wav)
}

/// Where the speech model is once the Mac has it, checked; meanwhile the phone hears how far
/// the download (or the check) is. A download that failed is said even when another request
/// for the model heard of it first (and started it again).
async fn speech_model(server: &Server, send: &mut SendStream) -> Result<PathBuf> {
    let name = crate::speech::MODEL;
    let mut first = None;
    loop {
        let info = server.models.info(name)?;
        if info.ready {
            return crate::models::Models::local(name, &info.files[0].path);
        }
        if let Some(e) = info.error {
            anyhow::bail!("speech model: {e}");
        }
        let (attempt, failed) = server.models.attempt(name);
        if *first.get_or_insert(attempt) != attempt {
            anyhow::bail!("speech model: {}", failed.as_deref().unwrap_or("the download failed"));
        }
        proto::write(send, &Reply::Preparing { done: info.done, total: info.total }).await?;
        tokio::time::sleep(SPEECH_NEWS).await;
    }
}

/// Dictations kept for training speech models: `<id>.wav` and a line per take in
/// `journal.jsonl` (id, at, text, engine, seconds). Private, like the uploads; never swept.
async fn keep_dictation(id: &str, at: i64, text: &str, engine: &str, size: u64, recv: &mut RecvStream) -> Result<()> {
    use tokio::io::AsyncWriteExt;
    anyhow::ensure!(!id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'), "bad id");
    let dir = crate::paths::dictations_dir();
    private_dir(&dir).await?;
    let wav = dir.join(format!("{id}.wav"));
    // A retry of one already kept.
    if tokio::fs::metadata(&wav).await.is_ok_and(|m| m.len() == size) {
        return Ok(());
    }
    // What a take cut short by a crash left.
    let _ = tokio::fs::remove_file(dir.join(format!("{id}.wav.part"))).await;
    receive(&wav, size, recv).await?;
    // 16 kHz mono 16-bit after a 44-byte header.
    let seconds = (size.saturating_sub(44) as f64 / 32_000.0 * 10.0).round() / 10.0;
    let line = serde_json::json!({ "id": id, "at": at, "text": text, "engine": engine, "seconds": seconds });
    let mut journal = tokio::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(dir.join("journal.jsonl")).await?;
    journal.write_all(format!("{line}\n").as_bytes()).await?;
    Ok(())
}

/// "20261106-142501" in local time, for file names.
fn local_stamp() -> String {
    let t: libc::time_t = (sessions::now_ms() / 1000) as libc::time_t;
    // SAFETY: localtime_r only writes the `tm` we give it; an all-zero `tm` is a valid value.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return sessions::now_ms().to_string();
    }
    format!("{:04}{:02}{:02}-{:02}{:02}{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec)
}

pub(crate) fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The agent's command line arguments for a new session.
fn agent_args(agent: &str, prompt: Option<String>, resume: Option<String>, model: Option<&str>) -> Result<Vec<String>> {
    let prompt = prompt.filter(|p| !p.trim().is_empty());
    // The model's flags go first: Codex takes its options before the `resume` subcommand.
    let mut args = crate::agent_models::flags(agent, model);
    let kind = Kind::of(agent);
    // Resuming: the agent's own way to pick a past conversation up.
    if let (Some(k), Some(id)) = (kind, resume) {
        args.extend(k.resume_args(&id)?);
    }
    // After "--": a prompt that starts with "-" is the prompt, not an option. Claude Code
    // (commander), Codex (clap) and Oh My Pi all read it so; for other agents such a prompt
    // is refused.
    if let Some(p) = prompt {
        if kind == Some(Kind::Agy) {
            // agy takes the initial prompt as a flag value. Keep leading dashes literal.
            args.push(format!("--prompt-interactive={p}"));
            return Ok(args);
        }
        if kind.is_some() {
            args.push("--".into());
        } else {
            anyhow::ensure!(!p.starts_with('-'), "A prompt for {agent} cannot start with \"-\"");
        }
        args.push(p);
    }
    Ok(args)
}

/// `holder`: where the phone asked for it (`Places::starts`, or "codex-app"); None: as before
/// it could ask, Herdr GUI's space when `space` is one of them or the folder works there, else
/// Herdr TUI when it runs, else tmux.
#[allow(clippy::too_many_arguments)]
async fn new_session(server: &Server, agent: &str, cwd: &str, prompt: Option<String>, resume: Option<String>, space: Option<String>, model: Option<String>, token: Option<String>, holder: Option<String>, space_name: Option<String>) -> Result<String> {
    anyhow::ensure!(sessions::KNOWN_AGENTS.contains(&agent), "unknown agent {agent}");
    anyhow::ensure!(std::path::Path::new(cwd).is_dir(), "no such folder: {cwd}");
    let holder = holder.as_deref();
    if agent == "codex-app" || holder == Some(sessions::Backend::CodexApp.name()) {
        anyhow::ensure!(matches!(agent, "codex" | "codex-app"), "the Codex app runs only Codex");
        let app = server.reg.backends.codex_app.as_ref().ok_or_else(|| anyhow!("Codex app is not connected"))?;
        // The Desktop catalog is available directly to Registry::get before a scan.
        return app.new_session(cwd, prompt, model, resume, token).await;
    }
    let args = agent_args(agent, prompt, resume, model.as_deref())?;
    let base = sessions::folder(cwd).chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect::<String>();
    let base = if base.is_empty() { "mau".to_string() } else { base };
    let tmux_only = tmux_only();
    let herdr_running = !tmux_only
        && match &server.reg.backends.herdr {
            Some(h) => h.running().await,
            None => false,
        };
    // In Herdr GUI: one of its spaces, or a new one.
    enum Gui {
        Space(String),
        New,
    }
    let (gui, use_herdr) = match holder {
        None if tmux_only => (None, false),
        None => (gui_space(server, space.as_deref(), cwd, herdr_running).await.map(Gui::Space), herdr_running),
        Some("herdr") => {
            anyhow::ensure!(herdr_running, "Herdr is not running");
            (None, true)
        }
        Some("herdr-gui") => {
            anyhow::ensure!(!tmux_only && server.reg.backends.herdr_gui.is_some(), "Herdr GUI is off on this computer");
            if space.as_deref() == Some(crate::herdr::NEW_SPACE) {
                (Some(Gui::New), false)
            } else {
                (Some(Gui::Space(gui_space(server, space.as_deref(), cwd, false).await.context("Herdr GUI has no space to open it in")?)), false)
            }
        }
        Some("tmux") => (None, false),
        Some(other) => anyhow::bail!("unknown holder {other}"),
    };
    let id = if let Some(gui) = gui {
        let core = server.reg.backends.herdr_gui.as_ref().unwrap();
        let mut argv = vec![agent.to_string()];
        // Codex's commands run outside the core when it uses its shared server.
        if agent == "codex" {
            argv.push("--no-daemon".into());
        }
        argv.extend(args);
        let address = match gui {
            Gui::Space(space) => core.new_session(argv, cwd, &space).await?,
            Gui::New => core.new_space(argv, cwd, space_name.as_deref()).await?,
        };
        format!("{}:{address}", sessions::Backend::HerdrGui.name())
    } else if use_herdr {
        let h = server.reg.backends.herdr.as_ref().unwrap();
        let name = herdr_name(&base, &short_id());
        let pane = h.new_session(agent, cwd, &name, args, space, space_name).await?;
        format!("herdr:{pane}")
    } else {
        let tmux = &server.reg.backends.tmux;
        let mut name = base.clone();
        let mut n = 2;
        while tmux.session_exists(&name).await {
            name = format!("{base}-{n}");
            n += 1;
        }
        // MAU_AGENT_COMMAND replaces the agent binary (tests run a fake agent).
        let mut cmd = std::env::var("MAU_AGENT_COMMAND").unwrap_or_else(|_| agent.to_string());
        for a in &args {
            cmd = format!("{cmd} {}", shell_quote(a));
        }
        // A login shell so the agent finds its PATH even when we run under launchd or systemd.
        let shell = crate::launch::login_shell();
        let full = format!("{shell} -lic {}", shell_quote(&cmd));
        let pane = tmux.new_session(&name, cwd, &full).await?;
        format!("tmux:{pane}")
    };
    // Wait until the registry sees it, so the phone can open it right away.
    wait_for_session(server, id).await
}

async fn wait_for_session(server: &Server, id: String) -> Result<String> {
    let started = Instant::now();
    let mut rx = server.reg.list.subscribe();
    while started.elapsed() < Duration::from_secs(15) {
        if rx.borrow_and_update().iter().any(|s| s.info.id == id) {
            break;
        }
        let _ = tokio::time::timeout(Duration::from_secs(1), rx.changed()).await;
    }
    Ok(id)
}

/// The folders in `path` ("" or "~" = home), hidden ones left out.
fn list_dir(path: &str) -> Result<mau_core::proto::Dir> {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
    let path = match path {
        "" | "~" => home,
        p if p.starts_with("~/") => format!("{home}/{}", &p[2..]),
        p => p.to_string(),
    };
    let path = std::fs::canonicalize(&path)?;
    let mut children: Vec<String> = std::fs::read_dir(&path)?
        .flatten()
        .filter(|e| std::fs::metadata(e.path()).is_ok_and(|m| m.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.'))
        .collect();
    children.sort_by_key(|n| n.to_lowercase());
    Ok(mau_core::proto::Dir { path: path.to_string_lossy().into_owned(), children })
}

/// In Herdr the name is the tab's, so the desk and the phone say the same; "" gives it back
/// to the agent's title.
async fn rename(server: &Server, id: &str, title: &str) -> Result<()> {
    let s = session(server, id)?;
    if s.backend == sessions::Backend::CodexApp {
        let app = server.reg.backends.codex_app.as_ref().ok_or_else(|| anyhow!("Codex app is not connected"))?;
        app.rename(&s.pane, title.trim()).await?;
        server.reg.rename(&s, "");
        return Ok(());
    }
    match &server.reg.backends.herdr {
        Some(h) if !s.tab.is_empty() => {
            // A bare number lands on the tab too but reads as Herdr's own label there
            // (`herdr_default_label`): the phone then shows the agent's title.
            h.rename_tab(&s.tab, title.trim()).await?;
            server.reg.rename(&s, "");
        }
        _ => server.reg.rename(&s, title),
    }
    Ok(())
}

/// Herdr's internal name starts with a lowercase ASCII letter, at most 32 bytes
/// including the four random digits. The folder and the visible tab label are unchanged.
fn herdr_name(base: &str, suffix: &str) -> String {
    let base = base.to_ascii_lowercase();
    let prefix = if base.starts_with(|c: char| c.is_ascii_lowercase()) { "" } else { "mau-" };
    let stem: String = base.chars().take(27 - prefix.len()).collect();
    format!("{prefix}{stem}-{suffix}")
}

/// Four hex digits that tell apart names made in the same second.
fn short_id() -> String {
    random_hex(2).unwrap_or_else(|_| format!("{:04x}", (sessions::now_ms() as u64 ^ std::process::id() as u64) & 0xffff))
}

fn sorted(list: &[Session]) -> Vec<SessionInfo> {
    let mut v: Vec<SessionInfo> = list.iter().map(|s| s.info.clone()).collect();
    let rank = |s: &Status| match s {
        Status::Blocked => 0,
        Status::Working => 1,
        _ => 2,
    };
    v.sort_by(|a, b| rank(&a.status).cmp(&rank(&b.status)).then(b.activity_ms.cmp(&a.activity_ms)));
    v
}

/// Ends when the phone closes its side.
async fn closed(recv: &mut RecvStream) {
    let mut buf = [0u8; 64];
    loop {
        match recv.read(&mut buf).await {
            Ok(Some(_)) => {}
            _ => return,
        }
    }
}

async fn watch_sessions(server: Arc<Server>, mut send: SendStream, mut recv: RecvStream) -> Result<()> {
    let mut rx = server.reg.list.subscribe();
    let mut scanned = server.reg.scanned.subscribe();
    let work = async {
        // Before the first scan the list is empty only because nothing was looked at yet.
        if scanned.wait_for(|done| *done).await.is_err() {
            return Ok(());
        }
        let mut usage: Option<Vec<proto::AgentUsage>> = None;
        let mut shown: Option<Vec<SessionInfo>> = None;
        loop {
            // The registry also changes for what the list does not show (a question's text).
            let list = sorted(&rx.borrow_and_update());
            if shown.as_ref() != Some(&list) {
                proto::write(&mut send, &Event::Sessions { list: list.clone() }).await?;
                shown = Some(list);
            }
            // The limits move slowly: a look every few seconds is plenty.
            let mut now = tokio::task::spawn_blocking(crate::meta::usage).await.unwrap_or_default();
            if let Some(app) = &server.reg.backends.codex_app {
                let limits = app.limits();
                if !limits.is_empty() {
                    now.retain(|u| u.agent != "codex");
                    now.push(proto::AgentUsage { agent: "codex".into(), limits });
                }
            }
            if usage.as_ref() != Some(&now) {
                proto::write(&mut send, &Event::Usage { usage: now.clone() }).await?;
                usage = Some(now);
            }
            tokio::select! {
                r = rx.changed() => {
                    if r.is_err() {
                        return anyhow::Ok(());
                    }
                }
                _ = tokio::time::sleep(Duration::from_secs(5)) => {}
            }
        }
    };
    tokio::select! {
        r = work => r,
        _ = closed(&mut recv) => Ok(()),
    }
}

/// Names a transcript, including the conversation for agents with a fixed file name.
/// The suffix changes whenever items are numbered differently, so phones drop their cache.
fn transcript_key(path: &std::path::Path) -> String {
    format!("{}.5", sessions::transcript_stem(path))
}

/// A chat item as the transcript has it, unclipped.
async fn full_item(server: &Server, id: &str, idx: u64) -> Option<ChatItem> {
    let (path, kind, sub) = match id.split_once('#') {
        Some((parent, agent)) => {
            let (path, kind) = subagent_path(server, parent, agent).await?;
            (path, kind, true)
        }
        None => {
            let (path, kind) = server.reg.get(id)?.transcript?;
            (path, kind, false)
        }
    };
    server.reg.transcripts.read(&path, kind, sub, move |t| t.full(idx)).await
}

async fn watch(server: Arc<Server>, id: String, chat_from: u64, chat_key: Option<String>, mut send: SendStream, mut recv: RecvStream) -> Result<()> {
    let work = async {
        match id.split_once('#') {
            Some((parent, agent)) => watch_subagent(&server, parent, agent, chat_from, chat_key, &mut send).await,
            None => watch_loop(&server, &id, chat_from, chat_key, &mut send).await,
        }
    };
    tokio::select! {
        r = work => r,
        _ = closed(&mut recv) => Ok(()),
    }
}

/// Sends a transcript's chat: from where the phone's copy ends, or all of it again when the
/// phone has a different transcript; then what changed.
struct ChatFeed {
    path: Option<PathBuf>,
    /// The transcript's generation and its last change already sent (see `Tail::since`).
    generation: u32,
    stamp: u64,
    from: u64,
    key: Option<String>,
    first: bool,
}

impl ChatFeed {
    fn new(from: u64, key: Option<String>) -> Self {
        ChatFeed { path: None, generation: 0, stamp: 0, from, key, first: true }
    }

    /// Sends what is new; `extra` looks at the transcript meanwhile (told whether items
    /// changed). Returns whether items went out, and what `extra` said.
    async fn pump<X: Send + 'static>(
        &mut self,
        transcripts: &Transcripts,
        (path, kind, sub): (&Path, Kind, bool),
        send: &mut (impl tokio::io::AsyncWrite + Unpin),
        extra: impl FnOnce(&Tail, bool) -> X + Send + 'static,
    ) -> Result<(bool, X)> {
        let key = transcript_key(path);
        if self.path.as_deref() != Some(path) {
            // A new transcript (/clear, /resume), or not the one the phone cached: its items
            // count from 0 again and the first batch tells the phone to start over.
            if self.path.is_some() || self.key.as_ref().is_some_and(|k| *k != key) {
                self.from = 0;
            }
            self.path = Some(path.to_path_buf());
            self.first = true;
        }
        let (first, generation, from, stamp) = (self.first, self.generation, self.from, self.stamp);
        let (snapshot, x) = transcripts
            .read(path, kind, sub, move |t| {
                // Keep the cursor and the phone's cache until the file is readable.
                if !t.readable {
                    return (None, extra(t, false));
                }
                // Rewritten in place: a new transcript as far as the phone is concerned.
                let restart = if first { from > t.len() as u64 } else { t.generation != generation };
                let (from, stamp) = if restart { (0, 0) } else if first { (from, 0) } else { (from, stamp) };
                // Opened from scratch: only the latest items.
                let from = if (first || restart) && from == 0 { t.len().saturating_sub(CHAT_INITIAL) as u64 } else { from };
                let items = t.since(from, stamp);
                let x = extra(t, !items.is_empty());
                (Some((restart, t.generation, t.stamp(), items)), x)
            })
            .await;
        let Some((restart, generation, stamp, items)) = snapshot else { return Ok((false, x)) };
        if restart {
            self.from = 0;
            self.first = true;
        }
        (self.generation, self.stamp) = (generation, stamp);
        // Reading a transcript from its start replaces whatever the phone holds.
        let fresh = !items.is_empty();
        // An empty non-reset batch acknowledges a matching cache with no changes.
        if self.first || fresh {
            proto::write_chat(send, items, self.first && self.from == 0, self.first.then_some(key)).await?;
        }
        self.first = false;
        Ok((fresh, x))
    }
}

/// A subagent's transcript, found through its session's.
async fn subagent_path(server: &Server, parent: &str, agent: &str) -> Option<(PathBuf, Kind)> {
    let (main, kind) = server.reg.get(parent)?.transcript?;
    let agent = agent.to_string();
    let path = blocking(move || transcript::find_subagent(&main, kind, &agent)).await.ok()??;
    Some((path, kind))
}

/// A subagent's chat and whether it still works; it ends with its session.
async fn watch_subagent(server: &Server, parent: &str, agent: &str, chat_from: u64, chat_key: Option<String>, send: &mut SendStream) -> Result<()> {
    let started = Instant::now();
    let mut feed = ChatFeed::new(chat_from, chat_key);
    let mut found: Option<(PathBuf, Kind)> = None;
    let mut status: Option<Status> = None;
    let mut missing_since: Option<Instant> = None;
    loop {
        if server.reg.get(parent).is_some() {
            missing_since = None;
        } else if missing_since.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(3) {
            proto::write(send, &Event::Gone).await?;
            return Ok(());
        }
        if found.is_none() {
            found = subagent_path(server, parent, agent).await;
            if found.is_none() && started.elapsed() > Duration::from_secs(10) {
                proto::write(send, &Event::Gone).await?;
                return Ok(());
            }
        }
        if let Some((path, kind)) = &found {
            let (_, working) = feed.pump(&server.reg.transcripts, (path, *kind, true), send, |t, _| transcript::subagent_working(t)).await?;
            let now = if working { Status::Working } else { Status::Idle };
            if status != Some(now) {
                proto::write(send, &Event::State { status: now, choices: vec![], activity: None, question: None, form: None }).await?;
                status = Some(now);
            }
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// The state last sent to the phone: status, choices, activity, question, form.
type SentState = (Status, Vec<Choice>, Option<String>, Option<String>, Option<proto::QuestionForm>);

async fn watch_loop(server: &Server, id: &str, chat_from: u64, chat_key: Option<String>, send: &mut SendStream) -> Result<()> {
    // A session the phone just created may not be in the list yet.
    let started = Instant::now();
    let mut s = loop {
        if let Some(s) = server.reg.get(id) {
            break s;
        }
        if started.elapsed() > Duration::from_secs(10) {
            proto::write(send, &Event::Gone).await?;
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    };
    let desktop = server.reg.backends.codex_app.as_ref().filter(|_| s.backend == sessions::Backend::CodexApp);
    let debug = desktop.is_some() && std::env::var_os("MAU_DEBUG").is_some();
    if debug {
        eprintln!("codex-app: registry {} ms", started.elapsed().as_millis());
    }
    let mut viewed = Instant::now();
    if let Some(app) = desktop {
        app.viewing(&s.pane);
        // Asking for approvals must not block local history or die with the watch.
        app.request_replay(&s.pane);
        if chat_from == 0 && app.is_new_empty(&s.pane) {
            // An acknowledged new thread has no rollout until the first message.
            proto::write_chat(send, vec![], true, None).await?;
        }
    }
    let mut replay_requested = Instant::now();
    let mut path_requested = None;
    let mut lines: Vec<Line> = Vec::new();
    let mut last_text = String::new();
    let mut state: Option<SentState> = None;
    let mut feed = ChatFeed::new(chat_from, chat_key);
    let mut missing_since: Option<Instant> = None;
    let mut meta: Option<proto::Meta> = None;
    let mut meta_at = Instant::now() - Duration::from_secs(60);
    loop {
        match server.reg.get(id) {
            Some(cur) => {
                s = cur;
                missing_since = None;
            }
            None => {
                // Give a flaky scan a few seconds before declaring the session gone.
                if missing_since.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(3) {
                    proto::write(send, &Event::Gone).await?;
                    return Ok(());
                }
            }
        }
        if let Some(app) = desktop {
            if viewed.elapsed() >= Duration::from_secs(60) {
                app.viewing(&s.pane);
                viewed = Instant::now();
            }
            // Desktop can ask for approval after the phone has already opened it.
            if s.info.status == Status::Blocked && s.form.is_none() && s.choices.is_empty()
                && replay_requested.elapsed() >= Duration::from_secs(5)
            {
                app.request_replay(&s.pane);
                replay_requested = Instant::now();
            }
            // A draft becomes a real conversation during this same watch. Try
            // again after a missed read, without an RPC on every 200 ms tick.
            if s.transcript.is_none()
                && path_requested.is_none_or(|t: Instant| t.elapsed() >= Duration::from_secs(30))
                && !app.is_new_empty(&s.pane)
            {
                app.request_path(&s.pane);
                path_requested = Some(Instant::now());
            }
        }
        // Chat, and the form Claude waits on.
        let mut form = None;
        if let Some((path, kind)) = &s.transcript {
            // Model, context, limits, plan: after new items, and every few seconds for the
            // status line's numbers.
            let due = meta.is_none() || meta_at.elapsed() > Duration::from_secs(3);
            let (kind, stem) = (*kind, sessions::transcript_stem(path));
            let first_read = (debug && feed.first).then(Instant::now);
            let (changed, (fresh_meta, ask)) = feed
                .pump(&server.reg.transcripts, (path, kind, false), send, move |t, fresh| {
                    ((fresh || due).then(|| crate::meta::meta(kind, &stem, &t.meta)), t.ask().cloned())
                })
                .await?;
            if let Some(read) = first_read.filter(|_| !feed.first) {
                eprintln!("codex-app: chat {} ms, read and send {} ms changed={changed}", started.elapsed().as_millis(), read.elapsed().as_millis());
            }
            form = if s.backend == sessions::Backend::CodexApp { s.form.clone() } else { ask };
            if let Some(mut now) = fresh_meta {
                meta_at = Instant::now();
                now.mode = screen::mode(&lines);
                if s.backend == sessions::Backend::CodexApp
                    && let Some(app) = &server.reg.backends.codex_app
                {
                    now = app.meta(&s.pane, now);
                }
                if meta.as_ref() != Some(&now) {
                    proto::write(send, &Event::Meta { meta: now.clone() }).await?;
                    meta = Some(now);
                }
            }
        } else if let Some(mode) = screen::mode(&lines) {
            // No transcript yet (a new session before its first message): the mode still shows.
            let now = proto::Meta { mode: Some(mode), ..Default::default() };
            if meta.as_ref() != Some(&now) {
                proto::write(send, &Event::Meta { meta: now.clone() }).await?;
                meta = Some(now);
            }
        }
        // The screen, read only for the state: the question's options, the spinner line.
        if s.backend == sessions::Backend::CodexApp {
            form = s.form.clone();
        }
        // (Herdr's pane `revision` tracks pane metadata, not output, so it is read every tick;
        // a read is ~1 ms and unchanged text is skipped.)
        let screen = server.reg.backends.screen(&s, SCREEN).await;
        if screen.is_err() && s.info.agent == "agy" {
            lines.clear();
            last_text.clear();
        }
        if let Ok(text) = screen && text != last_text {
            lines = screen::parse(&text);
            screen::drop_side_panel(&mut lines);
            last_text = text;
        }
        // State: the registry's status, the choices read off our own copy of the screen.
        let reading = screen::read_agent(&lines, "", &s.info.agent);
        let blocked = s.info.status == Status::Blocked;
        let remote = s.backend == sessions::Backend::CodexApp;
        let choices = if blocked {
            if remote { s.choices.clone() } else { reading.choices }
        } else {
            vec![]
        };
        let activity = if s.info.status == Status::Working {
            if remote { s.activity.clone() } else { reading.activity }
        } else {
            None
        };
        let question = if blocked {
            if remote { s.question.clone() } else { reading.question.or_else(|| s.question.clone()) }
        } else {
            None
        };
        if s.info.agent == "agy" {
            form = form.filter(|f| crate::agy::ready(&lines, f) || crate::agy::answering(&id));
        }
        let now = (s.info.status, choices, activity, question, form.filter(|_| blocked));
        if state.as_ref() != Some(&now) {
            let (status, choices, activity, question, form) = now.clone();
            proto::write(send, &Event::State { status, choices, activity, question, form }).await?;
            state = Some(now);
        }
        tokio::time::sleep(TICK).await;
    }
}

#[cfg(test)]
mod tests {
    use mau_core::proto::Request;

    #[test]
    fn herdr_names_fit_even_when_the_folder_does_not() {
        assert_eq!(super::herdr_name("MyApp", "abcd"), "myapp-abcd");
        assert_eq!(super::herdr_name("123", "abcd"), "mau-123-abcd");
        assert_eq!(super::herdr_name(&"_".repeat(90), "abcd").len(), 32);
    }

    #[test]
    fn prompts_are_never_options() {
        let args = |agent: &str, prompt: &str, resume: Option<&str>| super::agent_args(agent, Some(prompt.into()), resume.map(String::from), Some("opus"));
        assert_eq!(args("claude", "--help me", None).unwrap(), ["--model", "opus", "--", "--help me"]);
        let id = "01a0344d-670c-7730-8f13-ca558a6aefd9";
        assert_eq!(args("codex", "-x", Some(id)).unwrap(), ["-m", "opus", "resume", id, "--", "-x"]);
        assert_eq!(args("agy", "--mode=auto", None).unwrap(), ["--model=opus", "--prompt-interactive=--mode=auto"]);
        assert_eq!(args("omp", "hi", None).unwrap(), ["--model=opus", "--", "hi"]);
        assert_eq!(args("claude", "  ", None).unwrap(), ["--model", "opus"], "no prompt");
        assert!(args("claude", "hi", Some("a;b")).is_err(), "not a session id");
        assert!(args("claude", "hi", Some("--dangerously-skip-permissions")).is_err(), "an option in the session id's place");
        assert!(args("gemini", "-rf", None).is_err());
        assert_eq!(args("gemini", "fix it", None).unwrap(), ["fix it"]);
    }

    #[test]
    fn the_cursor_walks_only_to_a_row_there_is() {
        let c = |label: &str, selected| mau_core::proto::Choice { key: String::new(), label: label.into(), selected };
        let three = [c("Yes", false), c("Yes, always", true), c("No", false)];
        assert_eq!(super::cursor_walk(3, &three).unwrap(), ("Down", 1));
        assert_eq!(super::cursor_walk(1, &three).unwrap(), ("Up", 1));
        assert_eq!(super::cursor_walk(2, &three).unwrap().1, 0);
        assert!(super::cursor_walk(4, &three).is_err());
        assert!(super::cursor_walk(0, &three).is_err());
        assert_eq!(super::cursor_walk(9, &[]).unwrap(), ("Down", 8));
        assert!(super::cursor_walk(1_000_000, &[]).is_err(), "no million presses");
    }

    #[tokio::test]
    async fn a_missing_rollout_is_not_an_empty_snapshot() {
        use super::{ChatFeed, Event, Kind, Transcripts, proto, transcript_key};
        let path = std::env::temp_dir().join(format!("mau-late-rollout-{}.jsonl", std::process::id()));
        let transcripts = Transcripts::default();
        let source = (path.as_path(), Kind::Codex, false);
        let mut feed = ChatFeed::new(0, None);
        let mut wire = vec![];
        feed.pump(&transcripts, source, &mut wire, |_, _| ()).await.unwrap();
        assert!(wire.is_empty());
        let line = r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage","content":[{"text":"answer"}]}}}"#;
        std::fs::write(&path, format!("{line}\n").repeat(450)).unwrap();
        feed.pump(&transcripts, source, &mut wire, |_, _| ()).await.unwrap();
        let mut stream = &wire[..];
        for i in [50, 250] {
            let Some(Event::Chat { items, reset, key }) = proto::read(&mut stream).await.unwrap() else { panic!() };
            assert_eq!((items.len(), items[0].idx, reset, key.is_some()), (200, i, i == 50, i == 50));
        }
        assert!(stream.is_empty());
        let mut resumed = ChatFeed::new(450, Some(transcript_key(&path)));
        wire.clear();
        for _ in 0..2 {
            resumed.pump(&transcripts, source, &mut wire, |_, _| ()).await.unwrap();
        }
        let mut stream = &wire[..];
        let Some(Event::Chat { items, reset: false, key: Some(_) }) = proto::read(&mut stream).await.unwrap() else { panic!() };
        assert!(items.is_empty() && stream.is_empty(), "acknowledge a matching cache once");

        // The same path was rewritten while the phone was away.
        std::fs::write(&path, format!("{line}\n").repeat(2)).unwrap();
        let mut stale = ChatFeed::new(450, Some(transcript_key(&path)));
        wire.clear();
        stale.pump(&transcripts, source, &mut wire, |_, _| ()).await.unwrap();
        let Some(Event::Chat { items, reset: true, .. }) = proto::read(&mut &wire[..]).await.unwrap() else { panic!() };
        assert_eq!(items.len(), 2);
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn the_first_frame_is_small() {
        let mut frame = Vec::new();
        mau_core::proto::write(&mut frame, &Request::Hello { secret: Some("ab".repeat(16)) }).await.unwrap();
        assert!(matches!(super::read_hello(&mut frame.as_slice()).await, Ok(Request::Hello { secret: Some(_) })));
        // A length past the limit is refused before anything is read or allocated for it.
        let big = [&(64u32 << 20).to_be_bytes()[..], b"{}"].concat();
        assert!(super::read_hello(&mut big.as_slice()).await.is_err());
        let over = [&((super::HELLO_MAX + 1) as u32).to_be_bytes()[..], &vec![b' '; super::HELLO_MAX + 1]].concat();
        assert!(super::read_hello(&mut over.as_slice()).await.is_err());
        assert!(super::read_hello(&mut &b"\0\0"[..]).await.is_err(), "cut short");
    }

    #[test]
    fn strangers_cannot_keep_a_paired_phone_out() {
        let id = |n: u8| iroh::SecretKey::from_bytes(&[n; 32]).public();
        let gate = super::Gate::new(3, 2);
        // One caller holds at most two handshakes.
        let a1 = gate.enter(id(1), false).unwrap();
        let _a2 = gate.enter(id(1), false).unwrap();
        assert!(gate.enter(id(1), false).is_none(), "a third of the same caller");
        assert_eq!(a1.wait, super::STRANGER_WAIT);
        // Others fill the shared places...
        let _b = gate.enter(id(2), false).unwrap();
        assert!(gate.enter(id(3), false).is_none(), "every place taken");
        assert_eq!(gate.callers.lock().unwrap().len(), 2, "a caller turned away is not kept");
        // ...and a paired phone still gets in, with the longer wait.
        let phone = gate.enter(id(9), true).unwrap();
        assert_eq!(phone.wait, super::HELLO_WAIT);
        let _more: Vec<_> = (0..10).map(|_| gate.enter(id(9), true).unwrap()).collect();
        // A handshake that ends gives its places back.
        drop(a1);
        assert!(gate.enter(id(3), false).is_some());
        assert!(gate.callers.lock().unwrap().get(&id(3)).is_none(), "forgotten once done");
    }

    #[tokio::test]
    async fn a_session_that_did_not_start_is_not_started_again_by_a_retry() {
        use std::sync::atomic::{AtomicU32, Ordering};
        let created = super::Attempts::<Result<String, String>>::default();
        let runs = AtomicU32::new(0);
        let start = || async {
            runs.fetch_add(1, Ordering::SeqCst);
            Ok(Err("codex did not start: zsh: command not found: odex".to_string()))
        };
        for _ in 0..2 {
            let r = super::once(&created, "t1".into(), 32, start).await.unwrap();
            assert_eq!(r.unwrap_err(), "codex did not start: zsh: command not found: odex");
        }
        assert_eq!(runs.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_retry_waits_for_the_first_try_and_redoes_a_failed_one() {
        use std::sync::atomic::{AtomicU32, Ordering};
        let attempts = super::Attempts::<()>::default();
        let runs = AtomicU32::new(0);
        let ms = |n| tokio::time::sleep(std::time::Duration::from_millis(n));
        let succeed = || async {
            runs.fetch_add(1, Ordering::SeqCst);
            Ok(())
        };
        // The first try fails while its retry waits: the retry then runs for real.
        let fail_slowly = || async {
            runs.fetch_add(1, Ordering::SeqCst);
            ms(50).await;
            anyhow::bail!("pane gone")
        };
        let retry = async {
            ms(10).await;
            super::once(&attempts, "m1".into(), 10, succeed).await
        };
        let (first, retry) = tokio::join!(super::once(&attempts, "m1".into(), 10, fail_slowly), retry);
        assert!(first.is_err() && retry.is_ok());
        assert_eq!(runs.load(Ordering::SeqCst), 2);
        // Delivered: one more retry sends nothing and hears it went.
        assert!(super::once(&attempts, "m1".into(), 10, succeed).await.is_ok());
        assert_eq!(runs.load(Ordering::SeqCst), 2);
        // A retry while the first try still runs waits for it rather than sending again.
        let slow = || async {
            runs.fetch_add(1, Ordering::SeqCst);
            ms(50).await;
            Ok(())
        };
        let retry = async {
            ms(10).await;
            super::once(&attempts, "m2".into(), 10, succeed).await
        };
        let (a, b) = tokio::join!(super::once(&attempts, "m2".into(), 10, slow), retry);
        assert!(a.is_ok() && b.is_ok());
        assert_eq!(runs.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn pictures_only_from_where_agents_work() {
        let root = std::env::temp_dir().join(format!("mau-img-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (project, elsewhere) = (root.join("project"), root.join("elsewhere"));
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        let png = [&b"\x89PNG\r\n\x1a\n"[..], &[0u8; 64]].concat();
        let put = |p: &std::path::Path, bytes: &[u8]| std::fs::write(p, bytes).unwrap();
        put(&project.join("shot.png"), &png);
        put(&elsewhere.join("chart.png"), &png);
        put(&elsewhere.join("other.png"), &png);
        put(&elsewhere.join("key.png"), b"-----BEGIN OPENSSH PRIVATE KEY-----");
        let transcript = root.join("t.jsonl");
        let named = elsewhere.join("chart.png");
        put(&transcript, format!("{{\"text\":\"Saved the chart to {}.\"}}\n", named.display()).as_bytes());
        let roots = [project.clone()];
        let ts = [transcript];
        let get = |p: &std::path::Path| super::image_path(p.to_str().unwrap(), &roots, &ts);
        assert!(get(&project.join("shot.png")).is_ok(), "in the session's folder");
        assert!(get(&named).is_ok(), "named in the transcript");
        assert!(get(&elsewhere.join("other.png")).is_err(), "neither");
        assert!(get(&elsewhere.join("key.png")).is_err(), "not a picture inside");
        // A link in the project to a file outside it is judged by where it leads.
        std::os::unix::fs::symlink(elsewhere.join("other.png"), project.join("link.png")).unwrap();
        assert!(get(&project.join("link.png")).is_err());
        std::os::unix::fs::symlink(root.join("t.jsonl"), project.join("t.png")).unwrap();
        assert!(get(&project.join("t.png")).is_err(), "a link with a picture's name to something else");
        assert!(super::image_path("shot.png", &roots, &ts).is_err(), "relative");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn mentions_across_reads() {
        let f = std::env::temp_dir().join(format!("mau-mentions-{}", std::process::id()));
        let mut text = vec![b'x'; (1 << 20) - 3];
        text.extend_from_slice(b"/tmp/a.png");
        std::fs::write(&f, &text).unwrap();
        assert!(super::mentions(&f, "/tmp/a.png"));
        assert!(!super::mentions(&f, "/tmp/b.png"));
        let _ = std::fs::remove_file(&f);
    }

    #[tokio::test]
    async fn a_take_arrives_whole_or_not_at_all() {
        let wav = vec![7u8; 1000];
        assert_eq!(super::receive_take(1000, &mut wav.as_slice()).await.unwrap(), wav);
        let e = super::receive_take(1001, &mut wav.as_slice()).await.unwrap_err();
        assert!(e.to_string().contains("cut short"), "{e}");
        let e = super::receive_take(999, &mut wav.as_slice()).await.unwrap_err();
        assert!(e.to_string().contains("more bytes"), "{e}");
        let e = super::receive_take(mau_core::proto::MAX_TRANSCRIBE + 1, &mut wav.as_slice()).await.unwrap_err();
        assert!(e.to_string().contains("10 minutes"), "{e}");
    }

    #[test]
    fn uploads_never_share_a_name() {
        let dir = std::env::temp_dir().join(format!("mau-up-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        crate::paths::private_dir(&dir).unwrap();
        let names: std::collections::HashSet<_> = (0..200).map(|_| super::reserve_upload(&dir, "IMG_0001.JPG").unwrap()).collect();
        assert_eq!(names.len(), 200, "same second, still 200 files");
        assert!(names.iter().all(|p| p.extension().unwrap() == "jpg" && p.exists()));
        let odd = super::reserve_upload(&dir, "x.part").unwrap();
        assert_eq!(odd.extension().unwrap(), "bin");
        assert_eq!(super::reserve_upload(&dir, "a.tar;rm").unwrap().extension().unwrap(), "bin");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dir_lists_visible_folders_only() {
        let root = std::env::temp_dir().join(format!("mau-dir-{}", std::process::id()));
        for d in ["b", "A", ".hidden"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::write(root.join("file.txt"), "x").unwrap();
        let dir = super::list_dir(root.to_str().unwrap()).unwrap();
        assert_eq!(dir.children, vec!["A", "b"]);
        assert!(dir.path.ends_with(&format!("mau-dir-{}", std::process::id())));
        assert!(super::list_dir(root.join("nope").to_str().unwrap()).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
