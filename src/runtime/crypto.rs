//! `ayu:crypto`: pure functions the host computes (SPEC §6.1, "Signatures").
//! Their results depend on their arguments alone, so they need no
//! capability, and a recording leaves them out: a replay computes them
//! again. A private key goes to aws-lc and nowhere else: not into a
//! recording, a trace or an error message.

use super::Data;
use super::memory::{read_object, with_object, write_bytes};
use anyhow::{Result, anyhow};
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{self, RsaKeyPair, UnparsedPublicKey};
use greent_wasmtime::wasmtime;
use wasmtime::{Caller, Linker};

pub(super) fn link<T: Data>(linker: &mut Linker<T>) -> Result<()> {
    let m = crate::typeck::CRYPTO_MODULE;
    let e = |e: wasmtime::Error| anyhow!("{e}");
    linker
        .func_wrap(
            m,
            "rsa_verify_sha256",
            |mut caller: Caller<'_, T>, key: i32, message: i32, sig: i32| -> i32 {
                let memory = caller.get_export("memory");
                let mut arg = |p: i32| read_object(&mut caller, memory.clone(), p as u32 as i64, 8);
                let (Some(key), Some(message), Some(sig)) = (arg(key), arg(message), arg(sig))
                else {
                    return 0;
                };
                i32::from(verify(&key, &message, &sig))
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "ecdsa_p256_verify_sha256",
            |mut caller: Caller<'_, T>, key: i32, message: i32, sig: i32| -> i32 {
                let memory = caller.get_export("memory");
                let mut arg = |p: i32| read_object(&mut caller, memory.clone(), p as u32 as i64, 8);
                let (Some(key), Some(message), Some(sig)) = (arg(key), arg(message), arg(sig))
                else {
                    return 0;
                };
                i32::from(verify_es256(&key, &message, &sig))
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "rsa_sign",
            |mut caller: Caller<'_, T>, key: i32, message: i32| -> i64 {
                let memory = caller.get_export("memory");
                let mut arg = |p: i32| read_object(&mut caller, memory.clone(), p as u32 as i64, 8);
                let (Some(key), Some(message)) = (arg(key), arg(message)) else {
                    return left(
                        &mut caller,
                        Err("the key or the message could not be read".into()),
                    );
                };
                let signed = sign(&key, &message);
                left(&mut caller, signed)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "crc32_update",
            |mut caller: Caller<'_, T>, c: i64, data: i32, from: i64, to: i64| -> i64 {
                let memory = caller.get_export("memory");
                with_object(&mut caller, memory, data as u32 as i64, 8, |bytes| {
                    crc32_update(c, bytes, from, to)
                })
                .unwrap_or(c)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "crypto_take",
            |mut caller: Caller<'_, T>, buf: i32, n: i32| -> wasmtime::Result<()> {
                let bytes = std::mem::take(&mut caller.data_mut().host().pending);
                let n = (n.max(0) as usize).min(bytes.len());
                let memory = caller.get_export("memory");
                write_bytes(&mut caller, memory, buf as u32 as usize, &bytes[..n])
            },
        )
        .map_err(e)?;
    Ok(())
}

/// Leaves the signature for `crypto_take` (its length is the result), or
/// the error (the result is `-1 - length`).
fn left<T: Data>(caller: &mut Caller<'_, T>, r: Result<Vec<u8>, String>) -> i64 {
    let (ret, bytes) = match r {
        Ok(b) => (b.len() as i64, b),
        Err(e) => (-1 - e.len() as i64, e.into_bytes()),
    };
    caller.data_mut().host().pending = bytes;
    ret
}

/// Whether `sig` is an RSASSA-PKCS1-v1_5 SHA-256 signature of `message`
/// under the PKCS#1 RSAPublicKey `key` (DER) of 2048 to 8192 bits.
pub(crate) fn verify(key: &[u8], message: &[u8], sig: &[u8]) -> bool {
    UnparsedPublicKey::new(&signature::RSA_PKCS1_2048_8192_SHA256, key)
        .verify(message, sig)
        .is_ok()
}

/// Whether `sig` (`r || s`, 64 bytes, as JWS writes it) is an ECDSA P-256
/// SHA-256 signature (ES256) of `message` under `key`, an uncompressed SEC1
/// point (`0x04 || x || y`, 65 bytes). Anything not well formed is false.
pub(crate) fn verify_es256(key: &[u8], message: &[u8], sig: &[u8]) -> bool {
    key.len() == 65
        && key[0] == 4
        && sig.len() == 64
        && UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_FIXED, key)
            .verify(message, sig)
            .is_ok()
}

/// `message` signed with RSASSA-PKCS1-v1_5 SHA-256 under `key`: a PKCS#8
/// PrivateKeyInfo or a PKCS#1 RSAPrivateKey, in DER. The signature does
/// not depend on randomness; aws-lc draws some to blind the computation.
pub(crate) fn sign(key: &[u8], message: &[u8]) -> Result<Vec<u8>, String> {
    let pair = RsaKeyPair::from_pkcs8(key)
        .or_else(|_| RsaKeyPair::from_der(key))
        .map_err(|_| {
            "the key is not an RSA private key in PKCS#8 or PKCS#1 DER, or is shorter than 2048 bits"
                .to_string()
        })?;
    let mut sig = vec![0; pair.public_modulus_len()];
    pair.sign(
        &signature::RSA_PKCS1_SHA256,
        &SystemRandom::new(),
        message,
        &mut sig,
    )
    .map_err(|_| "the message could not be signed".to_string())?;
    Ok(sig)
}

/// `c`, a CRC-32 before its last step (inverted, as std/gzip keeps it),
/// after `bytes[from..to]`, each end clamped to the bytes there are: what
/// std/gzip's loop over a table gives, with the processor's CRC instructions
/// where it has them (crc32fast picks them at run time).
pub(crate) fn crc32_update(c: i64, bytes: &[u8], from: i64, to: i64) -> i64 {
    let len = bytes.len() as i64;
    let from = from.clamp(0, len) as usize;
    let to = to.clamp(0, len) as usize;
    if from >= to {
        return c;
    }
    let mut h = crc32fast::Hasher::new_with_initial(!(c as u32));
    h.update(&bytes[from..to]);
    i64::from(!h.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;
    use aws_lc_rs::encoding::{AsDer, Pkcs8V1Der};
    use aws_lc_rs::rsa::KeySize;
    use aws_lc_rs::signature::KeyPair;

    #[test]
    fn signs_and_verifies() {
        let pair = RsaKeyPair::generate(KeySize::Rsa2048).unwrap();
        let pkcs8: Pkcs8V1Der = pair.as_der().unwrap();
        let public = pair.public_key().as_ref().to_vec();
        let sig = sign(pkcs8.as_ref(), b"hello").unwrap();
        assert_eq!(sig.len(), 256);
        // The same signature again: PKCS#1 v1.5 has no randomness of its own.
        assert_eq!(sign(pkcs8.as_ref(), b"hello").unwrap(), sig);
        assert!(verify(&public, b"hello", &sig));
        assert!(!verify(&public, b"hellp", &sig));
        let mut bad = sig.clone();
        bad[100] ^= 1;
        assert!(!verify(&public, b"hello", &bad));
        assert!(!verify(b"not a key", b"hello", &sig));
        let err = sign(b"\x30\x03secret", b"hello").unwrap_err();
        assert!(!err.contains("secret"), "{err}");
    }
}
