//! Ed25519 signatures over `channel.json` manifests.
//!
//! The private key (base64 PKCS#8) is a CI secret; the public key (base64, 32 bytes) is
//! compiled into the app, which then refuses unsigned or tampered manifests. Every blob a
//! manifest points at is pinned by SHA-256, so the signature covers the whole update.

use anyhow::{anyhow, bail, Result};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use ring::signature::{Ed25519KeyPair, KeyPair, UnparsedPublicKey, ED25519};

/// New key pair: (private PKCS#8, public key), both base64.
pub fn keygen() -> Result<(String, String)> {
    let rng = ring::rand::SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).map_err(|_| anyhow!("keygen failed"))?;
    let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).map_err(|_| anyhow!("bad key"))?;
    Ok((
        B64.encode(pkcs8.as_ref()),
        B64.encode(pair.public_key().as_ref()),
    ))
}

pub fn sign(private_b64: &str, msg: &[u8]) -> Result<String> {
    let pkcs8 = B64.decode(private_b64.trim())?;
    let pair = Ed25519KeyPair::from_pkcs8(&pkcs8).map_err(|_| anyhow!("invalid signing key"))?;
    Ok(B64.encode(pair.sign(msg).as_ref()))
}

pub fn public_key(private_b64: &str) -> Result<String> {
    let pkcs8 = B64.decode(private_b64.trim())?;
    let pair = Ed25519KeyPair::from_pkcs8(&pkcs8).map_err(|_| anyhow!("invalid signing key"))?;
    Ok(B64.encode(pair.public_key().as_ref()))
}

pub fn verify(public_b64: &str, msg: &[u8], sig_b64: &str) -> Result<()> {
    let pk = B64.decode(public_b64.trim())?;
    if pk.len() != 32 {
        bail!("invalid update public key");
    }
    let sig = B64.decode(sig_b64.trim())?;
    UnparsedPublicKey::new(&ED25519, pk)
        .verify(msg, &sig)
        .map_err(|_| anyhow!("update manifest signature is invalid"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_verify() {
        let (private, public) = keygen().unwrap();
        assert_eq!(public_key(&private).unwrap(), public);
        let sig = sign(&private, b"manifest").unwrap();
        verify(&public, b"manifest", &sig).unwrap();
        assert!(verify(&public, b"manifest!", &sig).is_err());
        let (_, other) = keygen().unwrap();
        assert!(verify(&other, b"manifest", &sig).is_err());
    }
}
