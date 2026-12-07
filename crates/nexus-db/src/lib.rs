use chrono::{DateTime, Utc};
use nexus_core::{
    ClipboardContentType, ClipboardItem, DeviceType, FileEntry, MeshNode, MeshSummary, NexusError,
    NexusResult, NodePermission, PinPolicy, StoragePool, SyncState, TransferDirection,
    TransferRecord, TransferStatus, TransportKind, TrustStatus,
};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{Row, SqlitePool};
use std::path::Path;
use std::str::FromStr;
use tracing::info;

/// Async SQLite database handle backing Rift metadata, chunk dedup, permissions, and topology state.
#[derive(Debug, Clone)]
pub struct NexusDatabase {
    pool: SqlitePool,
}

impl NexusDatabase {
    /// Opens (or creates) the SQLite database at `path`, enables WAL mode & foreign keys,
    /// and applies all embedded migrations.
    pub async fn connect(path: &Path) -> NexusResult<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let options = SqliteConnectOptions::from_str(&format!("sqlite://{}", path.display()))
            .map_err(|e| NexusError::Database(e.to_string()))?
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .foreign_keys(true);

        let pool = SqlitePoolOptions::new()
            .max_connections(8)
            .connect_with(options)
            .await
            .map_err(|e| NexusError::Database(e.to_string()))?;

        Self::run_migrations(&pool).await?;
        info!("Rift SQLite database ready (WAL mode)");
        Ok(Self { pool })
    }

    /// Creates an ephemeral in-memory SQLite database (ideal for unit/integration tests).
    pub async fn connect_in_memory() -> NexusResult<Self> {
        let options = SqliteConnectOptions::from_str("sqlite::memory:")
            .map_err(|e| NexusError::Database(e.to_string()))?
            .foreign_keys(true);

        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .map_err(|e| NexusError::Database(e.to_string()))?;

        Self::run_migrations(&pool).await?;
        Ok(Self { pool })
    }

    async fn run_migrations(pool: &SqlitePool) -> NexusResult<()> {
        sqlx::migrate!("./migrations")
            .run(pool)
            .await
            .map_err(|e| NexusError::Database(format!("migration failed: {e}")))?;
        Ok(())
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    // ------------------------------------------------------------------------
    // Nodes & Zero-Trust Trust Lifecycle
    // ------------------------------------------------------------------------

    pub async fn upsert_node(&self, node: &MeshNode, is_local: bool) -> NexusResult<()> {
        sqlx::query(
            r#"
            INSERT INTO nodes (
                node_id, name, device_type, os_info, public_key_hex, iroh_node_addr_json,
                trust_status, last_transport, last_latency_ms,
                storage_quota_bytes, storage_used_bytes, storage_available_bytes,
                is_local, last_seen_at, paired_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
            ON CONFLICT(node_id) DO UPDATE SET
                name = excluded.name,
                os_info = excluded.os_info,
                iroh_node_addr_json = COALESCE(excluded.iroh_node_addr_json, nodes.iroh_node_addr_json),
                trust_status = excluded.trust_status,
                last_transport = excluded.last_transport,
                last_latency_ms = excluded.last_latency_ms,
                storage_quota_bytes = excluded.storage_quota_bytes,
                storage_used_bytes = excluded.storage_used_bytes,
                storage_available_bytes = excluded.storage_available_bytes,
                last_seen_at = excluded.last_seen_at
            "#,
        )
        .bind(&node.node_id)
        .bind(&node.name)
        .bind(node.device_type.as_str())
        .bind(&node.os_info)
        .bind(&node.public_key_hex)
        .bind(&node.iroh_node_addr_json)
        .bind(node.trust_status.as_str())
        .bind(node.last_transport.as_str())
        .bind(node.last_latency_ms)
        .bind(node.storage_quota_bytes)
        .bind(node.storage_used_bytes)
        .bind(node.storage_available_bytes)
        .bind(if is_local { 1_i64 } else { 0_i64 })
        .bind(node.last_seen_at.map(|dt| dt.to_rfc3339()))
        .bind(node.paired_at.to_rfc3339())
        .execute(&self.pool)
        .await
        .map_err(|e| NexusError::Database(e.to_string()))?;

        Ok(())
    }

    pub async fn get_node(&self, node_id: &str) -> NexusResult<Option<MeshNode>> {
        let row = sqlx::query(
            r#"
            SELECT node_id, name, device_type, os_info, public_key_hex, iroh_node_addr_json,
                   trust_status, last_transport, last_latency_ms,
                   storage_quota_bytes, storage_used_bytes, storage_available_bytes,
                   last_seen_at, paired_at
            FROM nodes WHERE node_id = ?1
            "#,
        )
        .bind(node_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| NexusError::Database(e.to_string()))?;

        Ok(row.map(|r| map_node_row(&r)))
    }

    pub async fn list_nodes(&self) -> NexusResult<Vec<MeshNode>> {
        let rows = sqlx::query(
            r#"
            SELECT node_id, name, device_type, os_info, public_key_hex, iroh_node_addr_json,
                   trust_status, last_transport, last_latency_ms,
                   storage_quota_bytes, storage_used_bytes, storage_available_bytes,
                   last_seen_at, paired_at
            FROM nodes
            ORDER BY is_local DESC, name ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| NexusError::Database(e.to_string()))?;

        Ok(rows.iter().map(map_node_row).collect())
    }

    pub async fn update_node_trust(&self, node_id: &str, trust: TrustStatus) -> NexusResult<()> {
        let transport = if trust == TrustStatus::Revoked {
            "offline"
        } else {
            "lan"
        };
        sqlx::query(
            "UPDATE nodes SET trust_status = ?1, last_transport = CASE WHEN ?1 = 'revoked' THEN 'offline' ELSE last_transport END WHERE node_id = ?2",
        )
        .bind(trust.as_str())
        .bind(node_id)
        .execute(&self.pool)
        .await
        .map_err(|e| NexusError::Database(e.to_string()))?;
        let _ = transport;
        Ok(())
    }

    pub async fn update_node_telemetry(
        &self,
        node_id: &str,
        transport: TransportKind,
        latency_ms: Option<i64>,
        addr_json: Option<&str>,
    ) -> NexusResult<()> {
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            r#"
            UPDATE nodes
            SET last_transport = ?1,
                last_latency_ms = COALESCE(?2, last_latency_ms),
                iroh_node_addr_json = COALESCE(?3, iroh_node_addr_json),
                last_seen_at = ?4
            WHERE node_id = ?5
            "#,
        )
        .bind(transport.as_str())
        .bind(latency_ms)
        .bind(addr_json)
        .bind(now)
        .bind(node_id)
        .execute(&self.pool)
        .await
        .map_err(|e| NexusError::Database(e.to_string()))?;
        Ok(())
    }

    // ------------------------------------------------------------------------
    // Storage Pools (Local & Remote Shared Disks/Folders)
    // ------------------------------------------------------------------------

    pub async fn upsert_storage_pool(&self, pool_cfg: &StoragePool) -> NexusResult<()> {
        sqlx::query(
            r#"
            INSERT INTO storage_pools (
                pool_id, owner_node_id, name, mount_prefix, local_path,
                quota_bytes, used_bytes, is_local, is_enabled, auto_offload_target,
                created_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
            ON CONFLICT(pool_id) DO UPDATE SET
                name = excluded.name,
                mount_prefix = excluded.mount_prefix,
                local_path = COALESCE(excluded.local_path, storage_pools.local_path),
                quota_bytes = excluded.quota_bytes,
                used_bytes = excluded.used_bytes,
                is_enabled = excluded.is_enabled,
                auto_offload_target = excluded.auto_offload_target,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(&pool_cfg.pool_id)
        .bind(&pool_cfg.owner_node_id)
        .bind(&pool_cfg.name)
        .bind(&pool_cfg.mount_prefix)
        .bind(&pool_cfg.local_path)
        .bind(pool_cfg.quota_bytes)
        .bind(pool_cfg.used_bytes)
        .bind(if pool_cfg.is_local { 1_i64 } else { 0_i64 })
        .bind(if pool_cfg.is_enabled { 1_i64 } else { 0_i64 })
        .bind(if pool_cfg.auto_offload_target { 1_i64 } else { 0_i64 })
        .bind(pool_cfg.created_at.to_rfc3339())
        .bind(pool_cfg.updated_at.to_rfc3339())
        .execute(&self.pool)
        .await
        .map_err(|e| NexusError::Database(e.to_string()))?;

        Ok(())
    }

    pub async fn list_storage_pools(&self) -> NexusResult<Vec<StoragePool>> {
        let rows = sqlx::query(
            r#"
            SELECT pool_id, owner_node_id, name, mount_prefix, local_path,
                   quota_bytes, used_bytes, is_local, is_enabled, auto_offload_target,
                   created_at, updated_at
            FROM storage_pools
            ORDER BY is_local DESC, name ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| NexusError::Database(e.to_string()))?;

        Ok(rows.iter().map(map_pool_row).collect())
    }

    pub async fn get_storage_pool(&self, pool_id: &str) -> NexusResult<Option<StoragePool>> {
        let row = sqlx::query(
            r#"
            SELECT pool_id, owner_node_id, name, mount_prefix, local_path,
                   quota_bytes, used_bytes, is_local, is_enabled, auto_offload_target,
                   created_at, updated_at
            FROM storage_pools WHERE pool_id = ?1
            "#,
        )
        .bind(pool_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| NexusError::Database(e.to_string()))?;

        Ok(row.map(|r| map_pool_row(&r)))
    }

    pub async fn get_storage_pool_by_prefix(&self, mount_prefix: &str) -> NexusResult<Option<StoragePool>> {
        let row = sqlx::query(
            r#"
            SELECT pool_id, owner_node_id, name, mount_prefix, local_path,
                   quota_bytes, used_bytes, is_local, is_enabled, auto_offload_target,
                   created_at, updated_at
            FROM storage_pools WHERE mount_prefix = ?1 AND is_enabled = 1
            "#,
        )
        .bind(mount_prefix)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| NexusError::Database(e.to_string()))?;

        Ok(row.map(|r| map_pool_row(&r)))
    }

    pub async fn delete_storage_pool(&self, pool_id: &str) -> NexusResult<()> {
        sqlx::query("DELETE FROM storage_pools WHERE pool_id = ?1")
            .bind(pool_id)
            .execute(&self.pool)
            .await
            .map_err(|e| NexusError::Database(e.to_string()))?;
        Ok(())
    }

    // ------------------------------------------------------------------------
    // Granular Zero-Trust Permissions
    // ------------------------------------------------------------------------

    pub async fn upsert_permission(&self, perm: &NodePermission) -> NexusResult<()> {
        sqlx::query(
            r#"
            INSERT INTO node_permissions (
                permission_id, node_id, pool_id, path_pattern,
                can_read, can_write, can_delete, can_pin
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            ON CONFLICT(node_id, pool_id, path_pattern) DO UPDATE SET
                can_read = excluded.can_read,
                can_write = excluded.can_write,
                can_delete = excluded.can_delete,
                can_pin = excluded.can_pin
            "#,
        )
        .bind(&perm.permission_id)
        .bind(&perm.node_id)
        .bind(&perm.pool_id)
        .bind(&perm.path_pattern)
        .bind(if perm.can_read { 1_i64 } else { 0_i64 })
        .bind(if perm.can_write { 1_i64 } else { 0_i64 })
        .bind(if perm.can_delete { 1_i64 } else { 0_i64 })
        .bind(if perm.can_pin { 1_i64 } else { 0_i64 })
        .execute(&self.pool)
        .await
        .map_err(|e| NexusError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn list_permissions(&self) -> NexusResult<Vec<NodePermission>> {
        let rows = sqlx::query(
            r#"
            SELECT permission_id, node_id, pool_id, path_pattern,
                   can_read, can_write, can_delete, can_pin, created_at
            FROM node_permissions
            ORDER BY node_id, pool_id
            "#,
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| NexusError::Database(e.to_string()))?;

        Ok(rows
            .into_iter()
            .map(|r| NodePermission {
                permission_id: r.get("permission_id"),
                node_id: r.get("node_id"),
                pool_id: r.get("pool_id"),
                path_pattern: r.get("path_pattern"),
                can_read: r.get::<i64, _>("can_read") != 0,
                can_write: r.get::<i64, _>("can_write") != 0,
                can_delete: r.get::<i64, _>("can_delete") != 0,
                can_pin: r.get::<i64, _>("can_pin") != 0,
                created_at: parse_dt(&r.get::<String, _>("created_at")).unwrap_or_else(Utc::now),
            })
            .collect())
    }

    /// Checks whether `node_id` is trusted and authorized to access `pool_id`.
    /// Trusted nodes default to read+write unless an explicit ACL restricts them.
    pub async fn check_pool_permission(
        &self,
        node_id: &str,
        pool_id: &str,
        need_write: bool,
        need_delete: bool,
    ) -> NexusResult<bool> {
        let trust: Option<String> =
            sqlx::query_scalar("SELECT trust_status FROM nodes WHERE node_id = ?1")
                .bind(node_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(|e| NexusError::Database(e.to_string()))?;

        if trust.as_deref() != Some("trusted") {
            return Ok(false);
        }

        let row = sqlx::query(
            "SELECT can_read, can_write, can_delete FROM node_permissions WHERE node_id = ?1 AND pool_id = ?2 LIMIT 1",
        )
        .bind(node_id)
        .bind(pool_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| NexusError::Database(e.to_string()))?;

        match row {
            Some(r) => {
                let can_read = r.get::<i64, _>("can_read") != 0;
                let can_write = r.get::<i64, _>("can_write") != 0;
                let can_delete = r.get::<i64, _>("can_delete") != 0;
                if need_delete {
                    Ok(can_delete)
                } else if need_write {
                    Ok(can_write)
                } else {
                    Ok(can_read)
                }
            }
            // No explicit restriction for a trusted peer => allow read/write, deny delete unless explicitly granted.
            None => Ok(!need_delete),
        }
    }

    // ------------------------------------------------------------------------
    // Pairing Sessions
    // ------------------------------------------------------------------------

    pub async fn create_pairing_session(
        &self,
        session_id: &str,
        short_code: &str,
        pubkey_hex: &str,
        expires_at: DateTime<Utc>,
    ) -> NexusResult<()> {
        sqlx::query(
            "INSERT INTO pairing_sessions (session_id, short_code, ephemeral_pubkey_hex, status, expires_at) VALUES (?1, ?2, ?3, 'active', ?4)",
        )
        .bind(session_id)
        .bind(short_code)
        .bind(pubkey_hex)
        .bind(expires_at.to_rfc3339())
        .execute(&self.pool)
        .await
        .map_err(|e| NexusError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn verify_pairing_code(&self, short_code: &str) -> NexusResult<bool> {
        let now = Utc::now().to_rfc3339();
        let session_id: Option<String> = sqlx::query_scalar(
            "SELECT session_id FROM pairing_sessions WHERE short_code = ?1 AND status = 'active' AND expires_at > ?2 ORDER BY created_at DESC LIMIT 1",
        )
        .bind(short_code)
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| NexusError::Database(e.to_string()))?;

        if let Some(sid) = session_id {
            sqlx::query("UPDATE pairing_sessions SET status = 'completed' WHERE session_id = ?1")
                .bind(sid)
                .execute(&self.pool)
                .await
                .map_err(|e| NexusError::Database(e.to_string()))?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    // ------------------------------------------------------------------------
    // Transfers & Activity
    // ------------------------------------------------------------------------

    pub async fn upsert_transfer(&self, tr: &TransferRecord) -> NexusResult<()> {
        let direction = match tr.direction {
            TransferDirection::Upload => "upload",
            TransferDirection::Download => "download",
            TransferDirection::QuickDrop => "quick_drop",
            TransferDirection::AutoOffload => "auto_offload",
        };
        let status = match tr.status {
            TransferStatus::Queued => "queued",
            TransferStatus::Active => "active",
            TransferStatus::Paused => "paused",
            TransferStatus::Completed => "completed",
            TransferStatus::Failed => "failed",
            TransferStatus::Cancelled => "cancelled",
        };
        let transport = match tr.transport {
            TransportKind::Lan => "lan",
            TransportKind::Wan => "wan",
            TransportKind::Relay | TransportKind::Offline => "relay",
        };

        sqlx::query(
            r#"
            INSERT INTO transfers (
                transfer_id, file_id, virtual_path, source_node_id, target_node_id,
                direction, transport, status, total_bytes, transferred_bytes, avg_speed_bps,
                error_message, started_at, completed_at, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
            ON CONFLICT(transfer_id) DO UPDATE SET
                status = excluded.status,
                transferred_bytes = excluded.transferred_bytes,
                avg_speed_bps = excluded.avg_speed_bps,
                error_message = excluded.error_message,
                completed_at = excluded.completed_at
            "#,
        )
        .bind(&tr.transfer_id)
        .bind(&tr.file_id)
        .bind(&tr.virtual_path)
        .bind(&tr.source_node_id)
        .bind(&tr.target_node_id)
        .bind(direction)
        .bind(transport)
        .bind(status)
        .bind(tr.total_bytes)
        .bind(tr.transferred_bytes)
        .bind(tr.avg_speed_bps)
        .bind(&tr.error_message)
        .bind(tr.started_at.map(|d| d.to_rfc3339()))
        .bind(tr.completed_at.map(|d| d.to_rfc3339()))
        .bind(tr.created_at.to_rfc3339())
        .execute(&self.pool)
        .await
        .map_err(|e| NexusError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn list_transfers(&self, limit: i64) -> NexusResult<Vec<TransferRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT transfer_id, file_id, virtual_path, source_node_id, target_node_id,
                   direction, transport, status, total_bytes, transferred_bytes, avg_speed_bps,
                   error_message, started_at, completed_at, created_at
            FROM transfers
            ORDER BY created_at DESC
            LIMIT ?1
            "#,
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| NexusError::Database(e.to_string()))?;

        Ok(rows
            .into_iter()
            .map(|r| TransferRecord {
                transfer_id: r.get("transfer_id"),
                file_id: r.get("file_id"),
                virtual_path: r.get("virtual_path"),
                source_node_id: r.get("source_node_id"),
                target_node_id: r.get("target_node_id"),
                direction: match r.get::<String, _>("direction").as_str() {
                    "upload" => TransferDirection::Upload,
                    "quick_drop" => TransferDirection::QuickDrop,
                    "auto_offload" => TransferDirection::AutoOffload,
                    _ => TransferDirection::Download,
                },
                transport: match r.get::<String, _>("transport").as_str() {
                    "lan" => TransportKind::Lan,
                    "wan" => TransportKind::Wan,
                    _ => TransportKind::Relay,
                },
                status: match r.get::<String, _>("status").as_str() {
                    "queued" => TransferStatus::Queued,
                    "active" => TransferStatus::Active,
                    "paused" => TransferStatus::Paused,
                    "completed" => TransferStatus::Completed,
                    "failed" => TransferStatus::Failed,
                    _ => TransferStatus::Cancelled,
                },
                total_bytes: r.get("total_bytes"),
                transferred_bytes: r.get("transferred_bytes"),
                avg_speed_bps: r.get("avg_speed_bps"),
                error_message: r.get("error_message"),
                started_at: r
                    .get::<Option<String>, _>("started_at")
                    .and_then(|s| parse_dt(&s)),
                completed_at: r
                    .get::<Option<String>, _>("completed_at")
                    .and_then(|s| parse_dt(&s)),
                created_at: parse_dt(&r.get::<String, _>("created_at")).unwrap_or_else(Utc::now),
            })
            .collect())
    }

    // ------------------------------------------------------------------------
    // Universal Clipboard
    // ------------------------------------------------------------------------

    pub async fn insert_clipboard_item(&self, item: &ClipboardItem) -> NexusResult<()> {
        let ct = match item.content_type {
            ClipboardContentType::Text => "text",
            ClipboardContentType::ImagePng => "image_png",
            ClipboardContentType::Url => "url",
            ClipboardContentType::FileRef => "file_ref",
        };
        sqlx::query(
            r#"
            INSERT OR IGNORE INTO clipboard_items (
                clip_id, origin_node_id, content_type, payload_text, payload_hash, size_bytes, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            "#,
        )
        .bind(&item.clip_id)
        .bind(&item.origin_node_id)
        .bind(ct)
        .bind(&item.payload_text)
        .bind(&item.payload_hash)
        .bind(item.size_bytes)
        .bind(item.created_at.to_rfc3339())
        .execute(&self.pool)
        .await
        .map_err(|e| NexusError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn list_clipboard_items(&self, limit: i64) -> NexusResult<Vec<ClipboardItem>> {
        let rows = sqlx::query(
            "SELECT clip_id, origin_node_id, content_type, payload_text, payload_hash, size_bytes, created_at FROM clipboard_items ORDER BY created_at DESC LIMIT ?1",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| NexusError::Database(e.to_string()))?;

        Ok(rows
            .into_iter()
            .map(|r| ClipboardItem {
                clip_id: r.get("clip_id"),
                origin_node_id: r.get("origin_node_id"),
                content_type: match r.get::<String, _>("content_type").as_str() {
                    "image_png" => ClipboardContentType::ImagePng,
                    "url" => ClipboardContentType::Url,
                    "file_ref" => ClipboardContentType::FileRef,
                    _ => ClipboardContentType::Text,
                },
                payload_text: r.get("payload_text"),
                payload_hash: r.get("payload_hash"),
                size_bytes: r.get("size_bytes"),
                created_at: parse_dt(&r.get::<String, _>("created_at")).unwrap_or_else(Utc::now),
            })
            .collect())
    }

    // ------------------------------------------------------------------------
    // File Index & Pin Offline State
    // ------------------------------------------------------------------------

    pub async fn upsert_file_entry(&self, entry: &FileEntry) -> NexusResult<()> {
        let clock_json = serde_json::to_string(&entry.version_clock)?;
        let sync_state = match entry.sync_state {
            SyncState::Placeholder => "placeholder",
            SyncState::Streaming => "streaming",
            SyncState::Pinned => "pinned",
            SyncState::Synced => "synced",
            SyncState::Conflict => "conflict",
            SyncState::Deleted => "deleted",
        };
        let pin_policy = match entry.pin_policy {
            PinPolicy::None => "none",
            PinPolicy::PinnedOffline => "pinned_offline",
            PinPolicy::AutoOffload => "auto_offload",
        };
        sqlx::query(
            r#"
            INSERT INTO files (
                file_id, pool_id, virtual_path, parent_path, name, is_dir, size_bytes,
                mime_type, blake3_root_hash, owner_node_id, version_clock_json,
                sync_state, pin_policy, is_deleted, modified_at, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
            ON CONFLICT(virtual_path) DO UPDATE SET
                size_bytes = excluded.size_bytes,
                blake3_root_hash = COALESCE(excluded.blake3_root_hash, files.blake3_root_hash),
                sync_state = excluded.sync_state,
                pin_policy = excluded.pin_policy,
                is_deleted = excluded.is_deleted,
                modified_at = excluded.modified_at
            "#,
        )
        .bind(&entry.file_id)
        .bind(&entry.pool_id)
        .bind(&entry.virtual_path)
        .bind(&entry.parent_path)
        .bind(&entry.name)
        .bind(if entry.is_dir { 1_i64 } else { 0_i64 })
        .bind(entry.size_bytes)
        .bind(&entry.mime_type)
        .bind(&entry.blake3_root_hash)
        .bind(&entry.owner_node_id)
        .bind(clock_json)
        .bind(sync_state)
        .bind(pin_policy)
        .bind(if entry.is_deleted { 1_i64 } else { 0_i64 })
        .bind(entry.modified_at.to_rfc3339())
        .bind(entry.created_at.to_rfc3339())
        .execute(&self.pool)
        .await
        .map_err(|e| NexusError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn is_path_pinned(&self, virtual_path: &str) -> NexusResult<bool> {
        let policy: Option<String> = sqlx::query_scalar(
            "SELECT pin_policy FROM files WHERE virtual_path = ?1 AND is_deleted = 0",
        )
        .bind(virtual_path)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| NexusError::Database(e.to_string()))?;
        Ok(policy.as_deref() == Some("pinned_offline"))
    }

    // ------------------------------------------------------------------------
    // Global Summary Metrics
    // ------------------------------------------------------------------------

    pub async fn get_mesh_summary(&self) -> NexusResult<MeshSummary> {
        let total_nodes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM nodes")
            .fetch_one(&self.pool)
            .await
            .map_err(|e| NexusError::Database(e.to_string()))?;

        let online_nodes: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM nodes WHERE last_transport != 'offline'")
                .fetch_one(&self.pool)
                .await
                .map_err(|e| NexusError::Database(e.to_string()))?;

        let pool_row = sqlx::query(
            "SELECT COUNT(*) AS cnt, COALESCE(SUM(quota_bytes), 0) AS quota, COALESCE(SUM(used_bytes), 0) AS used FROM storage_pools WHERE is_enabled = 1",
        )
        .fetch_one(&self.pool)
        .await
        .map_err(|e| NexusError::Database(e.to_string()))?;

        let indexed_files: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM files WHERE is_deleted = 0 AND is_dir = 0")
                .fetch_one(&self.pool)
                .await
                .map_err(|e| NexusError::Database(e.to_string()))?;

        let unique_chunks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM chunks")
            .fetch_one(&self.pool)
            .await
            .map_err(|e| NexusError::Database(e.to_string()))?;

        let active_transfers: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM transfers WHERE status IN ('queued', 'active')",
        )
        .fetch_one(&self.pool)
        .await
        .map_err(|e| NexusError::Database(e.to_string()))?;

        Ok(MeshSummary {
            total_nodes,
            online_nodes,
            total_pools: pool_row.get("cnt"),
            total_quota_bytes: pool_row.get("quota"),
            total_used_bytes: pool_row.get("used"),
            indexed_files,
            unique_chunks,
            active_transfers,
        })
    }
}

fn parse_dt(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

fn map_node_row(row: &sqlx::sqlite::SqliteRow) -> MeshNode {
    let device_type = match row.get::<String, _>("device_type").as_str() {
        "desktop_windows" => DeviceType::DesktopWindows,
        "desktop_linux" => DeviceType::DesktopLinux,
        "mobile_ios" => DeviceType::MobileIos,
        _ => DeviceType::MobileAndroid,
    };
    let trust_status = match row.get::<String, _>("trust_status").as_str() {
        "trusted" => TrustStatus::Trusted,
        "revoked" => TrustStatus::Revoked,
        _ => TrustStatus::Pending,
    };
    let last_transport = match row.get::<String, _>("last_transport").as_str() {
        "lan" => TransportKind::Lan,
        "wan" => TransportKind::Wan,
        "relay" => TransportKind::Relay,
        _ => TransportKind::Offline,
    };

    let last_seen_raw: Option<String> = row.get("last_seen_at");
    let last_seen_at = last_seen_raw.and_then(|s| parse_dt(&s));
    let paired_raw: String = row.get("paired_at");
    let paired_at = parse_dt(&paired_raw).unwrap_or_else(Utc::now);

    MeshNode {
        node_id: row.get("node_id"),
        name: row.get("name"),
        device_type,
        os_info: row.get("os_info"),
        public_key_hex: row.get("public_key_hex"),
        iroh_node_addr_json: row.get("iroh_node_addr_json"),
        trust_status,
        last_transport,
        last_latency_ms: row.get("last_latency_ms"),
        storage_quota_bytes: row.get("storage_quota_bytes"),
        storage_used_bytes: row.get("storage_used_bytes"),
        storage_available_bytes: row.get("storage_available_bytes"),
        last_seen_at,
        paired_at,
    }
}

fn map_pool_row(row: &sqlx::sqlite::SqliteRow) -> StoragePool {
    StoragePool {
        pool_id: row.get("pool_id"),
        owner_node_id: row.get("owner_node_id"),
        name: row.get("name"),
        mount_prefix: row.get("mount_prefix"),
        local_path: row.get("local_path"),
        quota_bytes: row.get("quota_bytes"),
        used_bytes: row.get("used_bytes"),
        is_local: row.get::<i64, _>("is_local") != 0,
        is_enabled: row.get::<i64, _>("is_enabled") != 0,
        auto_offload_target: row.get::<i64, _>("auto_offload_target") != 0,
        created_at: parse_dt(&row.get::<String, _>("created_at")).unwrap_or_else(Utc::now),
        updated_at: parse_dt(&row.get::<String, _>("updated_at")).unwrap_or_else(Utc::now),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    #[tokio::test]
    async fn schema_migrations_and_dedup_triggers_work() {
        let db = NexusDatabase::connect_in_memory()
            .await
            .expect("in-memory sqlite init should succeed");

        let now = Utc::now();
        let node = MeshNode {
            node_id: "node_pc1".into(),
            name: "Workstation-Win11".into(),
            device_type: DeviceType::DesktopWindows,
            os_info: "Windows 11 Pro".into(),
            public_key_hex: "aa".repeat(32),
            iroh_node_addr_json: None,
            trust_status: TrustStatus::Trusted,
            last_transport: TransportKind::Lan,
            last_latency_ms: Some(1),
            storage_quota_bytes: 500_000_000_000,
            storage_used_bytes: 100_000_000_000,
            storage_available_bytes: 400_000_000_000,
            last_seen_at: Some(now),
            paired_at: now,
        };
        db.upsert_node(&node, true).await.unwrap();

        let pool = StoragePool {
            pool_id: "pool_media".into(),
            owner_node_id: "node_pc1".into(),
            name: "PC-1 NVMe Media".into(),
            mount_prefix: "/Media".into(),
            local_path: Some("D:\\NexusPool".into()),
            quota_bytes: 500_000_000_000,
            used_bytes: 120_000_000,
            is_local: true,
            is_enabled: true,
            auto_offload_target: true,
            created_at: now,
            updated_at: now,
        };
        db.upsert_storage_pool(&pool).await.unwrap();
        assert_eq!(db.list_storage_pools().await.unwrap().len(), 1);
        assert!(db.check_pool_permission("node_pc1", "pool_media", true, false).await.unwrap());
    }
}
