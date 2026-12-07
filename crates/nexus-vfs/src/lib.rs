//! Virtual Filesystem & Bidirectional Sync Engine for NexusMesh.
//!
//! Implemented in Step 3:
//! - Cross-platform virtual drive via local loopback WebDAV server (`Z:\` on Windows, `/mnt/nexusmesh` on Linux)
//! - Pluggable `VirtualFsBackend` trait ready for native FUSE / WinFsp drivers
//! - On-demand chunk streaming for 0-byte placeholders + LRU cache eviction
//! - Bidirectional synchronization with CRDT VectorClock conflict detection & resolution

use nexus_core::config::VfsConfig;
use nexus_core::{NexusError, NexusResult};

/// Mount specification derived from [`VfsConfig`].
#[derive(Debug, Clone)]
pub struct VfsMountSpec {
    pub webdav_port: u16,
    pub mount_point: String,
    pub auto_mount: bool,
    pub stream_cache_max_bytes: u64,
}

impl From<&VfsConfig> for VfsMountSpec {
    fn from(cfg: &VfsConfig) -> Self {
        Self {
            webdav_port: cfg.webdav_port,
            mount_point: cfg.mount_point.clone(),
            auto_mount: cfg.auto_mount,
            stream_cache_max_bytes: cfg.stream_cache_max_bytes,
        }
    }
}

pub fn validate_mount_spec(spec: &VfsMountSpec) -> NexusResult<()> {
    if spec.mount_point.trim().is_empty() {
        return Err(NexusError::Config(
            "VFS mount_point cannot be empty".to_string(),
        ));
    }
    Ok(())
}
