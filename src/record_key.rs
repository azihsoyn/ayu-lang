//! The key that encrypts sealed answers in a recording (SPEC §12.8,
//! "Secrets"): `AYU_RECORD_KEY_FILE` names a file that holds 32 random
//! bytes as 64 hex digits, readable by its owner only. With it, a recording
//! keeps each sealed answer encrypted (AES-256-GCM, bound to the call's
//! name) beside its fingerprint, and a replay with the same key gives the
//! program the answer back. Without it, only the fingerprint is kept.
//!
//! The key never goes into the recording: what does is an id, the first 16
//! hex digits of a SHA-256 of the key, so that a replay with another key
//! says so rather than failing to decrypt.

use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use aws_lc_rs::rand::{SecureRandom, SystemRandom};

use crate::replay::Outcome;

/// The variable that names the key file.
pub const VAR: &str = "AYU_RECORD_KEY_FILE";

pub struct RecordKey {
    key: LessSafeKey,
    /// What a recording names the key by.
    pub id: String,
}

impl RecordKey {
    /// The key `AYU_RECORD_KEY_FILE` names, if it is set.
    pub fn from_env() -> Result<Option<RecordKey>, String> {
        match std::env::var_os(VAR) {
            Some(path) if !path.is_empty() => {
                RecordKey::read(std::path::Path::new(&path)).map(Some)
            }
            _ => Ok(None),
        }
    }

    fn read(path: &std::path::Path) -> Result<RecordKey, String> {
        let at = |why: &str| format!("{VAR}={}: {why}", path.display());
        let meta = std::fs::metadata(path).map_err(|e| at(&e.to_string()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o077 != 0 {
                return Err(at(
                    "the key file may be read by others; make it readable by its owner only (chmod 600)",
                ));
            }
        }
        let _ = meta;
        let text = std::fs::read_to_string(path).map_err(|e| at(&e.to_string()))?;
        let bytes = unhex(text.trim())
            .filter(|b| b.len() == 32)
            .ok_or_else(|| at("a key is 32 bytes as 64 hex digits (`openssl rand -hex 32`)"))?;
        RecordKey::new(&bytes).map_err(|_| at("not a key"))
    }

    fn new(bytes: &[u8]) -> Result<RecordKey, ()> {
        let unbound = UnboundKey::new(&AES_256_GCM, bytes).map_err(|_| ())?;
        let mut named = b"ayu-record-key\n".to_vec();
        named.extend_from_slice(bytes);
        Ok(RecordKey {
            key: LessSafeKey::new(unbound),
            id: crate::replay::sha256(&named)[..16].to_string(),
        })
    }

    /// `o`, encrypted for the answer of a call named `call`: a fresh
    /// nonce, then the ciphertext with its tag.
    pub fn seal(&self, call: &str, o: &Outcome) -> Vec<u8> {
        let mut nonce = [0u8; NONCE_LEN];
        SystemRandom::new()
            .fill(&mut nonce)
            .expect("the system's random numbers");
        let mut data = encode(o);
        self.key
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(call.as_bytes()),
                &mut data,
            )
            .expect("an answer fits");
        let mut out = nonce.to_vec();
        out.extend_from_slice(&data);
        out
    }

    /// The answer [`RecordKey::seal`] encrypted, if this key encrypted it
    /// for a call named `call`.
    pub fn open(&self, call: &str, sealed: &[u8]) -> Option<Outcome> {
        if sealed.len() < NONCE_LEN {
            return None;
        }
        let (nonce, rest) = sealed.split_at(NONCE_LEN);
        let nonce = Nonce::try_assume_unique_for_key(nonce).ok()?;
        let mut data = rest.to_vec();
        let plain = self
            .key
            .open_in_place(nonce, Aad::from(call.as_bytes()), &mut data)
            .ok()?;
        decode(plain)
    }
}

/// An outcome as bytes: `ret` (8, little-endian), whether there is an error
/// (1), the error's length (4) and text, then the bytes.
fn encode(o: &Outcome) -> Vec<u8> {
    let mut out = o.ret.to_le_bytes().to_vec();
    match &o.error {
        Some(e) => {
            out.push(1);
            out.extend_from_slice(&(e.len() as u32).to_le_bytes());
            out.extend_from_slice(e.as_bytes());
        }
        None => out.push(0),
    }
    out.extend_from_slice(&o.bytes);
    out
}

fn decode(b: &[u8]) -> Option<Outcome> {
    let ret = i64::from_le_bytes(b.get(..8)?.try_into().ok()?);
    let (error, rest) = match *b.get(8)? {
        0 => (None, &b[9..]),
        1 => {
            let n = u32::from_le_bytes(b.get(9..13)?.try_into().ok()?) as usize;
            let text = std::str::from_utf8(b.get(13..13 + n)?).ok()?;
            (Some(text.to_string()), &b[13 + n..])
        }
        _ => return None,
    };
    Some(Outcome {
        ret,
        bytes: rest.to_vec(),
        error,
    })
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_opens_with_its_key_and_call_only() {
        let key = RecordKey::new(&[7; 32]).unwrap();
        let other = RecordKey::new(&[8; 32]).unwrap();
        assert_ne!(key.id, other.id);
        let o = Outcome {
            ret: 5,
            bytes: b"tokyo".to_vec(),
            error: None,
        };
        let sealed = key.seal("env.lookup", &o);
        assert!(!sealed.windows(5).any(|w| w == b"tokyo"));
        assert_eq!(key.open("env.lookup", &sealed), Some(o.clone()));
        assert_eq!(key.open("fs.read", &sealed), None);
        assert_eq!(other.open("env.lookup", &sealed), None);
        // Two seals of one answer differ (a fresh nonce each).
        assert_ne!(key.seal("env.lookup", &o), sealed);
        let failed = Outcome {
            ret: -1,
            bytes: Vec::new(),
            error: Some("not found".into()),
        };
        assert_eq!(key.open("x", &key.seal("x", &failed)), Some(failed));
    }
}
