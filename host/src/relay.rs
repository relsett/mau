//! Which relay this host listens on: ours unless someone picked their own, from the phone
//! (`Request::SetRelay`) or with `mau relay set`. Kept in `relay.json` in the config folder
//! (with its token, so private to this user); no file means ours. Ours are two relays: the host
//! listens on the first, and on the second while it cannot reach the first (`Fallback`).

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use mau_core::{Reach, Relay};

/// Our relays as this host uses them (tests put local ones in their place).
#[derive(Clone, Debug)]
pub struct Ours {
    /// Where it listens.
    pub first: Relay,
    /// Where it listens while it cannot reach the first.
    pub second: Option<Relay>,
    pub timing: Timing,
}

impl Ours {
    /// The ones this build knows (`mau_core::our_relays`).
    pub fn built_in() -> Self {
        Ours { first: mau_core::default_relay(), second: mau_core::fallback_relay(), timing: Timing::default() }
    }

    /// Whether `relay` is one of them.
    pub fn contains(&self, relay: &Relay) -> bool {
        let Ok(url) = mau_core::relay_address(&relay.url) else { return false };
        let same = |r: &Relay| mau_core::relay_address(&r.url).is_ok_and(|u| u == url);
        same(&self.first) || self.second.as_ref().is_some_and(same)
    }

    /// Whether the host on `a` is in the same place on `b`: the same relay, or both ours.
    pub fn same_place(&self, a: &Relay, b: &Relay) -> bool {
        a == b || self.contains(a) && self.contains(b)
    }
}

/// When the host leaves our first relay for the second, and comes back.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// How long the first may keep the host out before it looks at the second. Not by
    /// latency: phones with apps from before look for it on the first only.
    pub down_for: Duration,
    /// On the second, how often it looks whether the first lets it in again.
    pub check_back: Duration,
    /// Looks in a row that find the first reachable before it goes back.
    pub back_after: u32,
}

impl Default for Timing {
    fn default() -> Self {
        Timing { down_for: Duration::from_secs(30), check_back: Duration::from_secs(60), back_after: 2 }
    }
}

/// Whether the host should be on our first relay or the second. A relay that turns the host
/// away (`Reach::Denied`: the token, the relay license) is reached: that is no reason to leave
/// it for the other, which would let anyone the first refuses in.
#[derive(Debug)]
pub struct Fallback {
    timing: Timing,
    /// Since when the first has not let the host in.
    down_since: Option<Instant>,
    /// On the second: when it next looks at the first.
    next_check: Option<Instant>,
    /// Looks in a row that found the first reachable.
    oks: u32,
}

impl Fallback {
    pub fn new(timing: Timing) -> Self {
        Fallback { timing, down_since: None, next_check: None, oks: 0 }
    }

    /// On the first, which makes `state` of the host at `now`. True: it has been out of
    /// reach for `down_for`, time to see whether the second lets the host in (and, if not,
    /// to wait as long again).
    pub fn on_first(&mut self, now: Instant, state: Reach) -> bool {
        self.next_check = None;
        self.oks = 0;
        if state != Reach::NoAnswer {
            self.down_since = None;
            return false;
        }
        let since = *self.down_since.get_or_insert(now);
        if now.duration_since(since) >= self.timing.down_for {
            self.down_since = Some(now);
            return true;
        }
        false
    }

    /// On the second: true when it is time to look at the first.
    pub fn check_due(&mut self, now: Instant) -> bool {
        self.down_since = None;
        let due = *self.next_check.get_or_insert(now + self.timing.check_back);
        if now >= due {
            self.next_check = Some(now + self.timing.check_back);
            return true;
        }
        false
    }

    /// What that look found. True: time to go back to the first.
    pub fn checked(&mut self, first: Reach) -> bool {
        if first == Reach::NoAnswer {
            self.oks = 0;
            return false;
        }
        self.oks += 1;
        if self.oks >= self.timing.back_after {
            self.oks = 0;
            return true;
        }
        false
    }

    /// A new endpoint (another network, or a move): on the first, it gets its full time.
    /// The looks back from the second go on.
    pub fn new_endpoint(&mut self) {
        self.down_since = None;
    }

    /// On a relay of the person's own: none of this applies.
    pub fn reset(&mut self) {
        *self = Fallback::new(self.timing);
    }
}

fn file(config: &Path) -> PathBuf {
    config.join("relay.json")
}

/// The relay picked, if not ours. A file that cannot be read means ours (and says so).
pub fn load(config: &Path) -> Option<Relay> {
    let path = file(config);
    let text = std::fs::read_to_string(&path).ok()?;
    match serde_json::from_str::<Relay>(&text) {
        Ok(r) if mau_core::relay_address(&r.url).is_ok() && !mau_core::is_default_relay(&r) => Some(r),
        Ok(_) => None,
        Err(e) => {
            eprintln!("{}: {e}; using our relay", path.display());
            None
        }
    }
}

/// The relay to listen on.
pub fn current(config: &Path) -> Relay {
    load(config).unwrap_or_else(mau_core::default_relay)
}

/// Keeps `relay` (`None`, or ours: no file).
pub fn save(config: &Path, relay: Option<&Relay>) -> Result<()> {
    let path = file(config);
    match relay.filter(|r| !mau_core::is_default_relay(r)) {
        Some(r) => {
            let url = mau_core::relay_address(&r.url)?.to_string();
            let token = r.token.clone().filter(|t| !t.trim().is_empty());
            let json = serde_json::to_vec_pretty(&Relay { url, token })?;
            crate::write_private(&path, &json).with_context(|| format!("writing {}", path.display()))
        }
        None => match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e).with_context(|| format!("removing {}", path.display())),
            _ => Ok(()),
        },
    }
}

/// Says so when this build has no token for our relay and `relay` is ours (not a local one
/// that `MAU_RELAY_URL` puts in its place): phones cannot reach the host there.
pub fn warn_if_tokenless(relay: &Relay) {
    let url = mau_core::relay_address(&relay.url).ok();
    let ours = [mau_core::RELAY_URL, mau_core::RELAY_FALLBACK_URL].iter().any(|u| mau_core::relay_address(u).ok() == url);
    if ours && mau_core::our_token().is_none() {
        eprintln!("This build has no token for Mau's relay, so phones cannot reach the host there: pick a relay of your own with `mau relay set <address> [--token T]`.");
    }
}

/// `relay` written out for people: its address, or for ours both of theirs.
pub fn describe(relay: &Relay) -> String {
    if !mau_core::is_default_relay(relay) {
        return relay.url.clone();
    }
    match mau_core::fallback_relay() {
        Some(second) => format!("Mau's own ({}, or {} while that is out of reach)", mau_core::default_relay().url, second.url),
        None => format!("{} (Mau's own)", relay.url),
    }
}

/// The first of `relays` that lets the host in (each checked for up to `RELAY_CHECK`).
pub async fn first_reachable(relays: Vec<Relay>) -> Result<Relay> {
    let mut last = None;
    for r in relays {
        match mau_core::check_relay(&r, mau_core::RELAY_CHECK).await {
            Ok(()) => return Ok(r),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| anyhow::anyhow!("no relay to check")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mau-relay-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_relay_is_kept_and_reset() {
        let d = dir("keep");
        assert_eq!(current(&d), mau_core::default_relay());
        let mine = Relay { url: "relay.example.com:8443".into(), token: Some("s3cret".into()) };
        save(&d, Some(&mine)).unwrap();
        let kept = load(&d).unwrap();
        assert_eq!(kept, Relay { url: "https://relay.example.com:8443/".into(), token: Some("s3cret".into()) });
        assert_eq!(current(&d), kept);
        // The token is for this user only.
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(file(&d)).unwrap().permissions().mode() & 0o077, 0);
        // Ours is no file at all.
        save(&d, Some(&mau_core::default_relay())).unwrap();
        assert!(!file(&d).exists());
        save(&d, Some(&mine)).unwrap();
        save(&d, None).unwrap();
        assert_eq!(load(&d), None);
        save(&d, None).unwrap();
        let _ = std::fs::remove_dir_all(d);
    }

    fn relay(url: &str) -> Relay {
        Relay { url: url.into(), token: None }
    }

    #[test]
    fn ours_are_one_place() {
        let ours = Ours { first: relay("http://127.0.0.1:1/"), second: Some(relay("http://127.0.0.1:2/")), timing: Timing::default() };
        assert!(ours.contains(&relay("http://127.0.0.1:2")));
        assert!(ours.same_place(&ours.first, ours.second.as_ref().unwrap()));
        assert!(!ours.same_place(&ours.first, &relay("https://relay.example.com/")));
        // The built-in pair: both ours, and kept as no file.
        let built = Ours::built_in();
        assert!(built.contains(&relay(mau_core::RELAY_FALLBACK_URL)));
        let d = dir("second");
        save(&d, built.second.as_ref()).unwrap();
        assert!(!file(&d).exists());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_host_leaves_the_first_only_after_it_is_out_of_reach_for_a_while() {
        let t = Timing { down_for: Duration::from_secs(30), check_back: Duration::from_secs(60), back_after: 2 };
        let mut f = Fallback::new(t);
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        assert!(!f.on_first(at(0), Reach::In));
        assert!(!f.on_first(at(1), Reach::NoAnswer));
        assert!(!f.on_first(at(20), Reach::NoAnswer));
        // Back in between: the wait starts over.
        assert!(!f.on_first(at(25), Reach::In));
        assert!(!f.on_first(at(26), Reach::NoAnswer));
        assert!(!f.on_first(at(55), Reach::NoAnswer));
        assert!(f.on_first(at(56), Reach::NoAnswer));
        // The second did not let it in either: as long again before the next look.
        assert!(!f.on_first(at(60), Reach::NoAnswer));
        assert!(f.on_first(at(86), Reach::NoAnswer));
        // Turned away is not out of reach.
        let mut f = Fallback::new(t);
        assert!(!f.on_first(at(0), Reach::Denied));
        assert!(!f.on_first(at(100), Reach::Denied));
    }

    #[test]
    fn on_the_second_the_host_goes_back_once_the_first_answers_twice_in_a_row() {
        let t = Timing { down_for: Duration::from_secs(30), check_back: Duration::from_secs(60), back_after: 2 };
        let mut f = Fallback::new(t);
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        assert!(!f.check_due(at(0)));
        assert!(!f.check_due(at(59)));
        assert!(f.check_due(at(60)));
        assert!(!f.checked(Reach::In));
        assert!(!f.check_due(at(61)));
        assert!(f.check_due(at(120)));
        assert!(!f.checked(Reach::NoAnswer), "not in a row");
        assert!(f.check_due(at(180)));
        assert!(!f.checked(Reach::In));
        assert!(f.check_due(at(240)));
        assert!(f.checked(Reach::Denied), "turned away there is reached: the first decides");
    }

    #[test]
    fn a_new_endpoint_gets_its_full_time_on_the_first() {
        let t = Timing { down_for: Duration::from_secs(30), check_back: Duration::from_secs(60), back_after: 2 };
        let mut f = Fallback::new(t);
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        // The old endpoint's silence (a dead socket after a network change) does not count.
        assert!(!f.on_first(at(0), Reach::NoAnswer));
        f.new_endpoint();
        assert!(!f.on_first(at(20), Reach::NoAnswer));
        assert!(!f.on_first(at(49), Reach::NoAnswer));
        assert!(f.on_first(at(50), Reach::NoAnswer));
        // On the second, the looks back go on across new endpoints.
        let mut f = Fallback::new(t);
        assert!(!f.check_due(at(0)));
        f.new_endpoint();
        assert!(f.check_due(at(60)));
        assert!(!f.checked(Reach::In));
        f.new_endpoint();
        assert!(f.check_due(at(120)));
        assert!(f.checked(Reach::In), "twice in a row");
    }

    #[test]
    fn a_broken_file_means_ours() {
        let d = dir("broken");
        std::fs::write(file(&d), "{ not json").unwrap();
        assert_eq!(current(&d), mau_core::default_relay());
        std::fs::write(file(&d), r#"{"url":"ftp://x"}"#).unwrap();
        assert_eq!(load(&d), None);
        assert!(save(&d, Some(&Relay { url: "not a url".into(), token: None })).is_err());
        let _ = std::fs::remove_dir_all(d);
    }
}
