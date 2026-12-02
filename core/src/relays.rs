//! Our relays, as a list our servers hand out signed: a relay is added, moved or taken out
//! without a new app or host. Each of our relays serves the list (`LIST_PATH`: the push server
//! on the first, Caddy on the others; `push/relays` signs and publishes it); phones and hosts
//! fetch it at start and every few hours (`keep`), keep the last good one in a folder of
//! theirs (`CACHE_FILE`), and fall back to the list built in. A list whose signature is not
//! `LIST_KEY`'s, or that is not newer than the one in use, is ignored.
//!
//! To the person ours stay one relay ("Mau relay"): the apps name it by `RELAY_URL` whatever the
//! list says, a ticket names none of them, and the core looks on all of them (`client`).

use std::{
    collections::BTreeSet,
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};

use iroh::{PublicKey, RelayUrl, Signature};
use serde::Deserialize;

use crate::{RELAY_FALLBACK_URL, RELAY_PINS, RELAY_URL, relay_dns};

/// The public half of the key our lists are signed with (`push/relays keygen`). The private
/// half is kept off the repo, in `~/.config/mau/relay-list-key`. `MAU_RELAY_LIST_KEY` puts
/// another in its place (tests).
pub const LIST_KEY: &str = "ea142df308a7c1eba79515a024ea21798eeeed97a17500adaf7a4cca192ba2e3";
/// Where on each of our relays the list is.
pub const LIST_PATH: &str = "mau-push/v1/relays";
/// The file the last good list is kept in, in the folder given (`load_cache`, `keep`).
pub const CACHE_FILE: &str = "relay-list.json";
/// How often the list is fetched again; after a round that reached no server, `RETRY`.
pub const REFRESH: Duration = Duration::from_secs(6 * 3600);
const RETRY: Duration = Duration::from_secs(20 * 60);
/// What a source may take to answer, and how big a list may be.
const FETCH_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_BYTES: usize = 64 << 10;
/// As many relays as a list may have.
pub const MAX_RELAYS: usize = 16;
/// Signed before the list, so the signature means nothing else.
const SIGNED_PREFIX: &[u8] = b"mau-relays-v1\n";

/// One of ours: its address, its last known IPv4 (used when DNS gives no usable one, see
/// `relay_dns`), and its token when it is not the one built in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OurRelay {
    pub url: RelayUrl,
    pub ip: Option<Ipv4Addr>,
    pub token: Option<String>,
}

/// Our relays, the first first, and when the list was signed (Unix seconds; 0: built in).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct List {
    pub issued: u64,
    pub relays: Vec<OurRelay>,
}

impl List {
    /// The one this build knows.
    pub fn built_in() -> Self {
        let pin = |url: &str| {
            let host = url.trim_start_matches("https://").trim_end_matches('/');
            RELAY_PINS.iter().find(|(h, _)| *h == host).map(|(_, ip)| *ip)
        };
        let relays = [RELAY_URL, RELAY_FALLBACK_URL]
            .iter()
            .map(|u| OurRelay { url: u.parse().expect("valid relay url"), ip: pin(u), token: None })
            .collect();
        List { issued: 0, relays }
    }

    /// Whether `url` is in it.
    pub fn has(&self, url: &RelayUrl) -> bool {
        self.relays.iter().any(|r| r.url == *url)
    }
}

/// The document served: the list as it was signed, and the signature (hex).
#[derive(Deserialize)]
struct Signed {
    list: String,
    sig: String,
}

#[derive(Deserialize)]
struct WireList {
    issued: u64,
    relays: Vec<WireRelay>,
}

#[derive(Deserialize)]
struct WireRelay {
    url: String,
    #[serde(default)]
    ip: Option<String>,
    #[serde(default)]
    token: Option<String>,
}

/// The list `doc` holds, if `key` signed it and it is one we can use: 1 to `MAX_RELAYS` relays,
/// each an `https://` address named once, its pin a public IPv4.
pub fn verify(doc: &str, key: &PublicKey) -> anyhow::Result<List> {
    anyhow::ensure!(doc.len() <= MAX_BYTES, "too big");
    let signed: Signed = serde_json::from_str(doc)?;
    let sig = decode_hex::<64>(&signed.sig).ok_or_else(|| anyhow::anyhow!("not a signature"))?;
    let message = [SIGNED_PREFIX, signed.list.as_bytes()].concat();
    key.verify(&message, &Signature::from_bytes(&sig)).map_err(|_| anyhow::anyhow!("bad signature"))?;
    let wire: WireList = serde_json::from_str(&signed.list)?;
    anyhow::ensure!((1..=MAX_RELAYS).contains(&wire.relays.len()), "a list has 1 to {MAX_RELAYS} relays");
    let mut relays: Vec<OurRelay> = Vec::new();
    for r in wire.relays {
        let url = crate::relay_address(&r.url)?;
        anyhow::ensure!(url.scheme() == "https", "{url}: not https");
        anyhow::ensure!(!relays.iter().any(|o| o.url == url), "{url}: listed twice");
        let ip = match r.ip.as_deref() {
            Some(ip) => {
                let ip: Ipv4Addr = ip.parse()?;
                anyhow::ensure!(relay_dns::plausible_v4(ip), "{url}: {ip} is no public address");
                Some(ip)
            }
            None => None,
        };
        let token = r.token.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
        relays.push(OurRelay { url, ip, token });
    }
    Ok(List { issued: wire.issued, relays })
}

fn decode_hex<const N: usize>(s: &str) -> Option<[u8; N]> {
    let s = s.trim();
    if s.len() != 2 * N {
        return None;
    }
    let mut out = [0u8; N];
    for (i, chunk) in s.as_bytes().chunks(2).enumerate() {
        out[i] = u8::from_str_radix(std::str::from_utf8(chunk).ok()?, 16).ok()?;
    }
    Some(out)
}

/// The key lists must be signed with.
fn list_key() -> PublicKey {
    let hex = std::env::var("MAU_RELAY_LIST_KEY").unwrap_or_else(|_| LIST_KEY.to_string());
    decode_hex::<32>(&hex).and_then(|b| PublicKey::from_bytes(&b).ok()).unwrap_or_else(|| {
        PublicKey::from_bytes(&decode_hex::<32>(LIST_KEY).expect("LIST_KEY is hex")).expect("LIST_KEY is a key")
    })
}

struct State {
    list: Arc<List>,
    /// The signed document it came in (none: built in), to keep.
    doc: Option<String>,
    /// Lists taken so far: a new one is news to the links looking for hosts (`client`).
    generation: u64,
    /// Every address that was ours in this run: still ours to the person after it left the list
    /// (no news when a host is found there), though no one goes there any more.
    known: BTreeSet<RelayUrl>,
}

/// The list in use, and what came before it in this run. The app's and the host's is `STORE`;
/// tests make their own.
pub struct Store(Mutex<State>);

impl Default for Store {
    fn default() -> Self {
        let list = List::built_in();
        let known = list.relays.iter().map(|r| r.url.clone()).collect();
        Store(Mutex::new(State { list: Arc::new(list), doc: None, generation: 0, known }))
    }
}

impl Store {
    pub fn list(&self) -> Arc<List> {
        self.0.lock().unwrap().list.clone()
    }

    pub fn generation(&self) -> u64 {
        self.0.lock().unwrap().generation
    }

    fn known(&self, url: &RelayUrl) -> bool {
        self.0.lock().unwrap().known.contains(url)
    }

    /// Takes the list in `doc` if `key` signed it and it is newer than the one in use. How it
    /// compares with that one: `Greater` if it was taken.
    pub fn take(&self, doc: &str, key: &PublicKey) -> anyhow::Result<std::cmp::Ordering> {
        let list = verify(doc, key)?;
        let mut state = self.0.lock().unwrap();
        let order = list.issued.cmp(&state.list.issued);
        if order == std::cmp::Ordering::Greater {
            state.known.extend(list.relays.iter().map(|r| r.url.clone()));
            state.list = Arc::new(list);
            state.doc = Some(doc.to_string());
            state.generation += 1;
        }
        Ok(order)
    }

    /// Takes the list kept in `dir`, if there is a good one.
    pub fn load(&self, dir: &Path, key: &PublicKey) {
        if let Ok(doc) = std::fs::read_to_string(dir.join(CACHE_FILE)) {
            let _ = self.take(&doc, key);
        }
    }

    /// Keeps the list in use in `dir`, for the next start.
    fn save(&self, dir: &Path) {
        let Some(doc) = self.0.lock().unwrap().doc.clone() else { return };
        let path = dir.join(CACHE_FILE);
        let tmp = dir.join(format!("{CACHE_FILE}.new"));
        let _ = std::fs::create_dir_all(dir);
        if std::fs::write(&tmp, doc).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }

    /// One round: the sources in turn, until one hands out a good list as new as ours or newer
    /// (one that is older, or not ours, or out of reach is passed over).
    pub async fn refresh(&self, sources: &[String], key: &PublicKey) -> Round {
        let Ok(client) = client() else { return Round::Nothing };
        for url in sources {
            let Ok(doc) = fetch(&client, url).await else { continue };
            match self.take(&doc, key) {
                Ok(std::cmp::Ordering::Greater) => return Round::Newer,
                Ok(std::cmp::Ordering::Equal) => return Round::Same,
                _ => {}
            }
        }
        Round::Nothing
    }
}

static STORE: LazyLock<Store> = LazyLock::new(Store::default);

#[cfg(test)]
thread_local! {
    /// A list of this test's own, in place of the one in use.
    static TEST_LIST: std::cell::RefCell<Option<Arc<List>>> = const { std::cell::RefCell::new(None) };
    /// Test lists taken on this thread: each is a new list to `generation`.
    static TEST_GENERATION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Every address in a test list on this thread so far (`State::known`).
    static TEST_KNOWN: std::cell::RefCell<BTreeSet<RelayUrl>> = const { std::cell::RefCell::new(BTreeSet::new()) };
}

/// Runs `f` with `list` as ours, on this thread only.
#[cfg(test)]
pub(crate) fn with_list<T>(list: List, f: impl FnOnce() -> T) -> T {
    TEST_KNOWN.with(|k| k.borrow_mut().extend(list.relays.iter().map(|r| r.url.clone())));
    let before = TEST_LIST.with(|t| t.borrow_mut().replace(Arc::new(list)));
    TEST_GENERATION.with(|g| g.set(g.get() + 1));
    let out = f();
    TEST_LIST.with(|t| *t.borrow_mut() = before);
    out
}

/// Our relays as `MAU_RELAY_URL` (and `MAU_RELAY_FALLBACK_URL`) name them for local testing,
/// in place of any list.
fn from_env() -> Option<List> {
    let first: RelayUrl = std::env::var("MAU_RELAY_URL").ok()?.trim().parse().ok()?;
    let second = std::env::var("MAU_RELAY_FALLBACK_URL").ok().and_then(|u| u.trim().parse::<RelayUrl>().ok());
    let relays = std::iter::once(first).chain(second).map(|url| OurRelay { url, ip: None, token: None }).collect();
    Some(List { issued: 0, relays })
}

/// Our relays now: the newest signed list taken, else the one built in.
pub fn current() -> Arc<List> {
    #[cfg(test)]
    if let Some(list) = TEST_LIST.with(|t| t.borrow().clone()) {
        return list;
    }
    if let Some(list) = from_env() {
        return Arc::new(list);
    }
    STORE.list()
}

/// How many lists were taken so far in this run (0: none).
pub fn generation() -> u64 {
    #[cfg(test)]
    if TEST_LIST.with(|t| t.borrow().is_some()) {
        return u64::MAX - TEST_GENERATION.with(|g| g.get());
    }
    STORE.generation()
}

/// Whether `url` is one of ours, or was in this run.
pub fn is_ours(url: &RelayUrl) -> bool {
    if current().has(url) {
        return true;
    }
    #[cfg(test)]
    if TEST_LIST.with(|t| t.borrow().is_some()) {
        return TEST_KNOWN.with(|k| k.borrow().contains(url));
    }
    from_env().is_none() && STORE.known(url)
}

/// Whether `url` is in our list now (one that left it is ours still, but not used).
pub fn is_listed(url: &RelayUrl) -> bool {
    current().has(url)
}

/// The token the list gives `url`, if it gives one.
pub fn token_of(url: &RelayUrl) -> Option<String> {
    current().relays.iter().find(|r| r.url == *url).and_then(|r| r.token.clone())
}

/// The pinned address of a relay host of ours, if it has one (see `relay_dns`): the list's,
/// else the one built in.
pub fn pin(host: &str) -> Option<Ipv4Addr> {
    let host = host.trim_end_matches('.');
    let listed = current().relays.iter().find(|r| r.url.host_str().is_some_and(|h| h.eq_ignore_ascii_case(host))).and_then(|r| r.ip);
    listed.or_else(|| RELAY_PINS.iter().find(|(h, _)| host.eq_ignore_ascii_case(h)).map(|(_, ip)| *ip))
}

/// Takes the list kept in `dir`, if there is a good one: before anything looks at our relays.
pub fn load_cache(dir: &Path) {
    STORE.load(dir, &list_key());
}

/// Where to fetch the list: each of our relays (the list in use first, then those built in),
/// once each. `MAU_RELAY_LIST_URL` names others in their place (comma-separated, tests); with
/// `MAU_RELAY_URL` and without it, nowhere.
pub fn sources() -> Vec<String> {
    if let Ok(urls) = std::env::var("MAU_RELAY_LIST_URL") {
        return urls.split(',').map(|u| u.trim().to_string()).filter(|u| !u.is_empty()).collect();
    }
    if from_env().is_some() {
        return vec![];
    }
    let mut out: Vec<String> = Vec::new();
    let listed = current().relays.iter().map(|r| r.url.clone()).collect::<Vec<_>>();
    for url in listed.into_iter().chain(List::built_in().relays.into_iter().map(|r| r.url)) {
        if let Ok(u) = url.join(LIST_PATH) {
            let u = u.to_string();
            if !out.contains(&u) {
                out.push(u);
            }
        }
    }
    out
}

/// DNS for the fetch: our relay hosts keep their pinned address when DNS gives no usable one,
/// as they do for the relay itself (`relay_dns`): the list must come through the same VPNs.
struct Dns(iroh::dns::DnsResolver);

impl reqwest::dns::Resolve for Dns {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let dns = self.0.clone();
        let host = name.as_str().to_string();
        Box::pin(async move {
            let mut out: Vec<SocketAddr> = Vec::new();
            if let Ok(v4) = dns.lookup_ipv4(host.clone(), Duration::from_secs(5)).await {
                out.extend(v4.map(|ip| SocketAddr::new(ip, 0)));
            }
            if let Ok(v6) = dns.lookup_ipv6(host.clone(), Duration::from_secs(5)).await {
                out.extend(v6.map(|ip| SocketAddr::new(ip, 0)));
            }
            if out.is_empty() {
                return Err(format!("no address for {host}").into());
            }
            Ok(Box::new(out.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

pub(crate) fn client() -> anyhow::Result<reqwest::Client> {
    let tls = iroh::tls::CaTlsConfig::default().client_config(iroh::tls::default_provider())?;
    let dns = iroh::dns::DnsResolver::custom(relay_dns::RelayFirst { system: iroh::dns::DnsResolver::new() });
    Ok(reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .dns_resolver(Arc::new(Dns(dns)))
        .connect_timeout(Duration::from_secs(5))
        .timeout(FETCH_TIMEOUT)
        .build()?)
}

async fn fetch(client: &reqwest::Client, url: &str) -> anyhow::Result<String> {
    let mut resp = client.get(url).send().await?.error_for_status()?;
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        body.extend_from_slice(&chunk);
        anyhow::ensure!(body.len() <= MAX_BYTES, "too big");
    }
    Ok(String::from_utf8(body)?)
}

/// What a round of fetching found.
#[derive(Debug, PartialEq, Eq)]
pub enum Round {
    /// A newer list, taken.
    Newer,
    /// The list in use is the newest a source has.
    Same,
    /// No source handed out a good list.
    Nothing,
}

/// How often `keep` looks at the clock: the fetches go by the wall clock, which goes on while
/// the computer or the phone sleeps (a timer of tokio's does not).
const TICK: Duration = Duration::from_secs(5 * 60);
/// A nudge fetches at once, but not more often than this.
const NUDGE_GAP: Duration = Duration::from_secs(10 * 60);

static NUDGE: LazyLock<tokio::sync::Notify> = LazyLock::new(tokio::sync::Notify::new);

/// A host on ours was not found on any of ours: the list may be new. `keep` fetches it now
/// (once per `NUDGE_GAP` at most).
pub fn nudge() {
    NUDGE.notify_one();
}

/// Whether a round is due: `last` was at `then` and found `round`; `nudged` asks for one sooner.
fn due(now: std::time::SystemTime, then: std::time::SystemTime, round: &Round, nudged: bool) -> bool {
    // A clock set back counts as time gone by.
    let gone = now.duration_since(then).unwrap_or(REFRESH);
    gone >= if round == &Round::Nothing { RETRY } else { REFRESH } || nudged && gone >= NUDGE_GAP
}

/// Keeps the list fresh for good: the one kept in `dir` first, then a round now and every
/// `REFRESH` of wall-clock time (`RETRY` after one that found nothing, sooner when nudged),
/// each newer list kept in `dir`.
pub async fn keep(dir: PathBuf) {
    let key = list_key();
    STORE.load(&dir, &key);
    loop {
        let round = STORE.refresh(&sources(), &key).await;
        if round == Round::Newer {
            STORE.save(&dir);
        }
        let then = std::time::SystemTime::now();
        let mut nudged = false;
        loop {
            tokio::select! {
                _ = tokio::time::sleep(TICK) => {}
                _ = NUDGE.notified() => nudged = true,
            }
            if due(std::time::SystemTime::now(), then, &round, nudged) {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 8032's first test key, and a list the Go tool signed with it
    /// (push/relaylist/main_test.go, `testDoc`).
    const TEST_SEED: &str = "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60";
    const GO_DOC: &str = r#"{
  "list": "{\"issued\":1764670000,\"relays\":[{\"url\":\"https://relay.example.com/\",\"ip\":\"203.0.113.7\"},{\"url\":\"https://relay-2.example.com:8443/\",\"token\":\"t\"}]}",
  "sig": "a680b923bef407ba1ce972348ec635d6478357f7cadc1a54af6e03d6edf04775a095e9521da4c087ebe8eaf64acaffcfe24cc787274ed7742894f1cb4e394f0c"
}"#;

    fn test_key() -> iroh::SecretKey {
        iroh::SecretKey::from_bytes(&decode_hex::<32>(TEST_SEED).unwrap())
    }

    /// A list signed as push/relays signs it.
    pub(crate) fn signed(key: &iroh::SecretKey, issued: u64, relays: &[&str]) -> String {
        let relays: Vec<serde_json::Value> = relays.iter().map(|u| serde_json::json!({ "url": u })).collect();
        let list = serde_json::json!({ "issued": issued, "relays": relays }).to_string();
        let sig = key.sign(&[SIGNED_PREFIX, list.as_bytes()].concat());
        let hex: String = sig.to_bytes().iter().map(|b| format!("{b:02x}")).collect();
        serde_json::json!({ "list": list, "sig": hex }).to_string()
    }

    #[test]
    fn a_list_signed_by_the_go_tool_reads() {
        let list = verify(GO_DOC, &test_key().public()).unwrap();
        assert_eq!(list.issued, 1764670000);
        assert_eq!(list.relays[0], OurRelay { url: "https://relay.example.com/".parse().unwrap(), ip: Some("203.0.113.7".parse().unwrap()), token: None });
        assert_eq!(list.relays[1].url.as_str(), "https://relay-2.example.com:8443/");
        assert_eq!(list.relays[1].token.as_deref(), Some("t"));
        // Not with another key.
        assert!(verify(GO_DOC, &iroh::SecretKey::from_bytes(&[7; 32]).public()).is_err());
        // Nor changed.
        assert!(verify(&GO_DOC.replace("203.0.113.7", "203.0.113.8"), &test_key().public()).is_err());
    }

    #[test]
    fn only_a_list_we_can_use_is_taken() {
        let key = test_key();
        let k = key.public();
        assert!(verify(&signed(&key, 5, &["https://a.example.com/"]), &k).is_ok());
        for bad in [
            vec![],
            vec!["http://a.example.com/"],
            vec!["not a url"],
            vec!["https://a.example.com/", "https://a.example.com"],
        ] {
            assert!(verify(&signed(&key, 5, &bad), &k).is_err(), "{bad:?}");
        }
        let many: Vec<String> = (0..=MAX_RELAYS).map(|i| format!("https://r{i}.example.com/")).collect();
        assert!(verify(&signed(&key, 5, &many.iter().map(String::as_str).collect::<Vec<_>>()), &k).is_err());
        // A pin is a public IPv4 address.
        let with_pin = |ip: &str| {
            let list = serde_json::json!({ "issued": 5, "relays": [{ "url": "https://a.example.com/", "ip": ip }] }).to_string();
            let sig: String = key.sign(&[SIGNED_PREFIX, list.as_bytes()].concat()).to_bytes().iter().map(|b| format!("{b:02x}")).collect();
            serde_json::json!({ "list": list, "sig": sig }).to_string()
        };
        assert!(verify(&with_pin("203.0.113.7"), &k).is_ok());
        for bad in ["10.0.0.1", "198.18.0.5", "::1", "nope"] {
            assert!(verify(&with_pin(bad), &k).is_err(), "{bad}");
        }
        assert!(verify("not json", &k).is_err());
    }

    #[test]
    fn the_built_in_list_is_ours_and_pinned() {
        let list = List::built_in();
        assert_eq!(list.issued, 0);
        let urls: Vec<&str> = list.relays.iter().map(|r| r.url.as_str()).collect();
        assert_eq!(urls, ["https://relay.driftstatic.com/", "https://relay-ru.driftstatic.com/"]);
        assert!(list.relays.iter().all(|r| r.ip.is_some()));
        assert_eq!(pin("relay-ru.driftstatic.com."), list.relays[1].ip);
        assert_eq!(pin("example.com"), None);
        // Fetched from each of them.
        assert_eq!(sources(), ["https://relay.driftstatic.com/mau-push/v1/relays", "https://relay-ru.driftstatic.com/mau-push/v1/relays"]);
    }

    #[test]
    fn the_list_is_fetched_again_by_the_wall_clock() {
        let t0 = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let at = |s: u64| t0 + Duration::from_secs(s);
        assert!(!due(at(REFRESH.as_secs() - 1), t0, &Round::Same, false));
        assert!(due(at(REFRESH.as_secs()), t0, &Round::Newer, false));
        // Sooner when the last round reached no one, or when a host was not found (not too often).
        assert!(due(at(RETRY.as_secs()), t0, &Round::Nothing, false));
        assert!(!due(at(NUDGE_GAP.as_secs() - 1), t0, &Round::Same, true));
        assert!(due(at(NUDGE_GAP.as_secs()), t0, &Round::Same, true));
        // A clock set back: time gone by.
        assert!(due(t0, at(60), &Round::Same, false));
    }

    #[test]
    fn the_list_built_in_trusts_our_key() {
        assert_eq!(decode_hex::<32>(LIST_KEY).map(|b| PublicKey::from_bytes(&b).is_ok()), Some(true));
    }

    #[test]
    fn a_test_list_is_ours_on_its_thread_only() {
        let list = List {
            issued: 9,
            relays: vec![
                OurRelay { url: "https://a.example.com/".parse().unwrap(), ip: Some("203.0.113.9".parse().unwrap()), token: Some("ta".into()) },
                OurRelay { url: "https://b.example.com/".parse().unwrap(), ip: None, token: None },
            ],
        };
        with_list(list, || {
            assert!(is_ours(&"https://b.example.com/".parse().unwrap()));
            assert!(!is_ours(&RELAY_URL.parse().unwrap()), "only the list's");
            assert_eq!(token_of(&"https://a.example.com/".parse().unwrap()).as_deref(), Some("ta"));
            assert_eq!(pin("a.example.com"), Some("203.0.113.9".parse().unwrap()));
            assert_eq!(sources()[..2], ["https://a.example.com/mau-push/v1/relays", "https://b.example.com/mau-push/v1/relays"]);
        });
        assert!(is_ours(&RELAY_URL.parse().unwrap()));
    }

    /// A server on this computer that hands out `doc` once per connection (`None`: a 404).
    async fn serve(doc: Option<String>) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let mut buf = [0u8; 2048];
                let _ = s.read(&mut buf).await;
                let reply = match &doc {
                    Some(d) => format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{d}", d.len()),
                    None => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
                };
                let _ = s.write_all(reply.as_bytes()).await;
            }
        });
        format!("http://{addr}/{LIST_PATH}")
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_newer_list_is_fetched_kept_and_taken_at_the_next_start() {
        let key = test_key();
        let k = key.public();
        let dir = std::env::temp_dir().join(format!("mau-relay-list-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::default();
        let newer = signed(&key, 2_000_000_000, &["https://c.example.com/", "https://relay.driftstatic.com/"]);
        let older = signed(&key, 1_000_000_000, &["https://old.example.com/"]);
        let foreign = signed(&iroh::SecretKey::from_bytes(&[7; 32]), 3_000_000_000, &["https://evil.example.com/"]);
        // Out of reach, missing, not ours, broken: passed over; then the newer one.
        let sources = vec![
            "http://127.0.0.1:9/".to_string(),
            serve(None).await,
            serve(Some(foreign)).await,
            serve(Some("{\"list\":".into())).await,
            serve(Some(newer.clone())).await,
        ];
        assert_eq!(store.refresh(&sources, &k).await, Round::Newer);
        assert_eq!(store.generation(), 1);
        assert_eq!(store.list().relays[0].url.as_str(), "https://c.example.com/");
        // One that left the list was ours in this run.
        assert!(store.known(&"https://relay-ru.driftstatic.com/".parse().unwrap()));
        assert!(!store.list().has(&"https://relay-ru.driftstatic.com/".parse().unwrap()));
        assert!(!store.known(&"https://evil.example.com/".parse().unwrap()));
        store.save(&dir);
        // The same again: no news; an older one is passed over, and on its own is nothing.
        assert_eq!(store.refresh(&[serve(Some(older.clone())).await, serve(Some(newer.clone())).await], &k).await, Round::Same);
        assert_eq!(store.refresh(&[serve(Some(older)).await], &k).await, Round::Nothing);
        assert_eq!(store.generation(), 1);
        // The next start takes the kept one; a broken file is no list.
        let next = Store::default();
        next.load(&dir, &k);
        assert_eq!(next.list(), store.list());
        std::fs::write(dir.join(CACHE_FILE), "{").unwrap();
        let broken = Store::default();
        broken.load(&dir, &k);
        assert_eq!(*broken.list(), List::built_in());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
