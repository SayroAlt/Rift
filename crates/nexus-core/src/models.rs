use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Default Blake3 chunk size: 1 MiB (optimal balance between dedup granularity & streaming latency).
pub const DEFAULT_CHUNK_SIZE: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceType {
    DesktopWindows,
    DesktopLinux,
    MobileIos,
    MobileAndroid,
}

impl DeviceType {
    pub fn current_os() -> Self {
        #[cfg(target_os = "windows")]
        {
            Self::DesktopWindows
        }
        #[cfg(target_os = "linux")]
        {
            Self::DesktopLinux
        }
        #[cfg(target_os = "ios")]
        {
            Self::MobileIos
        }
        #[cfg(target_os = "android")]
        {
            Self::MobileAndroid
        }
        #[cfg(not(any(
            target_os = "windows",
            target_os = "linux",
            target_os = "ios",
            target_os = "android"
        )))]
        {
            Self::DesktopLinux
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::DesktopWindows => "desktop_windows",
            Self::DesktopLinux => "desktop_linux",
            Self::MobileIos => "mobile_ios",
            Self::MobileAndroid => "mobile_android",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustStatus {
    Pending,
    Trusted,
    Revoked,
}

impl TrustStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Trusted => "trusted",
            Self::Revoked => "revoked",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportKind {
    Lan,
    Wan,
    Relay,
    Offline,
}

impl TransportKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Lan => "lan",
            Self::Wan => "wan",
            Self::Relay => "relay",
            Self::Offline => "offline",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncState {
    /// 0-byte local placeholder streamed on-demand from remote node.
    Placeholder,
    /// Currently being fetched chunk-by-chunk.
    Streaming,
    /// Explicitly pinned for full offline bidirectional availability.
    Pinned,
    /// Fully synchronized locally and remotely.
    Synced,
    /// Concurrent divergent modifications detected.
    Conflict,
    /// Tombstone marker for distributed deletion propagation.
    Deleted,
}

impl SyncState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Placeholder => "placeholder",
            Self::Streaming => "streaming",
            Self::Pinned => "pinned",
            Self::Synced => "synced",
            Self::Conflict => "conflict",
            Self::Deleted => "deleted",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PinPolicy {
    None,
    PinnedOffline,
    AutoOffload,
}

impl PinPolicy {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::PinnedOffline => "pinned_offline",
            Self::AutoOffload => "auto_offload",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferDirection {
    Upload,
    Download,
    QuickDrop,
    AutoOffload,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferStatus {
    Queued,
    Active,
    Paused,
    Completed,
    Failed,
    Cancelled,
}

/// Logical Vector Clock for causal ordering and conflict detection across mesh peers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VectorClock(pub BTreeMap<String, u64>);

impl VectorClock {
    pub fn increment(&mut self, node_id: &str) {
        let counter = self.0.entry(node_id.to_string()).or_insert(0);
        *counter += 1;
    }

    pub fn merge(&mut self, other: &Self) {
        for (node, &ts) in &other.0 {
            let entry = self.0.entry(node.clone()).or_insert(0);
            if ts > *entry {
                *entry = ts;
            }
        }
    }

    /// Returns true if `self` and `other` have concurrent (conflicting) updates.
    pub fn is_concurrent_with(&self, other: &Self) -> bool {
        let mut self_greater = false;
        let mut other_greater = false;

        for (k, &v) in &self.0 {
            let ov = other.0.get(k).copied().unwrap_or(0);
            if v > ov {
                self_greater = true;
            } else if v < ov {
                other_greater = true;
            }
        }
        for (k, &ov) in &other.0 {
            if !self.0.contains_key(k) && ov > 0 {
                other_greater = true;
            }
        }

        self_greater && other_greater
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeshNode {
    pub node_id: String,
    pub name: String,
    pub device_type: DeviceType,
    pub os_info: String,
    pub public_key_hex: String,
    pub iroh_node_addr_json: Option<String>,
    pub trust_status: TrustStatus,
    pub last_transport: TransportKind,
    pub last_latency_ms: Option<i64>,
    pub storage_quota_bytes: i64,
    pub storage_used_bytes: i64,
    pub storage_available_bytes: i64,
    pub last_seen_at: Option<DateTime<Utc>>,
    pub paired_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoragePool {
    pub pool_id: String,
    pub owner_node_id: String,
    pub name: String,
    pub mount_prefix: String,
    pub local_path: Option<String>,
    pub quota_bytes: i64,
    pub used_bytes: i64,
    pub is_local: bool,
    pub is_enabled: bool,
    pub auto_offload_target: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodePermission {
    pub permission_id: String,
    pub node_id: String,
    pub pool_id: String,
    pub path_pattern: String,
    pub can_read: bool,
    pub can_write: bool,
    pub can_delete: bool,
    pub can_pin: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEntry {
    pub file_id: String,
    pub pool_id: String,
    pub virtual_path: String,
    pub parent_path: String,
    pub name: String,
    pub is_dir: bool,
    pub size_bytes: i64,
    pub mime_type: Option<String>,
    pub blake3_root_hash: Option<String>,
    pub owner_node_id: String,
    pub version_clock: VectorClock,
    pub sync_state: SyncState,
    pub pin_policy: PinPolicy,
    pub is_deleted: bool,
    pub modified_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    pub indexed_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChunkRecord {
    pub chunk_hash: String,
    pub size_bytes: i64,
    pub encrypted_size_bytes: i64,
    pub ref_count: i64,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeshSummary {
    pub total_nodes: i64,
    pub online_nodes: i64,
    pub total_pools: i64,
    pub total_quota_bytes: i64,
    pub total_used_bytes: i64,
    pub indexed_files: i64,
    pub unique_chunks: i64,
    pub active_transfers: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferRecord {
    pub transfer_id: String,
    pub file_id: Option<String>,
    pub virtual_path: String,
    pub source_node_id: String,
    pub target_node_id: String,
    pub direction: TransferDirection,
    pub transport: TransportKind,
    pub status: TransferStatus,
    pub total_bytes: i64,
    pub transferred_bytes: i64,
    pub avg_speed_bps: i64,
    pub error_message: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    pub completed_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipboardContentType {
    Text,
    ImagePng,
    Url,
    FileRef,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipboardItem {
    pub clip_id: String,
    pub origin_node_id: String,
    pub content_type: ClipboardContentType,
    pub payload_text: Option<String>,
    pub payload_hash: String,
    pub size_bytes: i64,
    pub created_at: DateTime<Utc>,
}
