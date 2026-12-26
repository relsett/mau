//! Phone side: one `Mau` object keeps the connection to the Mac alive across network
//! changes and app suspension, resubscribes watches after every reconnect (resuming the chat
//! where it stopped) and retries sends until the Mac confirms them or their time is up.

use std::{
    collections::BTreeSet,
    net::Ipv4Addr,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use iroh::{
    Endpoint, EndpointAddr, EndpointId, SecretKey,
    endpoint::{Connection, PathId, RecvStream, SendStream},
};
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, watch};

use crate::{
    MauError, RELAY_CHECK, Result, applog, bind, default_relay, is_default_relay, our_relays, parse_ticket, relay_address,
    proto::{self, AgentModel, AgentUsage, Capabilities, ChatItem, Choice, Completion, Dir, Event, FormAnswer, Meta, ModelInfo, PastSession, QuestionForm, Relay, Places, RemoteFile, Reply, Request, SessionInfo, Status, ToolState, Heard},
    spawn_direct_path_keeper,
};

static RT: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("tokio runtime")
});

/// Per-attempt connect timeout: a working connect over the relay finishes in <2 s.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
/// How long an RPC waits for a live connection (spans a reconnect across relays).
const LIVE_WAIT: Duration = Duration::from_secs(15);
const PING_EVERY: Duration = Duration::from_secs(8);
/// A path that doesn't answer for this long is dead (Wi-Fi gone, app was suspended).
const PING_TIMEOUT: Duration = Duration::from_secs(4);
/// Back from the background the connection is often dead (iOS suspended us): a check after
/// `wake` gives up sooner, so a new connection starts in a couple of seconds, not four.
const WAKE_PING_TIMEOUT: Duration = Duration::from_secs(2);
/// How long a ping may go unanswered while the host is still heard (see `Pulse`).
const PING_GIVE_UP: Duration = Duration::from_secs(30);
/// How often to look whether the host is heard while a ping is out.
const PULSE_LOOK: Duration = Duration::from_millis(100);
/// How long a send keeps trying, waiting for a connection included.
const SEND_GIVE_UP: Duration = Duration::from_secs(180);
const NEW_SESSION_GIVE_UP: Duration = Duration::from_secs(60);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const ATTEMPT_TIMEOUT: Duration = Duration::from_secs(10);
/// Reconnect delays double from the first to the last, with ±25 % jitter; a wake (the app
/// came to the foreground) or a network change starts over at the first.
const BACKOFF_FIRST: Duration = Duration::from_millis(300);
const BACKOFF_LAST: Duration = Duration::from_secs(5);
/// Failed connects in a row before trying the other way of binding (see `run`).
const TRIES_PER_BIND: u32 = 1;
/// Failed connects in a row on one relay before looking for the host on the next (see `run`);
/// with a VPN up, as many again, so each relay is tried both ways of binding.
const TRIES_PER_RELAY: u32 = 1;
/// With a VPN up, how long a connection over all interfaces may stay on the relay before we
/// try the physical interface once for a direct path (see `run`).
const RELAY_ONLY_SWITCH: Duration = Duration::from_secs(30);
/// How long that move may take to connect before we go back to the way that worked.
const MOVE_TIMEOUT: Duration = Duration::from_secs(6);
pub use crate::proto::MAX_UPLOAD;
/// The largest file of an agent's taken from the host: what the host hands out at most (its
/// `files::MAX`), so a host that says more is not believed.
const AGENT_FILE_MAX: u64 = 50 << 20;
/// The oldest running tool call a resumed chat still goes back for.
const RESUME_WINDOW: u64 = 300;

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum ConnState {
    Connecting,
    Online { direct: bool, rtt_ms: f64 },
    Offline { reason: String },
    /// The Mac does not know this phone (never paired, or forgotten): scan its QR again.
    Unpaired,
}

#[uniffi::export(with_foreign)]
pub trait Listener: Send + Sync {
    fn connection(&self, state: ConnState);
    fn sessions(&self, list: Vec<SessionInfo>);
    /// Subscription limits per agent (Claude, Codex), for the sessions screen.
    fn usage(&self, usage: Vec<AgentUsage>);
    /// The host is on another relay now (`None`: ours): moved by `Mau::move_host`, or found
    /// there by `run`. Keep it in the ticket (`ticket_with_relay`) for the next launch.
    fn relay_moved(&self, relay: Option<Relay>);
}

/// What `check_relay` found.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum RelayCheck {
    Ok,
    /// Not a relay address (`https://host[:port]`).
    BadAddress,
    /// Nothing let us in: not there, not a relay, or the token is wrong.
    NoAnswer,
}

/// Keeps our relays' list fresh (`relays`): takes the one kept in `dir` (a folder of the app's
/// own) at once, then fetches it now and every few hours, keeping each newer one there. Once, at
/// launch, before the first `Mau`; later calls do nothing.
#[uniffi::export]
pub fn start_relay_list(dir: String) {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let dir = std::path::PathBuf::from(dir);
        crate::relays::load_cache(&dir);
        RT.spawn(crate::relays::keep(dir));
    });
}

/// Our relays now, the first first. To the person they are one relay ("Mau relay"), named by
/// `default_relay_url`.
#[uniffi::export]
pub fn our_relay_urls() -> Vec<String> {
    crate::our_relays().into_iter().map(|r| r.url).collect()
}

/// Whether the phone can use `relay`: it connects to it with its own endpoint, for up to ten
/// seconds.
#[uniffi::export(async_runtime = "tokio")]
pub async fn check_relay(relay: Relay) -> RelayCheck {
    if relay_address(&relay.url).is_err() {
        return RelayCheck::BadAddress;
    }
    let r = RT.spawn(async move { crate::check_relay(&relay, RELAY_CHECK).await }).await;
    if matches!(r, Ok(Ok(()))) { RelayCheck::Ok } else { RelayCheck::NoAnswer }
}

/// Bytes of a file on the phone so far, while it is being copied.
#[uniffi::export(with_foreign)]
pub trait Progress: Send + Sync {
    fn bytes(&self, have: u64);
}

/// What the computer does with a take sent for text (`Mau::transcribe`) while you wait.
#[uniffi::export(with_foreign)]
pub trait TranscribeListener: Send + Sync {
    /// It is getting its speech model ready: `done` of `total` bytes are there. The first
    /// dictation downloads it (about 900 MB, once); after a restart it checks it (seconds).
    fn preparing(&self, done: u64, total: u64);
    /// It is turning the take into text, or waits for the take before it.
    fn transcribing(&self);
}

#[uniffi::export(with_foreign)]
pub trait SessionListener: Send + Sync {
    /// `key` names the transcript (with the first batch); `resume` is where a later watch of
    /// this chat starts (`Mau::watch`'s `chat_from`): keep both with a cached chat.
    fn chat(&self, items: Vec<ChatItem>, reset: bool, key: Option<String>, resume: u64);
    fn state(&self, status: Status, choices: Vec<Choice>, activity: Option<String>, question: Option<String>, form: Option<QuestionForm>);
    /// Model, context, limits and plan.
    fn meta(&self, meta: Meta);
    fn gone(&self);
}

/// The phone's copy of a chat, as the app keeps it on disk (`encode_chat` / `decode_chat`).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, uniffi::Record)]
pub struct ChatCache {
    pub key: Option<String>,
    pub items: Vec<ChatItem>,
    /// Where the next watch starts (see `SessionListener::chat`).
    pub resume: u64,
    /// Photos you sent, by the chat index of the message that carried them.
    pub attachments: Vec<Attachment>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, uniffi::Record)]
pub struct Attachment {
    pub idx: u64,
    pub images: Vec<String>,
}

#[uniffi::export]
pub fn encode_chat(cache: ChatCache) -> Vec<u8> {
    serde_json::to_vec(&cache).unwrap_or_default()
}

/// Nil when `data` is not a chat this version wrote.
#[uniffi::export]
pub fn decode_chat(data: Vec<u8>) -> Option<ChatCache> {
    serde_json::from_slice(&data).ok()
}

#[uniffi::export]
pub fn encode_sessions(list: Vec<SessionInfo>) -> Vec<u8> {
    serde_json::to_vec(&list).unwrap_or_default()
}

#[uniffi::export]
pub fn decode_sessions(data: Vec<u8>) -> Vec<SessionInfo> {
    serde_json::from_slice(&data).unwrap_or_default()
}

/// The biggest file the Mac takes (bytes).
#[uniffi::export]
pub fn max_upload_bytes() -> u64 {
    MAX_UPLOAD
}

/// Where a chat resumes: after its last item, or at the oldest tool call still running (in
/// the last `RESUME_WINDOW` items) so its result is not missed.
#[derive(Debug, Default)]
struct Resume {
    next: u64,
    running: BTreeSet<u64>,
}

impl Resume {
    fn new(from: u64) -> Self {
        Resume { next: from, running: BTreeSet::new() }
    }

    fn add(&mut self, items: &[ChatItem], reset: bool) {
        if reset {
            self.running.clear();
            self.next = 0;
        }
        for i in items {
            if i.tool.as_ref().is_some_and(|t| t.state == ToolState::Running) {
                self.running.insert(i.idx);
            } else {
                self.running.remove(&i.idx);
            }
            self.next = self.next.max(i.idx + 1);
        }
        let next = self.next;
        self.running.retain(|r| next - r < RESUME_WINDOW);
    }

    fn from(&self) -> u64 {
        self.running.first().copied().unwrap_or(self.next)
    }
}

#[derive(Clone)]
struct Live {
    generation: u64,
    conn: Connection,
}

struct Inner {
    /// The host's endpoint id.
    host: EndpointId,
    /// Where to look for the host: the first is where it was last (the ticket's relay); the
    /// rest are the app's other relays, tried in turn when it is not there (see `run`).
    relays: Mutex<Vec<Relay>>,
    /// The generation of our relays' list `relays` was made with: a newer list puts its relays
    /// in place of the ones before (`follow_list`).
    list_generation: AtomicU64,
    /// The pairing secret from the QR, if it had one.
    secret: Option<String>,
    /// The phone's own identity: the Mac remembers it once paired.
    key: Option<SecretKey>,
    /// What the Mac encrypts pushes with (see `Request::RegisterPush`).
    push_key: Option<String>,
    listener: Arc<dyn Listener>,
    live: watch::Sender<Option<Live>>,
    /// The phone's physical IPv4 while a VPN is up (see `run`); nil without a VPN.
    physical_ip: watch::Sender<Option<Ipv4Addr>>,
    /// The endpoint of the connection, or of the connect under way: a new one for each connect
    /// (see `run`).
    endpoint: Mutex<Option<Endpoint>>,
    wake: Notify,
    stopped: watch::Sender<bool>,
    /// The Mac turned us away: every request fails with `Unpaired` from now on.
    unpaired: AtomicBool,
    push: Mutex<Option<(String, String)>>,
    /// The Live Activity push-to-start token, sent again after every reconnect.
    live_start: Mutex<Option<(String, String)>>,
    msg_seq: AtomicU64,
}

#[derive(uniffi::Object)]
pub struct Mau {
    inner: Arc<Inner>,
}

#[derive(uniffi::Object)]
pub struct Watcher {
    task: tokio::task::AbortHandle,
}

#[uniffi::export]
impl Watcher {
    pub fn stop(&self) {
        self.task.abort();
    }
}

/// Lets the app give up on a call that takes long (`Mau::transcribe`): `cancel` ends it at
/// once and drops its stream, so the computer stops too. Swift's async calls never cancel the
/// core's future when their Task is cancelled; this does it for them. Cancelled before the call
/// starts, the call ends at once.
#[derive(uniffi::Object)]
pub struct CancelToken {
    cancelled: watch::Sender<bool>,
}

#[uniffi::export]
impl CancelToken {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(CancelToken { cancelled: watch::channel(false).0 })
    }

    pub fn cancel(&self) {
        self.cancelled.send_replace(true);
    }

    pub fn is_cancelled(&self) -> bool {
        *self.cancelled.borrow()
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Drop for Mau {
    /// The app let go of it (forgot the Mac, paired anew): its tasks end and free the endpoint.
    fn drop(&mut self) {
        self.inner.stopped.send_replace(true);
    }
}

#[uniffi::export]
impl Mau {
    /// Starts connecting to the Mac in `ticket` right away; progress goes to `listener`.
    /// `key`: the phone's identity, 64 hex characters, the same on every launch (a new one
    /// each time if absent: tests). `physical_ip`: the phone's physical IPv4 while a VPN is up
    /// (see `PhysicalIP`), tried when connecting through the VPN fails. `push_key`: see
    /// `Request::RegisterPush`. `relays`: the app's other relays, where the host may have
    /// moved meanwhile (another phone moved it); the ticket's relay comes first.
    #[uniffi::constructor]
    pub fn new(ticket: String, key: Option<String>, push_key: Option<String>, physical_ip: Option<String>, relays: Vec<Relay>, listener: Arc<dyn Listener>) -> Result<Arc<Self>> {
        applog::init();
        let (host, secret, relay) = parse_ticket(&ticket)?;
        let key = match key {
            Some(hex) => Some(SecretKey::from_bytes(&decode_key(&hex).ok_or_else(|| anyhow::anyhow!("bad phone key"))?)),
            None => None,
        };
        let inner = Arc::new(Inner::new(host, secret, candidates(relay, relays), key, push_key, parse_ip(physical_ip), listener));
        RT.spawn(run(inner.clone()));
        RT.spawn(watch_sessions(inner.clone()));
        Ok(Arc::new(Mau { inner }))
    }

    /// The network changed (Wi-Fi ⇄ LTE, VPN on or off): check the path right away, and start
    /// over with the reconnect delays.
    pub fn set_network(&self, physical_ip: Option<String>) {
        self.inner.physical_ip.send_replace(parse_ip(physical_ip));
        if let Some(ep) = self.inner.endpoint.lock().unwrap().clone() {
            RT.spawn(async move { ep.network_change().await });
        }
    }

    /// The app came back to the foreground: verify the connection now instead of waiting
    /// for the next ping, or retry connecting now.
    pub fn wake(&self) {
        self.inner.wake.notify_one();
    }

    /// Ends the connection and every task of this object for good.
    pub fn stop(&self) {
        self.inner.stopped.send_replace(true);
    }

    /// Live view of one session: chat items from `chat_from` (0 = all), continuing after
    /// reconnects without repeats, with the agent's state and meta.
    pub fn watch(&self, id: String, chat_from: u64, chat_key: Option<String>, listener: Arc<dyn SessionListener>) -> Arc<Watcher> {
        let task = RT.spawn(watch_session(self.inner.clone(), id, chat_from, chat_key, listener));
        Arc::new(Watcher { task: task.abort_handle() })
    }

    /// The app's relays changed (one added or removed): look for the host there from now on.
    /// Where it was last stays first.
    pub fn set_relays(&self, relays: Vec<Relay>) {
        let mut list = self.inner.relays.lock().unwrap();
        let first = list[0].clone();
        *list = candidates(first, relays);
    }

    pub fn register_push(&self, token: String, env: String) {
        *self.inner.push.lock().unwrap() = Some((token.clone(), env.clone()));
        let inner = self.inner.clone();
        RT.spawn(async move {
            let key = inner.push_key.clone();
            // Sent again after every reconnect anyway (see `run`).
            let _ = inner.request_retrying(Request::RegisterPush { token, env, key }, SEND_GIVE_UP).await;
        });
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl Mau {
    /// Types `text` into the session (and presses Enter if `submit`). Returns once the Mac
    /// confirmed it; retries across reconnects without sending twice, for up to three minutes.
    /// `sent_ms`: when you pressed Send (Unix ms): the Mac refuses a message that has become
    /// too old (`proto::SEND_MAX_AGE_MS`) instead of typing it into a session long after.
    /// Moves the host to `relay` (`None`: ours), and this phone with it. The host checks the
    /// relay first: `Rejected` if it cannot reach it, `Outdated` if it is too old to move. That
    /// this phone can reach it is for the app to check first (`check_relay`).
    /// Its other phones find it there if the relay is in their list, or with a new QR.
    pub async fn move_host(&self, relay: Option<Relay>) -> Result<()> {
        let inner = self.inner.clone();
        spawn(async move {
            let target = match &relay {
                Some(r) => Relay { url: relay_address(&r.url)?.to_string(), token: r.token.clone() },
                None => default_relay(),
            };
            let relay = relay.filter(|r| !is_default_relay(r)).map(|_| target.clone());
            let live = inner.live_within(LIVE_WAIT).await?;
            let req = Request::SetRelay { relay: relay.clone() };
            // The host checks the relay before it answers.
            match tokio::time::timeout(REQUEST_TIMEOUT + crate::RELAY_CHECK, Inner::request_on(&live.conn, &req)).await {
                Ok(Ok(Reply::Ok)) => {}
                Ok(Ok(Reply::Err { message })) => return Err(MauError::Rejected { message }),
                Ok(Ok(_)) => return Err(MauError::Outdated),
                Err(_) => return Err(MauError::TimedOut),
                // A host from before drops a request it does not know, and stays connected.
                Ok(Err(_)) => {
                    let alive = tokio::time::timeout(PING_TIMEOUT, Inner::request_on(&live.conn, &Request::Ping)).await;
                    return Err(if matches!(alive, Ok(Ok(Reply::Pong))) { MauError::Outdated } else { MauError::Unreachable });
                }
            }
            // A host already on ours stays where it is, on either of them.
            let stays = is_default_relay(&target) && inner.relays.lock().unwrap().first().is_some_and(is_default_relay);
            if !stays {
                inner.found_on(target);
            }
            // The host hangs up to come back on the new relay; don't wait for the next ping.
            inner.wake.notify_one();
            Ok(())
        })
        .await
    }

    pub async fn send(&self, id: String, text: String, submit: bool, sent_ms: i64) -> Result<()> {
        let n = self.inner.msg_seq.fetch_add(1, Ordering::Relaxed);
        let msg_id = format!("{:x}-{n}", unix_nanos());
        let inner = self.inner.clone();
        // Its age is told, not the time: the Mac's clock may be minutes off the phone's.
        let req = move || {
            let age_ms = if sent_ms > 0 { ((unix_nanos() / 1_000_000) as i64 - sent_ms).max(1) } else { 0 };
            Request::Send { id: id.clone(), text: text.clone(), submit, msg_id: msg_id.clone(), age_ms }
        };
        spawn(async move { inner.retrying(req, SEND_GIVE_UP).await }).await.map(|_| ())
    }

    /// Live Activity tokens: `start` = push-to-start (kept and resent after reconnects),
    /// otherwise the running activity's update token ("" = it was dismissed).
    pub async fn register_live(&self, token: String, env: String, start: bool) -> Result<()> {
        if start {
            *self.inner.live_start.lock().unwrap() = Some((token.clone(), env.clone()));
        }
        let inner = self.inner.clone();
        spawn(async move { inner.request_once(Request::RegisterLive { token, env, start, key: inner.push_key.clone() }).await }).await.map(|_| ())
    }

    /// Picks choice `key`, only if the agent still asks `question` (answers from notifications).
    pub async fn answer(&self, id: String, key: String, question: Option<String>) -> Result<()> {
        self.ask(Request::Answer { id, key, question }).await.map(|_| ())
    }

    /// Fills in and submits the agent's question form.
    pub async fn answer_form(&self, id: String, answers: Vec<FormAnswer>, request_id: Option<String>) -> Result<()> {
        self.ask(Request::AnswerForm { id, answers, request_id }).await.map(|_| ())
    }

    /// Tells the computer to forget this phone and its push registrations (before the app
    /// forgets the computer). Waits a few seconds at most: an unreachable one keeps them.
    pub async fn leave(&self) -> Result<()> {
        match tokio::time::timeout(Duration::from_secs(5), self.ask(Request::Leave)).await {
            Ok(r) => r.map(|_| ()),
            Err(_) => Err(MauError::TimedOut),
        }
    }

    /// Your own name for the session ("" = the agent's title again).
    pub async fn rename(&self, id: String, title: String) -> Result<()> {
        self.ask(Request::Rename { id, title }).await.map(|_| ())
    }

    /// Tells the computer the session's replies up to `ms` were seen here
    /// (`Capabilities::keeps_seen`).
    pub async fn seen(&self, id: String, ms: i64, instance: Option<String>) -> Result<()> {
        self.ask(Request::Seen { id, ms, instance }).await.map(|_| ())
    }

    /// Closes the session's pane on the Mac.
    pub async fn close(&self, id: String) -> Result<()> {
        self.ask(Request::Close { id }).await.map(|_| ())
    }

    /// Sends a file to the Mac (at most `max_upload_bytes`); returns where the Mac saved it.
    pub async fn upload(&self, name: String, path: String) -> Result<String> {
        let inner = self.inner.clone();
        spawn(async move {
            let live = inner.live_within(LIVE_WAIT).await?;
            tokio::time::timeout(Duration::from_secs(120), upload_file(&live.conn, name, &path))
                .await
                .map_err(|_| MauError::TimedOut)?
        })
        .await
    }

    /// Hands a dictation (its WAV and the text it gave) to the Mac to keep.
    pub async fn keep_dictation(&self, id: String, at: i64, text: String, engine: String, path: String) -> Result<()> {
        let inner = self.inner.clone();
        spawn(async move {
            let live = inner.live_within(LIVE_WAIT).await?;
            tokio::time::timeout(Duration::from_secs(120), send_dictation(&live.conn, id, at, text, engine, &path))
                .await
                .map_err(|_| MauError::TimedOut)?
        })
        .await
    }

    /// Turns the take at `path` (a WAV, 16 kHz mono 16-bit, at most `proto::MAX_TRANSCRIBE`
    /// bytes: 10 minutes) into text with the computer's own Whisper. `languages`: the phone's
    /// preferred ones, most preferred first, as BCP 47 tags ("ru-RU") or Whisper codes ("ru");
    /// the take is read in the likeliest of them. `listener` hears what the computer does
    /// meanwhile; it may take minutes the first time (the model downloads), so there is no
    /// overall limit, only one on the computer going silent. `cancel` (or cancelling the call,
    /// where the language can) stops it on the computer too. Errors: `Outdated` (its Mau is
    /// too old to transcribe), `TimedOut` (it went silent), `Rejected` (it could not: the
    /// message says why), `Unreachable`, `Failed` (the file: unreadable or too long; or
    /// cancelled).
    pub async fn transcribe(&self, path: String, languages: Vec<String>, listener: Arc<dyn TranscribeListener>, cancel: Arc<CancelToken>) -> Result<Heard> {
        let inner = self.inner.clone();
        let languages = whisper_languages(&languages);
        cancellable(&cancel, async move {
            let live = inner.live_within(LIVE_WAIT).await?;
            match transcribe_on(&live.conn, &path, languages, listener.as_ref()).await {
                // The stream ended without an answer: a host from before drops a request it
                // does not know and stays connected.
                Err(MauError::Unreachable) => {
                    let alive = tokio::time::timeout(PING_TIMEOUT, Inner::request_on(&live.conn, &Request::Ping)).await;
                    Err(if matches!(alive, Ok(Ok(Reply::Pong))) { MauError::Outdated } else { MauError::Unreachable })
                }
                r => r,
            }
        })
        .await
    }

    pub async fn key(&self, id: String, key: String) -> Result<()> {
        self.ask(Request::Key { id, key }).await.map(|_| ())
    }

    /// Starts an agent in `cwd`: a new conversation (with `prompt` as its first message), or a
    /// past one when `resume` names it; returns the new session id.
    /// `holder`: one of `Places::starts`; None lets the Mac pick, as hosts before it do.
    /// `space_name`: the name of the space made for it, when `space` is "new".
    #[allow(clippy::too_many_arguments)]
    pub async fn new_session(&self, agent: String, cwd: String, prompt: Option<String>, resume: Option<String>, space: Option<String>, model: Option<String>, holder: Option<String>, space_name: Option<String>) -> Result<String> {
        let inner = self.inner.clone();
        // Retried across reconnects: the token makes the Mac answer a repeat with the session
        // it already started.
        let token = format!("{:016x}{:08x}", unix_nanos() as u64, std::process::id() ^ rand_u32());
        let req = Request::NewSession { agent, cwd, prompt, resume, token: Some(token), space, model, holder, space_name };
        match spawn(async move { inner.request_retrying(req, NEW_SESSION_GIVE_UP).await }).await? {
            Reply::Created { id } => Ok(id),
            other => Err(unexpected(other)),
        }
    }

    /// Conversations on the Mac that no pane runs now, newest first.
    pub async fn recent(&self) -> Result<Vec<PastSession>> {
        match self.ask(Request::Recent).await? {
            Reply::Recent { list } => Ok(list),
            other => Err(unexpected(other)),
        }
    }

    /// One chat item in full (the live stream clips long tool input and output).
    pub async fn item(&self, id: String, idx: u64) -> Result<ChatItem> {
        match self.ask(Request::Item { id, idx }).await? {
            Reply::Item { item } => Ok(item),
            other => Err(unexpected(other)),
        }
    }

    /// A speech model as the Mac has it; asking starts the Mac's download.
    pub async fn model_info(&self, name: String) -> Result<ModelInfo> {
        match self.ask(Request::Model { name }).await? {
            Reply::Model { info } => Ok(info),
            other => Err(unexpected(other)),
        }
    }

    /// Switches Claude's permission mode: "default", "acceptEdits", "plan", "auto".
    pub async fn set_mode(&self, id: String, mode: String) -> Result<()> {
        self.ask(Request::SetMode { id, mode }).await.map(|_| ())
    }

    /// Suggestions for the word being typed in a session ("/co", "@log").
    pub async fn complete(&self, id: String, word: String) -> Result<Vec<Completion>> {
        match self.ask(Request::Complete { id, word }).await? {
            Reply::Completions { items } => Ok(items),
            other => Err(unexpected(other)),
        }
    }

    /// The last part of a background task's output.
    pub async fn task_output(&self, path: String) -> Result<String> {
        match self.ask(Request::TaskOutput { path }).await? {
            Reply::Output { text } => Ok(text),
            other => Err(unexpected(other)),
        }
    }

    /// Copies a picture the agent mentioned from the Mac into `dest` (a new file). A copy that
    /// fails leaves no file behind.
    pub async fn fetch_image(&self, path: String, dest: String) -> Result<u64> {
        let inner = self.inner.clone();
        spawn(async move {
            let fetched = async {
                let live = inner.live_within(LIVE_WAIT).await?;
                let fetch = fetch_file(&live.conn, Request::Image { path }, 0, &dest, MAX_IMAGE, Arc::new(NoProgress));
                tokio::time::timeout(Duration::from_secs(60), fetch).await.map_err(|_| MauError::TimedOut)?
            }
            .await;
            if fetched.is_err() {
                let _ = tokio::fs::remove_file(&dest).await;
            }
            fetched
        })
        .await
    }

    /// What the Mac has of a file session `id`'s agent wrote or named (`path` as it wrote it).
    pub async fn file_info(&self, id: String, path: String) -> Result<RemoteFile> {
        match self.ask(Request::FileInfo { id, path }).await? {
            Reply::File { file } => Ok(file),
            other => Err(unexpected(other)),
        }
    }

    /// Copies that file into `dest` (a new file), unless `have` (the `modified_ms` of the copy
    /// here) is still what the Mac has: then `dest` is not touched. Returns the Mac's file
    /// either way. A copy that fails leaves no file behind.
    pub async fn fetch_agent_file(&self, id: String, path: String, have: Option<i64>, dest: String, progress: Arc<dyn Progress>) -> Result<RemoteFile> {
        let inner = self.inner.clone();
        spawn(async move {
            let fetched = async {
                let live = inner.live_within(LIVE_WAIT).await?;
                let (mut send, mut recv) = live.conn.open_bi().await.map_err(|_| MauError::Unreachable)?;
                proto::write(&mut send, &Request::File { id, path, have }).await.map_err(|_| MauError::Unreachable)?;
                let read = tokio::time::timeout(FETCH_STALL, proto::read::<Reply>(&mut recv)).await.map_err(|_| MauError::TimedOut)?;
                let file = match transfer_reply(read)? {
                    Reply::File { file } => file,
                    other => return Err(unexpected(other)),
                };
                if have == Some(file.modified_ms) {
                    return Ok(file);
                }
                agent_file_fits(file.size)?;
                let got = receive(&mut recv, &dest, 0, file.size, progress.as_ref()).await?;
                if got != file.size {
                    return Err(MauError::Failed { message: format!("got {got} of {} bytes", file.size) });
                }
                Ok(file)
            }
            .await;
            if fetched.is_err() {
                let _ = tokio::fs::remove_file(&dest).await;
            }
            fetched
        })
        .await
    }

    /// Copies one model file from the Mac into `dest`, appending from `offset` (what `dest`
    /// already holds; anything past it is dropped). Returns the file's size on the phone
    /// afterwards, never more than the size the Mac gives for the file.
    pub async fn fetch_model_file(&self, name: String, path: String, offset: u64, dest: String, progress: Arc<dyn Progress>) -> Result<u64> {
        let inner = self.inner.clone();
        spawn(async move {
            let size = match inner.request_once(Request::Model { name: name.clone() }).await? {
                Reply::Model { info } => info.files.iter().find(|f| f.path == path).map(|f| f.size),
                other => return Err(unexpected(other)),
            };
            let size = size.ok_or_else(|| MauError::Failed { message: format!("{path} is not a file of {name}") })?;
            let live = inner.live_within(LIVE_WAIT).await?;
            fetch_file(&live.conn, Request::ModelFile { name, path, offset }, offset, &dest, size, progress).await
        })
        .await
    }

    /// Folders where agents ran recently, most recent first.
    pub async fn folders(&self) -> Result<Vec<String>> {
        match self.ask(Request::Folders).await? {
            Reply::Folders { list } => Ok(list),
            other => Err(unexpected(other)),
        }
    }

    /// The models each agent can start with.
    pub async fn agent_models(&self) -> Result<Vec<AgentModel>> {
        match self.ask(Request::AgentModels).await? {
            Reply::AgentModels { list } => Ok(list),
            other => Err(unexpected(other)),
        }
    }

    /// The computer's agents, holders and their words.
    pub async fn capabilities(&self) -> Result<Capabilities> {
        match self.ask(Request::Capabilities).await? {
            Reply::Capabilities { capabilities } => Ok(capabilities),
            other => Err(unexpected(other)),
        }
    }

    /// Herdr's spaces in sidebar order (none when the Mac does not run Herdr) and the holders
    /// a new session can start in.
    pub async fn places(&self) -> Result<Places> {
        match self.ask(Request::Spaces).await? {
            Reply::Spaces { list, starts, makes } => Ok(Places { spaces: list, starts, makes }),
            other => Err(unexpected(other)),
        }
    }

    /// The folders in `path` on the Mac ("" = home).
    pub async fn dir(&self, path: String) -> Result<Dir> {
        match self.ask(Request::Dir { path }).await? {
            Reply::Dir { dir } => Ok(dir),
            other => Err(unexpected(other)),
        }
    }
}

impl Mau {
    /// One request, one attempt, on our runtime.
    async fn ask(&self, req: Request) -> Result<Reply> {
        let inner = self.inner.clone();
        spawn(async move { inner.request_once(req).await }).await
    }
}

fn parse_ip(ip: Option<String>) -> Option<Ipv4Addr> {
    ip.and_then(|s| s.parse().ok())
}

fn unexpected(r: Reply) -> MauError {
    MauError::Failed { message: format!("unexpected reply: {r:?}") }
}

fn unix_nanos() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()
}

/// Runs `fut` on our runtime (UniFFI's executor has no tokio reactor of its own).
async fn spawn<T: Send + 'static>(fut: impl Future<Output = Result<T>> + Send + 'static) -> Result<T> {
    RT.spawn(fut).await.map_err(|e| MauError::Failed { message: e.to_string() })?
}

/// Runs `fut` on the core's runtime until it ends, `cancel` is cancelled or the call is
/// dropped; then `fut` is dropped with whatever streams it holds, and the computer sees the
/// phone give up.
async fn cancellable<T: Send + 'static>(cancel: &CancelToken, fut: impl Future<Output = Result<T>> + Send + 'static) -> Result<T> {
    struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);
    impl<T> Drop for AbortOnDrop<T> {
        fn drop(&mut self) {
            self.0.abort();
        }
    }
    let mut cancelled = cancel.cancelled.subscribe();
    if *cancelled.borrow_and_update() {
        return Err(MauError::Failed { message: "cancelled".into() });
    }
    let mut task = AbortOnDrop(RT.spawn(fut));
    tokio::select! {
        // An answer that is there wins over a cancel that comes with it.
        biased;
        r = &mut task.0 => r.map_err(|e| MauError::Failed { message: e.to_string() })?,
        _ = cancelled.wait_for(|c| *c) => Err(MauError::Failed { message: "cancelled".into() }),
    }
}

impl Inner {
    fn new(host: EndpointId, secret: Option<String>, relays: Vec<Relay>, key: Option<SecretKey>, push_key: Option<String>, physical_ip: Option<Ipv4Addr>, listener: Arc<dyn Listener>) -> Self {
        Inner {
            host,
            relays: Mutex::new(relays),
            list_generation: AtomicU64::new(crate::relays::generation()),
            secret,
            // One identity for every endpoint of this object: a new one on another relay
            // would be a phone the host does not know.
            key: Some(key.unwrap_or_else(SecretKey::generate)),
            push_key,
            listener,
            live: watch::channel(None).0,
            physical_ip: watch::channel(physical_ip).0,
            endpoint: Mutex::new(None),
            wake: Notify::new(),
            stopped: watch::channel(false).0,
            unpaired: AtomicBool::new(false),
            push: Mutex::new(None),
            live_start: Mutex::new(None),
            msg_seq: AtomicU64::new(0),
        }
    }

    /// Why nothing can be sent any more, once stopped.
    fn stop_reason(&self) -> MauError {
        if self.unpaired.load(Ordering::Relaxed) { MauError::Unpaired } else { MauError::Unreachable }
    }

    /// Waits for a live connection other than `generation` (any if nil); fails once stopped.
    async fn wait_live(&self, not: Option<u64>) -> Result<Live> {
        let mut rx = self.live.subscribe();
        let mut stopped = self.stopped.subscribe();
        loop {
            if *stopped.borrow_and_update() {
                return Err(self.stop_reason());
            }
            if let Some(l) = rx.borrow_and_update().clone()
                && Some(l.generation) != not
            {
                return Ok(l);
            }
            tokio::select! {
                _ = rx.changed() => {}
                _ = stopped.changed() => {}
            }
        }
    }

    async fn live(&self) -> Result<Live> {
        self.wait_live(None).await
    }

    async fn live_within(&self, limit: Duration) -> Result<Live> {
        tokio::time::timeout(limit, self.live()).await.map_err(|_| MauError::Unreachable)?
    }

    async fn request_on(conn: &Connection, req: &Request) -> anyhow::Result<Reply> {
        let (mut send, mut recv) = conn.open_bi().await?;
        proto::write(&mut send, req).await?;
        send.finish()?;
        proto::read::<Reply>(&mut recv).await?.ok_or_else(|| anyhow::anyhow!("no reply"))
    }

    /// One attempt on the current (or next) connection; a host-side error is returned as is.
    async fn request_once(&self, req: Request) -> Result<Reply> {
        let live = self.live_within(LIVE_WAIT).await?;
        match tokio::time::timeout(REQUEST_TIMEOUT, Self::request_on(&live.conn, &req)).await {
            Err(_) => Err(MauError::TimedOut),
            Ok(Err(_)) => Err(MauError::Unreachable),
            Ok(Ok(Reply::Err { message })) => Err(MauError::Rejected { message }),
            Ok(Ok(r)) => Ok(r),
        }
    }

    /// Retries on transport errors across reconnects until the Mac answers, for at most
    /// `give_up` in all (waiting for a connection included).
    async fn request_retrying(&self, req: Request, give_up: Duration) -> Result<Reply> {
        self.retrying(move || req.clone(), give_up).await
    }

    /// `request_retrying` with the request made anew for each attempt.
    async fn retrying(&self, req: impl Fn() -> Request, give_up: Duration) -> Result<Reply> {
        // Whether an attempt reached a connection: then running out of time means the Mac did
        // not answer, otherwise that there was no way to it.
        let tried = AtomicBool::new(false);
        let attempts = async {
            let mut live = self.live().await?;
            loop {
                tried.store(true, Ordering::Relaxed);
                match tokio::time::timeout(ATTEMPT_TIMEOUT, Self::request_on(&live.conn, &req())).await {
                    Ok(Ok(Reply::Err { message })) => return Err(MauError::Rejected { message }),
                    Ok(Ok(r)) => return Ok(r),
                    // Wait for a fresh connection, or retry on this one after a pause.
                    _ => {
                        live = tokio::select! {
                            l = self.wait_live(Some(live.generation)) => l?,
                            _ = tokio::time::sleep(Duration::from_secs(2)) => self.live().await?,
                        };
                    }
                }
            }
        };
        let outcome = tokio::time::timeout(give_up, attempts).await;
        match outcome {
            Ok(r) => r,
            Err(_) if tried.load(Ordering::Relaxed) => Err(MauError::TimedOut),
            Err(_) => Err(MauError::Unreachable),
        }
    }

    /// A new endpoint bound to `ip` (all interfaces if nil) on `relay`, in place of the one before.
    async fn new_endpoint(&self, ip: Option<Ipv4Addr>, relay: &Relay) -> anyhow::Result<Endpoint> {
        self.close_endpoint();
        let ep = bind(self.key.clone(), vec![], ip, relay).await?;
        if let Some(old) = self.endpoint.lock().unwrap().replace(ep.clone()) {
            tokio::spawn(async move { old.close().await });
        }
        Ok(ep)
    }

    /// The relay to look for the host on after `n` turns through the list.
    fn relay_at(&self, n: usize) -> Relay {
        self.follow_list();
        let relays = self.relays.lock().unwrap();
        relays[n % relays.len()].clone()
    }

    fn relay_count(&self) -> usize {
        self.follow_list();
        self.relays.lock().unwrap().len()
    }

    /// Our relays' list changed (`relays`): ours are the new list's from now on. Where the
    /// host was last stays first, one that left the list too, until it is found elsewhere.
    fn follow_list(&self) {
        let generation = crate::relays::generation();
        if self.list_generation.swap(generation, Ordering::Relaxed) == generation {
            return;
        }
        let mut relays = self.relays.lock().unwrap();
        let first = relays[0].clone();
        let rest = relays.split_off(1);
        *relays = candidates(first, rest);
    }

    /// The host is on `relay`: look there first from now on, and tell the app if that is news.
    /// Our two relays are one to the app: the host going from one to the other is no news, and
    /// they stay side by side in the list.
    fn found_on(&self, relay: Relay) {
        let ours = is_default_relay(&relay);
        let moved = {
            let mut relays = self.relays.lock().unwrap();
            if relays.first() == Some(&relay) {
                false
            } else {
                let was_ours = relays.first().is_some_and(is_default_relay);
                relays.retain(|r| r.url != relay.url);
                relays.insert(0, relay.clone());
                if ours {
                    // Both of ours, even when the list had neither (a move to ours).
                    for o in our_relays() {
                        if !relays.iter().any(|r| r.url == o.url) {
                            relays.push(o);
                        }
                    }
                    let (mut list, rest): (Vec<Relay>, Vec<Relay>) = relays.drain(..).partition(is_default_relay);
                    list.extend(rest);
                    // One that left our list is looked at no more once the host is elsewhere.
                    list.retain(|r| *r == relay || !is_default_relay(r) || is_listed(r));
                    *relays = list;
                }
                !(was_ours && ours)
            }
        };
        if moved {
            self.listener.relay_moved((!ours).then_some(relay));
        }
    }

    fn close_endpoint(&self) {
        if let Some(ep) = self.endpoint.lock().unwrap().take() {
            tokio::spawn(async move { ep.close().await });
        }
    }
}

/// Whether a late ping means a dead path or only a slow one. On a network that loses packets the
/// answer waits behind the chat being sent, for longer than `PING_TIMEOUT`; hanging up then
/// throws away what has arrived and starts it all over. A dead path brings nothing at all, so
/// the ping's time counts from the last datagram that came from the host on the path the ping
/// takes: with a direct path dead, the relay's beside it still brings a heartbeat now and then.
struct Pulse {
    asked: tokio::time::Instant,
    last: tokio::time::Instant,
    /// The path in use at the last look, and the datagrams that had come on it.
    heard: Option<(PathId, u64)>,
}

impl Pulse {
    fn new(heard: Option<(PathId, u64)>) -> Self {
        let now = tokio::time::Instant::now();
        Pulse { asked: now, last: now, heard }
    }

    /// What has come by now on the path in use. Another path than before counts from here on.
    fn look(&mut self, heard: Option<(PathId, u64)>) {
        if let (Some((was, before)), Some((is, now))) = (self.heard, heard)
            && was == is
            && now > before
        {
            self.last = tokio::time::Instant::now();
        }
        self.heard = heard;
    }

    /// The ping's time is up: until when to wait on, if the host was heard within `timeout`.
    fn wait_until(&self, timeout: Duration) -> Option<tokio::time::Instant> {
        let until = (self.last + timeout).min(self.asked + PING_GIVE_UP);
        (until > tokio::time::Instant::now()).then_some(until)
    }
}

/// Which way the next connect binds: all interfaces, or the physical interface's address with
/// a VPN up (see `run`).
#[derive(Debug, Default)]
struct Ways {
    /// The network the rest is about: its physical address while a VPN is up, nil without one.
    network: Option<Ipv4Addr>,
    /// Bound to the physical interface's address rather than all interfaces.
    pinned: bool,
    /// Failed connects in a row this way.
    failures: u32,
    /// This network already had its move to the physical interface for a direct path.
    moved_for_direct: bool,
    /// The connect under way is that move: the way before it worked.
    moving: bool,
}

impl Ways {
    /// The address the next connect binds to (nil: all interfaces) while the network's physical
    /// address is `physical`. Another network starts over with all interfaces.
    fn bind(&mut self, physical: Option<Ipv4Addr>) -> Option<Ipv4Addr> {
        if physical != self.network {
            *self = Ways { network: physical, ..Ways::default() };
        }
        if self.pinned { physical } else { None }
    }

    /// How long the connect under way may take.
    fn timeout(&self) -> Duration {
        if self.moving { MOVE_TIMEOUT } else { CONNECT_TIMEOUT }
    }

    /// A connect failed. True if the next one should go at once: the move for a direct path
    /// failed, and the way before it worked a moment ago.
    fn failed(&mut self) -> bool {
        if self.moving {
            self.moving = false;
            self.pinned = false;
            self.failures = 0;
            return true;
        }
        self.failures += 1;
        if self.failures >= TRIES_PER_BIND && self.network.is_some() {
            self.pinned = !self.pinned;
            self.failures = 0;
        }
        false
    }

    fn connected(&mut self) {
        self.failures = 0;
        self.moving = false;
    }

    /// A connection that is `direct` or not has been up for `up`: whether to leave it for the
    /// physical interface, once per network, in the hope of a direct path.
    fn move_for_direct(&mut self, direct: bool, up: Duration) -> bool {
        if direct || self.pinned || self.moved_for_direct || self.network.is_none() || up < RELAY_ONLY_SWITCH {
            return false;
        }
        self.pinned = true;
        self.moved_for_direct = true;
        self.moving = true;
        true
    }
}

/// Tracks which relay in `Inner::relays` the next connect tries.
#[derive(Debug, Default)]
struct RelayTurn {
    turn: usize,
    failures: u32,
}

impl RelayTurn {
    fn index(&self) -> usize {
        self.turn
    }

    /// A fresh network, foreground wake, or successful connect starts over at the last working
    /// relay (`relays[0]`) instead of finishing out timeouts on another relay.
    fn reset(&mut self) {
        self.turn = 0;
        self.failures = 0;
    }

    /// Record a failed connect. Returns `true` when every relay in a multi-relay list has been
    /// tried and we wrapped back to `0` (time to nudge the relay list).
    fn failed(&mut self, relay_count: usize, behind_vpn: bool) -> bool {
        self.failures += 1;
        let per_relay = if behind_vpn { TRIES_PER_RELAY + TRIES_PER_BIND } else { TRIES_PER_RELAY };
        if self.failures >= per_relay && relay_count > 1 {
            self.turn += 1;
            self.failures = 0;
            return self.turn % relay_count == 0;
        }
        false
    }
}

/// Connection manager: connect, keep pinging, reconnect when the path dies.
///
/// The endpoint binds all interfaces (IPv4 and IPv6, any route). Behind a VPN in TUN mode that
/// can fail (the tunnel drops or mangles UDP), so after `TRIES_PER_BIND` failed connects in a
/// row with a VPN up (`physical_ip` set) it binds to the physical interface's address instead,
/// which bypasses the tunnel; after as many failures that way it goes back, and so on. The
/// tunnel often carries the relay's TCP but defeats hole punching, so a connection that stays
/// relay-only for `RELAY_ONLY_SWITCH` with a VPN up also moves to the physical interface, once
/// per network; if that move does not connect within `MOVE_TIMEOUT`, it goes back at once. A
/// connection keeps the way that worked; a network change starts over (`Ways`).
///
/// A failed connect, or a connection that ended, drops its endpoint, so the next connect dials
/// the relay afresh: an endpoint's own link to the relay backs off for up to 16 s after
/// failures and hears neither a wake nor a network change. A network change (or a wake once a
/// connect has already hung) also ends a connect under way and returns to the last working
/// relay (`RelayTurn::reset`).
///
/// The host is looked for on the ticket's relay. After `TRIES_PER_RELAY` failed connects in a
/// row it is looked for on the app's next relay, and so on round the list: another phone may
/// have moved it (`Mau::move_host`). Where it is found becomes the first place to look.
async fn run(inner: Arc<Inner>) {
    let mut stopped = inner.stopped.subscribe();
    let mut net = inner.physical_ip.subscribe();
    let mut generation = 0u64;
    let mut backoff = BACKOFF_FIRST;
    let mut ways = Ways::default();
    let mut relays = RelayTurn::default();
    'outer: loop {
        if *stopped.borrow_and_update() {
            break;
        }
        inner.listener.connection(ConnState::Connecting);
        // A wake from before is spent: this connect is the check it asked for.
        let _ = tokio::time::timeout(Duration::ZERO, inner.wake.notified()).await;
        let physical = *net.borrow_and_update();
        let bind_ip = ways.bind(physical);
        let relay = inner.relay_at(relays.index());
        let outcome = {
            let attempt = async {
                let endpoint = inner.new_endpoint(bind_ip, &relay).await?;
                let url = crate::relay_address(&relay.url)?;
                let conn = endpoint.connect(EndpointAddr::new(inner.host).with_relay_url(url), proto::ALPN).await?;
                // Introduce ourselves first. A Mac from before pairing does not know the
                // request; it is the Mac that decides, so carry on then.
                let hello = Request::Hello { secret: inner.secret.clone() };
                let unpaired = matches!(Inner::request_on(&conn, &hello).await, Ok(Reply::Unpaired));
                anyhow::Ok((endpoint, conn, unpaired))
            };
            let attempt_started = tokio::time::Instant::now();
            tokio::pin!(attempt);
            let attempt_deadline = tokio::time::sleep(ways.timeout());
            tokio::pin!(attempt_deadline);
            loop {
                tokio::select! {
                    r = &mut attempt => break Ok(r),
                    _ = &mut attempt_deadline => break Err(()),
                    _ = stopped.changed() => break 'outer,
                    // The connect was on the old path: start over on the new one with a new endpoint.
                    r = net.changed() => {
                        if r.is_err() {
                            break 'outer;
                        }
                        inner.close_endpoint();
                        backoff = BACKOFF_FIRST;
                        relays.reset();
                        continue 'outer;
                    }
                    _ = inner.wake.notified() => {
                        // Only abort an attempt that has already hung past WAKE_PING_TIMEOUT;
                        // a wake arriving right after a fresh attempt started is dropped cleanly.
                        if attempt_started.elapsed() >= WAKE_PING_TIMEOUT {
                            inner.close_endpoint();
                            backoff = BACKOFF_FIRST;
                            relays.reset();
                            continue 'outer;
                        }
                    }
                }
            }
        };
        let (endpoint, conn) = match outcome {
            Ok(Ok((_, conn, true))) => {
                conn.close(0u32.into(), b"unpaired");
                inner.unpaired.store(true, Ordering::Relaxed);
                inner.listener.connection(ConnState::Unpaired);
                inner.stopped.send_replace(true);
                break;
            }
            Ok(Ok((endpoint, conn, false))) => (endpoint, conn),
            failed => {
                inner.close_endpoint();
                if ways.failed() {
                    continue;
                }
                let reason = match failed {
                    Ok(Err(e)) => format!("{e:#}"),
                    _ => "timeout".into(),
                };
                inner.listener.connection(ConnState::Offline { reason });
                if relays.failed(inner.relay_count(), physical.is_some()) {
                    // Not on any relay we know of: our list may have changed meanwhile (the host
                    // follows a new one at once), so ask for it again (`relays::nudge`).
                    crate::relays::nudge();
                }
                tokio::select! {
                    _ = tokio::time::sleep(jittered(backoff)) => backoff = (backoff * 2).min(BACKOFF_LAST),
                    _ = inner.wake.notified() => {
                        backoff = BACKOFF_FIRST;
                        relays.reset();
                    }
                    r = net.changed() => {
                        if r.is_err() {
                            break;
                        }
                        backoff = BACKOFF_FIRST;
                        relays.reset();
                    }
                    _ = stopped.changed() => break,
                }
                continue;
            }
        };
        ways.connected();
        // Found elsewhere than where it was last: look there first from now on.
        inner.found_on(relay.clone());
        relays.reset();
        backoff = BACKOFF_FIRST;
        generation += 1;
        spawn_direct_path_keeper(endpoint, relay, conn.clone(), false);
        inner.live.send_replace(Some(Live { generation, conn: conn.clone() }));
        if let Some((token, env)) = inner.push.lock().unwrap().clone() {
            let (c, key) = (conn.clone(), inner.push_key.clone());
            tokio::spawn(async move {
                let _ = Inner::request_on(&c, &Request::RegisterPush { token, env, key }).await;
            });
        }
        if let Some((token, env)) = inner.live_start.lock().unwrap().clone() {
            let (c, key) = (conn.clone(), inner.push_key.clone());
            tokio::spawn(async move {
                let _ = Inner::request_on(&c, &Request::RegisterLive { token, env, start: true, key }).await;
            });
        }
        // Health loop.
        let mut check_now = true;
        let connected = Instant::now();
        loop {
            let mut timeout = PING_TIMEOUT;
            if !check_now {
                tokio::select! {
                    _ = conn.closed() => break,
                    _ = stopped.changed() => break 'outer,
                    r = net.changed() => {
                        let new_physical = *net.borrow_and_update();
                        // Bound to the old network's address: that socket is no good now.
                        if r.is_err() || (ways.pinned && new_physical != physical) {
                            break;
                        }
                        timeout = WAKE_PING_TIMEOUT;
                    }
                    _ = inner.wake.notified() => timeout = WAKE_PING_TIMEOUT,
                    _ = tokio::time::sleep(PING_EVERY) => {}
                }
            }
            check_now = false;
            let started = Instant::now();
            let heard = || conn.paths().iter().find(|p| p.is_selected()).map(|p| (p.id(), p.stats().udp_rx.datagrams));
            // Past its time, waited for only because the host is heard. The apps are not told:
            // to them Online means an answer, and what is on screen would pass for current.
            let mut late = false;
            let mut pulse = Pulse::new(heard());
            let ping = Inner::request_on(&conn, &Request::Ping);
            tokio::pin!(ping);
            let deadline = tokio::time::sleep(timeout);
            tokio::pin!(deadline);
            let mut shortened = timeout <= WAKE_PING_TIMEOUT;
            let reply = loop {
                tokio::select! {
                    r = &mut ping => break Ok(r),
                    _ = tokio::time::sleep(PULSE_LOOK) => pulse.look(heard()),
                    _ = &mut deadline => {
                        pulse.look(heard());
                        match pulse.wait_until(if shortened { WAKE_PING_TIMEOUT } else { timeout }) {
                            Some(until) => {
                                late = true;
                                deadline.as_mut().reset(until);
                            }
                            None => break Err(()),
                        }
                    }
                    _ = stopped.changed() => break 'outer,
                    r = net.changed() => {
                        let new_physical = *net.borrow_and_update();
                        // Late already: "Try again", or a network that may not carry this one.
                        if r.is_err() || late || (ways.pinned && new_physical != physical) {
                            break Err(());
                        }
                        if !shortened {
                            shortened = true;
                            let cap = tokio::time::Instant::now() + WAKE_PING_TIMEOUT;
                            if cap < deadline.deadline() {
                                deadline.as_mut().reset(cap);
                            }
                        }
                    }
                    _ = inner.wake.notified(), if !shortened => {
                        shortened = true;
                        let cap = tokio::time::Instant::now() + WAKE_PING_TIMEOUT;
                        if cap < deadline.deadline() {
                            deadline.as_mut().reset(cap);
                        }
                    }
                }
            };
            match reply {
                Ok(Ok(Reply::Pong)) => {
                    let direct = conn.paths().iter().find(|p| p.is_selected()).is_some_and(|p| !p.is_relay());
                    let rtt_ms = started.elapsed().as_secs_f64() * 1000.0;
                    inner.listener.connection(ConnState::Online { direct, rtt_ms });
                    if ways.move_for_direct(direct, connected.elapsed()) {
                        break;
                    }
                }
                _ => break,
            }
        }
        inner.live.send_replace(None);
        conn.close(0u32.into(), b"reconnect");
        // The next connect dials afresh: this endpoint's relay link may have gone with the path
        // (and is closed in the background, not within the next connect's time).
        inner.close_endpoint();
    }
    inner.live.send_replace(None);
    inner.close_endpoint();
}

/// `d` give or take a quarter, so phones do not retry in step.
fn jittered(d: Duration) -> Duration {
    let r = (rand_u32() % 1000) as f64 / 1000.0;
    d.mul_f64(0.75 + 0.5 * r)
}

struct NoProgress;

impl Progress for NoProgress {
    fn bytes(&self, _have: u64) {}
}

fn failed(e: impl std::fmt::Display) -> MauError {
    MauError::Failed { message: e.to_string() }
}

/// The Mac's reply to a transfer: its own error as `Rejected`, anything else as a failure.
fn transfer_reply(reply: anyhow::Result<Option<Reply>>) -> Result<Reply> {
    match reply {
        Ok(Some(Reply::Err { message })) => Err(MauError::Rejected { message }),
        Ok(Some(r)) => Ok(r),
        Ok(None) => Err(MauError::Unreachable),
        Err(_) => Err(MauError::Unreachable),
    }
}

/// No bytes from the Mac for this long: the transfer is stuck (the Mac or the path went away
/// without closing the stream), and fails instead of keeping the screen waiting for good.
const FETCH_STALL: Duration = Duration::from_secs(30);
/// The largest picture the Mac sends (host/src/server.rs `image_path`).
const MAX_IMAGE: u64 = 30 << 20;

/// Asks the Mac for a file and writes it into `dest` from `offset`; `size`: the most `dest`
/// may come to.
async fn fetch_file(conn: &Connection, req: Request, offset: u64, dest: &str, size: u64, progress: Arc<dyn Progress>) -> Result<u64> {
    let (mut send, mut recv) = conn.open_bi().await.map_err(|_| MauError::Unreachable)?;
    proto::write(&mut send, &req).await.map_err(|_| MauError::Unreachable)?;
    match transfer_reply(proto::read::<Reply>(&mut recv).await)? {
        Reply::Ok => {}
        other => return Err(unexpected(other)),
    }
    receive(&mut recv, dest, offset, size, progress.as_ref()).await
}

/// Writes what `recv` brings into `dest` from `offset` (what was there past it goes), up to
/// `size` bytes in all: a Mac that sends more fails the copy rather than filling the phone.
async fn receive(recv: &mut (impl tokio::io::AsyncRead + Unpin), dest: &str, offset: u64, size: u64, progress: &dyn Progress) -> Result<u64> {
    use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
    let mut out = tokio::fs::OpenOptions::new().create(true).write(true).truncate(false).open(dest).await.map_err(failed)?;
    let len = out.metadata().await.map_err(failed)?.len();
    if len < offset || offset > size {
        return Err(MauError::Failed { message: format!("cannot resume at {offset}: the file has {len} of {size} bytes") });
    }
    out.set_len(offset).await.map_err(failed)?;
    out.seek(std::io::SeekFrom::Start(offset)).await.map_err(failed)?;
    let mut buf = vec![0u8; 256 * 1024];
    let mut have = offset;
    let mut since = 0u64;
    loop {
        let n = match tokio::time::timeout(FETCH_STALL, recv.read(&mut buf)).await {
            Err(_) => return Err(MauError::TimedOut),
            Ok(r) => r.map_err(|_| MauError::Unreachable)?,
        };
        if n == 0 {
            break;
        }
        if have + n as u64 > size {
            return Err(MauError::Failed { message: format!("the host sent more than the {size} bytes expected") });
        }
        out.write_all(&buf[..n]).await.map_err(failed)?;
        have += n as u64;
        since += n as u64;
        if since >= 512 * 1024 {
            since = 0;
            progress.bytes(have);
        }
    }
    out.flush().await.map_err(failed)?;
    progress.bytes(have);
    Ok(have)
}

/// An agent's file the phone takes: no bigger than the host hands out.
fn agent_file_fits(size: u64) -> Result<()> {
    if size > AGENT_FILE_MAX {
        return Err(MauError::Failed { message: format!("too big ({} MB, at most {} MB)", size >> 20, AGENT_FILE_MAX >> 20) });
    }
    Ok(())
}

/// Streams the file at `path` after `header` (built from its size), and returns the reply.
async fn send_file(conn: &Connection, path: &str, header: impl FnOnce(u64) -> Request) -> Result<Reply> {
    use tokio::io::AsyncReadExt;
    let file = tokio::fs::File::open(path).await.map_err(failed)?;
    let size = file.metadata().await.map_err(failed)?.len();
    if size > MAX_UPLOAD {
        return Err(MauError::Failed { message: format!("larger than {} MB", MAX_UPLOAD >> 20) });
    }
    let (mut send, mut recv) = conn.open_bi().await.map_err(|_| MauError::Unreachable)?;
    proto::write(&mut send, &header(size)).await.map_err(|_| MauError::Unreachable)?;
    let mut body = tokio::io::BufReader::with_capacity(256 * 1024, file.take(size));
    tokio::io::copy_buf(&mut body, &mut send).await.map_err(|_| MauError::Unreachable)?;
    send.finish().map_err(|_| MauError::Unreachable)?;
    transfer_reply(proto::read::<Reply>(&mut recv).await)
}

async fn upload_file(conn: &Connection, name: String, path: &str) -> Result<String> {
    match send_file(conn, path, |size| Request::Upload { name, size }).await? {
        Reply::Uploaded { path } => Ok(path),
        other => Err(unexpected(other)),
    }
}

async fn send_dictation(conn: &Connection, id: String, at: i64, text: String, engine: String, path: &str) -> Result<()> {
    match send_file(conn, path, |size| Request::Dictation { id, at, text, engine, size }).await? {
        Reply::Ok => Ok(()),
        other => Err(unexpected(other)),
    }
}

/// The longest the host may stay silent while it gets a take (it answers every few seconds,
/// from while the take still arrives to the text).
const TRANSCRIBE_STALL: Duration = Duration::from_secs(30);

/// Languages as BCP 47 tags ("ru-RU", "zh-Hans-CN") or Java's old codes ("iw") turned into
/// Whisper's codes ("ru", "zh", "he"), once each, in order. The host ignores ones it does not
/// know.
fn whisper_languages(tags: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tag in tags {
        let code = tag.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
        let code = match code.as_str() {
            "iw" => "he",
            "in" => "id",
            "ji" => "yi",
            "nb" => "no",
            "jv" => "jw",
            "fil" => "tl",
            c => c,
        }
        .to_string();
        if (2..=3).contains(&code.len()) && code.chars().all(|c| c.is_ascii_alphabetic()) && !out.contains(&code) {
            out.push(code);
        }
    }
    out
}

/// Sends the take and waits for its text, telling `listener` how the host gets on; the host's
/// news comes while the take still goes, so a slow upload is not taken for silence. A stream
/// that ends without an answer is `Unreachable`; the take not read here is `Failed`.
async fn transcribe_on(conn: &Connection, path: &str, languages: Vec<String>, listener: &dyn TranscribeListener) -> Result<Heard> {
    // All of it first (19 MB at most): a file that cannot be read is never blamed on the host.
    let take = tokio::fs::read(path).await.map_err(failed)?;
    let size = take.len() as u64;
    if size > proto::MAX_TRANSCRIBE {
        return Err(MauError::Failed { message: "longer than 10 minutes".into() });
    }
    let (mut send, mut recv) = conn.open_bi().await.map_err(|_| MauError::Unreachable)?;
    let sending = async {
        proto::write(&mut send, &Request::Transcribe { size, languages }).await?;
        send.write_all(&take).await?;
        send.finish()?;
        anyhow::Ok(())
    };
    let hearing = hear_text(&mut recv, listener);
    tokio::pin!(sending, hearing);
    let mut sent = false;
    loop {
        tokio::select! {
            r = &mut sending, if !sent => match r {
                Ok(()) => sent = true,
                Err(_) => return Err(MauError::Unreachable),
            },
            heard = &mut hearing => return heard,
        }
    }
}

/// The host's answers to a `Transcribe`, up to the text. One this phone cannot read (a newer
/// host's news) is passed over.
async fn hear_text(recv: &mut (impl tokio::io::AsyncRead + Unpin), listener: &dyn TranscribeListener) -> Result<Heard> {
    loop {
        match tokio::time::timeout(TRANSCRIBE_STALL, proto::read::<Reply>(recv)).await {
            Err(_) => return Err(MauError::TimedOut),
            Ok(Ok(Some(Reply::Preparing { done, total }))) => listener.preparing(done, total),
            Ok(Ok(Some(Reply::Transcribing))) => listener.transcribing(),
            Ok(Ok(Some(Reply::Heard { heard }))) => return Ok(heard),
            Ok(Ok(Some(Reply::Err { message }))) => return Err(MauError::Rejected { message }),
            Ok(Ok(Some(other))) => return Err(unexpected(other)),
            Ok(Err(e)) if e.downcast_ref::<serde_json::Error>().is_some() => {}
            Ok(Ok(None) | Err(_)) => return Err(MauError::Unreachable),
        }
    }
}

async fn open_watch(conn: &Connection, req: &Request) -> anyhow::Result<(SendStream, RecvStream)> {
    let (mut send, recv) = conn.open_bi().await?;
    proto::write(&mut send, req).await?;
    Ok((send, recv))
}

/// After a watch stream ended: the next connection, or another try on this one in a second.
async fn before_rewatch(inner: &Inner, generation: u64) {
    tokio::select! {
        _ = inner.wait_live(Some(generation)) => {}
        _ = tokio::time::sleep(Duration::from_secs(1)) => {}
    }
}

async fn watch_sessions(inner: Arc<Inner>) {
    while let Ok(live) = inner.live().await {
        if let Ok((_send, mut recv)) = open_watch(&live.conn, &Request::WatchSessions).await {
            while let Ok(Some(ev)) = proto::read::<Event>(&mut recv).await {
                match ev {
                    Event::Sessions { list } => inner.listener.sessions(list),
                    Event::Usage { usage } => inner.listener.usage(usage),
                    _ => {}
                }
            }
        }
        before_rewatch(&inner, live.generation).await;
    }
}

async fn watch_session(inner: Arc<Inner>, id: String, chat_from: u64, chat_key: Option<String>, listener: Arc<dyn SessionListener>) {
    let mut chat_key = chat_key;
    let mut resume = Resume::new(chat_from);
    while let Ok(live) = inner.live().await {
        let req = Request::Watch { id: id.clone(), chat_from: resume.from(), chat_key: chat_key.clone() };
        if let Ok((_send, mut recv)) = open_watch(&live.conn, &req).await {
            while let Ok(Some(ev)) = proto::read::<Event>(&mut recv).await {
                match ev {
                    Event::Chat { items, reset, key } => {
                        if key.is_some() {
                            chat_key.clone_from(&key);
                        }
                        resume.add(&items, reset);
                        listener.chat(items, reset, key, resume.from());
                    }
                    Event::State { status, choices, activity, question, form } => listener.state(status, choices, activity, question, form),
                    Event::Meta { meta } => listener.meta(meta),
                    Event::Gone => {
                        listener.gone();
                        return;
                    }
                    Event::Sessions { .. } | Event::Usage { .. } => {}
                }
            }
        }
        before_rewatch(&inner, live.generation).await;
    }
}

/// Whether `relay` is in our relays' list now (`relays::is_listed`).
fn is_listed(relay: &Relay) -> bool {
    relay_address(&relay.url).is_ok_and(|u| crate::relays::is_listed(&u))
}

/// Where to look for a host: `first`, then the other relays of the list, each once (by its
/// address); ones that are not relay addresses are left out. Ours stands for all of our relays
/// (`our_relays`), the one named first; one that left our list is kept only as `first`.
fn candidates(first: Relay, others: Vec<Relay>) -> Vec<Relay> {
    let mut out: Vec<Relay> = vec![];
    let add = |r: Relay, out: &mut Vec<Relay>| {
        let Ok(url) = relay_address(&r.url) else { return };
        if !out.iter().any(|o| relay_address(&o.url).is_ok_and(|u| u == url)) {
            out.push(Relay { url: url.to_string(), token: r.token });
        }
    };
    for (i, r) in std::iter::once(first).chain(others).enumerate() {
        let ours = is_default_relay(&r);
        if i == 0 {
            // Where it was last, as it is.
            out.push(r);
        } else if !ours {
            add(r, &mut out);
        }
        if ours {
            for o in our_relays() {
                add(o, &mut out);
            }
        }
    }
    out
}

fn decode_key(hex: &str) -> Option<[u8; 32]> {
    let hex = hex.trim();
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, chunk) in hex.as_bytes().chunks(2).enumerate() {
        out[i] = u8::from_str_radix(std::str::from_utf8(chunk).ok()?, 16).ok()?;
    }
    Some(out)
}

fn rand_u32() -> u32 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(unix_nanos());
    h.finish() as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{Role, Tool};

    #[test]
    fn an_agent_file_is_no_bigger_than_the_host_hands_out() {
        assert!(agent_file_fits(AGENT_FILE_MAX).is_ok());
        assert!(agent_file_fits(AGENT_FILE_MAX + 1).is_err());
        assert!(agent_file_fits(u64::MAX).is_err());
    }

    struct Quiet;
    impl Listener for Quiet {
        fn connection(&self, _state: ConnState) {}
        fn sessions(&self, _list: Vec<SessionInfo>) {}
        fn usage(&self, _usage: Vec<AgentUsage>) {}
        fn relay_moved(&self, _relay: Option<Relay>) {}
    }

    fn inner() -> Inner {
        let (host, secret, relay) = parse_ticket("mau1:ae58ff8833241ac82d6ff7611046ed67b5072d142c588d0063e942d9a75502b6").unwrap();
        Inner::new(host, secret, vec![relay], None, None, None, Arc::new(Quiet))
    }

    fn relay(url: &str) -> Relay {
        Relay { url: url.into(), token: None }
    }

    #[test]
    fn the_host_is_looked_for_on_each_relay_once() {
        let mine = relay("https://relay.example.com/");
        let list = candidates(mine.clone(), vec![relay("relay.example.com"), relay("not a url"), default_relay(), relay("http://10.0.0.2:3340")]);
        let urls: Vec<&str> = list.iter().map(|r| r.url.as_str()).collect();
        let second = our_relays()[1].clone();
        assert_eq!(urls, [mine.url.as_str(), default_relay().url.as_str(), second.url.as_str(), "http://10.0.0.2:3340/"]);
    }

    struct Moves(Mutex<Vec<Option<Relay>>>);
    impl Listener for Moves {
        fn connection(&self, _state: ConnState) {}
        fn sessions(&self, _list: Vec<SessionInfo>) {}
        fn usage(&self, _usage: Vec<AgentUsage>) {}
        fn relay_moved(&self, relay: Option<Relay>) {
            self.0.lock().unwrap().push(relay);
        }
    }

    #[test]
    fn where_the_host_is_found_comes_first_and_the_app_hears_of_it() {
        let moves = Arc::new(Moves(Mutex::new(vec![])));
        let (host, _, _) = parse_ticket("mau1:ae58ff8833241ac82d6ff7611046ed67b5072d142c588d0063e942d9a75502b6").unwrap();
        let mine = relay("https://relay.example.com/");
        let inner = Inner::new(host, None, candidates(default_relay(), vec![mine.clone()]), None, None, None, moves.clone());
        inner.found_on(default_relay());
        assert!(moves.0.lock().unwrap().is_empty(), "already there");
        inner.found_on(mine.clone());
        inner.found_on(default_relay());
        assert_eq!(*moves.0.lock().unwrap(), [Some(mine.clone()), None]);
        // Ours stay side by side.
        assert_eq!(*inner.relays.lock().unwrap(), [default_relay(), our_relays()[1].clone(), mine]);
    }

    #[test]
    fn the_host_on_our_second_relay_is_looked_for_there_first_and_is_no_news() {
        let moves = Arc::new(Moves(Mutex::new(vec![])));
        let (host, _, ours) = parse_ticket("mau1:ae58ff8833241ac82d6ff7611046ed67b5072d142c588d0063e942d9a75502b6").unwrap();
        let mine = relay("https://relay.example.com/");
        let second = our_relays()[1].clone();
        // The app lists ours by its first address only: the second comes with it.
        let list = candidates(ours.clone(), vec![relay(crate::RELAY_URL), mine.clone()]);
        assert_eq!(list, [ours.clone(), second.clone(), mine.clone()]);
        let inner = Inner::new(host, None, list, None, None, None, moves.clone());
        inner.found_on(second.clone());
        assert_eq!(*inner.relays.lock().unwrap(), [second.clone(), ours.clone(), mine.clone()]);
        inner.found_on(ours.clone());
        assert!(moves.0.lock().unwrap().is_empty(), "one relay to the app");
        // From the person's own relay to our second one is news: ours again.
        inner.found_on(mine.clone());
        inner.found_on(second.clone());
        assert_eq!(*moves.0.lock().unwrap(), [Some(mine.clone()), None]);
        assert_eq!(*inner.relays.lock().unwrap(), [second, ours, mine]);
    }

    #[test]
    fn a_host_moved_to_ours_is_looked_for_on_both() {
        // Ours taken out of the list: only the person's own relay to look on.
        let (host, _, _) = parse_ticket("mau1:ae58ff8833241ac82d6ff7611046ed67b5072d142c588d0063e942d9a75502b6").unwrap();
        let mine = relay("https://relay.example.com/");
        let inner = Inner::new(host, None, candidates(mine.clone(), vec![]), None, None, None, Arc::new(Quiet));
        inner.found_on(default_relay());
        assert_eq!(*inner.relays.lock().unwrap(), [default_relay(), our_relays()[1].clone(), mine]);
    }

    #[test]
    fn a_host_on_its_own_relay_is_looked_for_on_ours_only_if_listed() {
        let mine = relay("https://relay.example.com/");
        assert_eq!(candidates(mine.clone(), vec![]), [mine.clone()]);
        assert_eq!(candidates(mine.clone(), vec![relay(crate::RELAY_URL)]), [mine, default_relay(), our_relays()[1].clone()]);
    }

    #[test]
    fn relays_added_later_are_looked_in_too() {
        let (host, secret, ours) = parse_ticket("mau1:ae58ff8833241ac82d6ff7611046ed67b5072d142c588d0063e942d9a75502b6").unwrap();
        let mau = Mau { inner: Arc::new(Inner::new(host, secret, vec![ours.clone()], None, None, None, Arc::new(Quiet))) };
        let mine = relay("https://relay.example.com/");
        mau.set_relays(vec![mine.clone()]);
        let second = our_relays()[1].clone();
        assert_eq!(*mau.inner.relays.lock().unwrap(), [ours.clone(), second.clone(), mine]);
        // Where the host is stays, even taken out of the list (ours: both).
        mau.set_relays(vec![]);
        assert_eq!(*mau.inner.relays.lock().unwrap(), [ours, second]);
        mau.inner.stopped.send_replace(true);
    }

    fn our_list(urls: &[&str]) -> crate::relays::List {
        let relays = urls.iter().map(|u| crate::relays::OurRelay { url: u.parse().unwrap(), ip: None, token: None }).collect();
        crate::relays::List { issued: 1, relays }
    }

    #[test]
    fn a_host_on_ours_is_looked_for_on_every_relay_of_our_list() {
        let ours = ["https://r1.example.com/", "https://r2.example.com/", "https://r3.example.com/"];
        crate::relays::with_list(our_list(&ours), || {
            let moves = Arc::new(Moves(Mutex::new(vec![])));
            let (host, _, first) = parse_ticket("mau1:ae58ff8833241ac82d6ff7611046ed67b5072d142c588d0063e942d9a75502b6").unwrap();
            assert_eq!(first.url, ours[0]);
            let mine = relay("https://mine.example.com/");
            // The app names ours by the address it always had: all three come with it.
            let list = candidates(first, vec![relay(crate::RELAY_URL), mine.clone()]);
            let urls: Vec<&str> = list.iter().map(|r| r.url.as_str()).collect();
            assert_eq!(urls, [ours[0], ours[1], ours[2], mine.url.as_str()]);
            // Found on the third: looked for there first, ours side by side, and no news.
            let inner = Inner::new(host, None, list, None, None, None, moves.clone());
            let third = our_relays()[2].clone();
            inner.found_on(third.clone());
            let urls: Vec<String> = inner.relays.lock().unwrap().iter().map(|r| r.url.clone()).collect();
            assert_eq!(urls, [ours[2], ours[0], ours[1], mine.url.as_str()]);
            assert!(moves.0.lock().unwrap().is_empty());
            assert_eq!(third.token, crate::our_token(), "ours bring their token");
        });
    }

    #[test]
    fn a_new_list_takes_the_place_of_the_old_one() {
        let (host, _, _) = parse_ticket("mau1:ae58ff8833241ac82d6ff7611046ed67b5072d142c588d0063e942d9a75502b6").unwrap();
        let mine = relay("https://mine.example.com/");
        let moves = Arc::new(Moves(Mutex::new(vec![])));
        let old = ["https://r1.example.com/", "https://r2.example.com/"];
        crate::relays::with_list(our_list(&old), || {
            let inner = Inner::new(host, None, candidates(default_relay(), vec![mine.clone()]), None, None, None, moves.clone());
            assert_eq!(inner.relay_count(), 3);
            // The host was last on r2. A new list takes r2 out and brings r3: r2 stays first, as
            // the host may be there still; r1 and r3 follow.
            inner.found_on(our_relays()[1].clone());
            crate::relays::with_list(our_list(&["https://r1.example.com/", "https://r3.example.com/"]), || {
                let urls = || inner.relays.lock().unwrap().iter().map(|r| r.url.clone()).collect::<Vec<_>>();
                assert_eq!(inner.relay_count(), 4);
                assert_eq!(urls(), [old[1], old[0], "https://r3.example.com/", mine.url.as_str()]);
                // Found on r3: r2 is looked at no more, and to the app nothing moved.
                inner.found_on(our_relays()[1].clone());
                assert_eq!(urls(), ["https://r3.example.com/", old[0], mine.url.as_str()]);
                assert!(moves.0.lock().unwrap().is_empty());
            });
        });
    }

    const WIFI: Option<Ipv4Addr> = Some(Ipv4Addr::new(192, 168, 1, 20));

    #[test]
    fn without_a_vpn_every_connect_binds_all_interfaces() {
        let mut ways = Ways::default();
        for _ in 0..10 {
            assert_eq!(ways.bind(None), None);
            assert!(!ways.failed());
        }
        assert!(!ways.move_for_direct(false, RELAY_ONLY_SWITCH * 10));
    }

    #[test]
    fn behind_a_vpn_failures_take_turns_between_the_two_ways() {
        let mut ways = Ways::default();
        let mut binds = vec![];
        for _ in 0..4 {
            binds.push(ways.bind(WIFI));
            assert!(!ways.failed(), "no failure goes again at once");
        }
        assert_eq!(binds, [None, WIFI, None, WIFI]);
        // The way that worked is kept for the first reconnect attempt after a drop.
        assert_eq!(ways.bind(WIFI), None);
        ways.connected();
        assert_eq!(ways.bind(WIFI), None);
        assert!(!ways.failed());
        assert_eq!(ways.bind(WIFI), WIFI);
    }

    #[test]
    fn relay_turn_rotates_and_resets_to_last_working_relay() {
        // Without a VPN: one failed attempt per relay before trying the next.
        let mut r = RelayTurn::default();
        assert_eq!(r.index(), 0);
        assert!(!r.failed(2, false));
        assert_eq!(r.index(), 1);
        assert!(r.failed(2, false), "wrapped back to 0: nudge relay list");
        assert_eq!(r.index() % 2, 0);
        // Behind a VPN: tries both bind modes on each relay before advancing.
        let mut v = RelayTurn::default();
        assert!(!v.failed(2, true));
        assert_eq!(v.index(), 0);
        assert!(!v.failed(2, true));
        assert_eq!(v.index(), 1);
        v.reset();
        assert_eq!(v.index(), 0);
        assert!(!v.failed(2, true));
        assert_eq!(v.index(), 0, "reset cleared prior failure count too");
    }

    #[test]
    fn a_failed_move_for_a_direct_path_goes_back_at_once() {
        let mut ways = Ways::default();
        assert_eq!(ways.bind(WIFI), None);
        ways.connected();
        assert!(!ways.move_for_direct(true, RELAY_ONLY_SWITCH), "already direct");
        assert!(!ways.move_for_direct(false, RELAY_ONLY_SWITCH / 2), "not long enough on the relay");
        assert!(ways.move_for_direct(false, RELAY_ONLY_SWITCH));
        assert_eq!(ways.bind(WIFI), WIFI);
        assert_eq!(ways.timeout(), MOVE_TIMEOUT);
        assert!(ways.failed(), "the way before worked: again at once");
        assert_eq!(ways.bind(WIFI), None);
        assert_eq!(ways.timeout(), CONNECT_TIMEOUT);
        // Once per network: a relay-only connection stays where it is.
        ways.connected();
        assert!(!ways.move_for_direct(false, RELAY_ONLY_SWITCH * 2));
        // Failures after it count as usual.
        assert!(!ways.failed());
        assert_eq!(ways.bind(WIFI), WIFI);
    }

    #[test]
    fn a_move_that_connects_stays() {
        let mut ways = Ways::default();
        ways.bind(WIFI);
        ways.connected();
        assert!(ways.move_for_direct(false, RELAY_ONLY_SWITCH));
        assert_eq!(ways.bind(WIFI), WIFI);
        ways.connected();
        assert_eq!(ways.timeout(), CONNECT_TIMEOUT);
        // The first reconnect after a drop still tries the way that worked before flipping.
        assert_eq!(ways.bind(WIFI), WIFI);
        assert!(!ways.failed(), "a failure later is an ordinary one");
        assert_eq!(ways.bind(WIFI), None);
    }

    #[test]
    fn another_network_starts_over() {
        let mut ways = Ways::default();
        ways.bind(WIFI);
        ways.connected();
        assert!(ways.move_for_direct(false, RELAY_ONLY_SWITCH));
        let cellular = Some(Ipv4Addr::new(10, 20, 30, 40));
        assert_eq!(ways.bind(cellular), None);
        assert_eq!(ways.timeout(), CONNECT_TIMEOUT);
        ways.connected();
        assert!(ways.move_for_direct(false, RELAY_ONLY_SWITCH), "a new network gets its own move");
        assert_eq!(ways.bind(None), None, "the VPN went off");
        assert!(!ways.move_for_direct(false, RELAY_ONLY_SWITCH));
    }

    fn send() -> Request {
        Request::Send { id: "tmux:%1".into(), text: "hi".into(), submit: true, msg_id: "m".into(), age_ms: 1 }
    }

    fn item(idx: u64, running: bool) -> ChatItem {
        let state = if running { ToolState::Running } else { ToolState::Done };
        ChatItem { idx, role: Role::Tool, text: String::new(), detail: None, at_ms: 0, tool: Some(Tool { name: "Bash".into(), state, output: None, agent: None, files: vec![] }), clipped: false, from: None }
    }

    #[tokio::test(start_paused = true)]
    async fn a_send_without_connection_gives_up_at_its_deadline() {
        let inner = inner();
        let started = tokio::time::Instant::now();
        let r = inner.request_retrying(send(), SEND_GIVE_UP).await;
        assert!(matches!(r, Err(MauError::Unreachable)), "{r:?}");
        assert_eq!(started.elapsed(), SEND_GIVE_UP);
    }

    #[tokio::test(start_paused = true)]
    async fn a_late_ping_waits_only_while_the_host_is_heard() {
        let on = |path: u32, datagrams: u64| Some((PathId::from(path), datagrams));
        // Heard half a second in, then nothing: its time counts from there, not anew.
        let mut pulse = Pulse::new(on(0, 10));
        tokio::time::advance(Duration::from_millis(500)).await;
        pulse.look(on(0, 11));
        tokio::time::advance(WAKE_PING_TIMEOUT - Duration::from_millis(500)).await;
        pulse.look(on(0, 11));
        let until = pulse.wait_until(WAKE_PING_TIMEOUT).expect("heard a moment ago");
        assert_eq!(until - tokio::time::Instant::now(), Duration::from_millis(500));
        tokio::time::advance(Duration::from_millis(500)).await;
        assert_eq!(pulse.wait_until(WAKE_PING_TIMEOUT), None, "silent since: a dead path");
        // Silent from the start: no longer than before.
        let pulse = Pulse::new(on(0, 10));
        tokio::time::advance(PING_TIMEOUT).await;
        assert_eq!(pulse.wait_until(PING_TIMEOUT), None);
        // Heard all along, but the answer never comes: not for ever.
        let mut pulse = Pulse::new(on(0, 0));
        tokio::time::advance(PING_GIVE_UP).await;
        pulse.look(on(0, 5));
        assert_eq!(pulse.wait_until(PING_TIMEOUT), None);
        // Near the end it gets only what is left.
        let mut pulse = Pulse::new(on(0, 0));
        tokio::time::advance(PING_GIVE_UP - Duration::from_secs(1)).await;
        pulse.look(on(0, 5));
        assert_eq!(pulse.wait_until(PING_TIMEOUT), Some(tokio::time::Instant::now() + Duration::from_secs(1)));
        // Moved to another path: what had come there before says nothing.
        let mut pulse = Pulse::new(on(0, 10));
        tokio::time::advance(PING_TIMEOUT).await;
        pulse.look(on(1, 500));
        assert_eq!(pulse.wait_until(PING_TIMEOUT), None);
        pulse.look(on(1, 501));
        assert!(pulse.wait_until(PING_TIMEOUT).is_some());
    }

    #[tokio::test]
    async fn a_stopped_connection_fails_requests_at_once() {
        let inner = inner();
        inner.unpaired.store(true, Ordering::Relaxed);
        inner.stopped.send_replace(true);
        let r = inner.request_retrying(send(), SEND_GIVE_UP).await;
        assert!(matches!(r, Err(MauError::Unpaired)), "{r:?}");
    }

    #[test]
    fn resume_goes_back_to_the_oldest_running_tool() {
        let mut r = Resume::new(0);
        r.add(&[item(0, false), item(1, true), item(2, true), item(3, false)], false);
        assert_eq!(r.from(), 1);
        r.add(&[item(1, false)], false);
        assert_eq!(r.from(), 2);
        r.add(&[item(2, false), item(4, false)], false);
        assert_eq!(r.from(), 5);
    }

    #[test]
    fn resume_forgets_tools_far_behind_and_starts_over_on_reset() {
        let mut r = Resume::new(0);
        r.add(&[item(0, true), item(400, false)], false);
        assert_eq!(r.from(), 401);
        r.add(&[item(0, false)], true);
        assert_eq!(r.from(), 1);
        assert_eq!(Resume::new(120).from(), 120);
    }

    #[test]
    fn chat_cache_round_trips() {
        let cache = ChatCache { key: Some("k".into()), items: vec![item(3, true)], resume: 3, attachments: vec![Attachment { idx: 3, images: vec!["a.jpg".into()] }] };
        assert_eq!(decode_chat(encode_chat(cache.clone())), Some(cache));
        assert_eq!(decode_chat(b"not json".to_vec()), None);
    }

    fn temp(name: &str) -> String {
        let p = std::env::temp_dir().join(format!("mau-core-{name}-{}", std::process::id()));
        let _ = std::fs::remove_file(&p);
        p.to_string_lossy().into()
    }

    #[tokio::test(start_paused = true)]
    async fn a_stalled_transfer_fails() {
        use tokio::io::AsyncWriteExt;
        let dest = temp("stall");
        let (mut mac, mut phone) = tokio::io::duplex(1024);
        mac.write_all(b"some bytes").await.unwrap();
        // The Mac goes quiet without closing the stream.
        let r = receive(&mut phone, &dest, 0, 1000, &NoProgress).await;
        assert!(matches!(r, Err(MauError::TimedOut)), "{r:?}");
        drop(mac);
        let _ = std::fs::remove_file(dest);
    }

    #[tokio::test]
    async fn a_transfer_stops_at_the_expected_size() {
        use tokio::io::AsyncWriteExt;
        let dest = temp("cap");
        // Resuming at 3 drops what was past it, and the rest arrives.
        std::fs::write(&dest, b"abcGARBAGE").unwrap();
        let (mut mac, mut phone) = tokio::io::duplex(1024);
        mac.write_all(b"def").await.unwrap();
        drop(mac);
        assert_eq!(receive(&mut phone, &dest, 3, 6, &NoProgress).await.unwrap(), 6);
        assert_eq!(std::fs::read(&dest).unwrap(), b"abcdef");
        // One byte more than the file has is refused.
        let (mut mac, mut phone) = tokio::io::duplex(1024);
        mac.write_all(b"1234567").await.unwrap();
        drop(mac);
        assert!(receive(&mut phone, &dest, 0, 6, &NoProgress).await.is_err());
        // A resume past what the phone has cannot be right.
        let (_mac, mut phone) = tokio::io::duplex(1024);
        assert!(receive(&mut phone, &dest, 100, 200, &NoProgress).await.is_err());
        let _ = std::fs::remove_file(dest);
    }

    #[test]
    fn keys_are_64_hex_characters() {
        assert!(decode_key(&"ab".repeat(32)).is_some());
        assert!(decode_key("abc").is_none());
        assert!(decode_key(&"zz".repeat(32)).is_none());
    }

    #[derive(Default)]
    struct News(Mutex<Vec<String>>);
    impl TranscribeListener for News {
        fn preparing(&self, done: u64, total: u64) {
            self.0.lock().unwrap().push(format!("preparing {done}/{total}"));
        }
        fn transcribing(&self) {
            self.0.lock().unwrap().push("transcribing".into());
        }
    }

    /// The host's frames for a `Transcribe`, as the phone reads them.
    async fn frames(replies: &[Reply]) -> Vec<u8> {
        let mut out = Vec::new();
        for r in replies {
            proto::write(&mut out, r).await.unwrap();
        }
        out
    }

    #[tokio::test]
    async fn a_transcript_comes_after_the_hosts_news() {
        let text = Heard { text: "Привет".into(), language: Some("ru".into()) };
        let body = frames(&[Reply::Preparing { done: 5, total: 10 }, Reply::Transcribing, Reply::Heard { heard: text.clone() }]).await;
        let news = News::default();
        assert_eq!(hear_text(&mut body.as_slice(), &news).await.unwrap(), text);
        assert_eq!(*news.0.lock().unwrap(), ["preparing 5/10", "transcribing"]);
    }

    #[tokio::test]
    async fn a_transcribe_the_host_could_not_do() {
        let body = frames(&[Reply::Transcribing, Reply::Err { message: "speech model: no network".into() }]).await;
        let r = hear_text(&mut body.as_slice(), &News::default()).await;
        assert!(matches!(&r, Err(MauError::Rejected { message }) if message == "speech model: no network"), "{r:?}");
        // A stream that ends without the text: the caller asks whether the host is still there.
        let body = frames(&[Reply::Transcribing]).await;
        assert!(matches!(hear_text(&mut body.as_slice(), &News::default()).await, Err(MauError::Unreachable)));
        let body = frames(&[Reply::Pong]).await;
        assert!(matches!(hear_text(&mut body.as_slice(), &News::default()).await, Err(MauError::Failed { .. })));
    }

    /// News a newer host sends that this phone does not know is passed over, not taken for an
    /// old host.
    #[tokio::test]
    async fn a_newer_hosts_news_is_passed_over() {
        let mut body = Vec::new();
        proto::write(&mut body, &serde_json::json!({ "Queued": { "ahead": 2 } })).await.unwrap();
        body.extend(frames(&[Reply::Heard { heard: Heard { text: "ok".into(), language: None } }]).await);
        assert_eq!(hear_text(&mut body.as_slice(), &News::default()).await.unwrap().text, "ok");
    }

    #[tokio::test(start_paused = true)]
    async fn a_silent_host_times_out() {
        let (_host, mut phone) = tokio::io::duplex(1024);
        let r = hear_text(&mut phone, &News::default()).await;
        assert!(matches!(r, Err(MauError::TimedOut)), "{r:?}");
    }

    /// The app gives up on a take: the call ends at once, and what it held (the stream to the
    /// computer) is dropped, so the computer sees the phone go and stops the take.
    #[tokio::test]
    async fn a_cancelled_call_ends_and_lets_go_of_its_stream() {
        use tokio::io::AsyncReadExt;
        let (mut host, phone) = tokio::io::duplex(1024);
        let cancel = CancelToken::new();
        let call = tokio::spawn({
            let cancel = cancel.clone();
            async move {
                cancellable(&cancel, async move {
                    let _phone = phone;
                    std::future::pending::<()>().await;
                    Ok(())
                })
                .await
            }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!call.is_finished());
        cancel.cancel();
        let r = tokio::time::timeout(Duration::from_secs(1), call).await.expect("the call did not end").unwrap();
        assert!(matches!(&r, Err(MauError::Failed { message }) if message == "cancelled"), "{r:?}");
        let read = tokio::time::timeout(Duration::from_secs(1), host.read(&mut [0u8; 8])).await.expect("the stream is still open");
        assert_eq!(read.unwrap(), 0, "the computer's end sees it close");
        // Cancelled before it starts: it never starts.
        let started = Arc::new(AtomicBool::new(false));
        let s = started.clone();
        let r = cancellable(&cancel, async move {
            s.store(true, Ordering::Relaxed);
            Ok(())
        })
        .await;
        assert!(r.is_err());
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!started.load(Ordering::Relaxed));
        // Not cancelled: its answer, and a cancel after it changes nothing.
        let cancel = CancelToken::new();
        assert_eq!(cancellable(&cancel, async { Ok(7) }).await.unwrap(), 7);
        cancel.cancel();
        assert!(cancel.is_cancelled());
    }

    /// `Mau::transcribe` cancelled while it still waits for the computer: it does not wait
    /// out the connection's 15 s.
    #[tokio::test]
    async fn a_transcribe_cancelled_before_the_computer_answers() {
        let mau = Mau { inner: Arc::new(inner()) };
        let cancel = CancelToken::new();
        let canceller = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            canceller.cancel();
        });
        let started = std::time::Instant::now();
        let r = mau.transcribe(temp("cancelled-take"), vec![], Arc::new(News::default()), cancel).await;
        assert!(matches!(&r, Err(MauError::Failed { message }) if message == "cancelled"), "{r:?}");
        assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());
        mau.inner.stopped.send_replace(true);
    }

    /// What phones and hosts from before make of it: an old host fails to read the request
    /// (and drops the stream); old phones never send it, so never see its replies.
    #[test]
    fn transcribe_on_the_wire() {
        let req: Request = serde_json::from_str(r#"{"Transcribe":{"size":44}}"#).unwrap();
        assert_eq!(req, Request::Transcribe { size: 44, languages: vec![] });
        let r: Reply = serde_json::from_str(r#"{"Heard":{"heard":{"text":"hi"}}}"#).unwrap();
        assert_eq!(r, Reply::Heard { heard: Heard { text: "hi".into(), language: None } });
        assert_eq!(serde_json::to_string(&Reply::Transcribing).unwrap(), r#""Transcribing""#);
    }

    #[test]
    fn the_phones_languages_as_whisper_reads_them() {
        let tags = ["ru-RU", "en-US", "en-GB", "zh-Hans-CN", "iw", "nb_NO", "", "x-private-long", "pt", "fil-PH", "jv"].map(String::from);
        assert_eq!(whisper_languages(&tags), ["ru", "en", "zh", "he", "no", "pt", "tl", "jw"]);
        assert!(whisper_languages(&[]).is_empty());
    }
}
