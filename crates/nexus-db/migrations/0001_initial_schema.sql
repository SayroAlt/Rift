-- ============================================================================
-- NexusMesh — SQLite Schema v0001
-- Purpose: Distributed P2P Storage Pooling, Content-Addressed Blake3 Chunking,
--          Zero-Trust Node Identity & RBAC, Universal Clipboard, & Telemetry.
-- Engine:  SQLite 3 (WAL mode, foreign_keys = ON)
-- ============================================================================

PRAGMA foreign_keys = ON;

-- ----------------------------------------------------------------------------
-- 1. LOCAL IDENTITY (Singleton row for this device's Ed25519 root keypair)
-- ----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS local_identity (
    id                      INTEGER PRIMARY KEY CHECK (id = 1),
    node_id                 TEXT NOT NULL UNIQUE,           -- Hex-encoded Ed25519 public key / iroh NodeId
    device_name             TEXT NOT NULL,
    device_type             TEXT NOT NULL CHECK (device_type IN (
                                'desktop_windows', 'desktop_linux', 'mobile_ios', 'mobile_android'
                            )),
    ed25519_public_key      BLOB NOT NULL,                  -- 32-byte raw public key
    ed25519_secret_enc      BLOB NOT NULL,                  -- Encrypted secret key (XChaCha20-Poly1305 / OS keychain wrapped)
    secret_nonce            BLOB NOT NULL,                  -- 24-byte nonce for secret key wrapping
    created_at              TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

-- ----------------------------------------------------------------------------
-- 2. MESH NODES (All known & paired peers in the Zero-Trust mesh, incl. self)
-- ----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS nodes (
    node_id                 TEXT PRIMARY KEY,               -- Ed25519 public key hex
    name                    TEXT NOT NULL,
    device_type             TEXT NOT NULL CHECK (device_type IN (
                                'desktop_windows', 'desktop_linux', 'mobile_ios', 'mobile_android'
                            )),
    os_info                 TEXT NOT NULL DEFAULT '',
    public_key_hex          TEXT NOT NULL UNIQUE,
    iroh_node_addr_json     TEXT,                           -- Serialized iroh NodeAddr (direct LAN IPs + relay URL)
    trust_status            TEXT NOT NULL DEFAULT 'pending' CHECK (trust_status IN (
                                'pending', 'trusted', 'revoked'
                            )),
    last_transport          TEXT NOT NULL DEFAULT 'offline' CHECK (last_transport IN (
                                'lan', 'wan', 'relay', 'offline'
                            )),
    last_latency_ms         INTEGER,
    storage_quota_bytes     INTEGER NOT NULL DEFAULT 0 CHECK (storage_quota_bytes >= 0),
    storage_used_bytes      INTEGER NOT NULL DEFAULT 0 CHECK (storage_used_bytes >= 0),
    storage_available_bytes INTEGER NOT NULL DEFAULT 0 CHECK (storage_available_bytes >= 0),
    is_local                INTEGER NOT NULL DEFAULT 0 CHECK (is_local IN (0, 1)),
    last_seen_at            TEXT,
    paired_at               TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE INDEX IF NOT EXISTS idx_nodes_trust_transport ON nodes (trust_status, last_transport);

-- ----------------------------------------------------------------------------
-- 3. STORAGE POOLS (Folders contributed by nodes to the unified virtual drive)
-- ----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS storage_pools (
    pool_id                 TEXT PRIMARY KEY,               -- UUIDv4
    owner_node_id           TEXT NOT NULL REFERENCES nodes(node_id) ON DELETE CASCADE,
    name                    TEXT NOT NULL,                  -- Friendly name (e.g. "PC-1 NVMe", "PC-2 Archive")
    mount_prefix            TEXT NOT NULL UNIQUE,           -- Virtual mount root (e.g. "/Media", "/Work", "/PC-2")
    local_path              TEXT,                           -- Physical folder path on disk (NULL if owned by remote node)
    quota_bytes             INTEGER NOT NULL CHECK (quota_bytes >= 0),
    used_bytes              INTEGER NOT NULL DEFAULT 0 CHECK (used_bytes >= 0),
    is_local                INTEGER NOT NULL DEFAULT 0 CHECK (is_local IN (0, 1)),
    is_enabled              INTEGER NOT NULL DEFAULT 1 CHECK (is_enabled IN (0, 1)),
    auto_offload_target     INTEGER NOT NULL DEFAULT 0 CHECK (auto_offload_target IN (0, 1)),
    created_at              TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at              TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE INDEX IF NOT EXISTS idx_storage_pools_owner ON storage_pools (owner_node_id);

-- ----------------------------------------------------------------------------
-- 4. GRANULAR ZERO-TRUST PERMISSIONS (Per-device, per-pool path ACLs)
-- ----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS node_permissions (
    permission_id           TEXT PRIMARY KEY,               -- UUIDv4
    node_id                 TEXT NOT NULL REFERENCES nodes(node_id) ON DELETE CASCADE,
    pool_id                 TEXT NOT NULL REFERENCES storage_pools(pool_id) ON DELETE CASCADE,
    path_pattern            TEXT NOT NULL DEFAULT '/*',     -- Glob prefix (e.g. '/Media/*', '/Work/Shared/*')
    can_read                INTEGER NOT NULL DEFAULT 1 CHECK (can_read IN (0, 1)),
    can_write               INTEGER NOT NULL DEFAULT 0 CHECK (can_write IN (0, 1)),
    can_delete              INTEGER NOT NULL DEFAULT 0 CHECK (can_delete IN (0, 1)),
    can_pin                 INTEGER NOT NULL DEFAULT 1 CHECK (can_pin IN (0, 1)),
    created_at              TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    UNIQUE (node_id, pool_id, path_pattern)
);

CREATE INDEX IF NOT EXISTS idx_permissions_node_pool ON node_permissions (node_id, pool_id);

-- ----------------------------------------------------------------------------
-- 5. UNIFIED VIRTUAL FILE INDEX (Placeholders, Streaming, Pinned, & Synced)
-- ----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS files (
    file_id                 TEXT PRIMARY KEY,               -- UUIDv4
    pool_id                 TEXT NOT NULL REFERENCES storage_pools(pool_id) ON DELETE CASCADE,
    virtual_path            TEXT NOT NULL UNIQUE,           -- Normalized POSIX virtual path: '/Media/Vacation/img.jpg'
    parent_path             TEXT NOT NULL,                  -- Parent directory path: '/Media/Vacation'
    name                    TEXT NOT NULL,                  -- Basename: 'img.jpg'
    is_dir                  INTEGER NOT NULL DEFAULT 0 CHECK (is_dir IN (0, 1)),
    size_bytes              INTEGER NOT NULL DEFAULT 0 CHECK (size_bytes >= 0),
    mime_type               TEXT,
    blake3_root_hash        TEXT,                           -- Merkle/root Blake3 hash across all file chunks (NULL for dirs)
    owner_node_id           TEXT NOT NULL REFERENCES nodes(node_id) ON DELETE RESTRICT,
    version_clock_json      TEXT NOT NULL DEFAULT '{}',     -- CRDT VectorClock JSON: {"nodeA": 3, "nodeB": 1}
    sync_state              TEXT NOT NULL DEFAULT 'placeholder' CHECK (sync_state IN (
                                'placeholder', 'streaming', 'pinned', 'synced', 'conflict', 'deleted'
                            )),
    pin_policy              TEXT NOT NULL DEFAULT 'none' CHECK (pin_policy IN (
                                'none', 'pinned_offline', 'auto_offload'
                            )),
    is_deleted              INTEGER NOT NULL DEFAULT 0 CHECK (is_deleted IN (0, 1)),
    modified_at             TEXT NOT NULL,
    created_at              TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    indexed_at              TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE INDEX IF NOT EXISTS idx_files_parent_path ON files (parent_path, is_deleted);
CREATE INDEX IF NOT EXISTS idx_files_pool ON files (pool_id, is_deleted);
CREATE INDEX IF NOT EXISTS idx_files_owner ON files (owner_node_id);
CREATE INDEX IF NOT EXISTS idx_files_blake3 ON files (blake3_root_hash);
CREATE INDEX IF NOT EXISTS idx_files_sync_state ON files (sync_state) WHERE is_deleted = 0;

-- ----------------------------------------------------------------------------
-- 6. CONTENT-ADDRESSED CHUNKS (Blake3 Deduplication Layer)
-- ----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS chunks (
    chunk_hash              TEXT PRIMARY KEY,               -- 64-char lowercase hex Blake3 hash of plaintext chunk
    size_bytes              INTEGER NOT NULL CHECK (size_bytes > 0),
    encrypted_size_bytes    INTEGER NOT NULL CHECK (encrypted_size_bytes >= size_bytes),
    encryption_nonce        BLOB,                           -- Optional 24-byte XChaCha20-Poly1305 nonce for at-rest cache
    ref_count               INTEGER NOT NULL DEFAULT 0 CHECK (ref_count >= 0),
    created_at              TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

-- ----------------------------------------------------------------------------
-- 7. FILE -> CHUNK MANIFEST (Ordered chunk list for random-access streaming)
-- ----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS file_chunks (
    file_id                 TEXT NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
    chunk_index             INTEGER NOT NULL CHECK (chunk_index >= 0),
    chunk_hash              TEXT NOT NULL REFERENCES chunks(chunk_hash) ON DELETE RESTRICT,
    byte_offset             INTEGER NOT NULL CHECK (byte_offset >= 0),
    chunk_size              INTEGER NOT NULL CHECK (chunk_size > 0),
    PRIMARY KEY (file_id, chunk_index)
);

CREATE INDEX IF NOT EXISTS idx_file_chunks_hash ON file_chunks (chunk_hash);

-- Automatically maintain deduplication reference counts on file_chunks mutations.
CREATE TRIGGER IF NOT EXISTS trg_file_chunks_inc_ref
AFTER INSERT ON file_chunks
BEGIN
    UPDATE chunks SET ref_count = ref_count + 1 WHERE chunk_hash = NEW.chunk_hash;
END;

CREATE TRIGGER IF NOT EXISTS trg_file_chunks_dec_ref
AFTER DELETE ON file_chunks
BEGIN
    UPDATE chunks SET ref_count = MAX(0, ref_count - 1) WHERE chunk_hash = OLD.chunk_hash;
END;

-- ----------------------------------------------------------------------------
-- 8. DISTRIBUTED CHUNK AVAILABILITY MAP (Which physical nodes hold which chunk)
-- ----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS chunk_locations (
    chunk_hash              TEXT NOT NULL REFERENCES chunks(chunk_hash) ON DELETE CASCADE,
    node_id                 TEXT NOT NULL REFERENCES nodes(node_id) ON DELETE CASCADE,
    pool_id                 TEXT REFERENCES storage_pools(pool_id) ON DELETE SET NULL,
    local_cache_path        TEXT,                           -- Populated if chunk is cached locally for streaming/pinning
    is_pinned               INTEGER NOT NULL DEFAULT 0 CHECK (is_pinned IN (0, 1)),
    last_accessed_at        TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    verified_at             TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (chunk_hash, node_id)
);

CREATE INDEX IF NOT EXISTS idx_chunk_locations_node ON chunk_locations (node_id);
CREATE INDEX IF NOT EXISTS idx_chunk_locations_lru ON chunk_locations (is_pinned, last_accessed_at);

-- ----------------------------------------------------------------------------
-- 9. TRANSFERS QUEUE & ACTIVITY LOG (Live progress, Quick Drop, Auto-Offload)
-- ----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS transfers (
    transfer_id             TEXT PRIMARY KEY,               -- UUIDv4
    file_id                 TEXT REFERENCES files(file_id) ON DELETE SET NULL,
    virtual_path            TEXT NOT NULL,
    source_node_id          TEXT NOT NULL REFERENCES nodes(node_id) ON DELETE CASCADE,
    target_node_id          TEXT NOT NULL REFERENCES nodes(node_id) ON DELETE CASCADE,
    direction               TEXT NOT NULL CHECK (direction IN (
                                'upload', 'download', 'quick_drop', 'auto_offload'
                            )),
    transport               TEXT NOT NULL DEFAULT 'lan' CHECK (transport IN (
                                'lan', 'wan', 'relay'
                            )),
    status                  TEXT NOT NULL DEFAULT 'queued' CHECK (status IN (
                                'queued', 'active', 'paused', 'completed', 'failed', 'cancelled'
                            )),
    total_bytes             INTEGER NOT NULL DEFAULT 0 CHECK (total_bytes >= 0),
    transferred_bytes       INTEGER NOT NULL DEFAULT 0 CHECK (transferred_bytes >= 0),
    avg_speed_bps           INTEGER NOT NULL DEFAULT 0 CHECK (avg_speed_bps >= 0),
    error_message           TEXT,
    started_at              TEXT,
    completed_at            TEXT,
    created_at              TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE INDEX IF NOT EXISTS idx_transfers_status_created ON transfers (status, created_at DESC);

-- ----------------------------------------------------------------------------
-- 10. SYNC CONFLICTS (Divergent concurrent edits awaiting resolution)
-- ----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS sync_conflicts (
    conflict_id             TEXT PRIMARY KEY,               -- UUIDv4
    file_id                 TEXT NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
    virtual_path            TEXT NOT NULL,
    local_hash              TEXT NOT NULL,
    remote_hash             TEXT NOT NULL,
    remote_node_id          TEXT NOT NULL REFERENCES nodes(node_id) ON DELETE CASCADE,
    local_clock_json        TEXT NOT NULL,
    remote_clock_json       TEXT NOT NULL,
    resolution_status       TEXT NOT NULL DEFAULT 'unresolved' CHECK (resolution_status IN (
                                'unresolved', 'kept_local', 'kept_remote', 'kept_both'
                            )),
    detected_at             TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    resolved_at             TEXT
);

CREATE INDEX IF NOT EXISTS idx_conflicts_unresolved ON sync_conflicts (resolution_status)
    WHERE resolution_status = 'unresolved';

-- ----------------------------------------------------------------------------
-- 11. UNIVERSAL CLIPBOARD (Real-time cross-device text/image/link sync)
-- ----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS clipboard_items (
    clip_id                 TEXT PRIMARY KEY,               -- UUIDv4
    origin_node_id          TEXT NOT NULL REFERENCES nodes(node_id) ON DELETE CASCADE,
    content_type            TEXT NOT NULL CHECK (content_type IN (
                                'text', 'image_png', 'url', 'file_ref'
                            )),
    payload_text            TEXT,
    payload_hash            TEXT NOT NULL,                  -- Blake3 hash for deduplication & loop prevention
    size_bytes              INTEGER NOT NULL DEFAULT 0 CHECK (size_bytes >= 0),
    created_at              TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    expires_at              TEXT
);

CREATE INDEX IF NOT EXISTS idx_clipboard_created ON clipboard_items (created_at DESC);

-- ----------------------------------------------------------------------------
-- 12. PAIRING SESSIONS (Ephemeral 6-digit PAKE / QR Code onboarding)
-- ----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS pairing_sessions (
    session_id              TEXT PRIMARY KEY,               -- UUIDv4
    short_code              TEXT NOT NULL,                  -- 6-digit ephemeral code (e.g. "482-910")
    ephemeral_pubkey_hex    TEXT NOT NULL,
    status                  TEXT NOT NULL DEFAULT 'active' CHECK (status IN (
                                'active', 'completed', 'expired', 'cancelled'
                            )),
    expires_at              TEXT NOT NULL,
    created_at              TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

-- ----------------------------------------------------------------------------
-- 13. BANDWIDTH & LATENCY TELEMETRY (Powers Topology Hub live charts)
-- ----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS bandwidth_metrics (
    metric_id               INTEGER PRIMARY KEY AUTOINCREMENT,
    node_id                 TEXT NOT NULL REFERENCES nodes(node_id) ON DELETE CASCADE,
    transport               TEXT NOT NULL CHECK (transport IN ('lan', 'wan', 'relay')),
    upload_bps              INTEGER NOT NULL DEFAULT 0 CHECK (upload_bps >= 0),
    download_bps            INTEGER NOT NULL DEFAULT 0 CHECK (download_bps >= 0),
    latency_ms              INTEGER NOT NULL DEFAULT 0 CHECK (latency_ms >= 0),
    recorded_at             TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE INDEX IF NOT EXISTS idx_metrics_recorded ON bandwidth_metrics (recorded_at DESC);
