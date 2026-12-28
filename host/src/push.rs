//! Push notifications: the phone registers its APNs token with us; when an agent finishes
//! or asks something, we ask our push relay (relay.driftstatic.com/mau-push) to deliver an
//! alert. The relay holds the APNs key; we sign each request with this Mac's own key (see
//! `Push::request`), and send the shared relay token too, for relays from before signing.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use mau_core::proto::Status;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::{pairing::Pairing, sessions::Session, transcript::Transcripts};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Device {
    pub token: String,
    pub env: String,
    /// The phone's push key (hex): what we push is sealed with it (see `seal`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// The paired phone (endpoint id) that registered it: forgetting the phone drops it.
    /// None in files from before: `Push::load` gives those to the one phone paired, or drops
    /// them (a phone registers again whenever it connects).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phone: Option<String>,
}

impl Device {
    /// Whether pushes may go to it, `paired` being the phones paired now. One that names no
    /// phone may be a forgotten phone's: never.
    fn allowed(&self, paired: &[String]) -> bool {
        self.phone.as_ref().is_some_and(|p| paired.contains(p))
    }

    /// The token's start, for the log.
    fn short(&self) -> String {
        self.token.chars().take(8).collect()
    }
}

/// Drops the push registrations of phones no longer paired (`left`: those still are) from
/// `devices.json`, and those from before registrations named their phone: one of them may be
/// the phone just forgotten, and a phone still paired registers again when it next connects.
/// Returns how many. A host that is running notices the forgotten phone by itself (see
/// `Push::paired`) and drops the same from what it holds, so it does not write them back.
pub fn forget_phones(path: &Path, left: &[String]) -> anyhow::Result<usize> {
    let Some(all) = std::fs::read(path).ok().and_then(|b| serde_json::from_slice::<Vec<Device>>(&b).ok()) else { return Ok(0) };
    let keep: Vec<Device> = all.iter().filter(|d| d.phone.as_ref().is_some_and(|p| left.contains(p))).cloned().collect();
    if keep.len() != all.len() {
        crate::write_private(path, &serde_json::to_vec_pretty(&keep)?)?;
    }
    Ok(all.len() - keep.len())
}

/// What one Live Activity push carries, and to whom: the push-to-start tokens, the running
/// activity's update tokens and its channels (see `Push::send_live`).
type LiveJob = (LiveSend, Vec<Device>, Vec<Device>, Vec<Device>);

pub struct Push {
    path: PathBuf,
    pairing: Arc<Pairing>,
    /// The sessions' transcripts: what the agent said last, the form it waits on.
    transcripts: Arc<Transcripts>,
    devices: Mutex<Vec<Device>>,
    http: reqwest::Client,
    url: String,
    /// Status transitions wait this long to settle before a push (screen-based statuses can
    /// flicker for a frame).
    pending: Mutex<Vec<(String, Status, Instant)>>,
    /// Each session's last reply time when its current turn began.
    reply_at_start: Mutex<HashMap<String, i64>>,
    /// When each session's current turn began, and when the phone last wrote to it: a turn
    /// started at the Mac's keyboard stays off the phone.
    turn_at: Mutex<HashMap<String, Instant>>,
    phone_at: Mutex<HashMap<String, Instant>>,
    /// The question each session was last notified about (a hash of it) and how long its
    /// transcript was then: a question that flickers away and back is not news.
    asked: Mutex<HashMap<String, (u64, u64)>>,
    russian: bool,
    live: Mutex<Live>,
    /// Each phone's broadcast channel for the Live Activity, per environment ("phone|env" →
    /// channel id), kept in `live-channels.json` next to the devices: made once, used while
    /// the phone stays paired.
    channels: Mutex<HashMap<String, String>>,
    channels_path: PathBuf,
    /// Channels of phones no longer paired, (env, id): deleted through the relay on the next
    /// tick (Apple allows the app only so many).
    stale_channels: Mutex<Vec<(String, String)>>,
    /// Live Activity pushes go out one after another, off the tick (see `tick`).
    live_tx: OnceLock<mpsc::UnboundedSender<LiveJob>>,
    /// This Mac's key: it signs what we ask of the relay. None in tests.
    key: Option<iroh::SecretKey>,
    /// The phones paired when we last looked, and when that was (see `paired`).
    known: Mutex<(Vec<String>, Option<Instant>)>,
    /// Last assistant reply timestamp seen per `Backend::External` session (proactive pushes).
    external_reply: Mutex<HashMap<String, i64>>,
}

/// How often `tick` looks whether a phone was forgotten (`mau forget` runs apart from us).
const PAIRED_CHECK: Duration = Duration::from_secs(5);

/// A message from the phone this long before a turn began still makes it the phone's turn.
const PHONE_LEAD: Duration = Duration::from_secs(30);
/// A working agent shows on the lock screen once it has worked this long (or asks something).
const LIVE_AFTER: Duration = Duration::from_secs(8);
/// With nothing working or waiting for this long, the Live Activity ends.
/// How long a finished session stays on the Live Activity (seconds).
const LIVE_DONE_FOR: f64 = 180.0;
/// All quiet this long ends the activity: as long as a finished session shows ("done"), so
/// agents that take turns one after another do not start a new activity each time (each one
/// left behind on the lock screen).
const LIVE_COOL: Duration = Duration::from_secs(180);
/// An unchanged activity is sent again this often, so that it does not go stale.
const LIVE_REFRESH: Duration = Duration::from_secs(90);
/// What the phone shows is stale this long after the last word from the Mac: a timer that
/// no update reaches stops counting instead of running on. Often none does: the activity
/// starts by push while the app sleeps, and its update token reaches the Mac only if the app
/// gets to connect (122 of 211 activities in this Mac's log never got one).
const LIVE_STALE: i64 = 240;
/// How long after a start the phone may still say it shows no activity.
const LIVE_START_GRACE: Duration = Duration::from_secs(30);
/// Minor changes (titles, questions) go out at most this often; status changes at once.
const LIVE_MINOR: Duration = Duration::from_secs(5);
/// iOS ends a Live Activity after 8 hours; we end it a bit before and start a fresh one.
const LIVE_MAX: Duration = Duration::from_secs(7 * 3600 + 1800);

/// How a push went.
enum Sent {
    /// Taken, in this environment.
    Ok(String),
    /// Apple says the app is gone from that phone.
    Gone,
    Failed(String),
}

/// One session on the lock screen. Field names are the app's `MauAttributes.Row`.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub title: String,
    /// "working", "blocked" or "done".
    pub status: &'static str,
    pub detail: Option<String>,
    /// Unix seconds since it is in this status.
    pub since: f64,
}

/// The Live Activity that summarizes the agents on the lock screen and in the Dynamic Island.
/// The Mac runs it by push: start (with the app's push-to-start token), update and end on the
/// phone's broadcast channel, which the start subscribes it to. Before channels, updates went
/// to the activity's own token, which reached us only if iOS let the app run to send it (122
/// of 211 activities never got one, and their timers ran on); that stays as the fallback.
#[derive(Default)]
pub struct Live {
    /// The app's push-to-start tokens: at most one per phone and environment.
    start_tokens: Vec<Device>,
    /// The running activity's tokens: at most one per phone.
    update_tokens: Vec<Device>,
    /// The channels the running activity listens on (`token` is the channel id): one per phone.
    channels: Vec<Device>,
    running: Option<Instant>,
    rows: Vec<Row>,
    sent: Option<(Vec<Row>, Instant)>,
    cold_since: Option<Instant>,
    hot_since: HashMap<String, Instant>,
}

/// What `Live::step` wants sent.
#[derive(Debug, PartialEq)]
pub enum LiveSend {
    Start(Vec<Row>),
    Update(Vec<Row>, bool),
    End(Vec<Row>),
}

fn unix_s() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs_f64()
}

fn rank(status: &str) -> u8 {
    match status {
        "blocked" => 0,
        "working" => 1,
        _ => 2,
    }
}

/// A terminal waiting at an unfamiliar prompt needs a visit to the computer,
/// not an Answer button (or a reply field that would paste into a dialog).
fn computer_only(s: &Session) -> bool {
    s.info.agent == "agy" && s.info.status == Status::Blocked && s.form.is_none() && s.choices.is_empty()
}

impl Live {
    /// Advances the activity to match `current`; returns what to send, if anything.
    pub fn step(&mut self, current: &[Session], now: Instant) -> Option<LiveSend> {
        for s in current {
            if matches!(s.info.status, Status::Working | Status::Blocked) {
                self.hot_since.entry(s.info.id.clone()).or_insert(now);
            } else {
                self.hot_since.remove(&s.info.id);
            }
        }
        self.hot_since.retain(|id, _| current.iter().any(|s| s.info.id == *id));
        let t = unix_s();
        for s in current {
            let blocked = s.info.status == Status::Blocked;
            let long = self.hot_since.get(&s.info.id).is_some_and(|h| now.duration_since(*h) >= LIVE_AFTER);
            if (blocked || long) && !self.rows.iter().any(|r| r.id == s.info.id) {
                // The timer counts from when the agent began, not from when the row came up.
                let began = self.hot_since.get(&s.info.id).map_or(t, |h| t - now.duration_since(*h).as_secs_f64());
                let status = if blocked { "blocked" } else { "working" };
                self.rows.push(Row { id: s.info.id.clone(), title: s.info.title.clone(), status, detail: None, since: began });
            }
        }
        self.rows.retain(|r| current.iter().any(|s| s.info.id == r.id));
        for r in &mut self.rows {
            let s = current.iter().find(|s| s.info.id == r.id).unwrap();
            let status = match s.info.status {
                Status::Blocked => "blocked",
                Status::Working => "working",
                // A glitchy read is not a finish.
                Status::Unknown => r.status,
                Status::Idle => "done",
            };
            if status != r.status {
                r.status = status;
                r.since = t;
            }
            r.title.clone_from(&s.info.title);
            r.detail = if status == "blocked" { s.question.clone().map(|q| clip(&q, 120)) } else { None };
        }
        // A finished session shows for a while, then makes room: "done" is news, not a list.
        self.rows.retain(|r| r.status != "done" || t - r.since < LIVE_DONE_FOR);
        self.rows.sort_by(|a, b| rank(a.status).cmp(&rank(b.status)).then(a.since.total_cmp(&b.since)));
        self.rows.truncate(4);
        let hot = self.rows.iter().any(|r| r.status != "done");

        let Some(started) = self.running else {
            self.rows.retain(|r| r.status != "done");
            if hot && !self.start_tokens.is_empty() {
                self.running = Some(now);
                self.cold_since = None;
                self.sent = Some((self.rows.clone(), now));
                return Some(LiveSend::Start(self.rows.clone()));
            }
            return None;
        };
        if !hot || now.duration_since(started) > LIVE_MAX {
            let cold = *self.cold_since.get_or_insert(now);
            if hot || now.duration_since(cold) >= LIVE_COOL {
                return Some(self.end());
            }
        } else {
            self.cold_since = None;
        }
        if self.update_tokens.is_empty() && self.channels.is_empty() {
            return None;
        }
        let (last, at) = self.sent.clone().unwrap_or((vec![], now.checked_sub(LIVE_MINOR).unwrap_or(now)));
        // Unchanged, it is said again now and then: what the phone shows goes stale without.
        if last == self.rows && now.duration_since(at) < LIVE_REFRESH {
            return None;
        }
        let statuses = |rows: &[Row]| rows.iter().map(|r| (r.id.clone(), r.status)).collect::<Vec<_>>();
        let important = statuses(&last) != statuses(&self.rows);
        if !important && now.duration_since(at) < LIVE_MINOR {
            return None;
        }
        self.sent = Some((self.rows.clone(), now));
        Some(LiveSend::Update(self.rows.clone(), important))
    }

    /// `step`, with whom to send it to: the targets as they were before the step, since an
    /// end forgets them (an end that went nowhere left the activity counting on the phone).
    pub fn next(&mut self, current: &[Session], now: Instant) -> Option<LiveJob> {
        let (updates, channels) = (self.update_tokens.clone(), self.channels.clone());
        let send = self.step(current, now)?;
        Some((send, self.start_tokens.clone(), updates, channels))
    }

    fn end(&mut self) -> LiveSend {
        let rows = std::mem::take(&mut self.rows);
        self.running = None;
        self.sent = None;
        self.cold_since = None;
        self.update_tokens.clear();
        self.channels.clear();
        LiveSend::End(rows)
    }
}


impl Push {
    /// `key`: this Mac's identity, which signs the requests to the relay.
    pub fn load(path: PathBuf, pairing: Arc<Pairing>, transcripts: Arc<Transcripts>, key: Option<iroh::SecretKey>) -> Arc<Self> {
        let mut devices: Vec<Device> = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let paired: Vec<String> = pairing.phones().into_iter().map(|p| p.id).collect();
        // Registrations from before they named their phone: the one phone paired made them;
        // with several, nobody can tell whose they are (they register again when they connect).
        let before = devices.clone();
        for d in devices.iter_mut().filter(|d| d.phone.is_none()) {
            if let [only] = paired.as_slice() {
                d.phone = Some(only.clone());
            }
        }
        devices.retain(|d| d.allowed(&paired));
        let channels_path = path.with_file_name("live-channels.json");
        let channels = std::fs::read(&channels_path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let url = std::env::var("MAU_PUSH_URL").unwrap_or_else(|_| format!("{}/v1/send", mau_core::PUSH_URL));
        let push = Arc::new(Push {
            path,
            pairing,
            transcripts,
            devices: Mutex::new(devices.clone()),
            // A proxy or NAT drops idle connections without a word: a pooled one older than
            // that failed the next push ("error sending request").
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(15))
                .pool_idle_timeout(Duration::from_secs(20))
                .tcp_keepalive(Duration::from_secs(15))
                .build()
                .expect("http client"),
            url,
            pending: Mutex::new(vec![]),
            reply_at_start: Mutex::new(HashMap::new()),
            turn_at: Mutex::new(HashMap::new()),
            phone_at: Mutex::new(HashMap::new()),
            asked: Mutex::new(HashMap::new()),
            russian: prefers_russian(),
            live: Mutex::new(Live::default()),
            channels: Mutex::new(channels),
            channels_path,
            stale_channels: Mutex::new(vec![]),
            live_tx: OnceLock::new(),
            key,
            known: Mutex::new((paired.clone(), Some(Instant::now()))),
            external_reply: Mutex::new(HashMap::new()),
        });
        if devices != before {
            push.save(&devices);
        }
        push.prune(&paired);
        push
    }

    /// The phones paired now (ids). A phone forgotten since we last looked (`mau forget` runs
    /// apart from us and edits only the files) takes its registrations with it here too, or the
    /// next save would write them back.
    fn paired(&self) -> Vec<String> {
        let now: Vec<String> = self.pairing.phones().into_iter().map(|p| p.id).collect();
        let changed = {
            let mut known = self.known.lock().unwrap();
            known.1 = Some(Instant::now());
            let changed = known.0 != now;
            known.0.clone_from(&now);
            changed
        };
        if changed {
            self.prune(&now);
        }
        now
    }

    /// Drops what belongs to phones not in `paired`: push registrations, Live Activity tokens
    /// and channels (those are queued for deletion at the relay).
    fn prune(&self, paired: &[String]) {
        {
            let mut d = self.devices.lock().unwrap();
            let before = d.len();
            d.retain(|x| x.allowed(paired));
            if d.len() != before {
                eprintln!("push: dropped {} registration(s) of forgotten phones", before - d.len());
                self.save(&d);
            }
        }
        {
            let mut l = self.live.lock().unwrap();
            l.start_tokens.retain(|x| x.allowed(paired));
            l.update_tokens.retain(|x| x.allowed(paired));
            l.channels.retain(|x| x.allowed(paired));
        }
        let mut all = self.channels.lock().unwrap();
        let gone: Vec<String> = all.keys().filter(|k| !k.split_once('|').is_some_and(|(phone, _)| paired.iter().any(|p| p == phone))).cloned().collect();
        if gone.is_empty() {
            return;
        }
        let mut stale = self.stale_channels.lock().unwrap();
        for k in gone {
            if let (Some(id), Some((_, env))) = (all.remove(&k), k.split_once('|')) {
                stale.push((env.to_string(), id));
            }
        }
        self.save_channels(&all);
    }

    /// Deletes the channels `prune` let go, through the relay. Once: the relay deletes any it
    /// misses after a while unused anyway.
    fn delete_stale_channels(self: &Arc<Self>) {
        let stale = std::mem::take(&mut *self.stale_channels.lock().unwrap());
        if stale.is_empty() {
            return;
        }
        let me = self.clone();
        tokio::spawn(async move {
            let url = me.url.replace("/send", "/channel/delete");
            for (env, id) in stale {
                let req = serde_json::json!({ "env": env, "channel": id });
                match me.request(&url, &req).send().await {
                    Ok(r) if r.status().is_success() => eprintln!("live: channel deleted in {env}"),
                    Ok(r) => eprintln!("live: deleting a channel: {}", r.status()),
                    Err(e) => eprintln!("live: deleting a channel: {e}"),
                }
            }
        });
    }

    /// A POST of `body` to the relay, signed with this Mac's key: over the method, path, time,
    /// a fresh nonce and the body's SHA-256 (push/main.go's `signedMessage`). The shared token
    /// goes along for relays from before signing; a new relay goes by the signature.
    fn request(&self, url: &str, body: &serde_json::Value) -> reqwest::RequestBuilder {
        let bytes = serde_json::to_vec(body).unwrap_or_default();
        let mut rb = self.http.post(url).header("content-type", "application/json");
        if let Some(token) = mau_core::our_token() {
            rb = rb.bearer_auth(token);
        }
        if let Some(key) = &self.key {
            let path = reqwest::Url::parse(url).map(|u| u.path().to_string()).unwrap_or_default();
            let time = (unix_s() as i64).to_string();
            let mut nonce = [0u8; 16];
            if crate::getrandom(&mut nonce).is_err() {
                // Unique is what matters: the clock and a counter.
                static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
                let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                nonce[..8].copy_from_slice(&(unix_s().to_bits()).to_le_bytes());
                nonce[8..].copy_from_slice(&n.to_le_bytes());
            }
            let nonce = hex(&nonce);
            let signature = key.sign(&signed_message("POST", &path, &time, &nonce, &bytes));
            rb = rb
                .header("Mau-Key", hex(key.public().as_bytes()))
                .header("Mau-Time", time)
                .header("Mau-Nonce", nonce)
                .header("Mau-Signature", hex(&signature.to_bytes()));
        }
        rb.body(bytes)
    }

    pub fn register(&self, mut device: Device) {
        let mut d = self.devices.lock().unwrap();
        // A phone whose keychain was still locked when it connected sends no key: the one it
        // gave before still holds (alerts go only sealed).
        if device.key.is_none() {
            device.key = d.iter().find(|x| x.token == device.token && x.phone == device.phone).and_then(|x| x.key.clone());
        }
        if d.contains(&device) {
            return;
        }
        d.retain(|x| x.token != device.token);
        d.push(device);
        self.save(&d);
        eprintln!("push: {} device(s) registered", d.len());
    }

    /// `start`: the app's push-to-start token; otherwise the running activity's update token
    /// ("" = the activity is gone: the person dismissed it).
    pub fn register_live(&self, device: Device, start: bool) {
        let mut l = self.live.lock().unwrap();
        if start {
            if !l.start_tokens.contains(&device) {
                // One per phone and environment: a newer token replaces that phone's older one.
                l.start_tokens.retain(|d| d.token != device.token && !(d.phone == device.phone && d.env == device.env));
                l.start_tokens.push(device);
                eprintln!("live: push-to-start token registered");
            }
        } else if device.token.is_empty() {
            l.update_tokens.retain(|d| d.phone != device.phone);
            // The phone shows none (dismissed, or ended by iOS while we kept updating it): a
            // fresh one starts on the next step. Not just after a start: iOS may not show it yet.
            let settled = l.running.is_some_and(|at| at.elapsed() >= LIVE_START_GRACE);
            if settled {
                l.channels.retain(|d| d.phone != device.phone);
            }
            if settled && l.update_tokens.is_empty() && l.channels.is_empty() {
                eprintln!("live: none on the phone");
                l.end();
            }
        } else {
            l.update_tokens.retain(|d| d.phone != device.phone && d.token != device.token);
            l.update_tokens.push(device);
            // Bring it up to date right away.
            l.sent = None;
        }
    }

    fn save(&self, d: &[Device]) {
        // The devices' push keys are secrets.
        match serde_json::to_vec_pretty(d).map_err(anyhow::Error::from).and_then(|b| crate::write_private(&self.path, &b)) {
            Ok(()) => {}
            Err(e) => eprintln!("push: saving {}: {e:#}", self.path.display()),
        }
    }

    /// Called on every status transition; remembers it and lets `tick` decide.
    pub fn transition(&self, s: &Session, from: Status) {
        // Where the agent's replies stood when this turn began: a turn that ends without a
        // new one (compacting the context, an interrupted step) has nothing to tell you.
        if s.info.status == Status::Working && from != Status::Working {
            self.reply_at_start.lock().unwrap().insert(s.info.id.clone(), s.info.last_reply_ms);
            self.turn_at.lock().unwrap().insert(s.info.id.clone(), Instant::now());
        }
        // A finished turn: the next question is news even if it reads the same.
        if s.info.status == Status::Idle {
            self.asked.lock().unwrap().remove(&s.info.id);
        }
        let wanted = s.info.status == Status::Blocked || (from == Status::Working && s.info.status == Status::Idle);
        let mut p = self.pending.lock().unwrap();
        // A later change cancels a pending one (e.g. answered before the push went out).
        p.retain(|(id, _, _)| id != &s.info.id);
        if wanted {
            p.push((s.info.id.clone(), s.info.status, Instant::now()));
        }
    }

    /// The phone wrote to (or answered) this session.
    pub fn from_phone(&self, id: &str) {
        self.phone_at.lock().unwrap().insert(id.to_string(), Instant::now());
    }

    /// Whether the session's current turn is the phone's: it wrote shortly before the turn
    /// began or during it. Turns typed at the Mac don't reach the phone.
    fn by_phone(&self, id: &str) -> bool {
        let Some(phone) = self.phone_at.lock().unwrap().get(id).copied() else { return false };
        match self.turn_at.lock().unwrap().get(id) {
            Some(turn) => phone + PHONE_LEAD >= *turn,
            None => true,
        }
    }

    /// Forgets what it kept about sessions that are gone.
    fn forget_sessions(&self, current: &[Session]) {
        let live = |id: &String| current.iter().any(|s| s.info.id == *id);
        self.reply_at_start.lock().unwrap().retain(|id, _| live(id));
        self.turn_at.lock().unwrap().retain(|id, _| live(id));
        self.phone_at.lock().unwrap().retain(|id, _| live(id));
        self.asked.lock().unwrap().retain(|id, _| live(id));
        self.external_reply.lock().unwrap().retain(|id, _| live(id));
    }

    /// Every second: pushes for transitions that held for 2 s, and the Live Activity kept
    /// current. Never waits for the network: the sends run on their own tasks.
    pub fn tick(self: &Arc<Self>, current: &[Session]) {
        self.forget_sessions(current);
        let due = self.known.lock().unwrap().1.is_none_or(|at| at.elapsed() >= PAIRED_CHECK);
        if due {
            self.paired();
        }
        self.delete_stale_channels();
        let mine: Vec<Session> = current.iter().filter(|s| !computer_only(s) && (s.info.status == Status::Blocked || self.by_phone(&s.info.id))).cloned().collect();
        let live = self.live.lock().unwrap().next(&mine, Instant::now());
        if let Some(job) = live {
            let _ = self.live_sender().send(job);
        }
        for (s, status) in self.due(current) {
            let me = self.clone();
            tokio::spawn(async move { me.alert(s, status).await });
        }
        // External headless daemons can push proactively (briefs, alerts) without a phone-initiated turn.
        for s in current {
            if s.backend != crate::sessions::Backend::External || s.info.last_reply_ms <= 0 {
                continue;
            }
            let notify = {
                let mut seen = self.external_reply.lock().unwrap();
                match seen.get_mut(&s.info.id) {
                    Some(prev) if s.info.last_reply_ms > *prev => {
                        *prev = s.info.last_reply_ms;
                        true
                    }
                    Some(_) => false,
                    None => {
                        seen.insert(s.info.id.clone(), s.info.last_reply_ms);
                        false
                    }
                }
            };
            if notify {
                let me = self.clone();
                let session = s.clone();
                tokio::spawn(async move { me.alert(session, Status::Idle).await });
            }
        }
    }

    /// The queue of Live Activity pushes, with its sender task started on first use: they go
    /// out in order (a start before its updates).
    fn live_sender(self: &Arc<Self>) -> &mpsc::UnboundedSender<LiveJob> {
        self.live_tx.get_or_init(|| {
            let (tx, mut rx) = mpsc::unbounded_channel::<LiveJob>();
            let me = Arc::downgrade(self);
            tokio::spawn(async move {
                while let Some((send, starts, updates, channels)) = rx.recv().await {
                    let Some(me) = me.upgrade() else { return };
                    me.send_live(send, starts, updates, channels).await;
                }
            });
            tx
        })
    }

    /// The phone's broadcast channel in `env`, made through the relay the first time.
    async fn channel_for(&self, d: &Device, env: &str) -> Option<String> {
        let key = format!("{}|{env}", d.phone.as_deref().unwrap_or("-"));
        if let Some(c) = self.channels.lock().unwrap().get(&key) {
            return Some(c.clone());
        }
        let url = self.url.replace("/send", "/channel");
        let r = self.request(&url, &serde_json::json!({ "env": env })).send().await;
        let body: serde_json::Value = match r {
            Ok(r) => r.json().await.unwrap_or_default(),
            Err(e) => {
                eprintln!("live: channel: {e}");
                return None;
            }
        };
        let Some(c) = body["channel"].as_str().map(String::from) else {
            eprintln!("live: channel: {body}");
            return None;
        };
        eprintln!("live: channel made in {env}");
        let mut all = self.channels.lock().unwrap();
        all.insert(key, c.clone());
        self.save_channels(&all);
        Some(c)
    }

    /// A channel Apple no longer knows: a new one is made for the next start.
    fn drop_channel(&self, id: &str) {
        let mut all = self.channels.lock().unwrap();
        all.retain(|_, c| c != id);
        self.save_channels(&all);
        self.live.lock().unwrap().channels.retain(|d| d.token != id);
    }

    fn save_channels(&self, all: &HashMap<String, String>) {
        let r = serde_json::to_vec_pretty(all).map_err(anyhow::Error::from).and_then(|b| crate::write_private(&self.channels_path, &b));
        if let Err(e) = r {
            eprintln!("live: saving {}: {e:#}", self.channels_path.display());
        }
    }

    async fn send_live(&self, send: LiveSend, starts: Vec<Device>, updates: Vec<Device>, channels: Vec<Device>) {
        let now = unix_s() as i64;
        // The accounts' limits ride along, how full; one line has no room for those of a part
        // of an account.
        let usage: Vec<serde_json::Value> = tokio::task::spawn_blocking(crate::limits::usage)
            .await
            .unwrap_or_default()
            .iter()
            .flat_map(|u| u.limits.iter().filter(|l| l.scope.is_none()).map(move |l| serde_json::json!({ "agent": u.agent, "label": l.label, "used": l.used_pct })))
            .collect();
        // Titles and questions are sealed for each phone; statuses and times stay plain.
        let state = |rows: &[Row], key: Option<&str>| {
            let rows: Vec<Row> = rows
                .iter()
                .map(|r| Row {
                    title: crate::seal::seal_text(key, &r.title),
                    detail: r.detail.as_deref().map(|d| crate::seal::seal_text(key, d)),
                    ..r.clone()
                })
                .collect();
            serde_json::json!({ "rows": rows, "usage": usage })
        };
        // (device, whether its `token` is a channel)
        let tagged = |v: Vec<Device>, ch: bool| v.into_iter().map(move |d| (d, ch));
        let (targets, priority): (Vec<(Device, bool)>, u8) = match &send {
            LiveSend::Start(_) => (tagged(starts, false).collect(), 10),
            LiveSend::Update(_, important) => (tagged(channels, true).chain(tagged(updates, false)).collect(), if *important { 10 } else { 5 }),
            LiveSend::End(_) => (tagged(channels, true).chain(tagged(updates, false)).collect(), 10),
        };
        let event = match send {
            LiveSend::Start(_) => "start",
            LiveSend::Update(..) => "update",
            LiveSend::End(_) => "end",
        };
        let paired = self.paired();
        let targets: Vec<(Device, bool)> = targets.into_iter().filter(|(d, _)| d.allowed(&paired)).collect();
        let mut delivered = false;
        let is_start = matches!(send, LiveSend::Start(_));
        let is_update = matches!(send, LiveSend::Update(..));
        for (d, is_channel) in targets {
            let key = d.key.as_deref();
            // A start subscribes the activity to the phone's channel, one for each environment
            // the token may turn out to be in.
            let (channel, other_channel) = if is_start {
                let other = if d.env == "production" { "sandbox" } else { "production" };
                match self.channel_for(&d, &d.env).await {
                    Some(c) => (Some(c), self.channel_for(&d, other).await),
                    None => (None, None),
                }
            } else {
                (None, None)
            };
            let mut aps = match &send {
                LiveSend::Start(rows) => {
                    let body = match (rows.first().map(|r| r.status), self.russian) {
                        (Some("blocked"), true) => "Нужен ответ",
                        (Some("blocked"), false) => "Needs your answer",
                        (_, true) => "Работает",
                        (_, false) => "Working",
                    };
                    serde_json::json!({
                        "timestamp": now, "event": "start", "content-state": state(rows, key),
                        "attributes-type": "MauAttributes", "attributes": {},
                        "alert": { "title": "Mau", "body": body },
                        "stale-date": now + LIVE_STALE,
                    })
                }
                LiveSend::Update(rows, _) => {
                    serde_json::json!({ "timestamp": now, "event": "update", "content-state": state(rows, key), "stale-date": now + LIVE_STALE })
                }
                LiveSend::End(rows) => {
                    let mut rows = rows.clone();
                    for r in &mut rows {
                        r.status = "done";
                        r.detail = None;
                    }
                    serde_json::json!({ "timestamp": now, "event": "end", "content-state": state(&rows, key), "dismissal-date": now + 60 })
                }
            };
            if let Some(c) = &channel {
                aps["input-push-channel"] = c.clone().into();
            }
            let req = if is_channel {
                // Kept an hour for a phone that is offline: the latest state when it is back.
                serde_json::json!({ "channel": d.token, "env": d.env, "kind": "liveactivity", "aps": aps, "priority": priority, "expiration": now + 3600 })
            } else {
                serde_json::json!({ "token": d.token, "env": d.env, "kind": "liveactivity", "aps": aps, "priority": priority })
            };
            let via = if is_channel { " on the channel" } else { "" };
            match self.post(req, other_channel.as_deref()).await {
                Sent::Ok(env) => {
                    delivered = true;
                    eprintln!("live: {event} sent{via}");
                    if is_start {
                        let mut l = self.live.lock().unwrap();
                        l.channels.retain(|x| x.phone != d.phone);
                        let id = if env == d.env { channel.clone() } else { other_channel.clone() };
                        if let Some(id) = id {
                            l.channels.push(Device { token: id, env: env.clone(), ..d.clone() });
                        }
                    }
                    if env != d.env {
                        eprintln!("live: token {}… is {env}", d.short());
                        let mut l = self.live.lock().unwrap();
                        let moved = Device { env: env.clone(), ..d.clone() };
                        // The token now lives in `env`, where it replaces its phone's older one.
                        l.start_tokens.retain(|x| x.token != d.token && !(x.phone == d.phone && x.env == env));
                        if matches!(send, LiveSend::Start(_)) {
                            l.start_tokens.push(moved.clone());
                        }
                        for u in l.update_tokens.iter_mut().filter(|u| u.token == d.token) {
                            *u = moved.clone();
                        }
                    }
                }
                Sent::Gone if is_channel => {
                    eprintln!("live: {event}: channel gone");
                    self.drop_channel(&d.token);
                }
                Sent::Failed(why) if is_channel && why.contains("BadChannelId") => {
                    eprintln!("live: {event}: {why}");
                    self.drop_channel(&d.token);
                }
                Sent::Gone => {
                    eprintln!("live: {event}: token {}… gone", d.short());
                    let mut l = self.live.lock().unwrap();
                    l.start_tokens.retain(|x| x.token != d.token);
                    l.update_tokens.retain(|x| x.token != d.token);
                }
                Sent::Failed(why) => eprintln!("live: {event}: {why}"),
            }
        }
        // Not taken anywhere: tried again on the next step, not taken for said (a "done" lost
        // to a dropped connection left the phone's timer counting on).
        if !delivered {
            let mut l = self.live.lock().unwrap();
            if is_start {
                l.running = None;
                l.sent = None;
            } else if is_update {
                l.sent = None;
            }
        }
    }

    /// Sends one request through the relay. A token Apple calls bad in its environment is
    /// tried in the other: iOS can keep a Live Activity token from a development install
    /// after a TestFlight one (and the other way round). `Sent::Ok` says which one took it.
    /// A start that subscribes to a channel goes there with `other_channel`, the phone's
    /// channel in that environment; a broadcast stays in its channel's.
    async fn post(&self, mut req: serde_json::Value, other_channel: Option<&str>) -> Sent {
        let first = req["env"].as_str().unwrap_or_default().to_string();
        let other = if first == "production" { "sandbox" } else { "production" };
        let envs: &[&str] = if req.get("channel").is_some() { &[first.as_str()] } else { &[first.as_str(), other] };
        for &env in envs {
            req["env"] = env.into();
            if let (true, Some(c)) = (env == other, other_channel) {
                req["aps"]["input-push-channel"] = c.into();
            }
            match self.request(&self.url, &req).send().await {
                Ok(r) if r.status().is_success() => return Sent::Ok(env.to_string()),
                Ok(r) if r.status().as_u16() == 410 => return Sent::Gone,
                Ok(r) => {
                    let status = r.status();
                    let text = r.text().await.unwrap_or_default();
                    if !text.contains("BadDeviceToken") || env == *envs.last().unwrap() {
                        return Sent::Failed(format!("{status} {text}"));
                    }
                }
                Err(e) => {
                    // The connection, not Apple: twice more on a fresh one.
                    for wait in [500u64, 2000] {
                        tokio::time::sleep(Duration::from_millis(wait)).await;
                        // Signed anew: the relay refuses a nonce it has seen.
                        if let Ok(r) = self.request(&self.url, &req).send().await {
                            if r.status().is_success() {
                                return Sent::Ok(env.to_string());
                            }
                            if r.status().as_u16() == 410 {
                                return Sent::Gone;
                            }
                        }
                    }
                    return Sent::Failed(e.to_string());
                }
            }
        }
        Sent::Failed("no environment took it".into())
    }

    /// The transitions that held for 2 s and are worth a push now.
    fn due(&self, current: &[Session]) -> Vec<(Session, Status)> {
        let due: Vec<(String, Status)> = {
            let mut p = self.pending.lock().unwrap();
            let (due, keep): (Vec<_>, Vec<_>) = p.drain(..).partition(|(_, _, t)| t.elapsed() >= Duration::from_secs(2));
            *p = keep;
            due.into_iter().map(|(id, st, _)| (id, st)).collect()
        };
        let mut out = Vec::new();
        for (id, status) in due {
            let Some(s) = current.iter().find(|s| s.info.id == id) else { continue };
            if s.info.status != status {
                continue;
            }
            // Questions always reach the phone, unless you are looking at that pane on the
            // Mac; "done" only for the phone's own turns.
            if status == Status::Blocked {
                if s.in_front || !self.new_question(s) {
                    continue;
                }
            } else if s.backend == crate::sessions::Backend::External || !self.by_phone(&id) {
                continue;
            }
            out.push((s.clone(), status));
        }
        out
    }

    /// Whether the session's question is not the one it was last notified about: another
    /// text, or the same text after the transcript moved on (the next "Proceed?" of a turn).
    fn new_question(&self, s: &Session) -> bool {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        norm(s.question.as_deref().unwrap_or_default()).hash(&mut h);
        s.form.as_ref().and_then(|f| f.request_id.as_ref()).hash(&mut h);
        for c in &s.choices {
            c.label.hash(&mut h);
        }
        let len = s.transcript.as_ref().and_then(|(p, _)| std::fs::metadata(p).ok()).map_or(0, |m| m.len());
        let now = (h.finish(), len);
        self.asked.lock().unwrap().insert(s.info.id.clone(), now) != Some(now)
    }

    /// One notification for a transition `due` let through.
    async fn alert(&self, s: Session, status: Status) {
        let id = s.info.id.clone();
        if status == Status::Idle {
            let start = self.reply_at_start.lock().unwrap().get(&id).copied();
            if start.is_some_and(|t| s.info.last_reply_ms <= t) {
                return;
            }
        }
        // What the transcript adds: the agent's last words, the form it waits on.
        let (last, transcript_form) = match &s.transcript {
            Some((p, k)) => self.transcripts.read(p, *k, false, |t| (t.last_reply().map(String::from), t.ask().cloned())).await,
            None => (None, None),
        };
        if s.info.agent == "agy" && status == Status::Blocked && s.form.is_some() && s.form != transcript_form {
            return; // Resolved or replaced since the scan.
        }
        let form = if s.backend == crate::sessions::Backend::CodexApp || s.info.agent == "agy" {
            s.form.clone()
        } else {
            transcript_form
        };
        let body = match status {
            Status::Blocked if computer_only(&s) => {
                if self.russian { "Проверьте на компьютере".into() } else { "Check on your computer".into() }
            }
            Status::Blocked => {
                let q = s.question.clone().unwrap_or_default();
                let lead = if self.russian { "Нужен ответ" } else { "Needs your answer" };
                if q.is_empty() { lead.to_string() } else { format!("{lead}: {q}") }
            }
            _ => last.map(|t| clip(&t, 180)).unwrap_or_else(|| (if self.russian { "Готово" } else { "Done" }).to_string()),
        };
        let title = format!("{} · {}", s.info.title, crate::sessions::folder(&s.info.cwd));
        // Buttons on the notification: the choices while it asks, a reply field after.
        let simple = form.as_ref().is_none_or(|f| f.questions.len() == 1 && !f.questions[0].multi);
        let (category, mut data) = match status {
            // Codex app forms need their structured answers, not a free-text Send.
            Status::Blocked
                if (s.backend == crate::sessions::Backend::CodexApp || s.info.agent == "agy") && s.choices.is_empty() =>
            {
                ("", serde_json::json!({}))
            }
            // A form of several questions is answered in the app.
            Status::Blocked if !simple => ("", serde_json::json!({})),
            Status::Blocked if !s.choices.is_empty() => {
                let choices: Vec<_> = s.choices.iter().map(|c| serde_json::json!({"key": c.key, "label": c.label})).collect();
                ("mau.ask", serde_json::json!({ "choices": choices, "question": s.question }))
            }
            _ => ("mau.reply", serde_json::json!({})),
        };
        if status == Status::Blocked && s.info.agent == "agy" {
            data["checkQuestion"] = true.into();
        }
        let fallback = match (status, self.russian) {
            (Status::Blocked, _) if computer_only(&s) => body.as_str(),
            (Status::Blocked, true) => "Нужен ответ",
            (Status::Blocked, false) => "Needs your answer",
            (_, true) => "Готово",
            (_, false) => "Done",
        };
        self.send_all(&title, &body, fallback, &id, category, data).await;
    }

    /// The relay and Apple see "Mau" and `fallback` (the status, nothing the agent said);
    /// the title, text and buttons travel sealed and the phone's notification extension puts
    /// them in place. A phone that gave no push key gets nothing: the relay takes only sealed
    /// alerts (an unsealed one could say anything as Mau).
    pub async fn send_all(&self, title: &str, body: &str, fallback: &str, session: &str, category: &str, data: serde_json::Value) {
        let paired = self.paired();
        let devices: Vec<Device> = self.devices.lock().unwrap().iter().filter(|d| d.allowed(&paired)).cloned().collect();
        for d in devices {
            if d.key.is_none() {
                eprintln!("push: device {}… gave no push key, skipped", d.short());
                continue;
            }
            let req = alert_request(&d, title, body, fallback, session, category, &data);
            match self.post(req, None).await {
                Sent::Gone => {
                    eprintln!("push: device {}… unregistered, dropping", d.short());
                    let mut all = self.devices.lock().unwrap();
                    all.retain(|x| x.token != d.token);
                    self.save(&all);
                }
                Sent::Ok(env) if env != d.env => {
                    eprintln!("push: device {}… is {env}", d.short());
                    let mut all = self.devices.lock().unwrap();
                    for x in all.iter_mut().filter(|x| x.token == d.token) {
                        x.env = env.clone();
                    }
                    self.save(&all);
                }
                Sent::Ok(_) => {}
                Sent::Failed(why) => eprintln!("push: {why}"),
            }
        }
    }
}

/// A question as a person reads it: whitespace runs as one space.
pub fn norm(q: &str) -> String {
    q.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What the relay gets for one alert to one phone (see `Push::send_all`).
fn alert_request(d: &Device, title: &str, body: &str, fallback: &str, session: &str, category: &str, data: &serde_json::Value) -> serde_json::Value {
    // The session rides inside too: the plain one below is for app builds from before.
    let inner = serde_json::to_vec(&serde_json::json!({ "title": title, "body": body, "data": data, "session": session })).unwrap_or_default();
    let sealed = d.key.as_deref().and_then(|k| crate::seal::seal(k, &inner));
    let data = sealed.map_or_else(|| serde_json::json!({}), |e| serde_json::json!({ "e": e }));
    let category = if category.is_empty() { "mau.plain" } else { category };
    serde_json::json!({
        "token": d.token, "env": d.env, "title": "Mau", "body": fallback,
        "thread": session, "session": session, "category": category, "data": data,
    })
}

/// What the Mac signs for the relay (push/main.go's `signedMessage`).
fn signed_message(method: &str, path: &str, time: &str, nonce: &str, body: &[u8]) -> Vec<u8> {
    use sha2::Digest;
    format!("mau-push-v1\n{method}\n{path}\n{time}\n{nonce}\n{}", hex(&sha2::Sha256::digest(body))).into_bytes()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn clip(s: &str, max: usize) -> String {
    let flat = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() > max { format!("{}…", flat.chars().take(max).collect::<String>()) } else { flat }
}

/// The language of alerts: `MAU_LANG` (`ru`, `en`) when set, else the Mac's first language,
/// or on Linux the locale (servers usually say C or en_US: set `MAU_LANG=ru` there).
pub fn prefers_russian() -> bool {
    if let Ok(lang) = std::env::var("MAU_LANG") {
        return lang.starts_with("ru");
    }
    system_prefers_russian()
}

#[cfg(target_os = "macos")]
fn system_prefers_russian() -> bool {
    std::process::Command::new("defaults")
        .args(["read", "-g", "AppleLanguages"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).split_whitespace().nth(1).is_some_and(|l| l.contains("ru")))
        .unwrap_or(false)
}

#[cfg(not(target_os = "macos"))]
fn system_prefers_russian() -> bool {
    ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|v| std::env::var(v).ok().filter(|s| !s.is_empty())).is_some_and(|l| l.starts_with("ru"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mau_core::proto::SessionInfo;

    fn s(id: &str, status: Status) -> Session {
        Session {
            info: SessionInfo {
                id: id.into(),
                backend: "tmux".into(),
                agent: "claude".into(),
                title: format!("T {id}"),
                cwd: "/x".into(),
                status,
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
            backend: crate::sessions::Backend::Tmux,
            pane: id.into(),
            tab: String::new(),
            agent_title: None,
            transcript: None,
            question: (status == Status::Blocked).then(|| "Proceed?".into()),
            choices: vec![],
            form: None,
            activity: None,
            in_front: false,
            working_since: 0,
            reads_screen: true,
            root_pid: None,
        }
    }

    fn dev(token: &str, env: &str, phone: Option<&str>) -> Device {
        Device { token: token.into(), env: env.into(), key: Some("5a".repeat(32)), phone: phone.map(String::from) }
    }

    /// Pairing state in a fresh folder with the phone `phone` paired (none for "").
    fn pairing(name: &str, phone: u8) -> Arc<Pairing> {
        let dir = std::env::temp_dir().join(format!("mau-push-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = Pairing::new(dir);
        if phone > 0 {
            let id = iroh::SecretKey::from_bytes(&[phone; 32]).public();
            assert!(p.admit(&id, Some(&p.secret().unwrap())));
        }
        Arc::new(p)
    }

    fn phone_id(n: u8) -> String {
        iroh::SecretKey::from_bytes(&[n; 32]).public().to_string()
    }

    fn kind(x: &Option<LiveSend>) -> &'static str {
        match x {
            None => "-",
            Some(LiveSend::Start(_)) => "start",
            Some(LiveSend::Update(_, true)) => "update!",
            Some(LiveSend::Update(_, false)) => "update",
            Some(LiveSend::End(_)) => "end",
        }
    }

    #[test]
    fn live_unchanged_is_said_again_now_and_then() {
        let mut l = Live::default();
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        l.start_tokens.push(dev(&"ab".repeat(32), "sandbox", None));
        let _ = l.step(&[s("a", Status::Working)], at(0));
        assert!(matches!(l.step(&[s("a", Status::Working)], at(10)), Some(LiveSend::Start(_))));
        l.update_tokens.push(dev(&"cd".repeat(32), "sandbox", None));
        assert!(l.step(&[s("a", Status::Working)], at(60)).is_none(), "nothing new");
        assert!(matches!(l.step(&[s("a", Status::Working)], at(110)), Some(LiveSend::Update(_, false))), "said again so it is not stale");
    }

    #[test]
    fn live_timer_counts_from_when_the_agent_began() {
        let mut l = Live::default();
        let t0 = Instant::now();
        l.start_tokens.push(dev(&"ab".repeat(32), "sandbox", None));
        let _ = l.step(&[s("a", Status::Working)], t0);
        let _ = l.step(&[s("a", Status::Working)], t0 + Duration::from_secs(40));
        let row = &l.rows[0];
        let ago = unix_s() - row.since;
        assert!((39.0..42.0).contains(&ago), "the row says the agent began {ago} s ago, not 40");
    }

    #[test]
    fn live_activity_lifecycle() {
        let mut l = Live::default();
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let tok = dev(&"ab".repeat(32), "sandbox", None);
        // No token from the phone yet: nothing to start.
        assert_eq!(kind(&l.step(&[s("a", Status::Working)], at(0))), "-");
        l.start_tokens.push(tok.clone());
        // A short turn never reaches the lock screen.
        assert_eq!(kind(&l.step(&[s("a", Status::Working)], at(5))), "-");
        assert_eq!(kind(&l.step(&[s("a", Status::Idle)], at(6))), "-");
        // A long one does.
        assert_eq!(kind(&l.step(&[s("a", Status::Working)], at(10))), "-");
        let started = l.step(&[s("a", Status::Working)], at(19));
        assert_eq!(kind(&started), "start");
        // Updates wait for the activity's own token.
        assert_eq!(kind(&l.step(&[s("a", Status::Blocked)], at(20))), "-");
        l.update_tokens = vec![tok.clone()];
        let blocked = l.step(&[s("a", Status::Blocked)], at(21));
        assert_eq!(kind(&blocked), "update!");
        let Some(LiveSend::Update(rows, _)) = blocked else { unreachable!() };
        assert_eq!((rows[0].status, rows[0].detail.as_deref()), ("blocked", Some("Proceed?")));
        assert_eq!(kind(&l.step(&[s("a", Status::Blocked)], at(22))), "-");
        // A second agent that asks something joins at once, blocked first.
        let both = l.step(&[s("a", Status::Working), s("b", Status::Blocked)], at(23));
        let Some(LiveSend::Update(rows, true)) = both else { panic!("{both:?}") };
        assert_eq!(rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["b", "a"]);
        // All done: the activity shows it for a while, then ends.
        assert_eq!(kind(&l.step(&[s("a", Status::Idle), s("b", Status::Idle)], at(30))), "update!");
        assert_eq!(kind(&l.step(&[s("a", Status::Idle), s("b", Status::Idle)], at(45))), "-");
        // A minute of quiet is not the end: the next turn comes into the same activity.
        assert_eq!(kind(&l.step(&[s("a", Status::Idle), s("b", Status::Idle)], at(90))), "-");
        let end = l.next(&[s("a", Status::Idle), s("b", Status::Idle)], at(211));
        let Some((LiveSend::End(_), _, updates, _)) = &end else { panic!("{end:?}") };
        assert_eq!(updates, &[tok.clone()], "the end goes to the activity it ends");
        assert!(l.update_tokens.is_empty() && l.running.is_none());
        // Dismissed on the phone: ends, and starts again with the next long turn.
        assert_eq!(kind(&l.step(&[s("a", Status::Blocked)], at(220))), "start");
        l.running = None;
        assert_eq!(kind(&l.step(&[s("a", Status::Blocked)], at(221))), "start");
    }

    #[test]
    fn alerts_are_sealed() {
        let key = "5a".repeat(32);
        let d = Device { key: Some(key.clone()), ..dev(&"ab".repeat(32), "sandbox", None) };
        let data = serde_json::json!({ "choices": [{ "key": "1", "label": "Yes, delete prod" }], "question": "Drop the table?" });
        let req = alert_request(&d, "Fix login · app", "Dropped the users table", "Needs your answer", "tmux:%1", "mau.ask", &data);
        let wire = req.to_string();
        for secret in ["Fix login", "Dropped", "delete prod", "Drop the table"] {
            assert!(!wire.contains(secret), "{secret} reaches the relay: {wire}");
        }
        assert_eq!((req["title"].as_str(), req["body"].as_str(), req["category"].as_str()), (Some("Mau"), Some("Needs your answer"), Some("mau.ask")));
        let opened = crate::seal::open(&key, req["data"]["e"].as_str().unwrap()).unwrap();
        let opened: serde_json::Value = serde_json::from_slice(&opened).unwrap();
        assert_eq!(opened["title"], "Fix login · app");
        assert_eq!(opened["data"], data);
        assert_eq!(opened["session"], "tmux:%1", "the session travels sealed too");
        // A phone that gave no key gets the status and nothing else.
        let bare = Device { key: None, ..d };
        let req = alert_request(&bare, "Fix login", "Dropped", "Done", "tmux:%1", "", &data);
        assert!(!req.to_string().contains("Fix login") && !req.to_string().contains("Drop the table"));
        assert_eq!(req["category"], "mau.plain");
    }

    #[test]
    fn only_turns_from_the_phone_notify() {
        let p = Push::load(std::env::temp_dir().join("mau-push-test-devices.json"), pairing("turns", 0), Default::default(), None);
        // Typed at the Mac: nothing.
        p.transition(&s("mac", Status::Working), Status::Idle);
        assert!(!p.by_phone("mac"));
        // Sent from the phone, then the agent starts: the phone's turn.
        p.from_phone("ph");
        p.transition(&s("ph", Status::Working), Status::Idle);
        assert!(p.by_phone("ph"));
        // The next turn begins at the Mac long after: not the phone's any more.
        p.turn_at.lock().unwrap().insert("ph".into(), Instant::now() + PHONE_LEAD + Duration::from_secs(1));
        assert!(!p.by_phone("ph"));
        // Writing from the phone during that turn takes it back.
        p.phone_at.lock().unwrap().insert("ph".into(), Instant::now() + PHONE_LEAD + Duration::from_secs(2));
        assert!(p.by_phone("ph"));
    }

    /// A relay that takes `ok_env` and answers anything else like Apple does for a token from
    /// the other environment; returns its URL and the envs it was asked for.
    /// One request per connection (`connection: close`), so reqwest never reuses a socket the
    /// fake has already dropped.
    fn fake_relay(ok_env: &'static str) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        let (url, seen, _) = fake_relay_bodies(ok_env);
        (url, seen)
    }

    type Log<T> = std::sync::Arc<std::sync::Mutex<Vec<T>>>;

    /// `fake_relay`, also logging each request (path, body); /channel answers "ch-<env>".
    fn fake_relay_bodies(ok_env: &'static str) -> (String, Log<String>, Log<(String, serde_json::Value)>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/send", listener.local_addr().unwrap());
        let seen = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let log = seen.clone();
        let bodies = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let blog = bodies.clone();
        std::thread::spawn(move || {
            for mut c in listener.incoming().flatten() {
                let mut buf = vec![0u8; 65536];
                let mut got = 0;
                loop {
                    let n = c.read(&mut buf[got..]).unwrap_or(0);
                    got += n;
                    let text = String::from_utf8_lossy(&buf[..got]).to_string();
                    if let Some(h) = text.find("\r\n\r\n") {
                        let len = text.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
                        if got >= h + 4 + len || n == 0 {
                            let body: serde_json::Value = serde_json::from_str(&text[h + 4..]).unwrap_or_default();
                            let env = body["env"].as_str().unwrap_or_default().to_string();
                            let path = text.split_whitespace().nth(1).unwrap_or_default().to_string();
                            blog.lock().unwrap().push((path.clone(), body.clone()));
                            if path.ends_with("/channel") {
                                let b = format!(r#"{{"ok":true,"channel":"ch-{env}"}}"#);
                                let _ = c.write_all(format!("HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{b}", b.len()).as_bytes());
                                break;
                            }
                            log.lock().unwrap().push(env.clone());
                            let reply = if env == ok_env { "HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: 11\r\n\r\n{\"ok\":true}".to_string() } else {
                                let b = r#"{"ok":false,"status":400,"reason":"BadDeviceToken"}"#;
                                format!("HTTP/1.1 502 Bad Gateway\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{b}", b.len())
                            };
                            let _ = c.write_all(reply.as_bytes());
                            break;
                        }
                    }
                    if n == 0 { break; }
                }
            }
        });
        (url, seen, bodies)
    }

    #[tokio::test]
    async fn live_updates_go_on_the_phones_channel() {
        let (url, _, bodies) = fake_relay_bodies("sandbox");
        let path = std::env::temp_dir().join(format!("mau-push-ch-{}/devices.json", std::process::id()));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let _ = std::fs::remove_file(path.with_file_name("live-channels.json"));
        let mut p = Push::load(path.clone(), pairing("ch", 1), Default::default(), None);
        Arc::get_mut(&mut p).unwrap().url = url.clone();
        let start_tok = dev(&"ef".repeat(32), "production", Some(&phone_id(1)));
        let row = Row { id: "a".into(), title: "t".into(), status: "working", detail: None, since: 0.0 };
        // The token turns out to be sandbox: the start goes there with the sandbox channel.
        p.send_live(LiveSend::Start(vec![row.clone()]), vec![start_tok.clone()], vec![], vec![]).await;
        let sends: Vec<serde_json::Value> = bodies.lock().unwrap().iter().filter(|(p, _)| p.ends_with("/send")).map(|(_, b)| b.clone()).collect();
        assert_eq!(sends.len(), 2);
        assert_eq!((sends[0]["env"].as_str(), sends[0]["aps"]["input-push-channel"].as_str()), (Some("production"), Some("ch-production")));
        assert_eq!((sends[1]["env"].as_str(), sends[1]["aps"]["input-push-channel"].as_str()), (Some("sandbox"), Some("ch-sandbox")));
        let channels = p.live.lock().unwrap().channels.clone();
        assert_eq!(channels.iter().map(|d| (d.token.as_str(), d.env.as_str())).collect::<Vec<_>>(), [("ch-sandbox", "sandbox")]);
        // Kept: the next start makes no new ones.
        let saved: HashMap<String, String> = serde_json::from_slice(&std::fs::read(path.with_file_name("live-channels.json")).unwrap()).unwrap();
        assert_eq!(saved.len(), 2);
        // Updates go on the channel, with no token from the app.
        bodies.lock().unwrap().clear();
        p.send_live(LiveSend::Update(vec![row], true), vec![], vec![], channels).await;
        let b = bodies.lock().unwrap();
        assert_eq!(b.len(), 1);
        assert_eq!((b[0].1["channel"].as_str(), b[0].1["token"].as_str(), b[0].1["aps"]["event"].as_str()), (Some("ch-sandbox"), None, Some("update")));
        assert!(b[0].1["expiration"].as_i64().unwrap() > unix_s() as i64);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[tokio::test]
    async fn a_token_from_the_other_environment_still_gets_through() {
        let (url, seen) = fake_relay("sandbox");
        let path = std::env::temp_dir().join(format!("mau-push-env-{}.json", std::process::id()));
        let tok = dev(&"cd".repeat(32), "production", Some(&phone_id(1)));
        std::fs::write(&path, serde_json::to_vec(&vec![tok.clone()]).unwrap()).unwrap();
        let mut p = Push::load(path.clone(), pairing("env", 1), Default::default(), None);
        Arc::get_mut(&mut p).unwrap().url = url;
        p.send_all("t", "b", "Done", "s", "mau.reply", serde_json::json!({})).await;
        assert_eq!(*seen.lock().unwrap(), ["production", "sandbox"]);
        // Remembered: the next one goes to sandbox straight away.
        assert_eq!(p.devices.lock().unwrap()[0].env, "sandbox");
        p.send_all("t", "b", "Done", "s", "mau.reply", serde_json::json!({})).await;
        assert_eq!(seen.lock().unwrap().last().map(String::as_str), Some("sandbox"));
        assert_eq!(seen.lock().unwrap().len(), 3);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn forgetting_a_phone_drops_its_devices() {
        let path = std::env::temp_dir().join(format!("mau-push-forget-{}.json", std::process::id()));
        let (a, b) = (phone_id(1), phone_id(2));
        let all = vec![dev("t-a", "sandbox", Some(&a)), dev("t-b", "sandbox", Some(&b)), dev("t-old", "sandbox", None)];
        std::fs::write(&path, serde_json::to_vec(&all).unwrap()).unwrap();
        // Phone b forgotten: its device goes, and so does the old one without a phone (it may
        // have been b's); a registers again when it connects.
        assert_eq!(forget_phones(&path, &[a.clone()]).unwrap(), 2);
        let left: Vec<Device> = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(left.iter().map(|d| d.token.as_str()).collect::<Vec<_>>(), ["t-a"]);
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        // No phone left: nothing stays.
        assert_eq!(forget_phones(&path, &[]).unwrap(), 1);
        assert!(!dev("x", "sandbox", None).allowed(&[]));
        assert!(!dev("x", "sandbox", Some(&b)).allowed(&[a.clone()]));
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn a_forgotten_phone_gets_no_push() {
        let (url, seen) = fake_relay("sandbox");
        let path = std::env::temp_dir().join(format!("mau-push-gone-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let pairing = pairing("gone", 1);
        let mut p = Push::load(path.clone(), pairing.clone(), Default::default(), None);
        Arc::get_mut(&mut p).unwrap().url = url;
        p.register(dev("t1", "sandbox", Some(&phone_id(1))));
        p.register(dev("t2", "sandbox", Some(&phone_id(2))));
        p.send_all("t", "b", "Done", "s", "mau.reply", serde_json::json!({})).await;
        assert_eq!(seen.lock().unwrap().len(), 1, "only the paired phone");
        pairing.forget("all").unwrap();
        p.send_all("t", "b", "Done", "s", "mau.reply", serde_json::json!({})).await;
        assert_eq!(seen.lock().unwrap().len(), 1, "nothing once forgotten");
        let _ = std::fs::remove_file(path);
    }

    /// `mau forget` while the host runs: it drops what the phone had from what it holds too,
    /// so a later save does not bring it back, and deletes the phone's channels.
    #[tokio::test]
    async fn forgetting_takes_effect_without_a_restart() {
        let (url, _, bodies) = fake_relay_bodies("sandbox");
        let dir = std::env::temp_dir().join(format!("mau-push-forget-live-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("devices.json");
        let pairing = pairing("forget-live", 1);
        let (one, two) = (phone_id(1), phone_id(2));
        std::fs::write(dir.join("live-channels.json"), serde_json::to_vec(&serde_json::json!({ format!("{one}|sandbox"): "ch-1" })).unwrap()).unwrap();
        let mut p = Push::load(path.clone(), pairing.clone(), Default::default(), None);
        Arc::get_mut(&mut p).unwrap().url = url;
        p.register(dev("t1", "sandbox", Some(&one)));
        p.register_live(dev("s1", "sandbox", Some(&one)), true);
        // What `mau forget` does, apart from us.
        pairing.forget(&one).unwrap();
        forget_phones(&path, &[]).unwrap();
        p.known.lock().unwrap().1 = None;
        p.tick(&[]);
        assert!(p.devices.lock().unwrap().is_empty() && p.live.lock().unwrap().start_tokens.is_empty());
        assert!(p.channels.lock().unwrap().is_empty());
        // Another phone registering writes the file: the forgotten one stays out of it.
        p.register(dev("t2", "sandbox", Some(&two)));
        let saved: Vec<Device> = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved.iter().map(|d| d.token.as_str()).collect::<Vec<_>>(), ["t2"]);
        // The channel is deleted at the relay.
        for _ in 0..50 {
            if !bodies.lock().unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let b = bodies.lock().unwrap();
        assert_eq!((b[0].0.as_str(), b[0].1["channel"].as_str()), ("/channel/delete", Some("ch-1")));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Registrations from before they named their phone: the one phone paired gets them; with
    /// several (or none), nobody can tell whose they are.
    #[test]
    fn old_registrations_go_to_the_only_phone_or_nowhere() {
        let dir = std::env::temp_dir().join(format!("mau-push-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("devices.json");
        std::fs::write(&path, serde_json::to_vec(&vec![dev("old", "sandbox", None)]).unwrap()).unwrap();
        let p = Push::load(path.clone(), pairing("old-one", 1), Default::default(), None);
        assert_eq!(p.devices.lock().unwrap()[0].phone.as_deref(), Some(phone_id(1).as_str()));
        std::fs::write(&path, serde_json::to_vec(&vec![dev("old", "sandbox", None)]).unwrap()).unwrap();
        let two = pairing("old-two", 1);
        let id = iroh::SecretKey::from_bytes(&[2; 32]).public();
        assert!(two.admit(&id, Some(&two.renew().unwrap())));
        let p = Push::load(path.clone(), two, Default::default(), None);
        assert!(p.devices.lock().unwrap().is_empty());
        let saved: Vec<Device> = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(saved.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The relay checks what the Mac signs byte for byte (push/main_test.go has the same
    /// vector), and each request has its own nonce.
    #[test]
    fn requests_are_signed() {
        let key = iroh::SecretKey::from_bytes(&[7; 32]);
        let msg = signed_message("POST", "/mau-push/v1/send", "1800000000", "000102030405060708090a0b0c0d0e0f", b"{}");
        assert_eq!(
            String::from_utf8(msg.clone()).unwrap(),
            "mau-push-v1\nPOST\n/mau-push/v1/send\n1800000000\n000102030405060708090a0b0c0d0e0f\n44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a"
        );
        assert_eq!(hex(key.public().as_bytes()), SIGN_VECTOR_KEY);
        assert_eq!(hex(&key.sign(&msg).to_bytes()), SIGN_VECTOR_SIG);

        let p = Push::load(std::env::temp_dir().join("mau-push-sign-devices.json"), pairing("sign", 0), Default::default(), Some(key.clone()));
        let body = serde_json::json!({ "env": "sandbox" });
        let req = p.request("https://relay.example/mau-push/v1/channel", &body).build().unwrap();
        let h = |n: &str| req.headers().get(n).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
        let sent = req.body().and_then(|b| b.as_bytes()).unwrap().to_vec();
        let sig_hex = h("mau-signature");
        let (a, b) = (crate::decode_hex(&sig_hex[..64]).unwrap(), crate::decode_hex(&sig_hex[64..]).unwrap());
        let sig: [u8; 64] = [a, b].concat().try_into().unwrap();
        let msg = signed_message("POST", "/mau-push/v1/channel", &h("mau-time"), &h("mau-nonce"), &sent);
        assert!(key.public().verify(&msg, &iroh::Signature::from_bytes(&sig)).is_ok());
        assert_eq!(h("mau-key"), SIGN_VECTOR_KEY);
        // The shared token rides along for push servers from before signing, when the build has one.
        let auth = req.headers().get("authorization").map(|v| v.to_str().unwrap().to_string());
        assert_eq!(auth, mau_core::our_token().map(|t| format!("Bearer {t}")));
        let again = p.request("https://relay.example/mau-push/v1/channel", &body).build().unwrap();
        assert_ne!(again.headers().get("mau-nonce"), req.headers().get("mau-nonce"));
    }

    const SIGN_VECTOR_KEY: &str = "ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c";
    const SIGN_VECTOR_SIG: &str = "eee0a8d32ce888a0c5ac6810a7677af515e1145fcf40cf590ad6af9afa581ce4cd91b3b81878a227d288d14fb09ddf51a5219547faed27b17477f1b0d1f92f09";

    #[test]
    fn live_tokens_per_phone() {
        let p = Push::load(std::env::temp_dir().join("mau-push-live-devices.json"), pairing("live", 0), Default::default(), None);
        p.register_live(dev("a1", "sandbox", Some("A")), true);
        p.register_live(dev("b1", "sandbox", Some("B")), true);
        p.register_live(dev("a2", "production", Some("A")), true);
        p.register_live(dev("a3", "sandbox", Some("A")), true);
        let tokens = |l: &Live| l.start_tokens.iter().map(|d| d.token.clone()).collect::<Vec<_>>();
        assert_eq!(tokens(&p.live.lock().unwrap()), ["b1", "a2", "a3"], "one per phone and environment");
        p.register_live(dev("ua", "sandbox", Some("A")), false);
        p.register_live(dev("ub", "sandbox", Some("B")), false);
        p.register_live(dev("ua2", "sandbox", Some("A")), false);
        let updates = p.live.lock().unwrap().update_tokens.iter().map(|d| d.token.clone()).collect::<Vec<_>>();
        assert_eq!(updates, ["ub", "ua2"]);
    }

    #[test]
    fn agy_needs_a_live_question_for_phone_actions() {
        let p = Push::load(std::env::temp_dir().join("mau-agy-asked.json"), pairing("agy", 0), Default::default(), None);
        let mut q = s("a", Status::Blocked);
        q.info.agent = "agy".into();
        q.question = None;
        assert!(computer_only(&q));
        p.transition(&q, Status::Working);
        assert!(p.due(&[q.clone()]).is_empty());
        p.transition(&s("a", Status::Working), Status::Blocked);
        assert!(p.pending.lock().unwrap().is_empty());
        q.form = Some(mau_core::proto::QuestionForm { questions: vec![], request_id: Some("first".into()) });
        assert!(!computer_only(&q));
        assert!(p.new_question(&q));
        assert!(!p.new_question(&q));
        q.form.as_mut().unwrap().request_id = Some("second".into());
        assert!(p.new_question(&q));
    }

    #[test]
    fn the_same_question_notifies_once() {
        let p = Push::load(std::env::temp_dir().join("mau-push-asked-devices.json"), pairing("asked", 0), Default::default(), None);
        let q = s("a", Status::Blocked);
        assert!(p.new_question(&q));
        // Blocked → Working → Blocked with nothing new in between: no second push.
        assert!(!p.new_question(&q));
        let mut other = q.clone();
        other.question = Some("Delete   the  branch?".into());
        assert!(p.new_question(&other));
        assert!(!p.new_question(&Session { question: Some("Delete the branch?".into()), ..q.clone() }));
        // A finished turn: the next question is news again.
        p.transition(&s("a", Status::Idle), Status::Blocked);
        assert!(p.new_question(&q));
    }
}
