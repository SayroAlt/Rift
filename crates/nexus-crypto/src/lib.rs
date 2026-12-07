//! Zero-Trust Cryptography & BLAKE3 Chunking for Rift (NexusMesh).
//!
//! Provides:
//! - Persistent Ed25519 node identities (`IdentityKeypair`) shared seamlessly with `iroh` QUIC.
//! - End-to-End Authenticated Encryption (`E2eeCipher`) using `XChaCha20-Poly1305` + `HKDF-SHA256`.
//! - Zero-Config Pairing tickets (`rift://pair/...`) with 6-digit ephemeral PIN verification.
//! - High-speed `BLAKE3` content-addressed chunking and integrity verification.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use hkdf::Hkdf;
use nexus_core::{NexusError, NexusResult};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::io::Read;
use std::path::Path;
use zeroize::Zeroize;

/// Size of an XChaCha20-Poly1305 extended nonce (192 bits).
pub const XCHACHA_NONCE_LEN: usize = 24;

/// Persistent Ed25519 root identity of a Rift node.
#[derive(Clone)]
pub struct IdentityKeypair {
    signing_key: SigningKey,
}

impl std::fmt::Debug for IdentityKeypair {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IdentityKeypair")
            .field("node_id", &self.node_id())
            .finish()
    }
}

impl IdentityKeypair {
    /// Generates a fresh cryptographically secure Ed25519 keypair.
    pub fn generate() -> Self {
        let mut bytes = [0u8; 32];
        OsRng.fill_bytes(&mut bytes);
        let signing_key = SigningKey::from_bytes(&bytes);
        bytes.zeroize();
        Self { signing_key }
    }

    /// Reconstructs an identity from 32 raw secret bytes.
    pub fn from_secret_bytes(bytes: [u8; 32]) -> Self {
        Self {
            signing_key: SigningKey::from_bytes(&bytes),
        }
    }

    /// Returns the raw 32-byte secret scalar (used to derive the matching `iroh::SecretKey`).
    pub fn secret_bytes(&self) -> [u8; 32] {
        self.signing_key.to_bytes()
    }

    /// Returns the 32-byte Ed25519 public key.
    pub fn public_bytes(&self) -> [u8; 32] {
        self.signing_key.verifying_key().to_bytes()
    }

    /// Canonical hex NodeId (64 lowercase hex characters).
    pub fn node_id(&self) -> String {
        hex::encode(self.public_bytes())
    }

    /// Short human-readable key fingerprint (e.g. `A1B2-C3D4-E5F6`).
    pub fn fingerprint(&self) -> String {
        let h = self.node_id().to_uppercase();
        format!("{}-{}-{}", &h[0..4], &h[4..8], &h[8..12])
    }

    /// Signs arbitrary bytes using Ed25519.
    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.signing_key.sign(message).to_bytes()
    }

    /// Verifies an Ed25519 signature against a 32-byte hex public key.
    pub fn verify_hex(public_key_hex: &str, message: &[u8], sig_bytes: &[u8; 64]) -> NexusResult<()> {
        let raw_pk = hex::decode(public_key_hex)
            .map_err(|e| NexusError::Crypto(format!("invalid public key hex: {e}")))?;
        let pk_arr: [u8; 32] = raw_pk
            .try_into()
            .map_err(|_| NexusError::Crypto("public key must be 32 bytes".into()))?;
        let verifying_key = VerifyingKey::from_bytes(&pk_arr)
            .map_err(|e| NexusError::Crypto(format!("invalid ed25519 public key: {e}")))?;
        let sig = Signature::from_bytes(sig_bytes);
        verifying_key
            .verify(message, &sig)
            .map_err(|_| NexusError::Crypto("ed25519 signature verification failed".into()))
    }

    /// Loads the identity keypair from `data_dir/identity.key`, or generates and persists one.
    pub fn load_or_generate(data_dir: &Path) -> NexusResult<Self> {
        std::fs::create_dir_all(data_dir)?;
        let key_path = data_dir.join("identity.key");
        if key_path.exists() {
            let encoded = std::fs::read_to_string(&key_path)?;
            let raw = hex::decode(encoded.trim())
                .map_err(|e| NexusError::Crypto(format!("corrupt identity.key: {e}")))?;
            let arr: [u8; 32] = raw
                .try_into()
                .map_err(|_| NexusError::Crypto("identity.key must be 32 bytes".into()))?;
            return Ok(Self::from_secret_bytes(arr));
        }

        let kp = Self::generate();
        std::fs::write(&key_path, hex::encode(kp.secret_bytes()))?;
        Ok(kp)
    }
}

/// Authenticated ciphertext produced by `XChaCha20-Poly1305`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncryptedEnvelope {
    pub nonce: [u8; XCHACHA_NONCE_LEN],
    pub ciphertext: Vec<u8>,
}

/// Symmetric E2EE cipher using `XChaCha20-Poly1305` with keys derived via `HKDF-SHA256`.
#[derive(Clone)]
pub struct E2eeCipher {
    key: [u8; 32],
}

impl Drop for E2eeCipher {
    fn drop(&mut self) {
        self.key.zeroize();
    }
}

impl E2eeCipher {
    pub fn from_raw_key(key: [u8; 32]) -> Self {
        Self { key }
    }

    /// Derives a deterministic symmetric session key from a pair of peer public keys + pairing salt.
    pub fn derive_pair_key(
        local_pub: &[u8; 32],
        remote_pub: &[u8; 32],
        context: &[u8],
    ) -> NexusResult<Self> {
        // Order deterministically so both peers derive the exact same key.
        let mut ikm = [0u8; 64];
        if local_pub <= remote_pub {
            ikm[..32].copy_from_slice(local_pub);
            ikm[32..].copy_from_slice(remote_pub);
        } else {
            ikm[..32].copy_from_slice(remote_pub);
            ikm[32..].copy_from_slice(local_pub);
        }

        let hk = Hkdf::<Sha256>::new(Some(b"rift-e2ee-v1-salt"), &ikm);
        let mut okm = [0u8; 32];
        hk.expand(context, &mut okm)
            .map_err(|e| NexusError::Crypto(format!("hkdf expand failed: {e}")))?;
        ikm.zeroize();
        Ok(Self { key: okm })
    }

    /// Encrypts `plaintext` with optional associated authenticated data (`aad`).
    pub fn encrypt(&self, plaintext: &[u8], aad: &[u8]) -> NexusResult<EncryptedEnvelope> {
        let cipher = XChaCha20Poly1305::new_from_slice(&self.key)
            .map_err(|e| NexusError::Crypto(e.to_string()))?;
        let mut nonce_bytes = [0u8; XCHACHA_NONCE_LEN];
        OsRng.fill_bytes(&mut nonce_bytes);
        let nonce = XNonce::from_slice(&nonce_bytes);

        let ciphertext = cipher
            .encrypt(
                nonce,
                Payload {
                    msg: plaintext,
                    aad,
                },
            )
            .map_err(|e| NexusError::Crypto(format!("xchacha20 encrypt failed: {e}")))?;

        Ok(EncryptedEnvelope {
            nonce: nonce_bytes,
            ciphertext,
        })
    }

    /// Decrypts and authenticates an [`EncryptedEnvelope`].
    pub fn decrypt(&self, env: &EncryptedEnvelope, aad: &[u8]) -> NexusResult<Vec<u8>> {
        let cipher = XChaCha20Poly1305::new_from_slice(&self.key)
            .map_err(|e| NexusError::Crypto(e.to_string()))?;
        let nonce = XNonce::from_slice(&env.nonce);

        cipher
            .decrypt(
                nonce,
                Payload {
                    msg: env.ciphertext.as_slice(),
                    aad,
                },
            )
            .map_err(|_| NexusError::Crypto("xchacha20 decryption/authentication failed".into()))
    }
}

/// Compact zero-config pairing payload encoded into `rift://pair/<base64url>` and QR codes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairingTicketPayload {
    /// Target peer's iroh EndpointAddr serialized as JSON (contains EndpointId + LAN IPs + relay URL).
    pub endpoint_addr_json: String,
    /// Human-readable device name.
    pub device_name: String,
    /// 6-digit ephemeral verification code (e.g. "482-910").
    pub code: String,
    /// Unix epoch seconds when this pairing ticket expires.
    pub expires_at_unix: i64,
}

impl PairingTicketPayload {
    /// Generates a cryptographically random 6-digit code formatted as `XXX-XXX`.
    pub fn generate_6digit_code() -> String {
        let mut bytes = [0u8; 4];
        OsRng.fill_bytes(&mut bytes);
        let num = u32::from_le_bytes(bytes) % 1_000_000;
        format!("{:03}-{:03}", num / 1000, num % 1000)
    }

    /// Encodes this ticket as a shareable `rift://pair/...` URI.
    pub fn to_uri(&self) -> NexusResult<String> {
        let json = serde_json::to_vec(self)?;
        Ok(format!("rift://pair/{}", URL_SAFE_NO_PAD.encode(json)))
    }

    /// Decodes a `rift://pair/...` URI (or raw base64url string).
    pub fn from_uri(input: &str) -> NexusResult<Self> {
        let trimmed = input.trim();
        let b64 = trimmed
            .strip_prefix("rift://pair/")
            .or_else(|| trimmed.strip_prefix("nexusmesh://pair/"))
            .unwrap_or(trimmed);
        let raw = URL_SAFE_NO_PAD
            .decode(b64)
            .map_err(|e| NexusError::PairingFailed(format!("invalid pairing ticket encoding: {e}")))?;
        let payload: Self = serde_json::from_slice(&raw)
            .map_err(|e| NexusError::PairingFailed(format!("invalid pairing ticket JSON: {e}")))?;
        Ok(payload)
    }
}

/// A single content-addressed BLAKE3 file chunk.
#[derive(Debug, Clone)]
pub struct HashedChunk {
    pub index: u64,
    pub offset: u64,
    pub size: usize,
    pub blake3_hash: String,
}

/// Computes a fast BLAKE3 hex digest for a byte slice.
pub fn blake3_hex(data: &[u8]) -> String {
    blake3::hash(data).to_hex().to_string()
}

/// Verifies that `data` matches `expected_hex`.
pub fn verify_blake3(data: &[u8], expected_hex: &str) -> bool {
    blake3_hex(data).eq_ignore_ascii_case(expected_hex)
}

/// Streams a file from disk into fixed-size BLAKE3 chunks, returning `(root_hash, total_bytes, chunks)`.
pub fn hash_file_chunks(
    path: &Path,
    chunk_size: usize,
) -> NexusResult<(String, u64, Vec<HashedChunk>)> {
    let mut file = std::fs::File::open(path)?;
    let mut root_hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; chunk_size.max(4096)];
    let mut chunks = Vec::new();
    let mut offset = 0u64;
    let mut index = 0u64;

    loop {
        let mut filled = 0;
        while filled < buf.len() {
            let n = file.read(&mut buf[filled..])?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        if filled == 0 {
            break;
        }

        let slice = &buf[..filled];
        root_hasher.update(slice);
        let chunk_hash = blake3::hash(slice).to_hex().to_string();
        chunks.push(HashedChunk {
            index,
            offset,
            size: filled,
            blake3_hash: chunk_hash,
        });

        offset += filled as u64;
        index += 1;
    }

    Ok((root_hasher.finalize().to_hex().to_string(), offset, chunks))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_sign_verify_and_xchacha20_roundtrip() {
        let alice = IdentityKeypair::generate();
        let bob = IdentityKeypair::generate();

        let msg = b"rift-handshake-challenge";
        let sig = alice.sign(msg);
        IdentityKeypair::verify_hex(&alice.node_id(), msg, &sig).unwrap();
        assert!(IdentityKeypair::verify_hex(&bob.node_id(), msg, &sig).is_err());

        let c1 = E2eeCipher::derive_pair_key(&alice.public_bytes(), &bob.public_bytes(), b"chunk").unwrap();
        let c2 = E2eeCipher::derive_pair_key(&bob.public_bytes(), &alice.public_bytes(), b"chunk").unwrap();

        let env = c1.encrypt(b"secret file bytes", b"file-1:chunk-0").unwrap();
        let plain = c2.decrypt(&env, b"file-1:chunk-0").unwrap();
        assert_eq!(plain, b"secret file bytes");
        assert!(c2.decrypt(&env, b"tampered-aad").is_err());
    }

    #[test]
    fn pairing_ticket_uri_roundtrip() {
        let code = PairingTicketPayload::generate_6digit_code();
        assert_eq!(code.len(), 7);
        let ticket = PairingTicketPayload {
            endpoint_addr_json: r#"{"id":"abc"}"#.into(),
            device_name: "ANGEL".into(),
            code: code.clone(),
            expires_at_unix: 2_000_000_000,
        };
        let uri = ticket.to_uri().unwrap();
        assert!(uri.starts_with("rift://pair/"));
        let decoded = PairingTicketPayload::from_uri(&uri).unwrap();
        assert_eq!(decoded.code, code);
        assert_eq!(decoded.device_name, "ANGEL");
    }
}
