//! Zero-Trust cryptography layer for NexusMesh.
//!
//! Implemented in Step 2:
//! - Local Ed25519 identity keypair management
//! - X25519 Diffie-Hellman & PAKE 6-digit / QR-code pairing handshake
//! - XChaCha20-Poly1305 authenticated end-to-end encryption (E2EE)
//! - Blake3 parallel file chunking & Merkle root verification

pub const PROTOCOL_VERSION: &str = "nexus-crypto/1";
