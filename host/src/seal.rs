//! What the Mac pushes is sealed with the phone's push key (AES-256-GCM): the push relay and
//! Apple carry only ciphertext. The phone's notification extension and Live Activity widget
//! open it (ios/Crypt/PushKey.swift). Format: base64 of nonce (12) | ciphertext | tag (16),
//! which is CryptoKit's `AES.GCM.SealedBox.combined`.

use aes_gcm::{Aes256Gcm, KeyInit, Nonce, aead::Aead};
use base64::Engine;

/// `key`: 32 bytes as hex. None if the key is malformed.
pub fn seal(key: &str, plain: &[u8]) -> Option<String> {
    let key = crate::decode_hex(key.trim())?;
    let cipher = Aes256Gcm::new_from_slice(&key).ok()?;
    let mut nonce = [0u8; 12];
    crate::getrandom(&mut nonce).ok()?;
    let sealed = cipher.encrypt(Nonce::from_slice(&nonce), plain).ok()?;
    let mut out = nonce.to_vec();
    out.extend(sealed);
    Some(base64::engine::general_purpose::STANDARD.encode(out))
}

/// A string for the Live Activity: "e:" and the sealed text, or "" without a key.
pub fn seal_text(key: Option<&str>, text: &str) -> String {
    key.and_then(|k| seal(k, text.as_bytes())).map(|s| format!("e:{s}")).unwrap_or_default()
}

#[cfg(test)]
pub fn open(key: &str, sealed: &str) -> Option<Vec<u8>> {
    let key = crate::decode_hex(key)?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(sealed).ok()?;
    let (nonce, rest) = bytes.split_at_checked(12)?;
    Aes256Gcm::new_from_slice(&key).ok()?.decrypt(Nonce::from_slice(nonce), rest).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let key = "11".repeat(32);
        let a = seal(&key, b"hello").unwrap();
        assert_ne!(a, seal(&key, b"hello").unwrap(), "a fresh nonce every time");
        assert_eq!(open(&key, &a).unwrap(), b"hello");
        assert!(open(&"22".repeat(32), &a).is_none(), "another key opens nothing");
        assert!(seal("short", b"x").is_none());
        assert_eq!(seal_text(None, "secret title"), "");
        assert!(seal_text(Some(&key), "t").starts_with("e:"));
    }
}

