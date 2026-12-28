//! mau-host — the Mac side. `install` also links it as `mau`, the name people type.
//!
//!   mau-host             serve the phone (and show the pairing QR in a terminal)
//!   mau claude|codex|agy …    start the agent in tmux (or right here inside tmux/Herdr)
//!   mau pair              print the pairing QR and code (good for one phone)
//!   mau phones            list the paired phones
//!   mau forget ID         forget a phone (ID: the start of its id, or "all")
//!   mau relay [set URL [--token [-]] | reset] show or change the relay (ours by default)
//!   mau install           run at login (launchd), then show the QR
//!   mau uninstall         stop running at login
//!   mau-host hook        (run by Claude Code's hooks: the session's state on stdin)

mod agent;
mod agent_models;
mod agy;
mod capabilities;
mod codex_app;
mod codex_daemon;
mod complete;
mod external;
mod files;
mod herdr;
mod herdr_core;
mod hooks;
mod launch;
mod license;
mod limits;
mod meta;
mod models;
mod pairing;
mod paths;
mod push;
mod relay;
mod seal;
mod screen;
mod server;
mod service;
mod sessions;
mod speech;
mod tmux;
mod transcript;

use std::{path::PathBuf, time::Duration};

use anyhow::{Context, Result};
use iroh::{Endpoint, SecretKey, protocol::Router};
use mau_core::Relay;
use qrcode::{QrCode, render::unicode};

#[tokio::main]
async fn main() -> Result<()> {
    // RUST_LOG=iroh=debug shows hole punching; off by default.
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "off".into()))
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let typed = std::env::args().next().is_some_and(|a| a.rsplit('/').next() == Some("mau"));
    // Our relays as last fetched (`serve` keeps them fresh): what is ours, before anything asks.
    if !matches!(args.first().map(String::as_str), Some("hook" | "claude" | "codex" | "agy")) {
        mau_core::relays::load_cache(&paths::config_dir());
    }
    match args.as_slice() {
        [] if typed => anyhow::bail!(USAGE),
        [] => serve().await,
        [agent, rest @ ..] if matches!(agent.as_str(), "claude" | "codex" | "agy") => launch::run(agent, rest),
        [cmd] if cmd == "pair" => pair(),
        [cmd] if cmd == "phones" => phones(),
        [cmd, id] if cmd == "forget" => forget(id),
        [cmd, rest @ ..] if cmd == "relay" => relay_command(rest).await,
        [cmd] if cmd == "license" => license::command(load_or_create_key()?, &paths::config_dir()).await,
        [cmd, agent @ ..] if cmd == "hook" => {
            use std::io::Read;
            let mut input = Vec::new();
            let _ = std::io::stdin().take(1 << 20).read_to_end(&mut input);
            let agent = if agent.first().is_some_and(|a| a == "codex") { hooks::Agent::Codex } else { hooks::Agent::Claude };
            if let Some(out) = hooks::record(&input, agent) {
                println!("{out}");
            }
            Ok(())
        }
        [cmd] if cmd == "install" => install(),
        [cmd] if cmd == "uninstall" => uninstall().await,
        [cmd] if cmd == "list" => list().await,
        [cmd] if cmd == "test-push" => test_push().await,
        [cmd, id] if cmd == "chat" => chat(id).await,
        _ => anyhow::bail!(USAGE),
    }
}

const USAGE: &str = "usage: mau [claude|codex|agy …] | pair | phones | forget ID|all | relay [set URL [--token [-]] | reset] | license | install | uninstall";
const RELAY_USAGE: &str = "usage: mau relay [set URL [--token [-]] | reset]
  --token alone asks for the token (or reads it from stdin: `… --token - < file`), as does
  MAU_RELAY_TOKEN_INPUT in the environment; `--token T` works too, but shows T to `ps`.";

/// `MAU_CONFIG_DIR` gives a second host its own identity (tests).
fn key_path() -> PathBuf {
    paths::config_dir().join("host.key")
}

/// The Mac's identity: kept across restarts so the QR stays valid.
fn load_or_create_key() -> Result<SecretKey> {
    let path = key_path();
    if let Ok(hex) = std::fs::read_to_string(&path) {
        let bytes: [u8; 32] = decode_hex(hex.trim()).context("bad host key")?;
        return Ok(SecretKey::from_bytes(&bytes));
    }
    let mut bytes = [0u8; 32];
    getrandom(&mut bytes)?;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    write_private(&path, hex.as_bytes())?;
    Ok(SecretKey::from_bytes(&bytes))
}

fn getrandom(buf: &mut [u8]) -> Result<()> {
    use std::io::Read;
    std::fs::File::open("/dev/urandom")?.read_exact(buf)?;
    Ok(())
}

pub use paths::write_private;

/// This process's user id.
pub fn uid() -> u32 {
    // SAFETY: getuid has no preconditions and cannot fail.
    unsafe { libc::getuid() }
}

fn decode_hex(s: &str) -> Option<[u8; 32]> {
    let mut out = [0u8; 32];
    if s.len() != 64 {
        return None;
    }
    for (i, chunk) in s.as_bytes().chunks(2).enumerate() {
        out[i] = u8::from_str_radix(std::str::from_utf8(chunk).ok()?, 16).ok()?;
    }
    Some(out)
}

/// Prints the QR (terminal + SVG file) for the phone to scan.
/// The code to scan: the ticket, then `#` and this computer's name, which the app shows for a
/// computer paired besides the first (apps from before read only the ticket).
fn qr_text(ticket: &str, hostname: &str) -> String {
    let name: String = hostname.split('.').next().unwrap_or("").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(40).collect();
    if name.is_empty() { ticket.to_string() } else { format!("{ticket}#{name}") }
}

fn show_qr(ticket: &str) -> Result<()> {
    let text = qr_text(ticket, &sessions::hostname());
    let ticket = text.as_str();
    let code = QrCode::new(ticket.as_bytes())?;
    // In a terminal, in colors of its own: block characters in the terminal's colors came out
    // inverted on a dark theme and split by line spacing, and phones did not read them.
    let qr = if unsafe { libc::isatty(1) } == 1 { qr_ansi(&code) } else { code.render::<unicode::Dense1x2>().quiet_zone(true).build() };
    println!("{qr}\n{ticket}\n");
    eprintln!("Or copy the line under the code and use Paste on the phone.");
    // Also as an SVG to open on screen: the terminal QR is not always scannable.
    let svg = QrCode::new(ticket.as_bytes())?
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(480, 480)
        .quiet_zone(true)
        .build();
    let svg_path = paths::config_dir().join("pair.svg");
    // It carries the live pairing secret.
    write_private(&svg_path, svg.as_bytes())?;
    eprintln!("QR: {} (valid {} minutes, for one phone)", svg_path.display(), pairing::SECRET_TTL.as_secs() / 60);
    Ok(())
}

/// The code for a terminal, as `qrencode -t ANSIUTF8` draws it: two rows of modules per line,
/// "▀" with the upper module as its color and the lower one as the background's, every cell's
/// colors set (black on white, whatever the theme) and a white margin of four modules. A
/// cell's background fills its whole height, line spacing included, so rows stay joined.
fn qr_ansi(code: &QrCode) -> String {
    const MARGIN: usize = 4;
    let w = code.width();
    let colors = code.to_colors();
    let n = w + 2 * MARGIN;
    let dark = |x: usize, y: usize| {
        x >= MARGIN && y >= MARGIN && x < w + MARGIN && y < w + MARGIN && colors[(y - MARGIN) * w + (x - MARGIN)] == qrcode::Color::Dark
    };
    let mut out = String::new();
    for y in (0..n).step_by(2) {
        for x in 0..n {
            let fg = if dark(x, y) { 30 } else { 97 };
            let bg = if dark(x, y + 1) { 40 } else { 107 };
            out.push_str(&format!("\x1b[{fg};{bg}m▀"));
        }
        out.push_str("\x1b[0m\n");
    }
    out
}

/// A QR with a fresh secret: the full lifetime ahead of it. In a terminal, waits for the
/// phone and says which one paired.
fn pair() -> Result<()> {
    let key = load_or_create_key()?;
    let dir = paths::config_dir();
    let pairing = pairing::Pairing::new(dir.clone());
    tell_new_phones(&pairing);
    let before: std::collections::HashSet<String> = pairing.phones().into_iter().map(|p| p.id).collect();
    show_qr(&mau_core::ticket(key.public(), &pairing.renew()?, relay::load(&dir).as_ref()))?;
    if std::io::IsTerminal::is_terminal(&std::io::stdout()) {
        wait_for_phone(&pairing, &before);
    }
    Ok(())
}

/// Until a phone pairs or the code expires: whoever scans it, you see it here. New is what was
/// not paired `before` (a host from before keeps no `seen`).
fn wait_for_phone(pairing: &pairing::Pairing, before: &std::collections::HashSet<String>) {
    eprintln!("Waiting for the phone… (Ctrl-C stops waiting; the code stays valid)");
    let until = std::time::Instant::now() + pairing::SECRET_TTL;
    while std::time::Instant::now() < until {
        std::thread::sleep(Duration::from_secs(1));
        let new: Vec<String> = pairing.phones().into_iter().map(|p| p.id).filter(|id| !before.contains(id)).collect();
        if !new.is_empty() {
            if let Err(e) = pairing.take_unseen() {
                eprintln!("pairing: {e:#}");
            }
            for id in new {
                println!("Paired: {} (`mau forget {}` if it isn't yours)", short_id(&id), short_id(&id));
            }
            return;
        }
    }
    eprintln!("The code expired: `mau pair` makes a new one.");
}

/// Phones paired since `mau` last said so (through the host's own QR, say): one you don't know
/// means someone else had the code.
fn tell_new_phones(pairing: &pairing::Pairing) {
    for p in pairing.take_unseen().unwrap_or_default() {
        eprintln!("A phone paired since you last looked: {} ({}). Not yours? `mau forget {}`", short_id(&p.id), ago(p.paired_ms), short_id(&p.id));
    }
}

fn short_id(id: &str) -> &str {
    &id[..id.len().min(12)]
}

fn ago(ms: i64) -> String {
    let days = (sessions::now_ms() - ms) / 86_400_000;
    if days == 0 { "today".into() } else { format!("{days} d ago") }
}

/// A last-seen time, kept to within the hour (`pairing::SEEN_STEP`): one connected now may be
/// kept as an hour ago, so anything under two hours is recent.
fn seen_ago(ms: i64) -> String {
    let hours = (sessions::now_ms() - ms) / 3_600_000;
    match hours {
        ..=1 => "within 2 h".into(),
        2..=47 => format!("{hours} h ago"),
        _ => format!("{} d ago", hours / 24),
    }
}

/// The relay `mau relay set|reset …` names (None: ours). Its token comes from the command line
/// (where `ps` shows it: kept for scripts from before), from `read` when `--token` has `-` or
/// nothing after it, or from `env` (MAU_RELAY_TOKEN_INPUT).
fn relay_target(args: &[String], env: Option<String>, read: impl FnOnce() -> Result<String>) -> Result<Option<Relay>> {
    let env = env.filter(|t| !t.trim().is_empty()).map(|t| t.trim().to_string());
    let token = match args {
        [cmd] if cmd == "reset" => return Ok(None),
        [cmd, _] if cmd == "set" => {
            if env.is_some() {
                eprintln!("with the token in MAU_RELAY_TOKEN_INPUT");
            }
            env
        }
        [cmd, _, flag] if cmd == "set" && flag == "--token" => Some(read()?),
        [cmd, _, flag, t] if cmd == "set" && flag == "--token" && t == "-" => Some(read()?),
        [cmd, _, flag, t] if cmd == "set" && flag == "--token" => Some(t.clone()),
        _ => anyhow::bail!(RELAY_USAGE),
    };
    Ok(Some(Relay { url: args[1].clone(), token }))
}

/// The terminal's settings while `read_token` hides what you type, for Ctrl-C to put back.
static TERMINAL: std::sync::OnceLock<libc::termios> = std::sync::OnceLock::new();

extern "C" fn restore_terminal(_: libc::c_int) {
    // SAFETY: tcsetattr and _exit are async-signal-safe; the settings were stored before the
    // handler was set.
    unsafe {
        if let Some(t) = TERMINAL.get() {
            libc::tcsetattr(0, libc::TCSANOW, t);
        }
        libc::_exit(130);
    }
}

/// A token from stdin: asked for without echo in a terminal, else its first line.
fn read_token() -> Result<String> {
    use std::io::{BufRead, IsTerminal};
    let mut saved = None;
    if std::io::stdin().is_terminal() {
        eprint!("Relay token: ");
        // SAFETY: termios is plain data; tcgetattr fills it, tcsetattr only reads it. The
        // handler puts the echo back if Ctrl-C ends the prompt.
        unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(0, &mut t) == 0 {
                saved = Some(t);
                let _ = TERMINAL.set(t);
                libc::signal(libc::SIGINT, restore_terminal as *const () as libc::sighandler_t);
                t.c_lflag &= !libc::ECHO;
                libc::tcsetattr(0, libc::TCSANOW, &t);
            }
        }
    }
    let mut line = String::new();
    let read = std::io::stdin().lock().read_line(&mut line);
    if let Some(t) = saved {
        // SAFETY: as above.
        unsafe { libc::tcsetattr(0, libc::TCSANOW, &t) };
        eprintln!();
    }
    read?;
    let token = line.trim().to_string();
    anyhow::ensure!(!token.is_empty(), "no token given");
    Ok(token)
}

/// `mau relay`: which relay the host listens on; `set` checks one and moves the host to it
/// (the running host follows within seconds), `reset` moves it back to ours.
async fn relay_command(args: &[String]) -> Result<()> {
    let dir = paths::config_dir();
    if args.is_empty() {
        tell_new_phones(&pairing::Pairing::new(dir.clone()));
        println!("{}", relay::describe(&relay::current(&dir)));
        return Ok(());
    }
    let new = relay_target(args, std::env::var("MAU_RELAY_TOKEN_INPUT").ok(), read_token)?;
    let target = match &new {
        Some(r) => {
            let target = Relay { url: mau_core::relay_address(&r.url)?.to_string(), token: r.token.clone() };
            eprintln!("checking {}…", target.url);
            mau_core::check_relay(&target, mau_core::RELAY_CHECK).await?;
            target
        }
        // Ours: any of them will do (the host goes down the list while the first is out of reach).
        None => {
            eprintln!("checking Mau's relay…");
            relay::first_reachable(mau_core::our_relays()).await?
        }
    };
    relay::save(&dir, new.as_ref())?;
    println!("The host now listens on {}.", relay::describe(&target));
    println!(
        "Phones paired before find it there if the relay is in their list (Settings → Relays in the app); otherwise scan this code again. Apps from before relays cannot use another relay."
    );
    pair()
}

fn phones() -> Result<()> {
    let pairing = pairing::Pairing::new(paths::config_dir());
    // Marked as told first: one paired after it is listed and still told of next time.
    let new: Vec<String> = pairing.take_unseen().unwrap_or_default().into_iter().map(|p| p.id).collect();
    let list = pairing.phones();
    if list.is_empty() {
        println!("No phones paired. Run `mau pair` and scan the code.");
    }
    for p in list {
        let seen = p.last_ms.map_or(String::new(), |t| format!(", last seen {}", seen_ago(t)));
        println!("{}  paired {}{seen}{}", short_id(&p.id), ago(p.paired_ms), if new.contains(&p.id) { "  (new since you last looked)" } else { "" });
    }
    Ok(())
}

fn forget(id: &str) -> Result<()> {
    let dir = paths::config_dir();
    let pairing = pairing::Pairing::new(dir.clone());
    let gone = pairing.forget(id)?;
    anyhow::ensure!(!gone.is_empty(), "no phone {id}; see `mau phones`");
    // A forgotten (lost, stolen) phone gets no more pushes.
    let left: Vec<String> = pairing.phones().into_iter().map(|p| p.id).collect();
    let dropped = push::forget_phones(&dir.join("devices.json"), &left)?;
    for p in gone {
        println!("forgot {}", &p.id[..12]);
    }
    if dropped > 0 {
        println!("dropped {dropped} push registration(s)");
    }
    Ok(())
}

/// Runs a long-lived task, starting it again if it panics.
fn supervise<F, Fut>(name: &'static str, make: F)
where
    F: Fn() -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    tokio::spawn(async move {
        loop {
            match tokio::spawn(make()).await {
                Err(e) if e.is_panic() => eprintln!("{name} panicked, restarting: {e}"),
                _ => eprintln!("{name} stopped, restarting"),
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
}

/// A running host: its phone protocol on the current relay. Moved to another relay (by a
/// phone, or `mau relay set`), it hangs up and listens there with the same identity.
pub struct Host {
    router: std::sync::Arc<tokio::sync::Mutex<Router>>,
    stopped: std::sync::Arc<std::sync::atomic::AtomicBool>,
    codex_app: Option<std::sync::Arc<codex_app::CodexApp>>,
    reg: std::sync::Arc<sessions::Registry>,
}

impl Host {
    /// Its endpoint now (a new one after a move).
    pub async fn endpoint(&self) -> Endpoint {
        self.router.lock().await.endpoint().clone()
    }

    pub async fn shutdown(&self) -> Result<()> {
        // First: what was seen in the last seconds must not come back unread.
        self.reg.save_seen();
        self.stopped.store(true, std::sync::atomic::Ordering::Relaxed);
        self.router.lock().await.shutdown().await?;
        if let Some(app) = &self.codex_app {
            app.detach();
        }
        Ok(())
    }
}

/// Where the host's endpoint binds UDP.
#[derive(Clone)]
pub enum BindIp {
    /// All interfaces (Linux, `MAU_BIND_IP=any`, tests).
    Any,
    /// The address of the interface that carries the default route, as this finds it at the time
    /// (`None`: no such route, or a tunnel's): on the Mac, the physical interface's
    /// (`physical_ipv4`). Looked up again for every endpoint and watched (`watch_address`).
    Lookup(std::sync::Arc<dyn Fn() -> Option<std::net::Ipv4Addr> + Send + Sync>),
}

/// How long a look at the network may take (it runs `route` and `ipconfig`).
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);

impl BindIp {
    /// The Mac's physical interface (or `MAU_BIND_IP`), as `physical_ipv4` finds it each time.
    fn physical() -> Self {
        match std::env::var("MAU_BIND_IP").ok().as_deref() {
            Some("any") => BindIp::Any,
            None if !cfg!(target_os = "macos") => BindIp::Any,
            _ => BindIp::Lookup(std::sync::Arc::new(physical_ipv4)),
        }
    }

    /// The address to bind now, the endpoint bound to `current` (`None`: all interfaces).
    async fn now(&self, current: Option<std::net::Ipv4Addr>) -> Option<std::net::Ipv4Addr> {
        match self {
            BindIp::Any => None,
            BindIp::Lookup(f) => {
                let f = f.clone();
                match tokio::time::timeout(LOOKUP_TIMEOUT, tokio::task::spawn_blocking(move || f())).await {
                    Ok(Ok(found)) => to_bind(current, found, is_ours),
                    // A look that hung or failed is no news.
                    _ => current,
                }
            }
        }
    }

    /// `ip` written out for the log.
    fn describe(&self, ip: Option<std::net::Ipv4Addr>) -> String {
        match (ip, self) {
            (Some(ip), _) => ip.to_string(),
            (None, BindIp::Lookup(_)) => "0.0.0.0 (no physical interface found)".into(),
            (None, BindIp::Any) => "0.0.0.0 (all interfaces)".into(),
        }
    }
}

/// What to bind, the endpoint bound to `current`, when the default route's interface has the
/// address `found`. With no such address (offline, or a VPN's tunnel carries the default route)
/// the endpoint keeps its address while the Mac still has it (`ours`): binding all interfaces
/// would put it in the tunnel the bind is there to avoid. Gone, all interfaces.
fn to_bind(current: Option<std::net::Ipv4Addr>, found: Option<std::net::Ipv4Addr>, ours: impl Fn(std::net::Ipv4Addr) -> bool) -> Option<std::net::Ipv4Addr> {
    found.or(current.filter(|&ip| ours(ip)))
}

/// Whether the Mac has `ip`: a socket binds to it.
fn is_ours(ip: std::net::Ipv4Addr) -> bool {
    std::net::UdpSocket::bind((ip, 0)).is_ok()
}

/// Looks in a row that must find all interfaces before the host leaves its address for them
/// (`AddressWatch`): Wi-Fi joining again, or the Mac waking, takes a few seconds.
const LOOKS_GONE: u32 = 8;

/// The address to bind as the host watches it. A new one counts once two looks in a row find
/// it; all interfaces only after `LOOKS_GONE`, so a moment without the network does not rebuild
/// the endpoint twice.
#[derive(Debug, Default)]
struct AddressWatch {
    /// What the last looks found, when that was not the address bound, and how many in a row.
    seen: Option<(Option<std::net::Ipv4Addr>, u32)>,
}

impl AddressWatch {
    /// A look found `now` while the endpoint is bound to `bound`. Some: bind to it instead.
    fn look(&mut self, bound: Option<std::net::Ipv4Addr>, now: Option<std::net::Ipv4Addr>) -> Option<Option<std::net::Ipv4Addr>> {
        if now == bound {
            self.seen = None;
            return None;
        }
        let looks = match self.seen {
            Some((ip, n)) if ip == now => n + 1,
            _ => 1,
        };
        if looks >= if now.is_some() { 2 } else { LOOKS_GONE } {
            self.seen = None;
            return Some(now);
        }
        self.seen = Some((now, looks));
        None
    }

    /// Whether a look found an address it has not settled on yet.
    fn pending(&self) -> bool {
        self.seen.is_some()
    }
}

/// What every incarnation of the phone protocol shares, whichever relay it listens on.
#[derive(Clone)]
struct Shared {
    secret: SecretKey,
    bind: BindIp,
    /// The address the endpoint binds (`None`: all interfaces); a new one rebuilds it.
    address: std::sync::Arc<tokio::sync::watch::Sender<Option<std::net::Ipv4Addr>>>,
    /// Endpoints built so far, and the address the one listening now binds. A new one is a new
    /// start for `keep_on_ours`.
    built: std::sync::Arc<tokio::sync::watch::Sender<(u64, Option<std::net::Ipv4Addr>)>>,
    reg: std::sync::Arc<sessions::Registry>,
    push: std::sync::Arc<push::Push>,
    pairing: std::sync::Arc<pairing::Pairing>,
    config: PathBuf,
    relay: std::sync::Arc<tokio::sync::watch::Sender<Relay>>,
    /// Our relays: the host on ours listens on the next while the first is out of reach.
    ours: relay::Ours,
    kept: server::Kept,
}

impl Shared {
    /// Takes `ip` as the address to bind; says so when it is a new one. True if it is.
    fn set_address(&self, ip: Option<std::net::Ipv4Addr>) -> bool {
        let new = self.address.send_if_modified(|a| if *a != ip { *a = ip; true } else { false });
        if new {
            eprintln!("the network changed: UDP bound to {}", self.bind.describe(ip));
        }
        new
    }
}

/// The phone protocol on `relay`, its UDP bound to `ip` (`None`: all interfaces).
async fn listen(shared: &Shared, relay: Relay, ip: Option<std::net::Ipv4Addr>) -> Result<Router> {
    let alpns = vec![mau_core::proto::ALPN.to_vec()];
    let endpoint = mau_core::bind(Some(shared.secret.clone()), alpns, ip, &relay).await?;
    let server = server::Server::new(endpoint.clone(), shared.reg.clone(), shared.push.clone(), shared.pairing.clone(), relay, shared.relay.clone(), shared.ours.clone(), shared.config.clone(), shared.kept.clone());
    let handler = server::Handler(server);
    Ok(Router::builder(endpoint).accept(mau_core::proto::ALPN, handler).spawn())
}

/// How often the host looks at `relay.json` for a change made with `mau relay set`.
const RELAY_FILE_CHECK: Duration = Duration::from_secs(3);

/// How often the host looks at how its relay takes it (see `keep_on_ours`).
const FALLBACK_TICK: Duration = Duration::from_secs(2);

/// How often the host looks whether it still has the address it binds (see `watch_address`).
const ADDRESS_CHECK: Duration = Duration::from_secs(2);

/// How often it also looks at the default route while it does (a process or two each time).
const ROUTE_CHECK: Duration = Duration::from_secs(30);

/// How often it looks at the route while bound to all interfaces: that works meanwhile.
const ROUTE_CHECK_ANY: Duration = Duration::from_secs(10);

/// How long the host waits before it tries again to listen.
const LISTEN_RETRY: Duration = Duration::from_secs(5);

/// Starts serving: the phone protocol, the session registry and push notifications.
pub async fn start(secret: SecretKey, bind: BindIp, backends: sessions::Backends, config: PathBuf) -> Result<Host> {
    start_on(secret, bind, backends, config, relay::Ours::listed()).await
}

/// `start` with `ours` for our relays.
pub async fn start_on(secret: SecretKey, bind: BindIp, backends: sessions::Backends, config: PathBuf, ours: relay::Ours) -> Result<Host> {
    let push_file = config.join("devices.json");
    let pairing = std::sync::Arc::new(pairing::Pairing::new(config.clone()));
    // The host's key also signs what it asks of the push server.
    let push_key = secret.clone();
    let codex_app = backends.codex_app.clone();
    let reg = sessions::Registry::keeping_seen(backends, &config);
    let push = push::Push::load(push_file, pairing.clone(), reg.transcripts.clone(), Some(push_key));
    // On our relays, the server hears of its phones: a license of the host's reaches them. Not
    // from tests, whose hosts on "ours" are local relays.
    if !cfg!(test) {
        tokio::spawn(license::keep(secret.clone(), config.clone(), pairing.clone()));
    }
    let first = relay::load(&config).unwrap_or_else(|| ours.first());
    relay::warn_if_tokenless(&first);
    let ip = bind.now(None).await;
    eprintln!("UDP bound to {}", bind.describe(ip));
    let shared = Shared {
        secret,
        bind,
        address: std::sync::Arc::new(tokio::sync::watch::channel(ip).0),
        built: std::sync::Arc::new(tokio::sync::watch::channel((0, ip)).0),
        reg: reg.clone(),
        push: push.clone(),
        pairing,
        config: config.clone(),
        relay: std::sync::Arc::new(tokio::sync::watch::channel(first.clone()).0),
        ours,
        kept: Default::default(),
    };
    let router = std::sync::Arc::new(tokio::sync::Mutex::new(listen(&shared, first, ip).await?));
    let stopped = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    {
        let (push, reg) = (push.clone(), reg.clone());
        supervise("registry", move || {
            let push = push.clone();
            reg.clone().run(move |s, from| push.transition(s, from))
        });
    }
    {
        let (push, reg) = (push.clone(), reg.clone());
        supervise("push", move || {
            let (push, reg) = (push.clone(), reg.clone());
            async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    let list = reg.list.borrow().clone();
                    push.tick(&list);
                }
            }
        });
    }
    // Uploads are for the agent to read once: kept a month, looked over twice a day.
    supervise("uploads", || async {
        loop {
            let gone = tokio::task::spawn_blocking(|| paths::sweep_uploads(&paths::uploads_dir(), paths::UPLOADS_KEPT)).await.unwrap_or(0);
            if gone > 0 {
                eprintln!("uploads: removed {gone} older than {} days", paths::UPLOADS_KEPT.as_secs() / 86_400);
            }
            tokio::time::sleep(Duration::from_secs(12 * 3600)).await;
        }
    });
    // `mau relay set` changed the file: the same as a phone asking.
    {
        let (shared, stopped) = (shared.clone(), stopped.clone());
        tokio::spawn(async move {
            while !stopped.load(std::sync::atomic::Ordering::Relaxed) {
                tokio::time::sleep(RELAY_FILE_CHECK).await;
                let now = relay::load(&shared.config).unwrap_or_else(|| shared.ours.first());
                // On ours, the host stays on whichever of them it is on.
                shared.relay.send_if_modified(|r| if !shared.ours.same_place(r, &now) { *r = now; true } else { false });
            }
        });
    }
    {
        let (shared, router, stopped) = (shared.clone(), router.clone(), stopped.clone());
        tokio::spawn(keep_on_ours(shared, router, stopped));
    }
    if let BindIp::Lookup(_) = shared.bind {
        let (shared, stopped) = (shared.clone(), stopped.clone());
        tokio::spawn(watch_address(shared, stopped));
    }
    // Moved to another relay, or onto another network: hang up, and listen there.
    {
        let (router, stopped) = (router.clone(), stopped.clone());
        let mut moved = shared.relay.subscribe();
        let mut address = shared.address.subscribe();
        tokio::spawn(async move {
            loop {
                let moving = tokio::select! {
                    r = moved.changed() => r.map(|_| true),
                    r = address.changed() => r.map(|_| false),
                };
                let Ok(moving) = moving else { break };
                // Both at once: still a move.
                let moving = moving || moved.has_changed().unwrap_or(false);
                if moving {
                    // The phone that asked gets its answer first.
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
                let relay = moved.borrow_and_update().clone();
                let stop = || stopped.load(std::sync::atomic::Ordering::Relaxed);
                if stop() {
                    break;
                }
                if moving {
                    eprintln!("moving to the relay {}", relay::describe(&relay));
                    relay::warn_if_tokenless(&relay);
                }
                let _ = router.lock().await.shutdown().await;
                // Not holding the lock while it retries: shutting down must not wait for it.
                let new = loop {
                    if stop() {
                        break None;
                    }
                    // The address of the moment, not the last one seen: that may be gone (the Mac
                    // on another network), and binding it would fail for good.
                    let current = *shared.address.borrow();
                    shared.set_address(shared.bind.now(current).await);
                    let ip = *address.borrow_and_update();
                    match listen(&shared, relay.clone(), ip).await {
                        Ok(r) => break Some((r, ip)),
                        Err(e) => {
                            eprintln!("cannot listen on {}: {e:#}; trying again", relay.url);
                            tokio::time::sleep(LISTEN_RETRY).await;
                        }
                    }
                };
                let Some((new, ip)) = new else { break };
                let mut current = router.lock().await;
                if stop() {
                    let _ = new.shutdown().await;
                    break;
                }
                *current = new;
                shared.built.send_modify(|(n, bound)| (*n, *bound) = (*n + 1, ip));
            }
        });
    }
    Ok(Host { router, stopped, codex_app, reg })
}

/// Watches the address the host binds: on another network (the Mac moved from one Wi-Fi to
/// another, or lost it), the endpoint is rebuilt on the same relay, bound to the new one. A
/// socket bound to an address the Mac no longer has is dead. While the Mac has it, the route is
/// looked at only every `ROUTE_CHECK` (bound to all interfaces, `ROUTE_CHECK_ANY`), not to start
/// processes every two seconds.
async fn watch_address(shared: Shared, stopped: std::sync::Arc<std::sync::atomic::AtomicBool>) {
    let mut watch = AddressWatch::default();
    let mut route_checked = tokio::time::Instant::now();
    while !stopped.load(std::sync::atomic::Ordering::Relaxed) {
        tokio::time::sleep(ADDRESS_CHECK).await;
        let bound = *shared.address.borrow();
        // A new address seen once is looked at again at the next tick.
        let every = match bound {
            None => ROUTE_CHECK_ANY,
            Some(ip) if is_ours(ip) => ROUTE_CHECK,
            Some(_) => Duration::ZERO,
        };
        if !watch.pending() && route_checked.elapsed() < every {
            continue;
        }
        route_checked = tokio::time::Instant::now();
        let now = shared.bind.now(bound).await;
        if let Some(ip) = watch.look(bound, now) {
            shared.set_address(ip);
        }
    }
}

/// While the host is on ours: off to the next of ours that lets it in when its relay has kept
/// it out for a while, and back to the first once that lets it in again (`relay::Fallback`); off
/// a relay that left our list to the first of the list that lets it in. It looks with its own
/// identity, from an endpoint of its own. A relay of the person's own is left alone. A new
/// endpoint (a move, or another network) gets its full time.
async fn keep_on_ours(shared: Shared, router: std::sync::Arc<tokio::sync::Mutex<Router>>, stopped: std::sync::Arc<std::sync::atomic::AtomicBool>) {
    let mut fallback = relay::Fallback::new(shared.ours.timing);
    let mut builds = 0;
    let mut was: Option<Relay> = None;
    // On a relay that left our list, none of the list let it in: when it looks again.
    let mut leave_again: Option<std::time::Instant> = None;
    let go = |from: &Relay, to: &Relay| shared.relay.send_if_modified(|r| if r == from { *r = to.clone(); true } else { false });
    while !stopped.load(std::sync::atomic::Ordering::Relaxed) {
        tokio::time::sleep(FALLBACK_TICK).await;
        let (n, bound) = *shared.built.borrow();
        if n != builds {
            builds = n;
            fallback.new_endpoint();
        }
        // On another network, until the endpoint is rebuilt there: the old one says nothing
        // of the relay, and its silence is no reason to leave it.
        if bound != *shared.address.borrow() {
            continue;
        }
        let current = shared.relay.borrow().clone();
        if was.as_ref() != Some(&current) {
            fallback.moved();
            leave_again = None;
            was = Some(current.clone());
        }
        if !shared.ours.contains(&current) {
            fallback.reset();
            continue;
        }
        let list = shared.ours.list();
        let secret = &shared.secret;
        if !shared.ours.is_listed(&current) {
            // No longer ours to use: the first of the list that lets the host in; if none does,
            // it stays where it is and looks again after `check_back`.
            if leave_again.is_some_and(|t| std::time::Instant::now() < t) {
                continue;
            }
            match relay::first_letting_in(&list, secret).await {
                Some(to) if go(&current, &to) => eprintln!("{} left our relays: listening on {}", current.url, to.url),
                Some(_) => {}
                None => leave_again = Some(std::time::Instant::now() + shared.ours.timing.check_back),
            }
            continue;
        }
        let first = list[0].clone();
        let others: Vec<Relay> = list.iter().filter(|r| !relay::same_relay(r, &current)).cloned().collect();
        if relay::same_relay(&current, &first) {
            if others.is_empty() {
                continue;
            }
            let state = mau_core::relay_state(router.lock().await.endpoint());
            // The endpoint may only be waiting out its reconnect backoff (the Mac was offline
            // a moment): a fresh look at the first, as a stranger (the host's own identity is the
            // endpoint's there), must find no answer too.
            if fallback.out_of_reach(std::time::Instant::now(), state)
                && mau_core::reach_relay(&first, None, mau_core::RELAY_CHECK).await == mau_core::Reach::NoAnswer
                && let Some(to) = relay::first_letting_in(&others, secret).await
                && go(&current, &to)
            {
                eprintln!("{} is out of reach: listening on {} until it is back", first.url, to.url);
            }
            continue;
        }
        if fallback.check_due(std::time::Instant::now())
            && fallback.checked(mau_core::reach_relay(&first, Some(secret.clone()), mau_core::RELAY_CHECK).await)
            && go(&current, &first)
        {
            eprintln!("{} is back: listening there again", first.url);
            continue;
        }
        // Away from the first, its relay out of reach too: the next of ours that lets it in.
        let state = mau_core::relay_state(router.lock().await.endpoint());
        if fallback.out_of_reach(std::time::Instant::now(), state)
            && mau_core::reach_relay(&current, None, mau_core::RELAY_CHECK).await == mau_core::Reach::NoAnswer
            && let Some(to) = relay::first_letting_in(&others, secret).await
            && go(&current, &to)
        {
            eprintln!("{} is out of reach too: listening on {}", current.url, to.url);
        }
    }
}

async fn serve() -> Result<()> {
    paths::tighten_existing();
    if !files::full_disk_access() {
        eprintln!("no Full Disk Access: files in Documents, Desktop and Downloads won't open on the phone ({FULL_DISK_ACCESS}, add {})", files::exe());
    }
    // MAU_TMUX_SOCKET / MAU_NO_HERDR: a host that sees only a private tmux server (tests);
    // MAU_NO_HERDR leaves out Herdr TUI and Herdr GUI, MAU_NO_HERDR_GUI only the app.
    let mut backends = local_backends();
    backends.codex_app = match codex_app::CodexApp::start() {
        Ok(app) => app,
        Err(e) => {
            eprintln!("codex-app: unavailable: {e:#}");
            None
        }
    };
    let dir = paths::config_dir();
    // Our relays' list, fetched now and every few hours (kept in the config folder).
    supervise("relay list", {
        let dir = dir.clone();
        move || mau_core::relays::keep(dir.clone())
    });
    let host = start(load_or_create_key()?, BindIp::physical(), backends, dir.clone()).await?;
    eprintln!("waiting for the relay {}…", relay::describe(&relay::current(&dir)));
    // On ours, the host may go to the next relay first (`keep_on_ours`): that takes longer.
    let wait = if relay::load(&dir).is_none() && mau_core::our_relays().len() > 1 { Duration::from_secs(90) } else { Duration::from_secs(20) };
    let endpoint = tokio::time::timeout(wait, async {
        loop {
            let endpoint = host.endpoint().await;
            if tokio::time::timeout(Duration::from_secs(1), endpoint.online()).await.is_ok() {
                break endpoint;
            }
        }
    })
    .await
    .with_context(|| format!("relay not reachable within {} s (`mau relay reset` goes back to ours)", wait.as_secs()))?;
    // The QR is a key to this host: only on a screen, never into the launchd log.
    if std::io::IsTerminal::is_terminal(&std::io::stdout()) {
        show_qr(&mau_core::ticket(endpoint.id(), &pairing::Pairing::new(dir.clone()).renew()?, relay::load(&dir).as_ref()))?;
    }
    eprintln!("serving; Ctrl-C to stop");
    // launchd and systemd stop it with SIGTERM.
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::select! {
        r = tokio::signal::ctrl_c() => r?,
        _ = term.recv() => {}
    }
    host.shutdown().await?;
    Ok(())
}

fn local_backends() -> sessions::Backends {
    sessions::Backends {
        tmux: tmux::Tmux { socket: std::env::var("MAU_TMUX_SOCKET").ok() },
        herdr: std::env::var("MAU_NO_HERDR").is_err().then(herdr::Herdr::default),
        herdr_gui: (std::env::var("MAU_NO_HERDR").is_err() && std::env::var("MAU_NO_HERDR_GUI").is_err()).then(herdr_core::HerdrCore::default),
        codex_app: None,
        external: Some(std::sync::Arc::new(external::External::new(paths::config_dir().join("external")))),
    }
}

/// Sends a sealed test notification to the registered phones.
async fn test_push() -> Result<()> {
    let dir = paths::config_dir();
    let push = push::Push::load(dir.join("devices.json"), std::sync::Arc::new(pairing::Pairing::new(dir)), Default::default(), Some(load_or_create_key()?));
    push.send_all("Mau · test", "Sealed on the host, opened on the iPhone", "Done", "test", "", serde_json::json!({})).await;
    Ok(())
}

/// Prints the sessions the phone would see.
async fn list() -> Result<()> {
    let reg = sessions::Registry::new(local_backends());
    let list = reg.scan(&mut Default::default()).await;
    for s in list {
        let i = &s.info;
        let ago = |ms: i64| if ms > 0 { format!("{}m", (sessions::now_ms() - ms) / 60_000) } else { "-".into() };
        println!(
            "{:<16} {:<7} {:<8} {:?} msg={} reply={} seen={} chat={} {}  [{}]",
            i.id,
            i.backend,
            i.agent,
            i.status,
            ago(i.last_message_ms),
            ago(i.last_reply_ms),
            ago(i.seen_ms),
            // The end of the name: Codex's rollouts all begin alike, then come the time and the thread.
            s.transcript.as_ref().map_or("-".into(), |(p, _)| {
                let stem: Vec<char> = sessions::transcript_stem(p).chars().collect();
                stem[stem.len().saturating_sub(12)..].iter().collect::<String>()
            }),
            i.title,
            sessions::folder(&i.cwd)
        );
    }
    Ok(())
}

/// Prints the last chat items of a session.
async fn chat(id: &str) -> Result<()> {
    let reg = sessions::Registry::new(local_backends());
    let list = reg.scan(&mut Default::default()).await;
    let s = list.iter().find(|s| s.info.id == id).context("no such session")?;
    let (path, kind) = s.transcript.clone().context("no transcript")?;
    let mut tail = transcript::Tail::new(path, kind, false);
    tail.advance();
    let items = tail.since(0, 0);
    for i in items.iter().rev().take(12).rev() {
        let t: String = i.text.chars().take(150).collect();
        println!("#{} {:?}: {}", i.idx, i.role, t.replace('\n', " / "));
    }
    let mut states = std::collections::BTreeMap::new();
    for t in items.iter().filter_map(|i| i.tool.as_ref()) {
        *states.entry(format!("{:?}", t.state)).or_insert(0) += 1;
    }
    println!("({} items, tools {states:?})", items.len());
    Ok(())
}

/// Where macOS lets the host into Documents, Desktop and Downloads (see `files::open_error`).
const FULL_DISK_ACCESS: &str = "System Settings → Privacy & Security → Full Disk Access";

/// Runs the host now and at login (launchd on the Mac, systemd on Linux), adds the agents'
/// hooks and the `mau` command, then shows the pairing code.
fn install() -> Result<()> {
    let exe = std::env::current_exe()?.canonicalize()?;
    let home = std::env::var("HOME")?;
    let log = service::install(&exe)?;
    eprintln!("Mau runs at login now (log: {log}).");
    // Without them the status comes off the screen, as before: not worth failing over.
    match hooks::install(&exe, hooks::Agent::Claude) {
        Ok(_) => eprintln!("Claude Code tells Mau what it is doing (hooks in ~/.claude/settings.json)."),
        Err(e) => eprintln!("Claude Code hooks not added: {e:#}"),
    }
    match hooks::install(&exe, hooks::Agent::Codex) {
        Ok(true) => eprintln!("So does Codex once you trust Mau's hooks: in Codex, open /hooks (hooks in ~/.codex/hooks.json)."),
        Ok(false) => {}
        Err(e) => eprintln!("Codex hooks not added: {e:#}"),
    }
    link_mau(&exe, &home);
    // From a terminal this process can't tell whether launchd's host has it: always said.
    if cfg!(target_os = "macos") {
        eprintln!("For the phone to open files in Documents, Desktop and Downloads: {FULL_DISK_ACCESS}, add {}.", exe.display());
    }
    if launch::find("tmux").is_none() && launch::find("herdr").is_none() {
        let how = if cfg!(target_os = "macos") { "brew install tmux" } else { "install tmux or Herdr" };
        eprintln!("Mau sees agents in tmux and Herdr: {how}");
    }
    pair()
}

/// `mau` next to the binary's usual home, so `mau claude` works from any terminal.
fn link_mau(exe: &std::path::Path, home: &str) {
    let bin = PathBuf::from(home).join(".local/bin");
    let link = bin.join("mau");
    let _ = std::fs::create_dir_all(&bin);
    if std::fs::read_link(&link).ok().as_deref() != Some(exe) {
        let _ = std::fs::remove_file(&link);
        if let Err(e) = std::os::unix::fs::symlink(exe, &link) {
            eprintln!("{}: {e}", link.display());
            return;
        }
    }
    let on_path = std::env::var("PATH").unwrap_or_default().split(':').any(|d| std::path::Path::new(d) == bin);
    if !on_path {
        let rc = if cfg!(target_os = "macos") { "~/.zshrc" } else { "~/.profile" };
        eprintln!("Add ~/.local/bin to PATH to type `mau`: echo 'export PATH=\"$HOME/.local/bin:$PATH\"' >> {rc}");
    }
}

async fn uninstall() -> Result<()> {
    service::uninstall()?;
    codex_app::uninstall().await;
    eprintln!("Mau no longer runs at login.");
    for (agent, name) in [(hooks::Agent::Claude, "Claude Code"), (hooks::Agent::Codex, "Codex")] {
        if let Err(e) = hooks::uninstall(agent) {
            eprintln!("{name} hooks not removed: {e:#}");
        }
    }
    Ok(())
}

/// IPv4 of the interface that carries the default route, skipping VPN tunnels (utun*).
/// `MAU_BIND_IP` overrides; `MAU_BIND_IP=any` keeps the old 0.0.0.0 behaviour.
fn physical_ipv4() -> Option<std::net::Ipv4Addr> {
    match std::env::var("MAU_BIND_IP").ok().as_deref() {
        Some("any") => return None,
        Some(ip) => return ip.parse().ok(),
        None => {}
    }
    // A Linux server has no Wi-Fi to tell from a VPN: all its interfaces will do.
    if !cfg!(target_os = "macos") {
        return None;
    }
    let out = std::process::Command::new("/sbin/route").args(["-n", "get", "default"]).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let iface = text.lines().find_map(|l| l.trim().strip_prefix("interface: "))?.trim().to_string();
    if iface.starts_with("utun") {
        return None;
    }
    let out = std::process::Command::new("/usr/sbin/ipconfig").args(["getifaddr", &iface]).output().ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}


#[cfg(test)]
mod e2e;

#[cfg(test)]
mod tests {
    #[test]
    fn last_seen_reads_as_a_rough_time() {
        use super::{seen_ago, sessions};
        let ago = |h: i64| seen_ago(sessions::now_ms() - h * 3_600_000 - 60_000);
        assert_eq!(ago(0), "within 2 h");
        assert_eq!(ago(1), "within 2 h", "a phone connected now may be kept as an hour ago");
        assert_eq!(ago(2), "2 h ago");
        assert_eq!(ago(47), "47 h ago");
        assert_eq!(ago(48), "2 d ago");
        assert_eq!(seen_ago(sessions::now_ms() + 3_600_000), "within 2 h", "a clock set back");
    }

    #[test]
    fn the_terminal_code_has_its_own_colors() {
        let code = qrcode::QrCode::new(b"mau1:ab-cd#x").unwrap();
        let out = super::qr_ansi(&code);
        let lines: Vec<&str> = out.lines().collect();
        // Two module rows a line, with a margin of four modules all around.
        assert_eq!(lines.len(), (code.width() + 8).div_ceil(2));
        // The margin is white on white; every line ends by resetting the colors.
        assert!(lines[0].starts_with("\x1b[97;107m▀"));
        assert!(lines.iter().all(|l| l.ends_with("\x1b[0m")));
        // Dark modules are there, drawn black.
        assert!(out.contains("\x1b[30;"));
    }

    #[test]
    fn the_relay_token_need_not_be_on_the_command_line() {
        use super::relay_target;
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let asked = || Ok("asked".to_string());
        let never = || -> anyhow::Result<String> { panic!("not asked for") };
        let token = |r: anyhow::Result<Option<mau_core::Relay>>| r.unwrap().unwrap().token;
        assert_eq!(token(relay_target(&args(&["set", "r.example", "--token", "T"]), None, never)).as_deref(), Some("T"), "as before");
        assert_eq!(token(relay_target(&args(&["set", "r.example", "--token", "-"]), None, asked)).as_deref(), Some("asked"));
        assert_eq!(token(relay_target(&args(&["set", "r.example", "--token"]), None, asked)).as_deref(), Some("asked"));
        assert_eq!(token(relay_target(&args(&["set", "r.example"]), Some(" E\n".into()), never)).as_deref(), Some("E"));
        assert_eq!(token(relay_target(&args(&["set", "r.example"]), Some("".into()), never)), None);
        assert_eq!(token(relay_target(&args(&["set", "r.example"]), None, never)), None, "a relay without a token");
        assert!(relay_target(&args(&["reset"]), Some("E".into()), never).unwrap().is_none());
        assert!(relay_target(&args(&["set"]), None, never).is_err());
        assert!(relay_target(&args(&["set", "r", "--tok", "T"]), None, never).is_err());
    }

    #[test]
    fn a_new_address_counts_once_two_looks_find_it() {
        let ip = |s: &str| Some(s.parse::<std::net::Ipv4Addr>().unwrap());
        let (old, new) = (ip("192.168.31.211"), ip("192.168.88.20"));
        let mut w = super::AddressWatch::default();
        assert_eq!(w.look(old, old), None, "nothing changed");
        assert_eq!(w.look(old, new), None, "one look is not enough");
        assert!(w.pending());
        assert_eq!(w.look(old, new), Some(new), "the Mac on another network");
        assert!(!w.pending());
        // A few seconds without the network, Wi-Fi joining again: no rebuild for that.
        for _ in 1..super::LOOKS_GONE {
            assert_eq!(w.look(new, None), None);
        }
        assert_eq!(w.look(new, new), None);
        for _ in 1..super::LOOKS_GONE {
            assert_eq!(w.look(new, None), None, "the moments before do not count");
        }
        // Gone for good: all interfaces, and back once a network is there again.
        assert_eq!(w.look(new, None), Some(None));
        assert_eq!(w.look(None, old), None);
        assert_eq!(w.look(None, old), Some(old));
        // Looks that disagree are no address yet.
        assert_eq!(w.look(old, new), None);
        assert_eq!(w.look(old, ip("10.0.0.2")), None);
        assert_eq!(w.look(old, new), None);
        assert_eq!(w.look(old, new), Some(new));
    }

    #[test]
    fn without_a_physical_default_route_the_host_keeps_its_address_while_it_has_it() {
        let ip = |s: &str| Some(s.parse::<std::net::Ipv4Addr>().unwrap());
        let (old, new) = (ip("192.168.31.211"), ip("192.168.88.20"));
        let (has, lost) = (|_| true, |_| false);
        assert_eq!(super::to_bind(old, new, has), new, "another network");
        assert_eq!(super::to_bind(None, new, has), new);
        // A VPN's tunnel carries the default route, or none does: the tunnel is no place to bind.
        assert_eq!(super::to_bind(old, None, has), old);
        assert_eq!(super::to_bind(old, None, lost), None, "an address the Mac no longer has");
        assert_eq!(super::to_bind(None, None, has), None);
        assert!(super::is_ours(std::net::Ipv4Addr::LOCALHOST));
        assert!(!super::is_ours("192.0.2.1".parse().unwrap()), "kept for docs, no one's");
    }

    #[test]
    fn the_code_names_the_computer() {
        assert_eq!(super::qr_text("mau1:ab-cd", "my-server"), "mau1:ab-cd#my-server");
        assert_eq!(super::qr_text("mau1:ab-cd", "My-MacBook-Pro.local"), "mau1:ab-cd#My-MacBook-Pro");
        assert_eq!(super::qr_text("mau1:ab-cd", ""), "mau1:ab-cd");
        assert_eq!(super::qr_text("mau1:ab-cd", "a b#c"), "mau1:ab-cd#abc");
    }
}
