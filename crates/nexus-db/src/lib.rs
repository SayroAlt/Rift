use nexus_core::{
    DeviceType, MeshNode, MeshSummary, NexusError, NexusResult, StoragePool, TransportKind,
    TrustStatus,
};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{Row, SqlitePool};
use std::path::Path;
use std::str::FromStr;
use tracing::info;

/// Async SQLite database handle backing NexusMesh metadata, chunk dedup, and topology state.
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
        info!("NexusMesh SQLite database ready (WAL mode)");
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

    /// Inserts or updates a mesh node in the `nodes` table.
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

    /// Registers a storage pool (shared folder with allocated quota).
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
                local_path = excluded.local_path,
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

    /// Lists all known mesh nodes ordered by local first, then name.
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

        let mut nodes = Vec::with_capacity(rows.len());
        for row in rows {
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
            let last_seen_at = last_seen_raw
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(&s).ok())
                .map(|dt| dt.with_timezone(&chrono::Utc));

            let paired_raw: String = row.get("paired_at");
            let paired_at = chrono::DateTime::parse_from_rfc3339(&paired_raw)
                .map(|dt| dt.with_timezone(&chrono::Utc))
                .unwrap_or_else(|_| chrono::Utc::now());

            nodes.push(MeshNode {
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
            });
        }

        Ok(nodes)
    }

    /// Computes global pooled storage & mesh health metrics for the Topology Hub.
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

        // Insert a file + Blake3 chunk to verify ref_count trigger.
        sqlx::query(
            "INSERT INTO files (file_id, pool_id, virtual_path, parent_path, name, is_dir, size_bytes, blake3_root_hash, owner_node_id, modified_at) VALUES (?1, ?2, ?3, ?4, ?5, 0, 1024, ?6, ?7, ?8)",
        )
        .bind("file_1")
        .bind("pool_media")
        .bind("/Media/test.bin")
        .bind("/Media")
        .bind("test.bin")
        .bind("bb".repeat(32))
        .bind("node_pc1")
        .bind(now.to_rfc3339())
        .execute(db.pool())
        .await
        .unwrap();

        let chunk_hash = "cc".repeat(32);
        sqlx::query(
            "INSERT INTO chunks (chunk_hash, size_bytes, encrypted_size_bytes) VALUES (?1, 1024, 1040)",
        )
        .bind(&chunk_hash)
        .execute(db.pool())
        .await
        .unwrap();

        sqlx::query(
            "INSERT INTO file_chunks (file_id, chunk_index, chunk_hash, byte_offset, chunk_size) VALUES ('file_1', 0, ?1, 0, 1024)",
        )
        .bind(&chunk_hash)
        .execute(db.pool())
        .await
        .unwrap();

        let ref_count: i64 =
            sqlx::query_scalar("SELECT ref_count FROM chunks WHERE chunk_hash = ?1")
                .bind(&chunk_hash)
                .fetch_one(db.pool())
                .await
                .unwrap();
        assert_eq!(ref_count, 1);

        let summary = db.get_mesh_summary().await.unwrap();
        assert_eq!(summary.total_nodes, 1);
        assert_eq!(summary.online_nodes, 1);
        assert_eq!(summary.total_pools, 1);
        assert_eq!(summary.indexed_files, 1);
        assert_eq!(summary.unique_chunks, 1);
    }
}
