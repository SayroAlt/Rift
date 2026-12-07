use chrono::{DateTime, Utc};
use nexus_core::{ClipboardItem, DeviceType, StoragePool};
use nexus_crypto::EncryptedEnvelope;
use serde::{Deserialize, Serialize};

/// Real directory item returned over QUIC when browsing a remote PC's shared disk/folder.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteDirEntry {
    pub name: String,
    pub rel_path: String,
    pub virtual_path: String,
    pub pool_id: String,
    pub owner_node_id: String,
    pub is_dir: bool,
    pub size_bytes: u64,
    pub modified_at: DateTime<Utc>,
    pub is_pinned: bool,
    pub is_local: bool,
}

/// Wire protocol requests framed over authenticated `iroh` QUIC bidirectional streams.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum MeshRequest {
    /// Pair a new peer using a 6-digit ephemeral code (or reconnect if already trusted).
    Pair {
        code: String,
        device_name: String,
        device_type: DeviceType,
        os_info: String,
        endpoint_addr_json: String,
        shared_pools: Vec<StoragePool>,
    },
    /// Heartbeat ping measuring real RTT + synchronizing shared Storage Pools.
    Ping {
        sent_at_ms: i64,
        device_name: String,
        endpoint_addr_json: String,
        shared_pools: Vec<StoragePool>,
    },
    /// Lists real entries inside a shared pool directory on the remote PC.
    ListDir {
        pool_id: String,
        rel_path: String,
    },
    /// Streams a byte range from a remote file, encrypted with XChaCha20-Poly1305 + BLAKE3 hash.
    ReadFileRange {
        pool_id: String,
        rel_path: String,
        offset: u64,
        length: u32,
    },
    /// Writes a chunk (or full file) to a remote PC's shared disk (XChaCha20-Poly1305 encrypted + BLAKE3 verified).
    WriteFileChunk {
        pool_id: String,
        rel_path: String,
        offset: u64,
        truncate: bool,
        blake3_hash: String,
        encrypted_data: EncryptedEnvelope,
    },
    /// Creates a real directory on a remote PC's shared disk.
    CreateDir {
        pool_id: String,
        rel_path: String,
    },
    /// Deletes a file or directory on a remote PC's shared disk (requires `can_delete`).
    DeletePath {
        pool_id: String,
        rel_path: String,
    },
    /// Pushes a Universal Clipboard item to this peer.
    PushClipboard {
        item: ClipboardItem,
    },
    /// Sends a Quick Drop file chunk into the peer's inbox / first shared pool.
    QuickDropChunk {
        file_name: String,
        offset: u64,
        total_bytes: u64,
        truncate: bool,
        blake3_hash: String,
        encrypted_data: EncryptedEnvelope,
    },
}

/// Wire protocol responses returned on the same QUIC bidirectional stream.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum MeshResponse {
    Paired {
        node_id: String,
        device_name: String,
        device_type: DeviceType,
        os_info: String,
        endpoint_addr_json: String,
        shared_pools: Vec<StoragePool>,
    },
    Pong {
        sent_at_ms: i64,
        device_name: String,
        shared_pools: Vec<StoragePool>,
    },
    DirListing {
        entries: Vec<RemoteDirEntry>,
    },
    FileChunk {
        total_size: u64,
        offset: u64,
        plain_len: u32,
        blake3_hash: String,
        encrypted_data: EncryptedEnvelope,
    },
    Ok {
        message: String,
    },
    Error {
        code: String,
        message: String,
    },
}
