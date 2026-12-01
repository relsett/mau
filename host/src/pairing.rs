//! Which phones may use this Mac. The QR carries a one-time secret that is good for
//! `SECRET_TTL` after it was made; the phone that brings it in time is remembered by its key
//! (`phones.json`) and the secret is replaced at once, so a QR seen later (a screenshot,
//! `pair.svg`) is worth nothing. Every connection starts with `Request::Hello`; anyone else is
//! turned away before any other request. When each phone was last here is kept with it, to
//! within `SEEN_STEP` (`touch`), so that `mau phones` shows the ones long gone.
//!
//! The host and `mau forget` / `mau pair` are separate processes changing the same files:
//! each change holds an flock on `pairing.lock` from reading the files to writing them.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::Mutex,
    time::Duration,
};

use anyhow::Result;
use iroh::EndpointId;
use serde::{Deserialize, Serialize};

/// How long a pairing secret (the QR) is good for after it was made: the code is a key to the
/// Mac until then, so not long.
pub const SECRET_TTL: Duration = Duration::from_secs(3 * 60);

/// How far behind a phone's last-seen time may be: it is written again only once it is that
/// old, so a phone connected all day costs a write an hour, not one per connection.
pub const SEEN_STEP: Duration = Duration::from_secs(60 * 60);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Phone {
    /// The phone's endpoint id (hex).
    pub id: String,
    pub paired_ms: i64,
    /// Whether `mau` has told you about it (`take_unseen`): a code someone else scanned shows
    /// up there. Phones paired before this was kept count as told.
    #[serde(default = "told_before")]
    pub seen: bool,
    /// When it was last connected (ms), to within `SEEN_STEP`. None: not since this was kept.
    /// A host from before ignores it, and drops it when it writes the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_ms: Option<i64>,
}

fn told_before() -> bool {
    true
}

#[derive(Debug)]
pub struct Pairing {
    dir: PathBuf,
    /// Serialises read-modify-write of the files within this process (`FileLock` does
    /// between processes).
    lock: Mutex<()>,
    /// The paired ids and when each was last seen, as last read, with the file they were read
    /// from (`is_paired` runs on every connection and request: it reads the file again only
    /// when it was replaced).
    known: Mutex<Option<(Stamp, HashMap<String, Option<i64>>)>>,
}

/// Which version of `phones.json`: it is always replaced whole (a new inode).
type Stamp = (u64, std::time::SystemTime, u64);

/// An exclusive flock on the pairing files, held until dropped. Blocks while another
/// process (or another `Pairing`) holds it.
struct FileLock(std::fs::File);

impl FileLock {
    fn take(dir: &std::path::Path) -> Result<FileLock> {
        use std::os::{fd::AsRawFd, unix::fs::OpenOptionsExt};
        crate::paths::private_dir(dir)?;
        let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(dir.join("pairing.lock"))?;
        loop {
            // SAFETY: flock only takes the descriptor, which `f` keeps open.
            if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) } == 0 {
                return Ok(FileLock(f));
            }
            let e = std::io::Error::last_os_error();
            if e.kind() != std::io::ErrorKind::Interrupted {
                return Err(e.into());
            }
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        // SAFETY: as in `take`; closing the file would release it as well.
        unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
    }
}

impl Pairing {
    pub fn new(dir: PathBuf) -> Self {
        Pairing { dir, lock: Mutex::new(()), known: Mutex::new(None) }
    }

    fn secret_path(&self) -> PathBuf {
        self.dir.join("pair-secret")
    }

    fn phones_path(&self) -> PathBuf {
        self.dir.join("phones.json")
    }

    /// The secret the next QR carries: the current one while it is good, else a new one.
    #[cfg(test)]
    pub fn secret(&self) -> Result<String> {
        let _g = self.lock.lock().unwrap();
        let _f = FileLock::take(&self.dir)?;
        match self.current_locked() {
            Some(s) => Ok(s),
            None => self.renew_locked(),
        }
    }

    /// A new secret, good for the whole `SECRET_TTL` (for a QR about to be shown).
    pub fn renew(&self) -> Result<String> {
        let _g = self.lock.lock().unwrap();
        let _f = FileLock::take(&self.dir)?;
        self.renew_locked()
    }

    /// The current secret, if there is one and it has not expired (its file's mtime is when
    /// it was made).
    fn current_locked(&self) -> Option<String> {
        let path = self.secret_path();
        let made = std::fs::metadata(&path).and_then(|m| m.modified()).ok()?;
        // A clock set back makes `elapsed` fail: treat that as expired too.
        if made.elapsed().map_or(true, |age| age > SECRET_TTL) {
            return None;
        }
        let s = std::fs::read_to_string(path).ok()?;
        let s = s.trim();
        (s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())).then(|| s.to_string())
    }

    fn renew_locked(&self) -> Result<String> {
        let mut bytes = [0u8; 16];
        crate::getrandom(&mut bytes)?;
        let s: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        crate::write_private(&self.secret_path(), s.as_bytes())?;
        Ok(s)
    }

    pub fn phones(&self) -> Vec<Phone> {
        std::fs::read(self.phones_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    fn save(&self, phones: &[Phone]) -> Result<()> {
        crate::write_private(&self.phones_path(), &serde_json::to_vec_pretty(phones)?)
    }

    pub fn is_paired(&self, phone: &EndpointId) -> bool {
        use std::os::unix::fs::MetadataExt;
        let id = phone.to_string();
        let meta = match std::fs::metadata(self.phones_path()) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return false,
            // Out of descriptors, say: what was read last, rather than hang up on everyone.
            Err(_) => return self.known.lock().unwrap().as_ref().is_some_and(|(_, ids)| ids.contains_key(&id)),
        };
        let stamp = (meta.ino(), meta.modified().unwrap_or(std::time::UNIX_EPOCH), meta.len());
        let mut known = self.known.lock().unwrap();
        if known.as_ref().is_none_or(|(s, _)| *s != stamp) {
            let Ok(bytes) = std::fs::read(self.phones_path()) else {
                return known.as_ref().is_some_and(|(_, ids)| ids.contains_key(&id));
            };
            let phones: Vec<Phone> = serde_json::from_slice(&bytes).unwrap_or_default();
            *known = Some((stamp, phones.into_iter().map(|p| (p.id, p.last_ms)).collect()));
        }
        known.as_ref().is_some_and(|(_, ids)| ids.contains_key(&id))
    }

    /// A paired phone is here now: its last-seen time is written if what is kept is more than
    /// `SEEN_STEP` off (or there is none). Otherwise only the file's stamp is looked at.
    pub fn touch(&self, phone: &EndpointId) {
        let id = phone.to_string();
        let now = crate::sessions::now_ms();
        let near = |t: Option<i64>| t.is_some_and(|t| (now - t).abs() < SEEN_STEP.as_millis() as i64);
        if !self.is_paired(phone) || near(self.known.lock().unwrap().as_ref().and_then(|(_, ids)| ids.get(&id).copied().flatten())) {
            return;
        }
        let _g = self.lock.lock().unwrap();
        let _f = match FileLock::take(&self.dir) {
            Ok(f) => f,
            Err(e) => return eprintln!("pairing: {e:#}"),
        };
        let mut phones = self.phones();
        // Forgotten meanwhile, or written by another process just now: nothing to do.
        let Some(p) = phones.iter_mut().find(|p| p.id == id) else { return };
        if near(p.last_ms) {
            return;
        }
        p.last_ms = Some(now);
        if let Err(e) = self.save(&phones) {
            eprintln!("pairing: {e:#}");
        }
    }

    /// A phone opening a connection: known, or bringing the current, unexpired secret (it is
    /// then remembered and the secret replaced).
    pub fn admit(&self, phone: &EndpointId, secret: Option<&str>) -> bool {
        let id = phone.to_string();
        // Known: no change to make, so no lock (the file is replaced whole, never half).
        if self.is_paired(phone) {
            return true;
        }
        let Some(given) = secret else { return false };
        let _g = self.lock.lock().unwrap();
        let _f = match FileLock::take(&self.dir) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("pairing: {e:#}");
                return false;
            }
        };
        let mut phones = self.phones();
        if phones.iter().any(|p| p.id == id) {
            return true;
        }
        let Some(current) = self.current_locked() else { return false };
        if !same(given.as_bytes(), current.as_bytes()) {
            return false;
        }
        let now = crate::sessions::now_ms();
        phones.push(Phone { id, paired_ms: now, seen: false, last_ms: Some(now) });
        if let Err(e) = self.save(&phones) {
            eprintln!("pairing: {e:#}");
            return false;
        }
        if let Err(e) = self.renew_locked() {
            eprintln!("pairing: {e:#}");
        }
        let _ = std::fs::remove_file(self.dir.join("pair.svg"));
        true
    }

    /// The phones paired since `mau` last told you of new ones, now marked as told.
    pub fn take_unseen(&self) -> Result<Vec<Phone>> {
        let _g = self.lock.lock().unwrap();
        let _f = FileLock::take(&self.dir)?;
        let mut phones = self.phones();
        let new: Vec<Phone> = phones.iter().filter(|p| !p.seen).cloned().collect();
        if !new.is_empty() {
            phones.iter_mut().for_each(|p| p.seen = true);
            self.save(&phones)?;
        }
        Ok(new)
    }

    /// Forgets phones whose id starts with `prefix` ("all" forgets every one); returns them.
    pub fn forget(&self, prefix: &str) -> Result<Vec<Phone>> {
        let _g = self.lock.lock().unwrap();
        let _f = FileLock::take(&self.dir)?;
        let (gone, keep): (Vec<_>, Vec<_>) =
            self.phones().into_iter().partition(|p| prefix == "all" || (!prefix.is_empty() && p.id.starts_with(prefix)));
        self.save(&keep)?;
        Ok(gone)
    }
}

/// Compares without stopping at the first difference.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u8) -> EndpointId {
        iroh::SecretKey::from_bytes(&[n; 32]).public()
    }

    #[test]
    fn one_time_secret() {
        let dir = std::env::temp_dir().join(format!("mau-pairing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = Pairing::new(dir.clone());
        let s = p.secret().unwrap();
        assert!(!p.admit(&id(1), None), "no secret, unknown phone");
        assert!(!p.admit(&id(1), Some("00000000000000000000000000000000")), "wrong secret");
        assert!(p.admit(&id(1), Some(&s)), "right secret");
        assert!(p.admit(&id(1), None), "known phone needs no secret");
        assert_ne!(p.secret().unwrap(), s, "secret replaced after use");
        assert!(!p.admit(&id(2), Some(&s)), "used secret admits no one else");
        assert!(p.is_paired(&id(1)) && !p.is_paired(&id(2)));
        let told = p.take_unseen().unwrap();
        assert_eq!(told.iter().map(|p| p.id.clone()).collect::<Vec<_>>(), [id(1).to_string()], "a new phone is told of");
        assert!(p.take_unseen().unwrap().is_empty(), "once");
        assert!(p.admit(&id(1), None) && p.take_unseen().unwrap().is_empty(), "coming back is not new");
        let gone = p.forget(&id(1).to_string()[..8]).unwrap();
        assert_eq!(gone.len(), 1);
        assert!(!p.is_paired(&id(1)) && !p.admit(&id(1), None), "forgotten phone is refused");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn phones_from_before_count_as_told() {
        let old: Vec<Phone> = serde_json::from_str(r#"[{"id": "ab", "paired_ms": 1}]"#).unwrap();
        assert!(old[0].seen);
        assert_eq!(old[0].last_ms, None, "never seen since last-seen was kept");
        let text = serde_json::to_string(&old).unwrap();
        assert!(!text.contains("last_ms"), "written as before when there is none: {text}");
    }

    #[test]
    fn last_seen_is_written_once_an_hour() {
        let dir = std::env::temp_dir().join(format!("mau-pairing-seen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = Pairing::new(dir.clone());
        let s = p.secret().unwrap();
        assert!(p.admit(&id(5), Some(&s)));
        let paired = p.phones()[0].last_ms.expect("seen when paired");
        let written = || std::fs::metadata(p.phones_path()).unwrap().modified().unwrap();
        let before = written();
        std::thread::sleep(Duration::from_millis(20));
        p.touch(&id(5));
        assert_eq!(written(), before, "touched again within the hour: no write");
        assert_eq!(p.phones()[0].last_ms, Some(paired));
        // Seen last two hours ago (written by another process, say): the next touch writes.
        let mut phones = p.phones();
        phones[0].last_ms = Some(paired - 2 * SEEN_STEP.as_millis() as i64);
        p.save(&phones).unwrap();
        p.touch(&id(5));
        assert!(p.phones()[0].last_ms.unwrap() >= paired, "an old last-seen time not renewed");
        // A phone from before has none: written at once. A stranger is not added.
        phones = p.phones();
        phones[0].last_ms = None;
        p.save(&phones).unwrap();
        p.touch(&id(5));
        assert!(p.phones()[0].last_ms.is_some());
        p.touch(&id(6));
        assert_eq!(p.phones().len(), 1, "touching an unpaired phone pairs it");
        // A forgotten phone stays forgotten.
        p.forget("all").unwrap();
        p.touch(&id(5));
        assert!(p.phones().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn another_process_waits_for_the_lock() {
        let dir = std::env::temp_dir().join(format!("mau-pairing-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let host = Pairing::new(dir.clone());
        let s = host.secret().unwrap();
        // `mau forget` holds the lock (a lock of its own file, as another process's would be).
        let held = FileLock::take(&dir).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let admitting = std::thread::spawn({
            let dir = dir.clone();
            move || {
                let r = Pairing::new(dir).admit(&id(4), Some(&s));
                tx.send(()).unwrap();
                r
            }
        });
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err(), "waits while the lock is held");
        drop(held);
        assert!(admitting.join().unwrap(), "then pairs");
        assert!(host.is_paired(&id(4)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn secret_expires() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("mau-pairing-ttl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = Pairing::new(dir.clone());
        let s = p.secret().unwrap();
        assert_eq!(p.secret().unwrap(), s, "still good");
        let mode = std::fs::metadata(p.secret_path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        // Made a minute too long ago: nobody gets in with it, and the next QR has a new one.
        let old = std::time::SystemTime::now() - SECRET_TTL - Duration::from_secs(60);
        std::fs::File::options().write(true).open(p.secret_path()).unwrap().set_modified(old).unwrap();
        assert!(!p.admit(&id(3), Some(&s)), "expired secret");
        assert!(!p.is_paired(&id(3)));
        let fresh = p.secret().unwrap();
        assert_ne!(fresh, s, "renewed once expired");
        assert!(p.admit(&id(3), Some(&fresh)));
        assert_ne!(p.renew().unwrap(), p.renew().unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
