//! Random ids, hashes and how they are written.

use base64::Engine;
use sha2::{Digest, Sha256};

/// Bytes as lowercase hex digits.
pub fn hex(b: &[u8]) -> String {
    let digit = |x: u8| char::from(b"0123456789abcdef"[usize::from(x)]);
    b.iter().flat_map(|x| [digit(x >> 4), digit(x & 15)]).collect()
}

/// The SHA-256 of `b`, in hex.
pub fn sha256_hex(b: &[u8]) -> String {
    hex(&Sha256::digest(b))
}

/// Bytes in URL-safe base64 without padding (PKCE, tokens).
pub fn base64url(b: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

/// 32 random bytes in URL-safe base64 (a token, a PKCE verifier).
pub fn random_string() -> String {
    base64url(&rand::random::<[u8; 32]>())
}

/// A new PKCE verifier, and its S256 challenge.
pub fn pkce() -> (String, String) {
    let verifier = random_string();
    let challenge = base64url(&Sha256::digest(verifier.as_bytes()));
    (verifier, challenge)
}

/// 16 bytes written as a UUID is ("8-4-4-4-12" hex digits).
pub fn uuid_text(b: &[u8]) -> String {
    let hex = hex(&b[..b.len().min(16)]);
    format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
}

/// A random (version 4) UUID.
pub fn new_uuid() -> String {
    let mut b: [u8; 16] = rand::random();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    uuid_text(&b)
}

/// How a key is named without showing it: the start of its SHA-256.
pub fn key_id(key: &str) -> String {
    hex(&Sha256::digest(key.as_bytes())[..6])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn written_forms() {
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(key_id("abc"), "ba7816bf8f01");
        assert_eq!(uuid_text(&[0xab; 32]), "abababab-abab-abab-abab-abababababab");
        let u = new_uuid();
        assert_eq!((u.len(), &u[14..15]), (36, "4"));
        assert_ne!(u, new_uuid());
    }
}
