//! Which relay this host listens on: ours unless someone picked their own, from the phone
//! (`Request::SetRelay`) or with `mau relay set`. Kept in `relay.json` in the config folder
//! (with its token, so private to this user); no file means ours. Ours are a list our servers
//! hand out (`mau_core::relays`): the host listens on the first, on the next that lets it in
//! while it cannot reach that one, and goes back once it can (`Fallback`).

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use mau_core::{Reach, Relay};

/// Our relays as this host uses them: our list (`mau_core::our_relays`), which may change
/// while it runs; tests put local ones in their place (`fixed`).
#[derive(Clone, Debug)]
pub struct Ours {
    /// A test's list, and every relay that was in it; none: ours.
    fixed: Option<Arc<Mutex<(Vec<Relay>, Vec<Relay>)>>>,
    pub timing: Timing,
}

/// Whether `a` and `b` are the same relay (by address).
pub fn same_relay(a: &Relay, b: &Relay) -> bool {
    match (mau_core::relay_address(&a.url), mau_core::relay_address(&b.url)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

impl Ours {
    /// Our list, as it is at each look.
    pub fn listed() -> Self {
        Ours { fixed: None, timing: Timing::default() }
    }

    /// These, in this order, for a test (`set` changes them).
    pub fn fixed(relays: Vec<Relay>, timing: Timing) -> Self {
        Ours { fixed: Some(Arc::new(Mutex::new((relays.clone(), relays)))), timing }
    }

    /// A new list in place of a test's.
    pub fn set(&self, relays: Vec<Relay>) {
        if let Some(fixed) = &self.fixed {
            let mut f = fixed.lock().unwrap();
            f.1.extend(relays.iter().cloned());
            f.0 = relays;
        }
    }

    /// Our relays now, the first first.
    pub fn list(&self) -> Vec<Relay> {
        match &self.fixed {
            Some(fixed) => fixed.lock().unwrap().0.clone(),
            None => mau_core::our_relays(),
        }
    }

    /// Where a host on ours listens when it can.
    pub fn first(&self) -> Relay {
        self.list().swap_remove(0)
    }

    /// Whether `relay` is in the list now.
    pub fn is_listed(&self, relay: &Relay) -> bool {
        self.list().iter().any(|r| same_relay(r, relay))
    }

    /// Whether `relay` is one of ours: in the list, or it was while the host ran (it is not
    /// the person's own; the host leaves it for one in the list, `keep_on_ours`).
    pub fn contains(&self, relay: &Relay) -> bool {
        match &self.fixed {
            Some(fixed) => fixed.lock().unwrap().1.iter().any(|r| same_relay(r, relay)),
            None => mau_core::is_default_relay(relay),
        }
    }

    /// Whether the host on `a` is in the same place on `b`: the same relay, or both ours.
    pub fn same_place(&self, a: &Relay, b: &Relay) -> bool {
        a == b || self.contains(a) && self.contains(b)
    }
}

/// When the host leaves our relay for the next of ours, and comes back to the first.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// How long its relay may keep the host out before it looks at the others. Not by
    /// latency: phones with apps from before look for it on the first only.
    pub down_for: Duration,
    /// Away from the first, how often it looks whether the first lets it in again.
    pub check_back: Duration,
    /// Looks in a row that find the first reachable before it goes back.
    pub back_after: u32,
}

impl Default for Timing {
    fn default() -> Self {
        Timing { down_for: Duration::from_secs(30), check_back: Duration::from_secs(60), back_after: 2 }
    }
}

/// Whether the host should stay on the relay of ours it is on. A relay that turns the host
/// away (`Reach::Denied`: the token, the relay license) is reached: that is no reason to leave
/// it for another, which would let anyone the first refuses in.
#[derive(Debug)]
pub struct Fallback {
    timing: Timing,
    /// Since when its relay has not let the host in.
    down_since: Option<Instant>,
    /// Away from the first: when it next looks at the first.
    next_check: Option<Instant>,
    /// Looks in a row that found the first reachable.
    oks: u32,
}

impl Fallback {
    pub fn new(timing: Timing) -> Self {
        Fallback { timing, down_since: None, next_check: None, oks: 0 }
    }

    /// Its relay makes `state` of the host at `now`. True: it has been out of reach for
    /// `down_for`, time to see whether another of ours lets the host in (and, if none does,
    /// to wait as long again).
    pub fn out_of_reach(&mut self, now: Instant, state: Reach) -> bool {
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

    /// Away from the first: true when it is time to look at the first.
    pub fn check_due(&mut self, now: Instant) -> bool {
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

    /// A new endpoint (another network, or a move): its relay gives it its full time. The
    /// looks back at the first go on.
    pub fn new_endpoint(&mut self) {
        self.down_since = None;
    }

    /// On another relay: everything starts over (a new endpoint comes with it).
    pub fn moved(&mut self) {
        *self = Fallback::new(self.timing);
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
    let ours = mau_core::is_default_relay(relay) && std::env::var_os("MAU_RELAY_URL").is_none();
    if ours && relay.token.is_none() && mau_core::our_token().is_none() {
        eprintln!("This build has no token for Mau's relay, so phones cannot reach the host there: pick a relay of your own with `mau relay set <address> [--token T]`.");
    }
}

/// `relay` written out for people: its address, or for ours each of theirs.
pub fn describe(relay: &Relay) -> String {
    if !mau_core::is_default_relay(relay) {
        return relay.url.clone();
    }
    let ours: Vec<String> = mau_core::our_relays().into_iter().map(|r| r.url).collect();
    match ours.as_slice() {
        [first] => format!("{first} (Mau's own)"),
        [first, rest @ ..] => format!("Mau's own ({first}, or {} while that is out of reach)", rest.join(", then ")),
        [] => relay.url.clone(),
    }
}

/// The first of `relays` that lets the host in with `secret` (each looked at for up to
/// `RELAY_CHECK`).
pub async fn first_letting_in(relays: &[Relay], secret: &iroh::SecretKey) -> Option<Relay> {
    for r in relays {
        if mau_core::reach_relay(r, Some(secret.clone()), mau_core::RELAY_CHECK).await == Reach::In {
            return Some(r.clone());
        }
    }
    None
}

/// The first of `relays` that lets a stranger in (each checked for up to `RELAY_CHECK`).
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
        let (one, two, three) = (relay("http://127.0.0.1:1/"), relay("http://127.0.0.1:2/"), relay("http://127.0.0.1:3/"));
        let ours = Ours::fixed(vec![one.clone(), two.clone()], Timing::default());
        assert!(ours.contains(&relay("http://127.0.0.1:2")));
        assert!(ours.same_place(&ours.first(), &two));
        assert!(!ours.same_place(&ours.first(), &relay("https://relay.example.com/")));
        // A new list: one that left it is ours still (the host leaves it), but no longer listed.
        ours.set(vec![three.clone(), one.clone()]);
        assert_eq!(ours.first(), three);
        assert!(ours.contains(&two) && !ours.is_listed(&two));
        assert!(ours.same_place(&two, &three));
        // Our list: each ours, and kept as no file.
        let listed = Ours::listed();
        assert!(listed.contains(&relay(mau_core::RELAY_FALLBACK_URL)));
        assert_eq!(listed.list(), mau_core::our_relays());
        let d = dir("second");
        save(&d, Some(&listed.list()[1])).unwrap();
        assert!(!file(&d).exists());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_host_leaves_the_first_only_after_it_is_out_of_reach_for_a_while() {
        let t = Timing { down_for: Duration::from_secs(30), check_back: Duration::from_secs(60), back_after: 2 };
        let mut f = Fallback::new(t);
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        assert!(!f.out_of_reach(at(0), Reach::In));
        assert!(!f.out_of_reach(at(1), Reach::NoAnswer));
        assert!(!f.out_of_reach(at(20), Reach::NoAnswer));
        // Back in between: the wait starts over.
        assert!(!f.out_of_reach(at(25), Reach::In));
        assert!(!f.out_of_reach(at(26), Reach::NoAnswer));
        assert!(!f.out_of_reach(at(55), Reach::NoAnswer));
        assert!(f.out_of_reach(at(56), Reach::NoAnswer));
        // The second did not let it in either: as long again before the next look.
        assert!(!f.out_of_reach(at(60), Reach::NoAnswer));
        assert!(f.out_of_reach(at(86), Reach::NoAnswer));
        // Turned away is not out of reach.
        let mut f = Fallback::new(t);
        assert!(!f.out_of_reach(at(0), Reach::Denied));
        assert!(!f.out_of_reach(at(100), Reach::Denied));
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
    fn away_from_the_first_its_relay_gets_its_time_too() {
        let t = Timing { down_for: Duration::from_secs(30), check_back: Duration::from_secs(60), back_after: 2 };
        let mut f = Fallback::new(t);
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        // On the second: the looks at the first and the second's own silence count apart.
        assert!(!f.check_due(at(0)));
        assert!(!f.out_of_reach(at(10), Reach::NoAnswer));
        assert!(!f.out_of_reach(at(39), Reach::NoAnswer));
        assert!(f.out_of_reach(at(40), Reach::NoAnswer), "out of reach for 30 s: look at the others");
        assert!(f.check_due(at(60)), "the looks at the first go on");
        assert!(!f.checked(Reach::In));
        // On the third now: all starts over.
        f.moved();
        assert!(!f.check_due(at(61)));
        assert!(!f.out_of_reach(at(61), Reach::NoAnswer));
        assert!(!f.check_due(at(120)));
        assert!(f.check_due(at(121)));
        assert!(!f.checked(Reach::In), "the look before the move does not count");
    }

    #[test]
    fn a_new_endpoint_gets_its_full_time_on_the_first() {
        let t = Timing { down_for: Duration::from_secs(30), check_back: Duration::from_secs(60), back_after: 2 };
        let mut f = Fallback::new(t);
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        // The old endpoint's silence (a dead socket after a network change) does not count.
        assert!(!f.out_of_reach(at(0), Reach::NoAnswer));
        f.new_endpoint();
        assert!(!f.out_of_reach(at(20), Reach::NoAnswer));
        assert!(!f.out_of_reach(at(49), Reach::NoAnswer));
        assert!(f.out_of_reach(at(50), Reach::NoAnswer));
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
