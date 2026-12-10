//! End-to-end encryption primitives for The Void (v1 scheme).
//!
//! Per message, the sender generates a fresh ephemeral X25519 keypair, does
//! DH with each recipient's published static public key, runs HKDF-SHA256
//! over the shared secret, and seals the content with ChaCha20-Poly1305
//! under a random 12-byte nonce. Only the intended recipients' private keys
//! can unseal it; the server stores and relays opaque envelopes it cannot
//! read.
//!
//! Known limitations, accepted for v1 (owner-approved 2026-12-10): no
//! forward secrecy or post-compromise security (no ratchet yet — the
//! versioned envelope format leaves room for one); users who have not
//! published a key receive nothing readable; history is only readable by
//! members present when it was sent.

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use chacha20poly1305::{aead::generic_array::GenericArray, aead::Aead, ChaCha20Poly1305, KeyInit};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use x25519_dalek::{EphemeralSecret, PublicKey, SharedSecret, StaticSecret};

/// Domain separation for HKDF.
const HKDF_INFO: &[u8] = b"the-void/v1/x25519-chacha20poly1305";

/// A user's long-lived encryption identity. The public half is published
/// via profile (login/register); the secret half never leaves the device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentityKey {
    /// Base64 X25519 public key (32 bytes).
    pub public_key: String,
    /// Base64 X25519 secret scalar (32 bytes).
    pub secret_key: String,
}

impl IdentityKey {
    pub fn generate() -> Self {
        let secret = StaticSecret::random();
        let public = PublicKey::from(&secret);
        IdentityKey {
            public_key: B64.encode(public.as_bytes()),
            secret_key: B64.encode(secret.to_bytes()),
        }
    }
}

fn decode_n(b64: &str, expected: usize) -> Result<Vec<u8>, String> {
    let bytes = decode_b64(b64)?;
    if bytes.len() != expected {
        return Err(format!("expected {expected} bytes, got {}", bytes.len()));
    }
    Ok(bytes)
}

fn decode_b64(b64: &str) -> Result<Vec<u8>, String> {
    B64.decode(b64.trim()).map_err(|_| "invalid base64 payload".to_string())
}

fn derive_key(shared: &SharedSecret) -> ChaCha20Poly1305 {
    let mut okm = [0u8; 32];
    hkdf::Hkdf::<sha2::Sha256>::new(None, shared.as_bytes())
        .expand(HKDF_INFO, &mut okm)
        .expect("32-byte HKDF output is within the expand limit");
    ChaCha20Poly1305::new_from_slice(&okm).expect("32 bytes is a valid ChaCha20Poly1305 key")
}

/// Seal `plaintext` for the recipient whose public key is `recipient_public_b64`.
/// Returns a JSON envelope `{"e": ephemeral_pub, "n": nonce, "c": ciphertext}`.
pub fn seal(recipient_public_b64: &str, plaintext: &str) -> Result<String, String> {
    let mut pub_bytes = [0u8; 32];
    pub_bytes.copy_from_slice(&decode_n(recipient_public_b64, 32)?);
    let recipient = PublicKey::from(pub_bytes);

    let eph = EphemeralSecret::random();
    let eph_pub = PublicKey::from(&eph);
    let cipher = derive_key(&eph.diffie_hellman(&recipient));

    let mut nonce = [0u8; 12];
    rand::rngs::OsRng.fill_bytes(&mut nonce);
    let ciphertext = cipher
        .encrypt(
            &GenericArray::clone_from_slice(&nonce),
            plaintext.as_bytes(),
        )
        .map_err(|_| "encryption failed".to_string())?;

    Ok(serde_json::json!({
        "e": B64.encode(eph_pub.as_bytes()),
        "n": B64.encode(nonce),
        "c": B64.encode(&ciphertext),
    })
    .to_string())
}

/// Open an envelope produced by [`seal`] with the recipient's secret key.
pub fn open(envelope: &str, recipient_secret_b64: &str) -> Result<String, String> {
    let value: serde_json::Value =
        serde_json::from_str(envelope).map_err(|_| "malformed envelope".to_string())?;
    let field = |key: &str| {
        value
            .get(key)
            .and_then(|v| v.as_str())
            .ok_or_else(|| format!("envelope missing field '{key}'"))
            .map(str::to_string)
    };
    let mut eph_bytes = [0u8; 32];
    eph_bytes.copy_from_slice(&decode_n(&field("e")?, 32)?);
    let nonce = decode_n(&field("n")?, 12)?;
    // Ciphertext length is data-dependent (plaintext + 16-byte tag).
    let ciphertext = decode_b64(&field("c")?)?;

    let mut secret_bytes = [0u8; 32];
    secret_bytes.copy_from_slice(&decode_n(recipient_secret_b64, 32)?);
    let secret = StaticSecret::from(secret_bytes);

    let plaintext = derive_key(&secret.diffie_hellman(&PublicKey::from(eph_bytes)))
        .decrypt(
            &GenericArray::clone_from_slice(&nonce),
            ciphertext.as_slice(),
        )
        .map_err(|_| "decryption failed (wrong key or tampered message)".to_string())?;
    String::from_utf8(plaintext).map_err(|_| "decrypted content was not valid UTF-8".to_string())
}

/// Encrypt `plaintext` for every recipient that has a published key, plus
/// the sender themself (so echoed deliveries decrypt on this device too).
/// Returns a JSON object mapping user_id -> envelope. Recipients without a
/// key are skipped: they will not see the message until they publish one.
pub fn encrypt_for_members(
    plaintext: &str,
    recipients: &[(i64, Option<String>)],
    self_id: i64,
    self_public_b64: &str,
) -> Result<String, String> {
    let mut targets: Vec<(i64, String)> = Vec::new();
    for (uid, pubkey) in recipients {
        if *uid != self_id {
            if let Some(pk) = pubkey {
                targets.push((*uid, pk.clone()));
            }
        }
    }
    targets.push((self_id, self_public_b64.to_string()));

    let mut map = serde_json::Map::new();
    for (uid, pk) in &targets {
        map.insert(
            uid.to_string(),
            serde_json::Value::String(seal(pk, plaintext)?),
        );
    }
    serde_json::to_string(&serde_json::Value::Object(map))
        .map_err(|e| e.to_string())
}

/// Try to extract this user's entry from an envelope-map `content` and open
/// it. Returns `None` when the content is not an envelope map (legacy
/// plaintext), carries no entry for `self_id`, or fails to decrypt — callers
/// fall back to showing the raw string.
pub fn decrypt_own(content: &str, self_id: i64, secret_b64: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(content).ok()?;
    let envelope = value.get(self_id.to_string())?.as_str()?;
    open(envelope, secret_b64).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_keys_are_32_bytes_base64() {
        let id = IdentityKey::generate();
        assert_eq!(decode_n(&id.public_key, 32).unwrap().len(), 32);
        assert_eq!(decode_n(&id.secret_key, 32).unwrap().len(), 32);
        // Random per generation.
        assert_ne!(IdentityKey::generate().secret_key, id.secret_key);
    }

    #[test]
    fn seal_open_round_trip() {
        let bob = IdentityKey::generate();
        let envelope = seal(&bob.public_key, "hello void").expect("seal");
        assert_ne!(envelope, "hello void", "content must not travel in the clear");
        assert_eq!(open(&envelope, &bob.secret_key).unwrap(), "hello void");
    }

    #[test]
    fn wrong_recipient_cannot_open() {
        let bob = IdentityKey::generate();
        let mallory = IdentityKey::generate();
        let envelope = seal(&bob.public_key, "secret").unwrap();
        assert!(open(&envelope, &mallory.secret_key).is_err());
    }

    #[test]
    fn tampered_ciphertext_fails_authentication() {
        let bob = IdentityKey::generate();
        let mut value: serde_json::Value =
            serde_json::from_str(&seal(&bob.public_key, "secret").unwrap()).unwrap();
        // Flip a bit inside the raw ciphertext bytes, then re-encode.
        let mut ct = B64.decode(value["c"].as_str().unwrap()).expect("valid b64");
        ct[0] ^= 0xFF;
        value["c"] = serde_json::Value::String(B64.encode(&ct));
        assert!(open(&value.to_string(), &bob.secret_key).is_err());
    }

    #[test]
    fn malformed_envelopes_and_keys_error_gracefully() {
        let bob = IdentityKey::generate();
        assert!(open("not json at all", &bob.secret_key).is_err());
        assert!(open(r#"{"e":"x"}"#, &bob.secret_key).is_err());
        assert!(seal("!!!not base64!!!", "hi").is_err());
        // Right alphabet, wrong length.
        assert!(seal(&B64.encode([7u8; 16]), "hi").is_err());
    }

    #[test]
    fn encrypt_for_members_covers_keyed_recipients_and_self() {
        let me = IdentityKey::generate();
        let bob = IdentityKey::generate();
        let carol = IdentityKey::generate();
        let recipients = vec![
            (1, Some(me.public_key.clone())),
            (2, Some(bob.public_key.clone())),
            (3, None), // no published key yet
            (4, Some(carol.public_key.clone())),
        ];
        let content = encrypt_for_members(
            "team sync",
            &recipients,
            1,
            &me.public_key,
        )
        .unwrap();
        let map: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(&content).unwrap();
        assert!(map.contains_key("1"), "self entry present for echo");
        assert!(map.contains_key("2"));
        assert!(map.contains_key("4"));
        assert!(!map.contains_key("3"), "keyless member is skipped");
        assert_eq!(
            decrypt_own(&content, 2, &bob.secret_key).as_deref(),
            Some("team sync")
        );
        assert_eq!(
            decrypt_own(&content, 4, &carol.secret_key).as_deref(),
            Some("team sync")
        );
    }

    #[test]
    fn decrypt_own_returns_none_for_plaintext_and_missing_entries() {
        let me = IdentityKey::generate();
        // Legacy plaintext content is not an envelope map.
        assert!(decrypt_own("just a normal message", 1, &me.secret_key).is_none());
        // An envelope map without my entry yields nothing readable.
        let bob = IdentityKey::generate();
        let map = serde_json::json!({ "2": seal(&bob.public_key, "hi").unwrap() });
        assert!(decrypt_own(&map.to_string(), 1, &me.secret_key).is_none());
    }
}
