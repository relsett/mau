//! Which relay this host listens on: ours unless someone picked their own, from the phone
//! (`Request::SetRelay`) or with `mau relay set`. Kept in `relay.json` in the config folder
//! (with its token, so private to this user); no file means ours.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use mau_core::Relay;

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
    let ours = mau_core::relay_address(&relay.url).ok() == mau_core::relay_address(mau_core::RELAY_URL).ok();
    if ours && mau_core::our_token().is_none() {
        eprintln!("This build has no token for Mau's relay, so phones cannot reach the host there: pick a relay of your own with `mau relay set <address> [--token T]`.");
    }
}

/// `relay` written out for people: its address, and whether it is ours.
pub fn describe(relay: &Relay) -> String {
    if mau_core::is_default_relay(relay) { format!("{} (Mau's own)", relay.url) } else { relay.url.clone() }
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
