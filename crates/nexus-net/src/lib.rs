//! Hybrid P2P networking layer for NexusMesh.
//!
//! Implemented in Step 2:
//! - iroh QUIC endpoint with NAT hole-punching & DERP/relay fallback (WAN)
//! - mDNS-SD automatic zero-config local discovery (LAN)
//! - Transparent LAN <-> WAN transport switching with live latency & bandwidth telemetry
//! - Authenticated framed P2P protocol (chunk streaming, sync deltas, Quick Drop, clipboard)

pub const ALPN_NEXUS_MESH: &[u8] = b"/nexusmesh/1";
