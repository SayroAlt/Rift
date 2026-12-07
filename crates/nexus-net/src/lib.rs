//! Hybrid P2P networking engine for Rift (NexusMesh).
//!
//! Real implementation powered by:
//! - `iroh 1.6` QUIC endpoint (mutual Ed25519 TLS, NAT hole-punching & relay fallback for WAN)
//! - `mdns-sd` automatic zero-config LAN discovery
//! - `XChaCha20-Poly1305` E2EE payload encryption + `BLAKE3` chunk integrity verification
//! - Real disk sharing, remote directory browsing, byte-range streaming, Quick Drop & Universal Clipboard

pub mod mdns;
pub mod protocol;

pub use mdns::{DiscoveredLanPeer, LanDiscovery};
pub use protocol::{MeshRequest, MeshResponse, RemoteDirEntry};

use chrono::{DateTime, Duration, Utc};
use iroh::endpoint::presets;
use iroh::{Endpoint, EndpointAddr, SecretKey};
use nexus_core::{
    ClipboardContentType, ClipboardItem, DeviceType, MeshNode, NexusConfig, NexusError,
    NexusResult, StoragePool, TransferDirection, TransferRecord, TransferStatus, TransportKind,
    TrustStatus,
};
use nexus_crypto::{blake3_hex, verify_blake3, E2eeCipher, IdentityKeypair, PairingTicketPayload};
use nexus_db::NexusDatabase;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use tokio::sync::Mutex;
use tracing::{debug, info, warn};
use uuid::Uuid;

pub const ALPN_NEXUS_MESH: &[u8] = b"/nexusmesh/1";
pub const STREAM_CHUNK_SIZE: usize = 512 * 1024; // 512 KiB chunks for smooth QUIC & WebDAV streaming
const MAX_FRAME_BYTES: usize = 32 * 1024 * 1024;

/// Rolling 1-second bandwidth telemetry sample for the Topology Hub live chart.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BandwidthSample {
    pub timestamp_unix: i64,
    pub upload_bps: u64,
    pub download_bps: u64,
}

/// Ephemeral pairing ticket returned to the UI (displayed as 6-digit code, QR Code & copyable token).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairingTicketInfo {
    pub code: String,
    pub ticket_uri: String,
    pub endpoint_addr_json: String,
    pub node_id: String,
    pub fingerprint: String,
    pub expires_at: DateTime<Utc>,
}

/// Core P2P Mesh Engine shared across Tauri IPC commands and the local WebDAV VFS server.
pub struct MeshEngine {
    pub config: NexusConfig,
    pub identity: IdentityKeypair,
    pub endpoint: Endpoint,
    pub db: Arc<NexusDatabase>,
    pub lan_discovery: LanDiscovery,
    connections: Arc<Mutex<HashMap<String, iroh::endpoint::Connection>>>,
    tx_bytes_total: Arc<AtomicU64>,
    rx_bytes_total: Arc<AtomicU64>,
    bandwidth_history: Arc<RwLock<VecDeque<BandwidthSample>>>,
}

impl MeshEngine {
    /// Boots the real `iroh` QUIC endpoint, persists local Ed25519 identity, registers this PC in SQLite,
    /// starts mDNS LAN discovery, and spawns incoming QUIC + heartbeat loops.
    pub async fn start(config: NexusConfig, db: Arc<NexusDatabase>) -> NexusResult<Arc<Self>> {
        let identity = IdentityKeypair::load_or_generate(&config.data_dir)?;
        let secret = SecretKey::from_bytes(&identity.secret_bytes());

        let endpoint = Endpoint::builder(presets::N0)
            .secret_key(secret)
            .alpns(vec![ALPN_NEXUS_MESH.to_vec()])
            .bind()
            .await
            .map_err(|e| NexusError::Network(format!("iroh endpoint bind failed: {e}")))?;

        // Give iroh up to 2.5s to discover home relay & direct sockets (never blocks offline LAN).
        let _ = tokio::time::timeout(std::time::Duration::from_millis(2500), endpoint.online()).await;

        let local_node_id = endpoint.id().to_string();
        let addr_json = serde_json::to_string(&endpoint.addr())?;
        let quic_port = endpoint
            .bound_sockets()
            .first()
            .map(|s| s.port())
            .unwrap_or(0);

        info!(
            node_id = %local_node_id,
            quic_port,
            "Rift iroh QUIC P2P endpoint online"
        );

        let now = Utc::now();
        let local_node = MeshNode {
            node_id: local_node_id.clone(),
            name: config.device_name.clone(),
            device_type: config.device_type,
            os_info: format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH),
            public_key_hex: identity.node_id(),
            iroh_node_addr_json: Some(addr_json.clone()),
            trust_status: TrustStatus::Trusted,
            last_transport: TransportKind::Lan,
            last_latency_ms: Some(0),
            storage_quota_bytes: 0,
            storage_used_bytes: 0,
            storage_available_bytes: 0,
            last_seen_at: Some(now),
            paired_at: now,
        };
        db.upsert_node(&local_node, true).await?;

        let lan_discovery = LanDiscovery::start(
            local_node_id,
            config.device_name.clone(),
            quic_port,
            addr_json,
        );

        let engine = Arc::new(Self {
            config,
            identity,
            endpoint,
            db,
            lan_discovery,
            connections: Arc::new(Mutex::new(HashMap::new())),
            tx_bytes_total: Arc::new(AtomicU64::new(0)),
            rx_bytes_total: Arc::new(AtomicU64::new(0)),
            bandwidth_history: Arc::new(RwLock::new(VecDeque::with_capacity(60))),
        });

        // Spawn incoming QUIC connection accept loop
        let accept_engine = engine.clone();
        tokio::spawn(async move {
            accept_engine.accept_loop().await;
        });

        // Spawn 1-second bandwidth sampler for live Topology Hub charts
        let bw_engine = engine.clone();
        tokio::spawn(async move {
            let mut prev_tx = 0u64;
            let mut prev_rx = 0u64;
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
            loop {
                interval.tick().await;
                let cur_tx = bw_engine.tx_bytes_total.load(Ordering::Relaxed);
                let cur_rx = bw_engine.rx_bytes_total.load(Ordering::Relaxed);
                let up = cur_tx.saturating_sub(prev_tx);
                let down = cur_rx.saturating_sub(prev_rx);
                prev_tx = cur_tx;
                prev_rx = cur_rx;

                if let Ok(mut hist) = bw_engine.bandwidth_history.write() {
                    if hist.len() >= 45 {
                        hist.pop_front();
                    }
                    hist.push_back(BandwidthSample {
                        timestamp_unix: Utc::now().timestamp(),
                        upload_bps: up,
                        download_bps: down,
                    });
                }
            }
        });

        // Spawn periodic peer heartbeat / pool sync loop (every 10s)
        let hb_engine = engine.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(10));
            loop {
                interval.tick().await;
                hb_engine.heartbeat_all_peers().await;
            }
        });

        Ok(engine)
    }

    pub fn local_node_id(&self) -> String {
        self.endpoint.id().to_string()
    }

    pub fn local_fingerprint(&self) -> String {
        self.identity.fingerprint()
    }

    pub fn current_endpoint_addr_json(&self) -> NexusResult<String> {
        Ok(serde_json::to_string(&self.endpoint.addr())?)
    }

    pub fn bandwidth_samples(&self) -> Vec<BandwidthSample> {
        self.bandwidth_history
            .read()
            .map(|h| h.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn discovered_lan_peers(&self) -> Vec<DiscoveredLanPeer> {
        self.lan_discovery.list_peers()
    }

    /// Generates a real 10-minute pairing ticket containing our live `iroh` EndpointAddr + 6-digit PIN.
    pub async fn generate_pairing_ticket(&self) -> NexusResult<PairingTicketInfo> {
        let code = PairingTicketPayload::generate_6digit_code();
        let expires_at = Utc::now() + Duration::minutes(10);
        let addr_json = self.current_endpoint_addr_json()?;
        let session_id = Uuid::new_v4().to_string();

        self.db
            .create_pairing_session(&session_id, &code, &self.identity.node_id(), expires_at)
            .await?;

        let payload = PairingTicketPayload {
            endpoint_addr_json: addr_json.clone(),
            device_name: self.config.device_name.clone(),
            code: code.clone(),
            expires_at_unix: expires_at.timestamp(),
        };

        Ok(PairingTicketInfo {
            code,
            ticket_uri: payload.to_uri()?,
            endpoint_addr_json: addr_json,
            node_id: self.local_node_id(),
            fingerprint: self.local_fingerprint(),
            expires_at,
        })
    }

    /// Connects to a remote PC using a `rift://pair/...` ticket (or LAN mDNS EndpointAddr + 6-digit code),
    /// completes mutual Ed25519 authentication, trusts the peer, and imports its shared disks.
    pub async fn pair_with_peer(
        &self,
        ticket_or_addr_json: &str,
        code_override: Option<String>,
    ) -> NexusResult<MeshNode> {
        let (addr_json, code) = if ticket_or_addr_json.trim().starts_with('{') {
            (
                ticket_or_addr_json.trim().to_string(),
                code_override.unwrap_or_default(),
            )
        } else {
            let payload = PairingTicketPayload::from_uri(ticket_or_addr_json)?;
            (
                payload.endpoint_addr_json,
                code_override.unwrap_or(payload.code),
            )
        };

        let remote_addr: EndpointAddr = serde_json::from_str(&addr_json)
            .map_err(|e| NexusError::PairingFailed(format!("invalid peer address: {e}")))?;

        let remote_id = remote_addr.id.to_string();
        if remote_id == self.local_node_id() {
            return Err(NexusError::PairingFailed(
                "Impossible d'appairer ce PC avec lui-même".into(),
            ));
        }

        let start = std::time::Instant::now();
        let conn = tokio::time::timeout(
            std::time::Duration::from_secs(15),
            self.endpoint.connect(remote_addr, ALPN_NEXUS_MESH),
        )
        .await
        .map_err(|_| NexusError::Network("Timeout de connexion P2P (15s)".into()))?
        .map_err(|e| NexusError::Network(format!("Connexion QUIC échouée: {e}")))?;

        let local_pools = self.local_shared_pools().await?;
        let req = MeshRequest::Pair {
            code,
            device_name: self.config.device_name.clone(),
            device_type: self.config.device_type,
            os_info: format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH),
            endpoint_addr_json: self.current_endpoint_addr_json()?,
            shared_pools: local_pools,
        };

        let resp = self.rpc_on_conn(&conn, &req).await?;
        let latency_ms = start.elapsed().as_millis() as i64;

        match resp {
            MeshResponse::Paired {
                node_id,
                device_name,
                device_type,
                os_info,
                endpoint_addr_json,
                shared_pools,
            } => {
                let transport = detect_transport_kind(&conn);
                let now = Utc::now();
                let node = MeshNode {
                    node_id: node_id.clone(),
                    name: device_name,
                    device_type,
                    os_info,
                    public_key_hex: node_id.clone(),
                    iroh_node_addr_json: Some(endpoint_addr_json),
                    trust_status: TrustStatus::Trusted,
                    last_transport: transport,
                    last_latency_ms: Some(latency_ms),
                    storage_quota_bytes: shared_pools.iter().map(|p| p.quota_bytes).sum(),
                    storage_used_bytes: shared_pools.iter().map(|p| p.used_bytes).sum(),
                    storage_available_bytes: shared_pools
                        .iter()
                        .map(|p| (p.quota_bytes - p.used_bytes).max(0))
                        .sum(),
                    last_seen_at: Some(now),
                    paired_at: now,
                };
                self.db.upsert_node(&node, false).await?;
                self.import_remote_pools(&node_id, shared_pools).await?;
                self.connections.lock().await.insert(node_id, conn);
                Ok(node)
            }
            MeshResponse::Error { message, .. } => Err(NexusError::PairingFailed(message)),
            _ => Err(NexusError::PairingFailed("Réponse d'appairage inattendue".into())),
        }
    }

    /// Registers a real local disk or folder as a shared Storage Pool immediately accessible to paired PCs.
    pub async fn add_local_storage_pool(
        &self,
        name: String,
        local_path: String,
        mount_prefix: String,
        quota_gb: u64,
        auto_offload_target: bool,
    ) -> NexusResult<StoragePool> {
        let path = PathBuf::from(&local_path);
        if !path.exists() || !path.is_dir() {
            return Err(NexusError::Config(format!(
                "Le dossier ou disque '{local_path}' n'existe pas ou est inaccessible"
            )));
        }

        let clean_prefix = normalize_mount_prefix(&mount_prefix, &name);
        let used_bytes = estimate_folder_size_fast(&path, 5_000) as i64;
        let quota_bytes = (quota_gb.max(1) * 1024 * 1024 * 1024) as i64;
        let now = Utc::now();

        let pool = StoragePool {
            pool_id: Uuid::new_v4().to_string(),
            owner_node_id: self.local_node_id(),
            name,
            mount_prefix: clean_prefix,
            local_path: Some(path.to_string_lossy().to_string()),
            quota_bytes,
            used_bytes,
            is_local: true,
            is_enabled: true,
            auto_offload_target,
            created_at: now,
            updated_at: now,
        };

        self.db.upsert_storage_pool(&pool).await?;
        // Broadcast updated pool list to all connected peers in background
        let me = self.clone_handle();
        tokio::spawn(async move {
            me.heartbeat_all_peers().await;
        });
        Ok(pool)
    }

    /// Lists entries in any Storage Pool (local disk directly, or remote PC's disk over QUIC P2P).
    pub async fn list_pool_dir(
        &self,
        pool_id: &str,
        rel_path: &str,
    ) -> NexusResult<Vec<RemoteDirEntry>> {
        let pool = self
            .db
            .get_storage_pool(pool_id)
            .await?
            .ok_or_else(|| NexusError::Config(format!("Storage pool introuvable: {pool_id}")))?;

        if pool.is_local {
            let root = pool
                .local_path
                .as_deref()
                .ok_or_else(|| NexusError::Config("Chemin local manquant pour ce pool".into()))?;
            let entries = read_local_dir_entries(
                Path::new(root),
                &pool.pool_id,
                &pool.owner_node_id,
                &pool.mount_prefix,
                rel_path,
                true,
            )?;
            return Ok(entries);
        }

        let conn = self.get_or_connect_peer(&pool.owner_node_id).await?;
        let resp = self
            .rpc_on_conn(
                &conn,
                &MeshRequest::ListDir {
                    pool_id: pool_id.to_string(),
                    rel_path: rel_path.to_string(),
                },
            )
            .await?;

        match resp {
            MeshResponse::DirListing { mut entries } => {
                for e in &mut entries {
                    e.is_local = false;
                    e.is_pinned = self
                        .db
                        .is_path_pinned(&e.virtual_path)
                        .await
                        .unwrap_or(false);
                }
                Ok(entries)
            }
            MeshResponse::Error { message, .. } => Err(NexusError::Network(message)),
            _ => Err(NexusError::Network("Réponse ListDir invalide".into())),
        }
    }

    /// Reads a byte range from a file in any pool (local disk or streamed over QUIC from remote PC).
    /// Returns `(bytes, total_file_size)`.
    pub async fn read_pool_file_range(
        &self,
        pool_id: &str,
        rel_path: &str,
        offset: u64,
        length: u32,
    ) -> NexusResult<(Vec<u8>, u64)> {
        let pool = self
            .db
            .get_storage_pool(pool_id)
            .await?
            .ok_or_else(|| NexusError::Config(format!("Pool introuvable: {pool_id}")))?;

        if pool.is_local {
            let root = pool
                .local_path
                .as_deref()
                .ok_or_else(|| NexusError::Config("Chemin local manquant".into()))?;
            let target = resolve_safe_path(Path::new(root), rel_path)?;
            return read_local_range(&target, offset, length);
        }

        // Check local Pin Offline cache first if present
        let cached = self.pinned_cache_path(pool_id, rel_path);
        if cached.exists() {
            if let Ok(res) = read_local_range(&cached, offset, length) {
                return Ok(res);
            }
        }

        let conn = self.get_or_connect_peer(&pool.owner_node_id).await?;
        let resp = self
            .rpc_on_conn(
                &conn,
                &MeshRequest::ReadFileRange {
                    pool_id: pool_id.to_string(),
                    rel_path: rel_path.to_string(),
                    offset,
                    length,
                },
            )
            .await?;

        match resp {
            MeshResponse::FileChunk {
                total_size,
                offset: _,
                plain_len: _,
                blake3_hash,
                encrypted_data,
            } => {
                let cipher = self.cipher_for_peer(&pool.owner_node_id)?;
                let aad = format!("{pool_id}:{rel_path}:{offset}");
                let plain = cipher.decrypt(&encrypted_data, aad.as_bytes())?;
                if !verify_blake3(&plain, &blake3_hash) {
                    return Err(NexusError::Crypto(
                        "Échec d'intégrité BLAKE3 sur le chunk reçu".into(),
                    ));
                }
                self.rx_bytes_total
                    .fetch_add(plain.len() as u64, Ordering::Relaxed);
                Ok((plain, total_size))
            }
            MeshResponse::Error { message, .. } => Err(NexusError::Network(message)),
            _ => Err(NexusError::Network("Réponse ReadFileRange invalide".into())),
        }
    }

    /// Streams a complete file from any pool (local or remote PC) directly to `dest_path`, logging transfer telemetry.
    pub async fn download_file_to_path(
        &self,
        pool_id: &str,
        rel_path: &str,
        dest_path: &Path,
    ) -> NexusResult<TransferRecord> {
        let pool = self
            .db
            .get_storage_pool(pool_id)
            .await?
            .ok_or_else(|| NexusError::Config(format!("Pool introuvable: {pool_id}")))?;

        if let Some(parent) = dest_path.parent() {
            fs::create_dir_all(parent)?;
        }

        let transfer_id = Uuid::new_v4().to_string();
        let now = Utc::now();
        let virtual_path = join_virtual_path(&pool.mount_prefix, rel_path);

        let mut tr = TransferRecord {
            transfer_id: transfer_id.clone(),
            file_id: None,
            virtual_path,
            source_node_id: pool.owner_node_id.clone(),
            target_node_id: self.local_node_id(),
            direction: TransferDirection::Download,
            transport: if pool.is_local {
                TransportKind::Lan
            } else {
                self.peer_transport(&pool.owner_node_id).await
            },
            status: TransferStatus::Active,
            total_bytes: 0,
            transferred_bytes: 0,
            avg_speed_bps: 0,
            error_message: None,
            started_at: Some(now),
            completed_at: None,
            created_at: now,
        };
        self.db.upsert_transfer(&tr).await?;

        let started = std::time::Instant::now();
        let mut out_file = fs::File::create(dest_path)?;
        let mut offset = 0u64;

        loop {
            let (chunk, total_size) = match self
                .read_pool_file_range(pool_id, rel_path, offset, STREAM_CHUNK_SIZE as u32)
                .await
            {
                Ok(v) => v,
                Err(e) => {
                    tr.status = TransferStatus::Failed;
                    tr.error_message = Some(e.to_string());
                    let _ = self.db.upsert_transfer(&tr).await;
                    return Err(e);
                }
            };

            tr.total_bytes = total_size as i64;
            if chunk.is_empty() {
                break;
            }
            out_file.write_all(&chunk)?;
            offset += chunk.len() as u64;
            tr.transferred_bytes = offset as i64;
            let elapsed = started.elapsed().as_secs_f64().max(0.001);
            tr.avg_speed_bps = (offset as f64 / elapsed) as i64;
            let _ = self.db.upsert_transfer(&tr).await;

            if offset >= total_size {
                break;
            }
        }

        out_file.flush()?;
        tr.status = TransferStatus::Completed;
        tr.completed_at = Some(Utc::now());
        self.db.upsert_transfer(&tr).await?;
        Ok(tr)
    }

    /// Uploads a local file into any pool (local disk or remote PC's disk via encrypted QUIC chunks).
    pub async fn upload_file_to_pool(
        &self,
        pool_id: &str,
        dest_rel_path: &str,
        source_local_path: &Path,
    ) -> NexusResult<TransferRecord> {
        let pool = self
            .db
            .get_storage_pool(pool_id)
            .await?
            .ok_or_else(|| NexusError::Config(format!("Pool introuvable: {pool_id}")))?;

        let meta = fs::metadata(source_local_path)?;
        let total_size = meta.len();
        let now = Utc::now();
        let transfer_id = Uuid::new_v4().to_string();

        let mut tr = TransferRecord {
            transfer_id,
            file_id: None,
            virtual_path: join_virtual_path(&pool.mount_prefix, dest_rel_path),
            source_node_id: self.local_node_id(),
            target_node_id: pool.owner_node_id.clone(),
            direction: TransferDirection::Upload,
            transport: if pool.is_local {
                TransportKind::Lan
            } else {
                self.peer_transport(&pool.owner_node_id).await
            },
            status: TransferStatus::Active,
            total_bytes: total_size as i64,
            transferred_bytes: 0,
            avg_speed_bps: 0,
            error_message: None,
            started_at: Some(now),
            completed_at: None,
            created_at: now,
        };
        self.db.upsert_transfer(&tr).await?;

        if pool.is_local {
            let root = pool
                .local_path
                .as_deref()
                .ok_or_else(|| NexusError::Config("Chemin local manquant".into()))?;
            let target = resolve_safe_path(Path::new(root), dest_rel_path)?;
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(source_local_path, &target)?;
            tr.transferred_bytes = total_size as i64;
            tr.status = TransferStatus::Completed;
            tr.completed_at = Some(Utc::now());
            self.db.upsert_transfer(&tr).await?;
            return Ok(tr);
        }

        let conn = self.get_or_connect_peer(&pool.owner_node_id).await?;
        let cipher = self.cipher_for_peer(&pool.owner_node_id)?;
        let mut file = fs::File::open(source_local_path)?;
        let mut buf = vec![0u8; STREAM_CHUNK_SIZE];
        let mut offset = 0u64;
        let started = std::time::Instant::now();

        loop {
            let n = file.read(&mut buf)?;
            if n == 0 && offset > 0 {
                break;
            }
            let slice = &buf[..n];
            let hash = blake3_hex(slice);
            let aad = format!("{pool_id}:{dest_rel_path}:{offset}");
            let encrypted = cipher.encrypt(slice, aad.as_bytes())?;

            let req = MeshRequest::WriteFileChunk {
                pool_id: pool_id.to_string(),
                rel_path: dest_rel_path.to_string(),
                offset,
                truncate: offset == 0,
                blake3_hash: hash,
                encrypted_data: encrypted,
            };

            match self.rpc_on_conn(&conn, &req).await? {
                MeshResponse::Ok { .. } => {}
                MeshResponse::Error { message, .. } => {
                    tr.status = TransferStatus::Failed;
                    tr.error_message = Some(message.clone());
                    let _ = self.db.upsert_transfer(&tr).await;
                    return Err(NexusError::Network(message));
                }
                _ => return Err(NexusError::Network("Réponse WriteFileChunk invalide".into())),
            }

            offset += n as u64;
            self.tx_bytes_total.fetch_add(n as u64, Ordering::Relaxed);
            tr.transferred_bytes = offset as i64;
            let elapsed = started.elapsed().as_secs_f64().max(0.001);
            tr.avg_speed_bps = (offset as f64 / elapsed) as i64;
            let _ = self.db.upsert_transfer(&tr).await;

            if n == 0 || offset >= total_size {
                break;
            }
        }

        tr.status = TransferStatus::Completed;
        tr.completed_at = Some(Utc::now());
        self.db.upsert_transfer(&tr).await?;
        Ok(tr)
    }

    /// Writes raw bytes directly to a file in any pool (used by the local WebDAV VFS `PUT` handler).
    pub async fn write_pool_file_bytes(
        &self,
        pool_id: &str,
        rel_path: &str,
        data: &[u8],
    ) -> NexusResult<()> {
        let pool = self
            .db
            .get_storage_pool(pool_id)
            .await?
            .ok_or_else(|| NexusError::Config(format!("Pool introuvable: {pool_id}")))?;

        if pool.is_local {
            let root = pool
                .local_path
                .as_deref()
                .ok_or_else(|| NexusError::Config("Chemin local manquant".into()))?;
            let target = resolve_safe_path(Path::new(root), rel_path)?;
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(target, data)?;
            return Ok(());
        }

        let conn = self.get_or_connect_peer(&pool.owner_node_id).await?;
        let cipher = self.cipher_for_peer(&pool.owner_node_id)?;
        let mut offset = 0u64;

        if data.is_empty() {
            let hash = blake3_hex(&[]);
            let aad = format!("{pool_id}:{rel_path}:0");
            let encrypted = cipher.encrypt(&[], aad.as_bytes())?;
            let resp = self
                .rpc_on_conn(
                    &conn,
                    &MeshRequest::WriteFileChunk {
                        pool_id: pool_id.to_string(),
                        rel_path: rel_path.to_string(),
                        offset: 0,
                        truncate: true,
                        blake3_hash: hash,
                        encrypted_data: encrypted,
                    },
                )
                .await?;
            if let MeshResponse::Error { message, .. } = resp {
                return Err(NexusError::Network(message));
            }
            return Ok(());
        }

        for chunk in data.chunks(STREAM_CHUNK_SIZE) {
            let hash = blake3_hex(chunk);
            let aad = format!("{pool_id}:{rel_path}:{offset}");
            let encrypted = cipher.encrypt(chunk, aad.as_bytes())?;
            let resp = self
                .rpc_on_conn(
                    &conn,
                    &MeshRequest::WriteFileChunk {
                        pool_id: pool_id.to_string(),
                        rel_path: rel_path.to_string(),
                        offset,
                        truncate: offset == 0,
                        blake3_hash: hash,
                        encrypted_data: encrypted,
                    },
                )
                .await?;
            if let MeshResponse::Error { message, .. } = resp {
                return Err(NexusError::Network(message));
            }
            offset += chunk.len() as u64;
            self.tx_bytes_total
                .fetch_add(chunk.len() as u64, Ordering::Relaxed);
        }

        Ok(())
    }

    pub async fn create_dir_in_pool(&self, pool_id: &str, rel_path: &str) -> NexusResult<()> {
        let pool = self
            .db
            .get_storage_pool(pool_id)
            .await?
            .ok_or_else(|| NexusError::Config(format!("Pool introuvable: {pool_id}")))?;

        if pool.is_local {
            let root = pool
                .local_path
                .as_deref()
                .ok_or_else(|| NexusError::Config("Chemin local manquant".into()))?;
            let target = resolve_safe_path(Path::new(root), rel_path)?;
            fs::create_dir_all(target)?;
            return Ok(());
        }

        let conn = self.get_or_connect_peer(&pool.owner_node_id).await?;
        let resp = self
            .rpc_on_conn(
                &conn,
                &MeshRequest::CreateDir {
                    pool_id: pool_id.to_string(),
                    rel_path: rel_path.to_string(),
                },
            )
            .await?;
        if let MeshResponse::Error { message, .. } = resp {
            return Err(NexusError::Network(message));
        }
        Ok(())
    }

    pub async fn delete_in_pool(&self, pool_id: &str, rel_path: &str) -> NexusResult<()> {
        let pool = self
            .db
            .get_storage_pool(pool_id)
            .await?
            .ok_or_else(|| NexusError::Config(format!("Pool introuvable: {pool_id}")))?;

        if pool.is_local {
            let root = pool
                .local_path
                .as_deref()
                .ok_or_else(|| NexusError::Config("Chemin local manquant".into()))?;
            let target = resolve_safe_path(Path::new(root), rel_path)?;
            if target.is_dir() {
                fs::remove_dir_all(target)?;
            } else if target.exists() {
                fs::remove_file(target)?;
            }
            return Ok(());
        }

        let conn = self.get_or_connect_peer(&pool.owner_node_id).await?;
        let resp = self
            .rpc_on_conn(
                &conn,
                &MeshRequest::DeletePath {
                    pool_id: pool_id.to_string(),
                    rel_path: rel_path.to_string(),
                },
            )
            .await?;
        if let MeshResponse::Error { message, .. } = resp {
            return Err(NexusError::Network(message));
        }
        Ok(())
    }

    /// Pins a remote file offline into the local cache (`data_dir/pinned/<pool_id>/<rel_path>`).
    pub async fn pin_file_offline(&self, pool_id: &str, rel_path: &str) -> NexusResult<PathBuf> {
        let dest = self.pinned_cache_path(pool_id, rel_path);
        self.download_file_to_path(pool_id, rel_path, &dest).await?;
        Ok(dest)
    }

    pub fn pinned_cache_path(&self, pool_id: &str, rel_path: &str) -> PathBuf {
        let clean = rel_path.trim_start_matches(['/', '\\']);
        self.config
            .data_dir
            .join("pinned")
            .join(pool_id)
            .join(clean)
    }

    /// Sends a real file directly to a peer's QuickDrop inbox over encrypted QUIC.
    pub async fn quick_drop_file(
        &self,
        target_node_id: &str,
        source_path: &Path,
    ) -> NexusResult<TransferRecord> {
        let file_name = source_path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| NexusError::Config("Nom de fichier invalide".into()))?
            .to_string();
        let total_size = fs::metadata(source_path)?.len();
        let now = Utc::now();

        let mut tr = TransferRecord {
            transfer_id: Uuid::new_v4().to_string(),
            file_id: None,
            virtual_path: format!("/QuickDrop/{file_name}"),
            source_node_id: self.local_node_id(),
            target_node_id: target_node_id.to_string(),
            direction: TransferDirection::QuickDrop,
            transport: self.peer_transport(target_node_id).await,
            status: TransferStatus::Active,
            total_bytes: total_size as i64,
            transferred_bytes: 0,
            avg_speed_bps: 0,
            error_message: None,
            started_at: Some(now),
            completed_at: None,
            created_at: now,
        };
        self.db.upsert_transfer(&tr).await?;

        let conn = self.get_or_connect_peer(target_node_id).await?;
        let cipher = self.cipher_for_peer(target_node_id)?;
        let mut file = fs::File::open(source_path)?;
        let mut buf = vec![0u8; STREAM_CHUNK_SIZE];
        let mut offset = 0u64;
        let started = std::time::Instant::now();

        loop {
            let n = file.read(&mut buf)?;
            if n == 0 && offset > 0 {
                break;
            }
            let slice = &buf[..n];
            let hash = blake3_hex(slice);
            let aad = format!("quickdrop:{file_name}:{offset}");
            let encrypted = cipher.encrypt(slice, aad.as_bytes())?;

            let resp = self
                .rpc_on_conn(
                    &conn,
                    &MeshRequest::QuickDropChunk {
                        file_name: file_name.clone(),
                        offset,
                        total_bytes: total_size,
                        truncate: offset == 0,
                        blake3_hash: hash,
                        encrypted_data: encrypted,
                    },
                )
                .await?;

            if let MeshResponse::Error { message, .. } = resp {
                tr.status = TransferStatus::Failed;
                tr.error_message = Some(message.clone());
                let _ = self.db.upsert_transfer(&tr).await;
                return Err(NexusError::Network(message));
            }

            offset += n as u64;
            self.tx_bytes_total.fetch_add(n as u64, Ordering::Relaxed);
            tr.transferred_bytes = offset as i64;
            let elapsed = started.elapsed().as_secs_f64().max(0.001);
            tr.avg_speed_bps = (offset as f64 / elapsed) as i64;
            let _ = self.db.upsert_transfer(&tr).await;

            if n == 0 || offset >= total_size {
                break;
            }
        }

        tr.status = TransferStatus::Completed;
        tr.completed_at = Some(Utc::now());
        self.db.upsert_transfer(&tr).await?;
        Ok(tr)
    }

    /// Saves a clipboard text snippet locally and broadcasts it to all trusted peers in real time.
    pub async fn push_clipboard_text(&self, text: String) -> NexusResult<ClipboardItem> {
        let item = ClipboardItem {
            clip_id: Uuid::new_v4().to_string(),
            origin_node_id: self.local_node_id(),
            content_type: if text.starts_with("http://") || text.starts_with("https://") {
                ClipboardContentType::Url
            } else {
                ClipboardContentType::Text
            },
            payload_hash: blake3_hex(text.as_bytes()),
            size_bytes: text.len() as i64,
            payload_text: Some(text),
            created_at: Utc::now(),
        };
        self.db.insert_clipboard_item(&item).await?;

        let nodes = self.db.list_nodes().await?;
        let my_id = self.local_node_id();
        for node in nodes {
            if node.node_id == my_id || node.trust_status != TrustStatus::Trusted {
                continue;
            }
            if let Ok(conn) = self.get_or_connect_peer(&node.node_id).await {
                let _ = self
                    .rpc_on_conn(&conn, &MeshRequest::PushClipboard { item: item.clone() })
                    .await;
            }
        }
        Ok(item)
    }

    // ------------------------------------------------------------------------
    // Internal QUIC Connection & Incoming RPC Server
    // ------------------------------------------------------------------------

    fn clone_handle(&self) -> Self {
        Self {
            config: self.config.clone(),
            identity: self.identity.clone(),
            endpoint: self.endpoint.clone(),
            db: self.db.clone(),
            lan_discovery: LanDiscovery::start(
                self.local_node_id(),
                self.config.device_name.clone(),
                0,
                String::new(),
            ),
            connections: self.connections.clone(),
            tx_bytes_total: self.tx_bytes_total.clone(),
            rx_bytes_total: self.rx_bytes_total.clone(),
            bandwidth_history: self.bandwidth_history.clone(),
        }
    }

    async fn accept_loop(self: Arc<Self>) {
        while let Some(incoming) = self.endpoint.accept().await {
            let engine = self.clone();
            tokio::spawn(async move {
                match incoming.await {
                    Ok(conn) => {
                        let remote_id = conn.remote_id().to_string();
                        debug!(%remote_id, "Accepted incoming QUIC connection");
                        engine
                            .connections
                            .lock()
                            .await
                            .insert(remote_id.clone(), conn.clone());

                        loop {
                            match conn.accept_bi().await {
                                Ok((mut send, mut recv)) => {
                                    let eng = engine.clone();
                                    let peer_id = remote_id.clone();
                                    let c = conn.clone();
                                    tokio::spawn(async move {
                                        if let Err(e) =
                                            eng.handle_stream(&peer_id, &c, &mut send, &mut recv).await
                                        {
                                            debug!(%peer_id, error = %e, "Stream ended");
                                        }
                                    });
                                }
                                Err(_) => break,
                            }
                        }
                    }
                    Err(e) => warn!(error = %e, "Incoming QUIC handshake failed"),
                }
            });
        }
    }

    async fn handle_stream(
        &self,
        peer_id: &str,
        conn: &iroh::endpoint::Connection,
        send: &mut iroh::endpoint::SendStream,
        recv: &mut iroh::endpoint::RecvStream,
    ) -> NexusResult<()> {
        let req: MeshRequest = read_frame(recv).await?;
        let resp = self.dispatch_request(peer_id, conn, req).await;
        write_frame(send, &resp).await?;
        let _ = send.finish();
        Ok(())
    }

    async fn dispatch_request(
        &self,
        peer_id: &str,
        conn: &iroh::endpoint::Connection,
        req: MeshRequest,
    ) -> MeshResponse {
        match req {
            MeshRequest::Pair {
                code,
                device_name,
                device_type,
                os_info,
                endpoint_addr_json,
                shared_pools,
            } => {
                // Allow if already trusted OR valid 6-digit active pairing code
                let already_trusted = self
                    .db
                    .get_node(peer_id)
                    .await
                    .ok()
                    .flatten()
                    .map(|n| n.trust_status == TrustStatus::Trusted)
                    .unwrap_or(false);

                let valid_code = if already_trusted {
                    true
                } else {
                    self.db.verify_pairing_code(&code).await.unwrap_or(false)
                };

                if !valid_code {
                    return MeshResponse::Error {
                        code: "INVALID_CODE".into(),
                        message: "Code d'appairage invalide ou expiré. Générez un nouveau ticket sur le PC cible.".into(),
                    };
                }

                let now = Utc::now();
                let transport = detect_transport_kind(conn);
                let peer_node = MeshNode {
                    node_id: peer_id.to_string(),
                    name: device_name,
                    device_type,
                    os_info,
                    public_key_hex: peer_id.to_string(),
                    iroh_node_addr_json: Some(endpoint_addr_json),
                    trust_status: TrustStatus::Trusted,
                    last_transport: transport,
                    last_latency_ms: Some(1),
                    storage_quota_bytes: shared_pools.iter().map(|p| p.quota_bytes).sum(),
                    storage_used_bytes: shared_pools.iter().map(|p| p.used_bytes).sum(),
                    storage_available_bytes: shared_pools
                        .iter()
                        .map(|p| (p.quota_bytes - p.used_bytes).max(0))
                        .sum(),
                    last_seen_at: Some(now),
                    paired_at: now,
                };
                let _ = self.db.upsert_node(&peer_node, false).await;
                let _ = self.import_remote_pools(peer_id, shared_pools).await;

                let local_pools = self.local_shared_pools().await.unwrap_or_default();
                let addr_json = self.current_endpoint_addr_json().unwrap_or_default();
                MeshResponse::Paired {
                    node_id: self.local_node_id(),
                    device_name: self.config.device_name.clone(),
                    device_type: self.config.device_type,
                    os_info: format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH),
                    endpoint_addr_json: addr_json,
                    shared_pools: local_pools,
                }
            }

            MeshRequest::Ping {
                sent_at_ms,
                device_name: _,
                endpoint_addr_json,
                shared_pools,
            } => {
                if !self.is_peer_trusted(peer_id).await {
                    return MeshResponse::Error {
                        code: "UNAUTHORIZED".into(),
                        message: "Nœud non autorisé".into(),
                    };
                }
                let transport = detect_transport_kind(conn);
                let _ = self
                    .db
                    .update_node_telemetry(peer_id, transport, None, Some(&endpoint_addr_json))
                    .await;
                let _ = self.import_remote_pools(peer_id, shared_pools).await;
                let local_pools = self.local_shared_pools().await.unwrap_or_default();
                MeshResponse::Pong {
                    sent_at_ms,
                    device_name: self.config.device_name.clone(),
                    shared_pools: local_pools,
                }
            }

            MeshRequest::ListDir { pool_id, rel_path } => {
                if !self
                    .db
                    .check_pool_permission(peer_id, &pool_id, false, false)
                    .await
                    .unwrap_or(false)
                {
                    return MeshResponse::Error {
                        code: "FORBIDDEN".into(),
                        message: "Permission de lecture refusée sur ce pool".into(),
                    };
                }
                match self.db.get_storage_pool(&pool_id).await {
                    Ok(Some(pool)) if pool.is_local => {
                        if let Some(root) = pool.local_path.as_deref() {
                            match read_local_dir_entries(
                                Path::new(root),
                                &pool.pool_id,
                                &pool.owner_node_id,
                                &pool.mount_prefix,
                                &rel_path,
                                false,
                            ) {
                                Ok(entries) => MeshResponse::DirListing { entries },
                                Err(e) => MeshResponse::Error {
                                    code: "IO_ERROR".into(),
                                    message: e.to_string(),
                                },
                            }
                        } else {
                            MeshResponse::Error {
                                code: "NOT_FOUND".into(),
                                message: "Chemin local introuvable".into(),
                            }
                        }
                    }
                    _ => MeshResponse::Error {
                        code: "NOT_FOUND".into(),
                        message: "Pool introuvable".into(),
                    },
                }
            }

            MeshRequest::ReadFileRange {
                pool_id,
                rel_path,
                offset,
                length,
            } => {
                if !self
                    .db
                    .check_pool_permission(peer_id, &pool_id, false, false)
                    .await
                    .unwrap_or(false)
                {
                    return MeshResponse::Error {
                        code: "FORBIDDEN".into(),
                        message: "Permission de lecture refusée".into(),
                    };
                }
                let pool = match self.db.get_storage_pool(&pool_id).await {
                    Ok(Some(p)) if p.is_local => p,
                    _ => {
                        return MeshResponse::Error {
                            code: "NOT_FOUND".into(),
                            message: "Pool introuvable".into(),
                        }
                    }
                };
                let root = match pool.local_path.as_deref() {
                    Some(r) => r,
                    None => {
                        return MeshResponse::Error {
                            code: "NOT_FOUND".into(),
                            message: "Chemin local manquant".into(),
                        }
                    }
                };
                let target = match resolve_safe_path(Path::new(root), &rel_path) {
                    Ok(t) => t,
                    Err(e) => {
                        return MeshResponse::Error {
                            code: "BAD_PATH".into(),
                            message: e.to_string(),
                        }
                    }
                };
                let (plain, total_size) = match read_local_range(&target, offset, length) {
                    Ok(r) => r,
                    Err(e) => {
                        return MeshResponse::Error {
                            code: "IO_ERROR".into(),
                            message: e.to_string(),
                        }
                    }
                };
                let hash = blake3_hex(&plain);
                let cipher = match self.cipher_for_peer(peer_id) {
                    Ok(c) => c,
                    Err(e) => {
                        return MeshResponse::Error {
                            code: "CRYPTO".into(),
                            message: e.to_string(),
                        }
                    }
                };
                let aad = format!("{pool_id}:{rel_path}:{offset}");
                match cipher.encrypt(&plain, aad.as_bytes()) {
                    Ok(encrypted_data) => {
                        self.tx_bytes_total
                            .fetch_add(plain.len() as u64, Ordering::Relaxed);
                        MeshResponse::FileChunk {
                            total_size,
                            offset,
                            plain_len: plain.len() as u32,
                            blake3_hash: hash,
                            encrypted_data,
                        }
                    }
                    Err(e) => MeshResponse::Error {
                        code: "CRYPTO".into(),
                        message: e.to_string(),
                    },
                }
            }

            MeshRequest::WriteFileChunk {
                pool_id,
                rel_path,
                offset,
                truncate,
                blake3_hash,
                encrypted_data,
            } => {
                if !self
                    .db
                    .check_pool_permission(peer_id, &pool_id, true, false)
                    .await
                    .unwrap_or(false)
                {
                    return MeshResponse::Error {
                        code: "FORBIDDEN".into(),
                        message: "Permission d'écriture refusée".into(),
                    };
                }
                let pool = match self.db.get_storage_pool(&pool_id).await {
                    Ok(Some(p)) if p.is_local => p,
                    _ => {
                        return MeshResponse::Error {
                            code: "NOT_FOUND".into(),
                            message: "Pool introuvable".into(),
                        }
                    }
                };
                let root = match pool.local_path.as_deref() {
                    Some(r) => r,
                    None => {
                        return MeshResponse::Error {
                            code: "NOT_FOUND".into(),
                            message: "Chemin local manquant".into(),
                        }
                    }
                };
                let target = match resolve_safe_path(Path::new(root), &rel_path) {
                    Ok(t) => t,
                    Err(e) => {
                        return MeshResponse::Error {
                            code: "BAD_PATH".into(),
                            message: e.to_string(),
                        }
                    }
                };
                let cipher = match self.cipher_for_peer(peer_id) {
                    Ok(c) => c,
                    Err(e) => {
                        return MeshResponse::Error {
                            code: "CRYPTO".into(),
                            message: e.to_string(),
                        }
                    }
                };
                let aad = format!("{pool_id}:{rel_path}:{offset}");
                let plain = match cipher.decrypt(&encrypted_data, aad.as_bytes()) {
                    Ok(p) => p,
                    Err(e) => {
                        return MeshResponse::Error {
                            code: "CRYPTO".into(),
                            message: e.to_string(),
                        }
                    }
                };
                if !verify_blake3(&plain, &blake3_hash) {
                    return MeshResponse::Error {
                        code: "INTEGRITY".into(),
                        message: "Hash BLAKE3 invalide".into(),
                    };
                }
                if let Some(parent) = target.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                match write_local_chunk(&target, offset, truncate, &plain) {
                    Ok(_) => {
                        self.rx_bytes_total
                            .fetch_add(plain.len() as u64, Ordering::Relaxed);
                        MeshResponse::Ok {
                            message: "Chunk écrit".into(),
                        }
                    }
                    Err(e) => MeshResponse::Error {
                        code: "IO_ERROR".into(),
                        message: e.to_string(),
                    },
                }
            }

            MeshRequest::CreateDir { pool_id, rel_path } => {
                if !self
                    .db
                    .check_pool_permission(peer_id, &pool_id, true, false)
                    .await
                    .unwrap_or(false)
                {
                    return MeshResponse::Error {
                        code: "FORBIDDEN".into(),
                        message: "Permission d'écriture refusée".into(),
                    };
                }
                if let Ok(Some(pool)) = self.db.get_storage_pool(&pool_id).await {
                    if let Some(root) = pool.local_path.as_deref() {
                        if let Ok(target) = resolve_safe_path(Path::new(root), &rel_path) {
                            if let Err(e) = fs::create_dir_all(target) {
                                return MeshResponse::Error {
                                    code: "IO_ERROR".into(),
                                    message: e.to_string(),
                                };
                            }
                            return MeshResponse::Ok {
                                message: "Dossier créé".into(),
                            };
                        }
                    }
                }
                MeshResponse::Error {
                    code: "NOT_FOUND".into(),
                    message: "Pool introuvable".into(),
                }
            }

            MeshRequest::DeletePath { pool_id, rel_path } => {
                if !self
                    .db
                    .check_pool_permission(peer_id, &pool_id, false, true)
                    .await
                    .unwrap_or(false)
                {
                    return MeshResponse::Error {
                        code: "FORBIDDEN".into(),
                        message: "Permission de suppression refusée (activez can_delete dans Sécurité)".into(),
                    };
                }
                if let Ok(Some(pool)) = self.db.get_storage_pool(&pool_id).await {
                    if let Some(root) = pool.local_path.as_deref() {
                        if let Ok(target) = resolve_safe_path(Path::new(root), &rel_path) {
                            let res = if target.is_dir() {
                                fs::remove_dir_all(&target)
                            } else {
                                fs::remove_file(&target)
                            };
                            return match res {
                                Ok(_) => MeshResponse::Ok {
                                    message: "Supprimé".into(),
                                },
                                Err(e) => MeshResponse::Error {
                                    code: "IO_ERROR".into(),
                                    message: e.to_string(),
                                },
                            };
                        }
                    }
                }
                MeshResponse::Error {
                    code: "NOT_FOUND".into(),
                    message: "Pool introuvable".into(),
                }
            }

            MeshRequest::PushClipboard { item } => {
                if !self.is_peer_trusted(peer_id).await {
                    return MeshResponse::Error {
                        code: "UNAUTHORIZED".into(),
                        message: "Non autorisé".into(),
                    };
                }
                let _ = self.db.insert_clipboard_item(&item).await;
                MeshResponse::Ok {
                    message: "Clipboard synchronisé".into(),
                }
            }

            MeshRequest::QuickDropChunk {
                file_name,
                offset,
                total_bytes: _,
                truncate,
                blake3_hash,
                encrypted_data,
            } => {
                if !self.is_peer_trusted(peer_id).await {
                    return MeshResponse::Error {
                        code: "UNAUTHORIZED".into(),
                        message: "Non autorisé".into(),
                    };
                }
                let cipher = match self.cipher_for_peer(peer_id) {
                    Ok(c) => c,
                    Err(e) => {
                        return MeshResponse::Error {
                            code: "CRYPTO".into(),
                            message: e.to_string(),
                        }
                    }
                };
                let aad = format!("quickdrop:{file_name}:{offset}");
                let plain = match cipher.decrypt(&encrypted_data, aad.as_bytes()) {
                    Ok(p) => p,
                    Err(e) => {
                        return MeshResponse::Error {
                            code: "CRYPTO".into(),
                            message: e.to_string(),
                        }
                    }
                };
                if !verify_blake3(&plain, &blake3_hash) {
                    return MeshResponse::Error {
                        code: "INTEGRITY".into(),
                        message: "BLAKE3 invalide".into(),
                    };
                }

                // Store into first local pool's QuickDrop folder, or data_dir/QuickDrop
                let base_dir = self
                    .local_shared_pools()
                    .await
                    .ok()
                    .and_then(|pools| pools.into_iter().next())
                    .and_then(|p| p.local_path)
                    .map(PathBuf::from)
                    .unwrap_or_else(|| self.config.data_dir.clone())
                    .join("QuickDrop");
                let _ = fs::create_dir_all(&base_dir);
                let safe_name = Path::new(&file_name)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("drop.bin");
                let target = base_dir.join(safe_name);
                match write_local_chunk(&target, offset, truncate, &plain) {
                    Ok(_) => {
                        self.rx_bytes_total
                            .fetch_add(plain.len() as u64, Ordering::Relaxed);
                        MeshResponse::Ok {
                            message: format!("Reçu dans {}", target.display()),
                        }
                    }
                    Err(e) => MeshResponse::Error {
                        code: "IO_ERROR".into(),
                        message: e.to_string(),
                    },
                }
            }
        }
    }

    async fn is_peer_trusted(&self, peer_id: &str) -> bool {
        self.db
            .get_node(peer_id)
            .await
            .ok()
            .flatten()
            .map(|n| n.trust_status == TrustStatus::Trusted)
            .unwrap_or(false)
    }

    async fn local_shared_pools(&self) -> NexusResult<Vec<StoragePool>> {
        let all = self.db.list_storage_pools().await?;
        Ok(all
            .into_iter()
            .filter(|p| p.is_local && p.is_enabled)
            .collect())
    }

    async fn import_remote_pools(&self, owner_node_id: &str, pools: Vec<StoragePool>) -> NexusResult<()> {
        for mut pool in pools {
            pool.owner_node_id = owner_node_id.to_string();
            pool.is_local = false;
            pool.local_path = None;
            // Avoid mount_prefix collisions across PCs
            if let Ok(Some(existing)) = self.db.get_storage_pool_by_prefix(&pool.mount_prefix).await {
                if existing.pool_id != pool.pool_id {
                    pool.mount_prefix = format!(
                        "{}-{}",
                        pool.mount_prefix,
                        &owner_node_id[..4.min(owner_node_id.len())]
                    );
                }
            }
            let _ = self.db.upsert_storage_pool(&pool).await;
        }
        Ok(())
    }

    async fn get_or_connect_peer(&self, peer_id: &str) -> NexusResult<iroh::endpoint::Connection> {
        {
            let map = self.connections.lock().await;
            if let Some(conn) = map.get(peer_id) {
                if conn.close_reason().is_none() {
                    return Ok(conn.clone());
                }
            }
        }

        let node = self
            .db
            .get_node(peer_id)
            .await?
            .ok_or_else(|| NexusError::Network(format!("Pair inconnu: {peer_id}")))?;
        if node.trust_status == TrustStatus::Revoked {
            return Err(NexusError::PermissionDenied("Ce pair a été révoqué".into()));
        }

        let addr_json = node
            .iroh_node_addr_json
            .ok_or_else(|| NexusError::Network("Adresse iroh manquante pour ce pair".into()))?;
        let remote_addr: EndpointAddr = serde_json::from_str(&addr_json)
            .map_err(|e| NexusError::Network(format!("Adresse iroh invalide: {e}")))?;

        let conn = tokio::time::timeout(
            std::time::Duration::from_secs(12),
            self.endpoint.connect(remote_addr, ALPN_NEXUS_MESH),
        )
        .await
        .map_err(|_| NexusError::Network("Impossible de joindre le PC distant (timeout)".into()))?
        .map_err(|e| NexusError::Network(format!("Échec connexion QUIC: {e}")))?;

        self.connections
            .lock()
            .await
            .insert(peer_id.to_string(), conn.clone());
        Ok(conn)
    }

    async fn peer_transport(&self, peer_id: &str) -> TransportKind {
        if let Some(conn) = self.connections.lock().await.get(peer_id) {
            if conn.close_reason().is_none() {
                return detect_transport_kind(conn);
            }
        }
        TransportKind::Wan
    }

    async fn rpc_on_conn(
        &self,
        conn: &iroh::endpoint::Connection,
        req: &MeshRequest,
    ) -> NexusResult<MeshResponse> {
        let (mut send, mut recv) = conn
            .open_bi()
            .await
            .map_err(|e| NexusError::Network(format!("open_bi failed: {e}")))?;
        write_frame(&mut send, req).await?;
        let _ = send.finish();
        read_frame(&mut recv).await
    }

    async fn heartbeat_all_peers(&self) {
        let my_id = self.local_node_id();
        let nodes = match self.db.list_nodes().await {
            Ok(n) => n,
            Err(_) => return,
        };
        let local_pools = self.local_shared_pools().await.unwrap_or_default();
        let addr_json = self.current_endpoint_addr_json().unwrap_or_default();

        for node in nodes {
            if node.node_id == my_id || node.trust_status != TrustStatus::Trusted {
                continue;
            }
            let started = std::time::Instant::now();
            match self.get_or_connect_peer(&node.node_id).await {
                Ok(conn) => {
                    let req = MeshRequest::Ping {
                        sent_at_ms: Utc::now().timestamp_millis(),
                        device_name: self.config.device_name.clone(),
                        endpoint_addr_json: addr_json.clone(),
                        shared_pools: local_pools.clone(),
                    };
                    match tokio::time::timeout(
                        std::time::Duration::from_secs(5),
                        self.rpc_on_conn(&conn, &req),
                    )
                    .await
                    {
                        Ok(Ok(MeshResponse::Pong { shared_pools, .. })) => {
                            let rtt = started.elapsed().as_millis() as i64;
                            let transport = detect_transport_kind(&conn);
                            let _ = self
                                .db
                                .update_node_telemetry(&node.node_id, transport, Some(rtt), None)
                                .await;
                            let _ = self.import_remote_pools(&node.node_id, shared_pools).await;
                        }
                        _ => {
                            let _ = self
                                .db
                                .update_node_telemetry(
                                    &node.node_id,
                                    TransportKind::Offline,
                                    None,
                                    None,
                                )
                                .await;
                        }
                    }
                }
                Err(_) => {
                    let _ = self
                        .db
                        .update_node_telemetry(&node.node_id, TransportKind::Offline, None, None)
                        .await;
                }
            }
        }
    }

    fn cipher_for_peer(&self, peer_node_id: &str) -> NexusResult<E2eeCipher> {
        let local_pub = self.identity.public_bytes();
        let remote_id: iroh::EndpointId = peer_node_id
            .parse()
            .map_err(|e| NexusError::Crypto(format!("invalid peer endpoint id: {e}")))?;
        let remote_pub: [u8; 32] = *remote_id.as_bytes();
        E2eeCipher::derive_pair_key(&local_pub, &remote_pub, b"rift-chunk-xchacha20-v1")
    }
}

// ----------------------------------------------------------------------------
// Framing & Filesystem Helpers
// ----------------------------------------------------------------------------

async fn write_frame<T: Serialize>(
    send: &mut iroh::endpoint::SendStream,
    msg: &T,
) -> NexusResult<()> {
    let bytes = serde_json::to_vec(msg)?;
    if bytes.len() > MAX_FRAME_BYTES {
        return Err(NexusError::Network("Frame exceeds max size".into()));
    }
    let len = (bytes.len() as u32).to_be_bytes();
    send.write_all(&len)
        .await
        .map_err(|e| NexusError::Network(format!("stream write len failed: {e}")))?;
    send.write_all(&bytes)
        .await
        .map_err(|e| NexusError::Network(format!("stream write body failed: {e}")))?;
    Ok(())
}

async fn read_frame<T: for<'de> Deserialize<'de>>(
    recv: &mut iroh::endpoint::RecvStream,
) -> NexusResult<T> {
    let mut len_buf = [0u8; 4];
    recv.read_exact(&mut len_buf)
        .await
        .map_err(|e| NexusError::Network(format!("stream read len failed: {e}")))?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len > MAX_FRAME_BYTES {
        return Err(NexusError::Network("Incoming frame too large".into()));
    }
    let mut body = vec![0u8; len];
    recv.read_exact(&mut body)
        .await
        .map_err(|e| NexusError::Network(format!("stream read body failed: {e}")))?;
    let val = serde_json::from_slice(&body)?;
    Ok(val)
}

fn detect_transport_kind(conn: &iroh::endpoint::Connection) -> TransportKind {
    // Inspect iroh active paths: private LAN IP -> Lan, public direct IP -> Wan, relay -> Relay.
    for path in conn.paths().into_iter() {
        if !path.is_selected() {
            continue;
        }
        match path.remote_addr() {
            iroh::TransportAddr::Ip(sock) => {
                let ip = sock.ip();
                let is_lan = match ip {
                    std::net::IpAddr::V4(v4) => {
                        v4.is_private() || v4.is_loopback() || v4.is_link_local()
                    }
                    std::net::IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local(),
                };
                return if is_lan {
                    TransportKind::Lan
                } else {
                    TransportKind::Wan
                };
            }
            iroh::TransportAddr::Relay(_) => return TransportKind::Relay,
            _ => {}
        }
    }
    TransportKind::Wan
}

pub fn resolve_safe_path(root: &Path, rel_path: &str) -> NexusResult<PathBuf> {
    let clean = rel_path.trim().trim_start_matches(['/', '\\']);
    let mut out = root.to_path_buf();
    for comp in Path::new(clean).components() {
        match comp {
            Component::Normal(seg) => out.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(NexusError::PermissionDenied(
                    "Chemin relatif invalide (traversal interdit)".into(),
                ));
            }
        }
    }
    Ok(out)
}

fn read_local_dir_entries(
    root: &Path,
    pool_id: &str,
    owner_node_id: &str,
    mount_prefix: &str,
    rel_path: &str,
    is_local: bool,
) -> NexusResult<Vec<RemoteDirEntry>> {
    let dir_path = resolve_safe_path(root, rel_path)?;
    let mut entries = Vec::new();
    let clean_parent = rel_path.trim().trim_matches(['/', '\\']);

    for entry in fs::read_dir(&dir_path)? {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => continue,
        };
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        let name = entry.file_name().to_string_lossy().to_string();
        let child_rel = if clean_parent.is_empty() {
            name.clone()
        } else {
            format!("{clean_parent}/{name}")
        };
        let modified_at = meta
            .modified()
            .ok()
            .map(DateTime::<Utc>::from)
            .unwrap_or_else(Utc::now);

        entries.push(RemoteDirEntry {
            name,
            rel_path: child_rel.clone(),
            virtual_path: join_virtual_path(mount_prefix, &child_rel),
            pool_id: pool_id.to_string(),
            owner_node_id: owner_node_id.to_string(),
            is_dir: meta.is_dir(),
            size_bytes: if meta.is_dir() { 0 } else { meta.len() },
            modified_at,
            is_pinned: is_local,
            is_local,
        });
    }

    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(entries)
}

fn read_local_range(path: &Path, offset: u64, length: u32) -> NexusResult<(Vec<u8>, u64)> {
    let mut file = fs::File::open(path)?;
    let total_size = file.metadata()?.len();
    if offset >= total_size || length == 0 {
        return Ok((Vec::new(), total_size));
    }
    file.seek(SeekFrom::Start(offset))?;
    let to_read = (length as u64).min(total_size - offset) as usize;
    let mut buf = vec![0u8; to_read];
    let n = file.read(&mut buf)?;
    buf.truncate(n);
    Ok((buf, total_size))
}

fn write_local_chunk(path: &Path, offset: u64, truncate: bool, data: &[u8]) -> NexusResult<()> {
    let mut opts = OpenOptions::new();
    opts.create(true).write(true);
    if truncate {
        opts.truncate(true);
    }
    let mut file = opts.open(path)?;
    file.seek(SeekFrom::Start(offset))?;
    file.write_all(data)?;
    file.flush()?;
    Ok(())
}

fn normalize_mount_prefix(mount_prefix: &str, fallback_name: &str) -> String {
    let raw = if mount_prefix.trim().is_empty() {
        fallback_name
    } else {
        mount_prefix
    };
    let clean: String = raw
        .trim()
        .trim_matches(['/', '\\'])
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    format!("/{}", if clean.is_empty() { "Pool" } else { &clean })
}

pub fn join_virtual_path(mount_prefix: &str, rel_path: &str) -> String {
    let prefix = mount_prefix.trim_end_matches('/');
    let rel = rel_path.trim_start_matches(['/', '\\']);
    if rel.is_empty() {
        prefix.to_string()
    } else {
        format!("{prefix}/{rel}")
    }
}

fn estimate_folder_size_fast(root: &Path, max_entries: usize) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![root.to_path_buf()];
    let mut visited = 0usize;

    while let Some(dir) = stack.pop() {
        if visited >= max_entries {
            break;
        }
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            visited += 1;
            if visited >= max_entries {
                break;
            }
            if let Ok(meta) = entry.metadata() {
                if meta.is_file() {
                    total = total.saturating_add(meta.len());
                } else if meta.is_dir() {
                    stack.push(entry.path());
                }
            }
        }
    }
    total
}
