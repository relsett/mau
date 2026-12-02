//! Mau core: the connection between the phone and the Mac, shared by both sides.
//! `proto` is the wire protocol, `client` the phone side (exported to Swift via UniFFI).

use std::time::{Duration, Instant};

use iroh::{
    Endpoint, EndpointId, RelayMap, RelayMode, RelayUrl, SecretKey,
    endpoint::{Connection, presets},
};

uniffi::setup_scaffolding!();

pub mod license;
pub mod proto;
pub mod relays;
mod client;
#[cfg(target_os = "android")]
mod android;
pub use client::{Attachment, CancelToken, ChatCache, ConnState, Listener, Progress, Mau, SessionListener, TranscribeListener, Watcher};
pub use proto::{Heard, Relay};

/// In-app debug log: iroh's own tracing kept in a ring buffer so the phone can attach it to a
/// report. Quiet (warnings) by default; `set_debug_logging(true)` adds hole punching, paths and
/// net reports while someone is chasing a connection problem.
mod applog {
    use std::{
        collections::VecDeque,
        io::Write,
        sync::{Mutex, Once, OnceLock},
    };

    use tracing_subscriber::EnvFilter;

    static LINES: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
    const MAX: usize = 5_000;
    const QUIET: &str = "warn,iroh::socket=info";
    const VERBOSE: &str = "warn,iroh::socket=debug,iroh::_events=debug,iroh::net_report=debug,noq_proto::n0_nat_traversal=trace,noq_proto::connection=debug";

    struct Sink;
    impl Write for Sink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            let text = String::from_utf8_lossy(buf);
            let mut lines = LINES.lock().unwrap();
            for line in text.lines().filter(|l| !l.is_empty()) {
                if lines.len() >= MAX {
                    lines.pop_front();
                }
                lines.push_back(line.to_string());
            }
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    type Reload = Box<dyn Fn(EnvFilter) + Send + Sync>;
    static RELOAD: OnceLock<Reload> = OnceLock::new();

    pub fn init() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            let builder = tracing_subscriber::fmt()
                .with_env_filter(EnvFilter::new(QUIET))
                .with_ansi(false)
                .with_target(false)
                .with_writer(|| Sink)
                .with_filter_reloading();
            let handle = builder.reload_handle();
            if builder.try_init().is_ok() {
                let _ = RELOAD.set(Box::new(move |f| {
                    let _ = handle.reload(f);
                }));
            }
        });
    }

    pub fn set_verbose(on: bool) {
        init();
        if let Some(reload) = RELOAD.get() {
            reload(EnvFilter::new(if on { VERBOSE } else { QUIET }));
        }
    }

    pub fn dump() -> String {
        let lines = LINES.lock().unwrap().clone();
        lines.into_iter().collect::<Vec<_>>().join("\n")
    }
}

/// The iroh debug log collected on this device (phone side), newest last.
#[uniffi::export]
pub fn debug_log() -> String {
    applog::dump()
}

/// Verbose connection logging (hole punching, paths) into `debug_log`; off by default.
#[uniffi::export]
pub fn set_debug_logging(on: bool) {
    applog::set_verbose(on);
}

/// Our relay: where phones and hosts meet unless the person picks their own (`Relay`). Ours are
/// a list our servers hand out (`relays`); this one is first in the list built in, and is how
/// the apps name ours, whatever the list says.
pub const RELAY_URL: &str = "https://relay.driftstatic.com";
/// Our second relay in the list built in, in another datacenter: a host on ours moves down the
/// list while it cannot reach the first, and back once it can (`mau-host`), and phones look for
/// it on all of ours. To the person they are one relay ("Mau relay"): a ticket never names one,
/// and `is_default_relay` takes each. Apps from before look only on the first.
pub const RELAY_FALLBACK_URL: &str = "https://relay-ru.driftstatic.com";
/// Its access token, baked in by `build.rs`; empty in a build made without one, which cannot
/// use our relay (see `our_token`).
pub const RELAY_TOKEN: &str = env!("MAU_RELAY_TOKEN");
/// Our push server, on the relay's host. Pushes go through it whichever relay is in use: it
/// holds the APNs key, and sees only sealed alerts.
pub const PUSH_URL: &str = "https://relay.driftstatic.com/mau-push";
const TICKET_PREFIX: &str = "mau1:";

/// What can go wrong talking to the host. Small on purpose: the app words each case itself.
#[derive(Debug, uniffi::Error)]
pub enum MauError {
    /// No connection to the host (offline, the host asleep or out of reach).
    Unreachable,
    /// The host does not know this phone any more.
    Unpaired,
    /// Connected, but the host did not answer in time.
    TimedOut,
    /// The host answered with an error (the session is gone, the message is too old…).
    Rejected { message: String },
    /// Something on the phone: a bad ticket, a file that cannot be read.
    Failed { message: String },
    /// The host is too old for what was asked: update `mau-host` on it.
    Outdated,
}

impl std::fmt::Display for MauError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MauError::Unreachable => f.write_str("Host not reachable"),
            MauError::Unpaired => f.write_str("not paired"),
            MauError::TimedOut => f.write_str("Host did not answer"),
            MauError::Outdated => f.write_str("the host needs an update"),
            MauError::Rejected { message } | MauError::Failed { message } => f.write_str(message),
        }
    }
}

impl std::error::Error for MauError {}

impl From<anyhow::Error> for MauError {
    fn from(e: anyhow::Error) -> Self {
        MauError::Failed { message: format!("{e:#}") }
    }
}

pub(crate) type Result<T, E = MauError> = std::result::Result<T, E>;

/// Our relay's address as the apps name ours. `MAU_RELAY_URL` overrides it for local testing
/// (`iroh-relay --dev`), and then ours are it and `MAU_RELAY_FALLBACK_URL` (`relays::current`).
fn relay_url() -> RelayUrl {
    std::env::var("MAU_RELAY_URL").ok().as_deref().unwrap_or(RELAY_URL).parse().expect("valid relay url")
}

/// Our relay's token, if this build has one.
pub fn our_token() -> Option<String> {
    token_of(RELAY_TOKEN)
}

fn token_of(baked: &str) -> Option<String> {
    Some(baked.trim().to_string()).filter(|t| !t.is_empty())
}

/// Whether `url` is one of ours: in our list, the name the apps give ours, or one that was in
/// the list earlier in this run.
fn is_ours(url: &RelayUrl) -> bool {
    *url == relay_url() || relays::is_ours(url)
}

/// One of ours as iroh takes it: with the list's token for it, else the one built in.
fn our_relay(r: &relays::OurRelay) -> Relay {
    Relay { url: r.url.to_string(), token: r.token.clone().or_else(our_token) }
}

/// Our first relay, with its token: where a host on ours listens.
pub fn default_relay() -> Relay {
    our_relay(&relays::current().relays[0])
}

/// Our relays, the first first (`relays::current`).
pub fn our_relays() -> Vec<Relay> {
    relays::current().relays.iter().map(our_relay).collect()
}

/// Our relay's address, as the app lists it: the same whatever our list says.
#[uniffi::export]
pub fn default_relay_url() -> String {
    relay_url().to_string()
}

/// A relay address someone typed: `https://host[:port]` (a path is allowed; `http://` only
/// for a relay on the local network, as its token would travel in the clear). Written the one
/// way iroh writes it.
pub fn relay_address(url: &str) -> anyhow::Result<RelayUrl> {
    let url = url.trim();
    let with_scheme = if url.contains("://") { url.to_string() } else { format!("https://{url}") };
    let parsed: RelayUrl = with_scheme.parse().map_err(|_| anyhow::anyhow!("not a relay address: {url}"))?;
    anyhow::ensure!(matches!(parsed.scheme(), "https" | "http"), "a relay address starts with https://");
    anyhow::ensure!(parsed.host_str().is_some_and(|h| !h.is_empty()), "a relay address needs a host");
    anyhow::ensure!(parsed.query().is_none() && parsed.fragment().is_none(), "not a relay address: {url}");
    anyhow::ensure!(parsed.scheme() == "https" || on_local_network(&parsed), "http:// is only for a relay on the local network: use https://");
    Ok(parsed)
}

/// Whether `url`'s host is on this computer or its local network: a private, loopback or
/// link-local address, `localhost`, or a `.local` name.
fn on_local_network(url: &RelayUrl) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        Some(url::Host::Ipv6(ip)) => {
            let first = ip.segments()[0];
            ip.is_loopback() || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        }
        Some(url::Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            name == "localhost" || name.ends_with(".local")
        }
        None => false,
    }
}

/// Whether `relay` is ours: its address is one of our relays' (`our_relays`).
pub fn is_default_relay(relay: &Relay) -> bool {
    relay_address(&relay.url).is_ok_and(|u| is_ours(&u))
}

/// `relay` as iroh takes it: its address, and its token (ours have their own when none is given).
fn relay_parts(relay: &Relay) -> anyhow::Result<(RelayUrl, Option<String>)> {
    let url = relay_address(&relay.url)?;
    let token = relay.token.clone().filter(|t| !t.trim().is_empty()).map(|t| t.trim().to_string());
    let token = token.or_else(|| is_ours(&url).then(|| relays::token_of(&url).or_else(our_token)).flatten());
    Ok((url, token))
}

/// Our relays' last known addresses in the list built in (the list in use may give others,
/// `relays::pin`), used when DNS does not give a usable one. VPN apps in
/// "fake-IP" mode (Clash and friends) answer DNS with addresses inside the tunnel (seen:
/// 172.19.0.5); after the VPN reconnects those stop working, and address discovery against
/// the relay fails until a DNS reset (2+ min stuck on the relay in the 14:29 UTC run).
const RELAY_PINS: &[(&str, std::net::Ipv4Addr)] = &[
    ("relay.driftstatic.com", std::net::Ipv4Addr::new(94, 131, 87, 187)),
    ("relay-ru.driftstatic.com", std::net::Ipv4Addr::new(81, 26, 186, 96)),
];

mod relay_dns {
    use std::net::{Ipv4Addr, Ipv6Addr};

    use iroh::dns::{BoxIter, DnsError, DnsResolver, Resolver, TxtRecordData};
    use n0_future::boxed::BoxFuture;

    const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
    /// The relay host gets less: the pinned address is there if DNS is slow.
    const RELAY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

    /// The system resolver, except that our relay hosts always have an answer: DNS's public
    /// addresses first, then the pinned one (`relays::pin`). Addresses a public host cannot have
    /// (private, CGNAT, the 198.18/15 range VPNs use for fake IPs) are dropped. The TCP relay
    /// dial tries every address in turn; address discovery takes the first, so it is a real one
    /// if DNS gave one, else the pinned one.
    #[derive(Debug)]
    pub struct RelayFirst {
        pub system: DnsResolver,
    }

    impl RelayFirst {
        fn pinned(&self, host: &str) -> Option<Ipv4Addr> {
            crate::relays::pin(host)
        }

        fn is_relay(&self, host: &str) -> bool {
            self.pinned(host).is_some()
        }
    }

    /// Whether a public host may resolve to `ip`.
    pub fn plausible_v4(ip: Ipv4Addr) -> bool {
        let o = ip.octets();
        !(ip.is_private()
            || ip.is_loopback()
            || ip.is_link_local()
            || ip.is_unspecified()
            || o[0] == 100 && (o[1] & 0xc0) == 64
            || o[0] == 198 && (o[1] & 0xfe) == 18)
    }

    fn plausible_v6(ip: Ipv6Addr) -> bool {
        let first = ip.segments()[0];
        !(ip.is_loopback() || ip.is_unspecified() || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80)
    }

    impl Resolver for RelayFirst {
        fn lookup_ipv4(&self, host: String) -> BoxFuture<Result<BoxIter<Ipv4Addr>, DnsError>> {
            let system = self.system.clone();
            if let Some(pinned) = self.pinned(&host) {
                return Box::pin(async move {
                    let mut out: Vec<Ipv4Addr> = match system.lookup_ipv4(host, RELAY_TIMEOUT).await {
                        Ok(addrs) => addrs
                            .filter_map(|a| match a {
                                std::net::IpAddr::V4(v4) if plausible_v4(v4) => Some(v4),
                                _ => None,
                            })
                            .collect(),
                        Err(_) => Vec::new(),
                    };
                    if !out.contains(&pinned) {
                        out.push(pinned);
                    }
                    Ok(Box::new(out.into_iter()) as BoxIter<Ipv4Addr>)
                });
            }
            Box::pin(async move {
                let v4: Vec<Ipv4Addr> = system
                    .lookup_ipv4(host, TIMEOUT)
                    .await?
                    .filter_map(|a| match a {
                        std::net::IpAddr::V4(v4) => Some(v4),
                        _ => None,
                    })
                    .collect();
                Ok(Box::new(v4.into_iter()) as BoxIter<Ipv4Addr>)
            })
        }

        fn lookup_ipv6(&self, host: String) -> BoxFuture<Result<BoxIter<Ipv6Addr>, DnsError>> {
            let system = self.system.clone();
            let relay = self.is_relay(&host);
            let timeout = if relay { RELAY_TIMEOUT } else { TIMEOUT };
            Box::pin(async move {
                let found = system.lookup_ipv6(host, timeout).await;
                let addrs = match found {
                    Ok(addrs) => addrs,
                    // The relay has its pinned IPv4: no answer here is not an error.
                    Err(_) if relay => return Ok(Box::new(std::iter::empty()) as BoxIter<Ipv6Addr>),
                    Err(e) => return Err(e),
                };
                let v6: Vec<Ipv6Addr> = addrs
                    .filter_map(|a| match a {
                        std::net::IpAddr::V6(v6) if !relay || plausible_v6(v6) => Some(v6),
                        _ => None,
                    })
                    .collect();
                Ok(Box::new(v6.into_iter()) as BoxIter<Ipv6Addr>)
            })
        }

        fn lookup_txt(&self, host: String) -> BoxFuture<Result<BoxIter<TxtRecordData>, DnsError>> {
            let system = self.system.clone();
            Box::pin(async move {
                let records: Vec<TxtRecordData> = system.lookup_txt(host, TIMEOUT).await?.collect();
                Ok(Box::new(records.into_iter()) as BoxIter<TxtRecordData>)
            })
        }

        fn clear_cache(&self) {
            self.system.clear_cache();
        }

        fn reset(&self) -> Box<dyn Resolver> {
            Box::new(RelayFirst { system: DnsResolver::new() })
        }
    }
}

/// Binds an endpoint that uses only `relay` (no n0 relays, no DNS publishing).
///
/// `bind_ip`: bind UDP to this address instead of all interfaces (IPv4 and IPv6). On a device
/// with a VPN in TUN mode (Clash and the like) a socket bound to the physical interface's
/// address bypasses the tunnel: the OS routes by the bound source address. Through the tunnel
/// every peer sees a new port, which defeats hole punching. It also loses IPv6 and any route
/// that is not via that interface, so the phone uses it only as a fallback (see `client`).
pub async fn bind(
    secret: Option<SecretKey>,
    alpns: Vec<Vec<u8>>,
    bind_ip: Option<std::net::Ipv4Addr>,
    relay: &Relay,
) -> anyhow::Result<Endpoint> {
    let (url, token) = relay_parts(relay)?;
    let relays = match token {
        Some(token) => RelayMap::from(url).with_auth_token(token),
        None => RelayMap::from(url),
    };
    let dns = iroh::dns::DnsResolver::custom(relay_dns::RelayFirst { system: iroh::dns::DnsResolver::new() });
    let mut builder = Endpoint::builder(presets::Minimal)
        .dns_resolver(dns)
        .relay_mode(RelayMode::Custom(relays))
        .alpns(alpns);
    if let Some(ip) = bind_ip {
        builder = builder.clear_ip_transports().bind_addr(std::net::SocketAddrV4::new(ip, 0))?;
    }
    if let Some(secret) = secret {
        builder = builder.secret_key(secret);
    }
    Ok(builder.bind().await?)
}

/// How long a relay may take to let us in before we call it unreachable.
pub const RELAY_CHECK: Duration = Duration::from_secs(10);

/// Whether `relay` lets us in within `wait`: an endpoint of its own, gone again after.
pub async fn check_relay(relay: &Relay, wait: Duration) -> anyhow::Result<()> {
    let endpoint = bind(None, vec![], None, relay).await?;
    let online = tokio::time::timeout(wait, endpoint.online()).await;
    endpoint.close().await;
    online.map_err(|_| anyhow::anyhow!("the relay did not let us in within {} s: check its address and token", wait.as_secs()))
}

/// What a relay made of an endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// Let in.
    In,
    /// Reached, and turned away (the token, or the relay license).
    Denied,
    /// Not reached (yet).
    NoAnswer,
}

/// What `endpoint`'s relay makes of it now.
pub fn relay_state(endpoint: &Endpoint) -> Reach {
    use iroh::Watcher;
    let status = endpoint.home_relay_status().get();
    if status.iter().any(|s| s.is_connected()) {
        Reach::In
    } else if status.iter().any(|s| s.auth_denied_reason().is_some()) {
        Reach::Denied
    } else {
        Reach::NoAnswer
    }
}

/// What `relay` makes of an endpoint with `secret` (a new identity if none) within `wait`:
/// one of its own, gone again after. A host checks with its own identity a relay it is not
/// listening on, so the relay meets no stranger (it may note each one for the relay license);
/// a phone that dials the host there meanwhile reaches this endpoint, which takes no call, and
/// tries again (it would not have found the host there anyway).
pub async fn reach_relay(relay: &Relay, secret: Option<SecretKey>, wait: Duration) -> Reach {
    use iroh::Watcher;
    let Ok(endpoint) = bind(secret, vec![], None, relay).await else { return Reach::NoAnswer };
    let mut status = endpoint.home_relay_status();
    let verdict = tokio::time::timeout(wait, async {
        loop {
            match relay_state(&endpoint) {
                Reach::NoAnswer => {}
                known => return known,
            }
            if status.updated().await.is_err() {
                return Reach::NoAnswer;
            }
        }
    })
    .await
    .unwrap_or(Reach::NoAnswer);
    endpoint.close().await;
    verdict
}

/// The ticket a host shows as a QR code: its endpoint id, a one-time pairing secret and, when
/// it is not ours, its relay: `mau1:<id>-<secret>[?relay=<url>[&token=<token>]]`. A ticket
/// without the secret still parses; the host then lets the phone in only if it already knows
/// it. Apps from before read the `mau1:<id>-<secret>` part only.
pub fn ticket(id: EndpointId, secret: &str, relay: Option<&Relay>) -> String {
    make_ticket(id, Some(secret), relay)
}

fn make_ticket(id: EndpointId, secret: Option<&str>, relay: Option<&Relay>) -> String {
    let mut out = format!("{TICKET_PREFIX}{id}");
    if let Some(secret) = secret {
        out.push('-');
        out.push_str(secret);
    }
    if let Some(relay) = relay.filter(|r| !is_default_relay(r)) {
        let url = relay_address(&relay.url).map_or_else(|_| relay.url.clone(), |u| u.to_string());
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        query.append_pair("relay", &url);
        if let Some(token) = relay.token.as_deref().filter(|t| !t.is_empty()) {
            query.append_pair("token", token);
        }
        out.push('?');
        out.push_str(&query.finish());
    }
    out
}

/// A ticket's parts: the host's id, the pairing secret, its relay (`None`: ours).
fn split_ticket(ticket: &str) -> anyhow::Result<(EndpointId, Option<String>, Option<Relay>)> {
    let t = ticket.trim();
    // The host's name follows a QR's ticket after `#`.
    let t = t.split('#').next().unwrap_or_default();
    let rest = t.strip_prefix(TICKET_PREFIX).ok_or_else(|| anyhow::anyhow!("not a Mau ticket"))?;
    let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (id, secret) = match rest.split_once('-') {
        Some((id, secret)) => (id, Some(secret.to_string())),
        None => (rest, None),
    };
    // The host's secret is 16 random bytes as hex: anything else (an empty one, `mau1:<id>-`)
    // is not a ticket it made.
    if secret.as_ref().is_some_and(|s| s.len() != 32 || !s.bytes().all(|b| b.is_ascii_hexdigit())) {
        anyhow::bail!("not a Mau ticket: bad pairing secret");
    }
    let id: EndpointId = id.parse()?;
    let (mut url, mut token) = (None, None);
    for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
        match &*k {
            "relay" => url = Some(v.into_owned()),
            "token" => token = Some(v.into_owned()).filter(|t| !t.is_empty()),
            _ => {}
        }
    }
    let relay = match url {
        Some(url) => Some(Relay { url: relay_address(&url)?.to_string(), token }).filter(|r| !is_default_relay(r)),
        None => None,
    };
    Ok((id, secret, relay))
}

pub(crate) fn parse_ticket(ticket: &str) -> anyhow::Result<(EndpointId, Option<String>, Relay)> {
    let (id, secret, relay) = split_ticket(ticket)?;
    Ok((id, secret, relay.unwrap_or_else(default_relay)))
}

/// The relay a ticket names; `None` for ours.
#[uniffi::export]
pub fn ticket_relay(ticket: String) -> Option<Relay> {
    split_ticket(&ticket).ok().and_then(|(_, _, relay)| relay)
}

/// The same ticket with another relay (`None`: ours). Nil if it is not a ticket.
#[uniffi::export]
pub fn ticket_with_relay(ticket: String, relay: Option<Relay>) -> Option<String> {
    let (id, secret, _) = split_ticket(&ticket).ok()?;
    Some(make_ticket(id, secret.as_deref(), relay.as_ref()))
}

/// A relay address as it is kept and compared (`relay.example.com` → `https://relay.example.com/`);
/// nil if it is not one.
#[uniffi::export]
pub fn normalize_relay_url(url: String) -> Option<String> {
    relay_address(&url).ok().map(|u| u.to_string())
}

/// While a peer is reachable only through the relay, re-learn our public address sooner than
/// iroh's ~22 s timer: home routers may change the Mac's external UDP port (seen on Keenetic:
/// 63300 → 47612 the moment the phone left Wi-Fi), and the phone then punches at a stale port
/// until the next periodic check. Re-inserting the same relay config is the public way to
/// trigger that check.
async fn refresh_public_addr(endpoint: &Endpoint, relay: &Relay) {
    let Ok((url, token)) = relay_parts(relay) else { return };
    let config = iroh::RelayConfig::from(url.clone());
    let config = match token {
        Some(token) => config.with_auth_token(token),
        None => config,
    };
    endpoint.insert_relay(url, std::sync::Arc::new(config)).await;
}

const POLL_PATHS: Duration = Duration::from_secs(1);
/// The first refresh in a relay period comes at once, then 3, 6, 12, 24 s apart: a network
/// change is caught quickly, while a peer that is simply behind CGNAT (relay for good) costs
/// five net reports, not one every few seconds for hours.
const REFRESH_FIRST_GAP: Duration = Duration::from_secs(3);
const REFRESHES_PER_RELAY_PERIOD: u32 = 5;

/// While a connection runs over the relay, re-learn our public address a few times (see
/// `refresh_public_addr`). Used on both sides: after a network change (VPN off, Wi-Fi → LTE)
/// the first address probe often fails while the OS is still re-routing, and iroh's own retry
/// is 20–26 s away; until then the peer is told stale addresses and punching misses.
/// `relay`: the one the endpoint was bound with. `log` prints path changes (host only).
pub fn spawn_direct_path_keeper(endpoint: Endpoint, relay: Relay, conn: Connection, log: bool) {
    let remote = conn.remote_id().fmt_short().to_string();
    tokio::spawn(async move {
        let mut last = String::new();
        let started = Instant::now();
        let mut was_direct = false;
        // This relay period: refreshes done, and when the next is due.
        let mut refreshes = 0u32;
        let mut next_refresh: Option<Instant> = None;
        while conn.close_reason().is_none() {
            if log {
                let now = describe_paths(&conn);
                if now != last {
                    eprintln!("[{remote}] paths:\n{now}");
                    last = now;
                }
            }
            let on_relay = conn.paths().iter().find(|p| p.is_selected()).is_none_or(|p| p.is_relay());
            if on_relay {
                if was_direct {
                    if log {
                        eprintln!("[{remote}] lost direct path after {:.1}s", started.elapsed().as_secs_f64());
                    }
                    was_direct = false;
                }
                let due = *next_refresh.get_or_insert_with(Instant::now);
                if refreshes < REFRESHES_PER_RELAY_PERIOD && Instant::now() >= due {
                    next_refresh = Some(Instant::now() + REFRESH_FIRST_GAP * 2u32.pow(refreshes));
                    refreshes += 1;
                    let (ep, relay) = (endpoint.clone(), relay.clone());
                    tokio::spawn(async move { refresh_public_addr(&ep, &relay).await });
                }
            } else {
                if !was_direct {
                    if log {
                        eprintln!("[{remote}] direct after {:.1}s", started.elapsed().as_secs_f64());
                    }
                    was_direct = true;
                }
                refreshes = 0;
                next_refresh = None;
            }
            tokio::select! {
                _ = conn.closed() => break,
                _ = tokio::time::sleep(POLL_PATHS) => {}
            }
        }
        if log {
            eprintln!("[{remote}] closed");
        }
    });
}

/// Human-readable description of the connection's paths, selected one first.
pub fn describe_paths(conn: &Connection) -> String {
    let paths = conn.paths();
    let mut out: Vec<String> = paths
        .iter()
        .map(|p| {
            format!(
                "{}{} {:?}",
                if p.is_selected() { "*" } else { " " },
                if p.is_relay() { "relay" } else { "direct" },
                p.remote_addr()
            )
        })
        .collect();
    out.sort();
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "ae58ff8833241ac82d6ff7611046ed67b5072d142c588d0063e942d9a75502b6";

    const SECRET: &str = "0123456789abcdef0123456789abcdef";

    fn mine() -> Relay {
        Relay { url: "https://relay.example.com/".into(), token: Some("t0k&n=#1".into()) }
    }

    #[test]
    fn parses_a_ticket_with_secret() {
        let (id, secret, relay) = parse_ticket(&format!("  mau1:{ID}-{SECRET}\n")).unwrap();
        assert_eq!(id.to_string(), ID);
        assert_eq!(secret.as_deref(), Some(SECRET));
        assert_eq!(relay, default_relay());
    }

    #[test]
    fn parses_a_ticket_without_secret() {
        let (id, secret, _) = parse_ticket(&format!("mau1:{ID}")).unwrap();
        assert_eq!(id.to_string(), ID);
        assert_eq!(secret, None);
    }

    #[test]
    fn rejects_what_is_not_a_ticket() {
        assert!(parse_ticket(ID).is_err());
        assert!(parse_ticket("mau1:nothex-00").is_err());
        assert!(parse_ticket("").is_err());
        // A secret, if there is one, is 32 hex characters.
        for bad in ["", "00", "s3cret", &"0".repeat(31), &"g".repeat(32), &"0".repeat(33)] {
            assert!(parse_ticket(&format!("mau1:{ID}-{bad}")).is_err(), "secret {bad:?}");
        }
        // A relay, if there is one, is an address.
        assert!(parse_ticket(&format!("mau1:{ID}-{SECRET}?relay=ftp%3A%2F%2Fx")).is_err());
    }

    #[test]
    fn ticket_round_trips() {
        let id: EndpointId = ID.parse().unwrap();
        let (got, secret, relay) = parse_ticket(&ticket(id, "0123456789ABCDEF0123456789abcdef", None)).unwrap();
        assert_eq!(got, id);
        assert_eq!(secret.as_deref(), Some("0123456789ABCDEF0123456789abcdef"));
        assert_eq!(relay, default_relay());
    }

    #[test]
    fn a_ticket_carries_its_own_relay() {
        let id: EndpointId = ID.parse().unwrap();
        let t = ticket(id, SECRET, Some(&mine()));
        assert!(t.starts_with(&format!("mau1:{ID}-{SECRET}?relay=")), "{t}");
        // Nothing in it a QR's `#name` or a space could cut short.
        assert!(!t.contains('#') && !t.contains(' '), "{t}");
        let (got, secret, relay) = parse_ticket(&format!("{t}#my-server")).unwrap();
        assert_eq!((got, secret.as_deref(), relay), (id, Some(SECRET), mine()));
        assert_eq!(ticket_relay(t.clone()), Some(mine()));
        // Ours is not written out.
        assert_eq!(ticket(id, SECRET, Some(&default_relay())), format!("mau1:{ID}-{SECRET}"));
        assert_eq!(ticket_relay(format!("mau1:{ID}-{SECRET}")), None);
    }

    #[test]
    fn a_ticket_moves_to_another_relay() {
        let plain = format!("mau1:{ID}-{SECRET}");
        let moved = ticket_with_relay(plain.clone(), Some(mine())).unwrap();
        assert_eq!(ticket_relay(moved.clone()), Some(mine()));
        assert_eq!(ticket_with_relay(moved, None).unwrap(), plain);
        // Without a token, and without a secret.
        let bare = Relay { url: "http://192.168.1.5:3340".into(), token: None };
        let t = ticket_with_relay(format!("mau1:{ID}"), Some(bare)).unwrap();
        assert_eq!(ticket_relay(t), Some(Relay { url: "http://192.168.1.5:3340/".into(), token: None }));
        assert_eq!(ticket_with_relay("nope".into(), None), None);
    }

    #[test]
    fn relay_addresses() {
        assert_eq!(normalize_relay_url("relay.example.com".into()).as_deref(), Some("https://relay.example.com/"));
        assert_eq!(normalize_relay_url(" https://relay.example.com:8443 ".into()).as_deref(), Some("https://relay.example.com:8443/"));
        assert_eq!(normalize_relay_url("http://10.0.0.2:3340".into()).as_deref(), Some("http://10.0.0.2:3340/"));
        assert_eq!(normalize_relay_url("http://localhost:3340".into()).as_deref(), Some("http://localhost:3340/"));
        assert_eq!(normalize_relay_url("http://mac-mini.local:3340".into()).as_deref(), Some("http://mac-mini.local:3340/"));
        assert_eq!(normalize_relay_url("http://[fd00::5]:3340".into()).as_deref(), Some("http://[fd00::5]:3340/"));
        // A token in the clear over the internet: no.
        for bad in ["http://relay.example.com", "http://8.8.8.8:3340", "http://[2001:db8::1]/"] {
            assert_eq!(normalize_relay_url(bad.into()), None, "{bad:?}");
        }
        for bad in ["", "ftp://relay.example.com", "https://", "https://relay.example.com/?a=1", "not a url"] {
            assert_eq!(normalize_relay_url(bad.into()), None, "{bad:?}");
        }
        assert!(is_default_relay(&Relay { url: RELAY_URL.into(), token: None }));
        assert!(!is_default_relay(&mine()));
        // Ours brings its own token.
        assert_eq!(relay_parts(&Relay { url: RELAY_URL.into(), token: None }).unwrap().1, our_token());
        assert_eq!(relay_parts(&Relay { url: "relay.example.com".into(), token: Some(" ".into()) }).unwrap().1, None);
    }

    #[test]
    fn our_two_relays_are_one_to_the_person() {
        let second = our_relays()[1].clone();
        assert_eq!(our_relays(), [default_relay(), second.clone()]);
        assert_eq!(second.url, "https://relay-ru.driftstatic.com/");
        assert_eq!(second.token, our_token());
        assert!(is_default_relay(&Relay { url: "relay-ru.driftstatic.com".into(), token: None }));
        assert_eq!(relay_parts(&Relay { url: RELAY_FALLBACK_URL.into(), token: None }).unwrap().1, our_token());
        // A ticket names neither, and one that names the second means ours.
        let id: EndpointId = ID.parse().unwrap();
        assert_eq!(ticket(id, SECRET, Some(&second)), format!("mau1:{ID}-{SECRET}"));
        let named = format!("mau1:{ID}-{SECRET}?relay=https%3A%2F%2Frelay-ru.driftstatic.com%2F");
        assert_eq!(ticket_relay(named.clone()), None);
        assert_eq!(parse_ticket(&named).unwrap().2, default_relay());
    }

    fn listed(urls: &[(&str, Option<&str>)]) -> relays::List {
        let relays = urls.iter().map(|(u, t)| relays::OurRelay { url: u.parse().unwrap(), ip: None, token: t.map(String::from) }).collect();
        relays::List { issued: 1, relays }
    }

    #[test]
    fn ours_are_whatever_our_list_says() {
        let list = listed(&[("https://r3.example.com/", None), ("https://relay.driftstatic.com/", None), ("https://r4.example.com/", Some("own"))]);
        relays::with_list(list, || {
            // The first of the list is where a host on ours listens; each is ours, and ours to a ticket.
            assert_eq!(default_relay().url, "https://r3.example.com/");
            assert_eq!(our_relays().len(), 3);
            for url in ["r3.example.com", "relay.driftstatic.com", "r4.example.com"] {
                assert!(is_default_relay(&Relay { url: url.into(), token: None }), "{url}");
            }
            assert!(!is_default_relay(&Relay { url: RELAY_FALLBACK_URL.into(), token: None }), "left the list");
            let id: EndpointId = ID.parse().unwrap();
            assert_eq!(ticket(id, SECRET, Some(&our_relays()[2])), format!("mau1:{ID}-{SECRET}"));
            // A relay with a token of its own in the list gets it; the others the one built in.
            assert_eq!(relay_parts(&Relay { url: "r4.example.com".into(), token: None }).unwrap().1.as_deref(), Some("own"));
            assert_eq!(relay_parts(&Relay { url: "r3.example.com".into(), token: None }).unwrap().1, our_token());
            // The apps name ours as before, whatever the list.
            assert_eq!(default_relay_url(), "https://relay.driftstatic.com/");
            let none = listed(&[("https://r3.example.com/", None)]);
            relays::with_list(none, || assert!(is_default_relay(&Relay { url: RELAY_URL.into(), token: None })));
        });
    }

    #[test]
    fn both_relay_hosts_are_pinned() {
        for url in [RELAY_URL, RELAY_FALLBACK_URL] {
            let host = url.trim_start_matches("https://");
            assert!(RELAY_PINS.iter().any(|(h, _)| *h == host), "{host}");
            assert!(relays::pin(host).is_some());
        }
    }

    #[test]
    fn a_build_without_a_token_has_none_for_ours() {
        assert_eq!(token_of(""), None);
        assert_eq!(token_of(" \n"), None);
        assert_eq!(token_of(" t \n").as_deref(), Some("t"));
    }

    #[test]
    fn fake_ips_are_not_the_relay() {
        use std::net::Ipv4Addr;
        for (_, ip) in RELAY_PINS {
            assert!(relay_dns::plausible_v4(*ip));
        }
        assert!(relay_dns::plausible_v4(Ipv4Addr::new(1, 1, 1, 1)));
        for fake in [[198, 18, 0, 5], [198, 19, 255, 1], [172, 19, 0, 5], [10, 0, 0, 1], [192, 168, 1, 1], [100, 64, 0, 1], [127, 0, 0, 1]] {
            assert!(!relay_dns::plausible_v4(Ipv4Addr::from(fake)), "{fake:?}");
        }
    }
}
