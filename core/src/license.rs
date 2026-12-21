//! Our relays' license, as our push server keeps it (push/license.go): a device is let in during
//! its 14-day trial, or under a license (a purchase, a grant from us, or the group of a device
//! that has one). A request here is signed with the device's own key, as the host signs its
//! pushes (push/main.go's `signedMessage`), and says where that device stands.
//!
//! A phone names the other devices it is paired with (its other keys, its computers): they join
//! its license if it has one. A host names its paired phones the same way. Naming never
//! licenses the one who names: a phone gets into a computer's group only when the computer, with
//! its key, names it. What leaves the device is public keys only (CONTRIBUTING.md, privacy).

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use iroh::SecretKey;
use serde::{Deserialize, Serialize};

use crate::{MauError, PUSH_URL};

/// The license's path under `PUSH_URL`.
pub const PATH: &str = "/v1/license";
/// As many devices as one request names (push/license.go's maxHostsPerRequest).
pub const MOST_NAMED: usize = 16;

/// Where a device stands with our relays, as the server says.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, uniffi::Record)]
pub struct Standing {
    /// Under a license: in for good, or until `until`.
    pub licensed: bool,
    /// When its trial ends (Unix seconds); 0: it has not connected to our relays yet.
    pub trial_ends: i64,
    /// Whether our relays keep out a device past its trial without a license.
    pub enforced: bool,
    /// When its license ends (Unix seconds); 0: never, or no license.
    #[serde(default)]
    pub until: i64,
    /// Why the request was not taken in full, the standing holding all the same: a refused
    /// purchase ("BadTransaction"), a full license ("TooManyDevices", "SomeHostsLeftOut"), or a
    /// RuStore purchase the server could not check yet ("StoreUnreachable": send it again).
    #[serde(default)]
    pub reason: Option<String>,
}

/// An Android phone's purchase of the license in RuStore, as its Pay SDK gives it: the server
/// checks it with RuStore (push/rustore.go). Sent as `rustore`; servers from before ignore it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, uniffi::Record)]
pub struct RuStorePurchase {
    /// `invoiceId`: what RuStore's API is asked about.
    pub invoice: String,
    /// `purchaseId`: a random UUID only the buyer has, which the invoice must name.
    pub purchase: String,
    /// Made in RuStore's sandbox (a test purchase).
    pub sandbox: bool,
}

#[derive(Deserialize)]
struct Answer {
    #[serde(flatten)]
    standing: Standing,
}

/// What is signed: the method, the path, the time, a nonce and the body's SHA-256
/// (push/main.go's `signedMessage`).
pub fn signed_message(method: &str, path: &str, time: &str, nonce: &str, body: &[u8]) -> Vec<u8> {
    use sha2::Digest;
    format!("mau-push-v1\n{method}\n{path}\n{time}\n{nonce}\n{}", hex(&sha2::Sha256::digest(body))).into_bytes()
}

/// The headers that sign `body` for `url` with `key`.
pub fn signature(key: &SecretKey, url: &str, body: &[u8]) -> Vec<(&'static str, String)> {
    let path = reqwest::Url::parse(url).map(|u| u.path().to_string()).unwrap_or_default();
    let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs().to_string();
    // A fresh key's bytes are as random as anything here.
    let nonce = hex(&SecretKey::generate().to_bytes()[..16]);
    let sig = key.sign(&signed_message("POST", &path, &time, &nonce, body));
    vec![("Mau-Key", hex(key.public().as_bytes())), ("Mau-Time", time), ("Mau-Nonce", nonce), ("Mau-Signature", hex(&sig.to_bytes()))]
}

/// The server's license address: `MAU_LICENSE_URL` (tests), else under `PUSH_URL`.
pub fn url() -> String {
    std::env::var("MAU_LICENSE_URL").unwrap_or_else(|_| format!("{PUSH_URL}{PATH}"))
}

/// Asks where `key`'s device stands, naming the devices paired with it: `hosts` (from a phone:
/// its other keys and its computers) and `phones` (from a computer). Those join its license if
/// it has one. At most `MOST_NAMED` of each go.
pub async fn ask(url: &str, key: &SecretKey, hosts: &[String], phones: &[String]) -> anyhow::Result<Standing> {
    ask_with(url, key, hosts, phones, None).await
}

/// `ask`, with the phone's RuStore purchase: it licenses the phone and the devices named. A
/// refused purchase still answers (unlicensed); RuStore out of the server's reach is no answer.
pub async fn ask_with(url: &str, key: &SecretKey, hosts: &[String], phones: &[String], purchase: Option<&RuStorePurchase>) -> anyhow::Result<Standing> {
    let mut body = serde_json::Map::new();
    if let Some(p) = purchase {
        body.insert("rustore".into(), serde_json::to_value(p)?);
    }
    if !hosts.is_empty() {
        body.insert("hosts".into(), hosts.iter().take(MOST_NAMED).cloned().collect());
    }
    if !phones.is_empty() {
        body.insert("phones".into(), phones.iter().take(MOST_NAMED).cloned().collect());
    }
    let answer: Answer = serde_json::from_slice(&post(url, key, &serde_json::Value::Object(body)).await?)?;
    Ok(answer.standing)
}

/// Takes `key` off the license it is under: the device is throwing it away (forgotten, paired
/// anew), and its place should go to the next. Best effort.
pub async fn release(url: &str, key: &SecretKey) -> anyhow::Result<()> {
    post(url, key, &serde_json::json!({ "release": true })).await.map(|_| ())
}

async fn post(url: &str, key: &SecretKey, body: &serde_json::Value) -> anyhow::Result<Vec<u8>> {
    let bytes = serde_json::to_vec(body)?;
    let mut rb = crate::relays::client()?.post(url).header("content-type", "application/json").timeout(Duration::from_secs(20));
    for (k, v) in signature(key, url, &bytes) {
        rb = rb.header(k, v);
    }
    let resp = rb.body(bytes).send().await?;
    let status = resp.status();
    let body = resp.bytes().await?.to_vec();
    // A refused purchase still says where the device stands; anything else is no answer.
    anyhow::ensure!(status.is_success() || status.as_u16() == 400 || status.as_u16() == 403, "license: {status}");
    Ok(body)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex<const N: usize>(s: &str) -> Option<[u8; N]> {
    let mut out = [0u8; N];
    if s.len() != 2 * N {
        return None;
    }
    for (i, pair) in s.as_bytes().chunks(2).enumerate() {
        out[i] = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

fn key_from_hex(key: &str) -> Result<SecretKey, MauError> {
    unhex::<32>(key).map(|b| SecretKey::from_bytes(&b)).ok_or_else(|| MauError::Failed { message: "not a key".into() })
}

/// The phone's standing with our relays (Android; iOS asks in Swift, with its purchase). `keys`
/// are the phone's keys on our relays (64 hex each), one per computer; `hosts` those computers.
/// Each key in turn signs, naming the computers and the other keys: they join its license if it
/// has one. A license may have come to any of them (the computer it is paired with named it), so
/// the first key that is licensed answers; with none, the first key's standing does. A RuStore
/// `purchase` goes with the first request that is answered; the answer's `reason` says whether
/// the server took it.
#[uniffi::export(async_runtime = "tokio")]
pub async fn relay_license(keys: Vec<String>, hosts: Vec<String>, purchase: Option<RuStorePurchase>) -> Result<Standing, MauError> {
    let keys = keys.iter().map(|k| key_from_hex(k)).collect::<Result<Vec<_>, _>>()?;
    if keys.is_empty() {
        return Err(MauError::Failed { message: "no key".into() });
    }
    let mut first = None;
    let mut purchase = purchase;
    for (i, key) in keys.iter().enumerate() {
        let others = keys.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, k)| hex(k.public().as_bytes()));
        let named = named(hosts.iter().map(|h| h.to_lowercase()).chain(others));
        let Ok(s) = ask_with(&url(), key, &named, &[], purchase.as_ref()).await else { continue };
        // Taken, refused or not checkable yet, the server has had it: the other keys only ask,
        // and the answer that had it is the one that says what became of it.
        if purchase.take().is_some() {
            if s.licensed {
                return Ok(s);
            }
            first = Some(s);
            continue;
        }
        if s.licensed {
            return Ok(s);
        }
        first.get_or_insert(s);
    }
    first.ok_or(MauError::Unreachable)
}

/// The devices to name, each once, in order (the computers first: a request takes `MOST_NAMED`).
fn named(ids: impl Iterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in ids {
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// Takes the phone's `key` (64 hex), which it is throwing away, off its license (see `release`).
#[uniffi::export(async_runtime = "tokio")]
pub async fn release_relay_license(key: String) {
    if let Ok(key) = key_from_hex(&key) {
        let _ = release(&url(), &key).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same message push/main_test.go's TestHostSignatureVector checks, so both sides sign
    /// alike.
    #[test]
    fn signs_as_the_server_checks() {
        assert_eq!(
            String::from_utf8(signed_message("POST", "/mau-push/v1/send", "1800000000", "000102030405060708090a0b0c0d0e0f", b"{}")).unwrap(),
            "mau-push-v1\nPOST\n/mau-push/v1/send\n1800000000\n000102030405060708090a0b0c0d0e0f\n44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a"
        );
        let key = SecretKey::from_bytes(&[7; 32]);
        let headers = signature(&key, "https://relay.example/mau-push/v1/license", b"{}");
        let get = |k: &str| headers.iter().find(|(h, _)| *h == k).map(|(_, v)| v.clone()).unwrap();
        assert_eq!(get("Mau-Key"), hex(key.public().as_bytes()));
        assert_eq!(get("Mau-Nonce").len(), 32);
        let message = signed_message("POST", "/mau-push/v1/license", &get("Mau-Time"), &get("Mau-Nonce"), b"{}");
        let sig = iroh::Signature::from_bytes(&unhex::<64>(&get("Mau-Signature")).unwrap());
        key.public().verify(&message, &sig).expect("the signature verifies");
    }

    /// The answer as the server writes it, with or without the fields added later.
    #[test]
    fn reads_the_servers_answer() {
        let a: Answer = serde_json::from_str(r#"{"ok":true,"licensed":true,"trial_ends":1795000000,"enforced":false,"until":1800000000}"#).unwrap();
        assert_eq!(a.standing, Standing { licensed: true, trial_ends: 1795000000, enforced: false, until: 1800000000, reason: None });
        let b: Answer = serde_json::from_str(r#"{"ok":false,"reason":"BadTransaction","licensed":false,"trial_ends":0,"enforced":true}"#).unwrap();
        assert_eq!((b.standing.until, b.standing.reason.as_deref()), (0, Some("BadTransaction")));
    }

    /// The purchase as push/rustore.go's rustorePurchase reads it.
    #[test]
    fn a_rustore_purchase_goes_as_the_server_reads_it() {
        let p = RuStorePurchase { invoice: "123".into(), purchase: "38746279-3eae".into(), sandbox: true };
        assert_eq!(serde_json::to_value(&p).unwrap(), serde_json::json!({"invoice": "123", "purchase": "38746279-3eae", "sandbox": true}));
    }

    #[test]
    fn each_device_is_named_once_computers_first() {
        let ids = ["c1", "c2", "k1", "c1", "k1"].map(String::from);
        assert_eq!(named(ids.into_iter()), ["c1", "c2", "k1"]);
    }

    #[test]
    fn keys_are_read_from_hex() {
        assert!(key_from_hex(&"ab".repeat(32)).is_ok());
        for bad in ["", "ab", &"zz".repeat(32), &"ab".repeat(33)] {
            assert!(key_from_hex(bad).is_err(), "{bad}");
        }
    }
}
