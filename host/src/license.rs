//! This computer and our relays' license (push/license.go). On our relays the host names its
//! paired phones to our push server, signed with its own key: if the host is licensed, they join
//! its license, so a phone paired with a licensed computer gets in (an Android phone has no
//! purchase of its own). Only the host can speak for itself, so knowing its id (no secret) gets
//! nobody in. It does so a little after it starts, whenever its phones change, and hourly.
//! `mau license` does it at once and says where the computer stands.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::Result;
use iroh::SecretKey;
use mau_core::license::Standing;

use crate::{pairing::Pairing, relay};

/// How often the host looks whether its phones changed.
const CHECK: Duration = Duration::from_secs(60);
/// How often it names them anyway: a license given to it meanwhile reaches its phones.
const EVERY: Duration = Duration::from_secs(3600);
/// After a request that got no answer.
const RETRY: Duration = Duration::from_secs(10 * 60);

/// The server's license address: next to the push server the host uses (`MAU_PUSH_URL` in
/// tests), else ours.
pub fn url() -> String {
    url_beside(std::env::var("MAU_PUSH_URL").ok())
}

fn url_beside(push: Option<String>) -> String {
    match push {
        Some(push) if push.ends_with("/send") => format!("{}/license", push.trim_end_matches("/send")),
        _ => mau_core::license::url(),
    }
}

/// The phones to name: the ones seen most lately first, as many as a request takes.
fn phones(pairing: &Pairing) -> Vec<String> {
    let mut all = pairing.phones();
    all.sort_by_key(|p| std::cmp::Reverse(p.last_ms.unwrap_or(p.paired_ms)));
    let mut ids: Vec<String> = all.into_iter().map(|p| p.id).take(mau_core::license::MOST_NAMED).collect();
    ids.sort();
    ids
}

/// Names this computer's phones and returns where it stands.
pub async fn ask(key: &SecretKey, pairing: &Pairing) -> Result<Standing> {
    mau_core::license::ask(&url(), key, &[], &phones(pairing)).await
}

/// Keeps the server told of this computer's phones while it is on our relays (see the module).
pub async fn keep(key: SecretKey, config: PathBuf, pairing: Arc<Pairing>) {
    // The phones last named, when to name them again anyway, and no sooner than when (after a
    // request that got no answer).
    let mut told: Option<Vec<String>> = None;
    let (mut next, mut not_before) = (Instant::now(), Instant::now());
    let mut last: Option<String> = None;
    loop {
        tokio::time::sleep(CHECK).await;
        if !on_ours(&config) || Instant::now() < not_before {
            continue;
        }
        let now = phones(&pairing);
        if told.as_ref() == Some(&now) && Instant::now() < next {
            continue;
        }
        match mau_core::license::ask(&url(), &key, &[], &now).await {
            Ok(standing) => {
                let said = describe(&standing, unix_now());
                if last.as_ref() != Some(&said) {
                    eprintln!("license: {said}");
                    last = Some(said);
                }
                told = Some(now);
                next = Instant::now() + EVERY;
            }
            Err(e) => {
                eprintln!("license: no answer from the server: {e:#}");
                not_before = Instant::now() + RETRY;
            }
        }
    }
}

/// Whether the host is on our relays, and so known to our server: not on one of the person's own,
/// nor on a local relay standing in for ours (`MAU_RELAY_URL`, tests and development) unless a
/// push server is named for it too (`MAU_PUSH_URL`).
fn on_ours(config: &Path) -> bool {
    relay::load(config).is_none() && (std::env::var_os("MAU_RELAY_URL").is_none() || std::env::var_os("MAU_PUSH_URL").is_some())
}

fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64
}

/// Where the computer stands, in a sentence.
pub fn describe(s: &Standing, now: i64) -> String {
    if s.licensed {
        return if s.until > 0 { format!("licensed until {}", day(s.until - 1)) } else { "licensed".into() };
    }
    if s.trial_ends == 0 {
        return "free for 14 days from its first connection to our relay".into();
    }
    let left = s.trial_ends - now;
    if left > 0 {
        let days = (left + 86_399) / 86_400;
        return format!("free trial, {days} day{} left", if days == 1 { "" } else { "s" });
    }
    if s.enforced { "refused: the free trial is over".into() } else { "the free trial is over (not enforced yet)".into() }
}

/// A Unix time as a UTC date.
fn day(t: i64) -> String {
    // Days since 1970 to a civil date (Howard Hinnant's algorithm).
    let z = t.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// `mau license`: this computer's id and where it stands; on our relays it names its phones
/// first, so a license given to it reaches them at once.
pub async fn command(key: SecretKey, config: &Path) -> Result<()> {
    println!("This computer: {}", key.public());
    if let Some(own) = relay::load(config) {
        println!("Mau relay: not used, this computer is on its own relay ({}).", relay::describe(&own));
        return Ok(());
    }
    let pairing = Pairing::new(config.to_path_buf());
    let standing = ask(&key, &pairing).await.map_err(|e| anyhow::anyhow!("our server didn't answer: {e:#}"))?;
    println!("Mau relay: {}.", describe(&standing, unix_now()));
    if !standing.licensed && standing.trial_ends != 0 && standing.trial_ends <= unix_now() {
        println!("A phone paired with this computer that has a license brings it in; your own relay is free (`mau relay set`).");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standings_in_words() {
        let now = 1_800_000_000;
        let s = |licensed, trial_ends, enforced, until| Standing { licensed, trial_ends, enforced, until, reason: None };
        assert_eq!(describe(&s(true, 0, true, 0), now), "licensed");
        // A grant through 2027-01-31 ends at the start of the next day.
        assert_eq!(describe(&s(true, 0, true, 1_801_440_000), now), "licensed until 2027-01-31");
        assert_eq!(describe(&s(false, 0, true, 0), now), "free for 14 days from its first connection to our relay");
        assert_eq!(describe(&s(false, now + 9 * 86_400 - 60, true, 0), now), "free trial, 9 days left");
        assert_eq!(describe(&s(false, now + 3600, true, 0), now), "free trial, 1 day left");
        assert_eq!(describe(&s(false, now - 1, true, 0), now), "refused: the free trial is over");
        assert_eq!(describe(&s(false, now - 1, false, 0), now), "the free trial is over (not enforced yet)");
    }

    #[test]
    fn dates() {
        assert_eq!(day(0), "1970-01-01");
        assert_eq!(day(1_801_439_999), "2027-01-31");
        assert_eq!(day(951_782_400), "2000-02-29");
    }

    #[test]
    fn the_license_is_asked_next_to_the_push_server() {
        assert_eq!(url_beside(Some("http://127.0.0.1:9/mau-push/v1/send".into())), "http://127.0.0.1:9/mau-push/v1/license");
        assert_eq!(url_beside(None), "https://relay.driftstatic.com/mau-push/v1/license");
    }

    #[test]
    fn the_phones_seen_most_lately_are_named() {
        let dir = std::env::temp_dir().join(format!("mau-license-phones-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = Pairing::new(dir.clone());
        let list: Vec<crate::pairing::Phone> = (0..20)
            .map(|i| crate::pairing::Phone { id: format!("{i:064x}"), paired_ms: i, seen: true, last_ms: Some(1000 + i) })
            .collect();
        std::fs::write(dir.join("phones.json"), serde_json::to_vec(&list).unwrap()).unwrap();
        let named = phones(&p);
        assert_eq!(named.len(), mau_core::license::MOST_NAMED);
        assert!(!named.contains(&format!("{:064x}", 0)) && named.contains(&format!("{:064x}", 19)));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
