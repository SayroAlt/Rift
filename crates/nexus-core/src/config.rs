use crate::error::{NexusError, NexusResult};
use crate::models::{DeviceType, DEFAULT_CHUNK_SIZE};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkConfig {
    /// Local mDNS service discovery enabled for ultra-low-latency LAN routing.
    pub enable_mdns: bool,
    /// Enable NAT hole-punching & DERP/relay fallback for WAN access.
    pub enable_wan_relay: bool,
    /// Optional explicit QUIC bind port (0 = OS ephemeral port).
    pub quic_port: u16,
    /// mDNS service type announced on LAN.
    pub mdns_service_type: String,
}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            enable_mdns: true,
            enable_wan_relay: true,
            quic_port: 0,
            mdns_service_type: "_nexusmesh._udp.local.".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VfsConfig {
    /// Automatically mount the unified storage pool on startup.
    pub auto_mount: bool,
    /// Local loopback WebDAV server port used for zero-driver mounting (Z:\ or /mnt/nexus).
    pub webdav_port: u16,
    /// Preferred mount point (Windows drive letter e.g. "Z:" or Linux mount path).
    pub mount_point: String,
    /// Maximum local LRU streaming cache size in bytes (default: 4 GiB).
    pub stream_cache_max_bytes: u64,
}

impl Default for VfsConfig {
    fn default() -> Self {
        #[cfg(target_os = "windows")]
        let mount_point = "Z:".to_string();
        #[cfg(not(target_os = "windows"))]
        let mount_point = "/mnt/nexusmesh".to_string();

        Self {
            auto_mount: true,
            webdav_port: 49210,
            mount_point,
            stream_cache_max_bytes: 4 * 1024 * 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncConfig {
    /// Fixed Blake3 chunk size in bytes.
    pub chunk_size: usize,
    /// Enable universal clipboard synchronization across trusted nodes.
    pub enable_universal_clipboard: bool,
    /// Mobile auto-offload: only upload photos/videos when charging + on LAN Wi-Fi.
    pub mobile_offload_wifi_charging_only: bool,
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            chunk_size: DEFAULT_CHUNK_SIZE,
            enable_universal_clipboard: true,
            mobile_offload_wifi_charging_only: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NexusConfig {
    pub device_name: String,
    pub device_type: DeviceType,
    pub data_dir: PathBuf,
    pub network: NetworkConfig,
    pub vfs: VfsConfig,
    pub sync: SyncConfig,
}

impl NexusConfig {
    pub fn default_data_dir() -> PathBuf {
        ProjectDirs::from("io", "nexusmesh", "NexusMesh")
            .map(|dirs| dirs.data_local_dir().to_path_buf())
            .unwrap_or_else(|| PathBuf::from(".nexusmesh"))
    }

    pub fn default_device_name() -> String {
        std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_else(|_| "NexusNode".to_string())
    }

    pub fn config_file_path(&self) -> PathBuf {
        self.data_dir.join("config.json")
    }

    pub fn database_path(&self) -> PathBuf {
        self.data_dir.join("nexusmesh.db")
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.data_dir.join("chunk_cache")
    }

    pub fn load_or_default() -> NexusResult<Self> {
        let data_dir = Self::default_data_dir();
        fs::create_dir_all(&data_dir)?;

        let config_path = data_dir.join("config.json");
        if config_path.exists() {
            let raw = fs::read_to_string(&config_path)?;
            let cfg: Self = serde_json::from_str(&raw)
                .map_err(|e| NexusError::Config(format!("invalid config.json: {e}")))?;
            fs::create_dir_all(cfg.cache_dir())?;
            return Ok(cfg);
        }

        let cfg = Self {
            device_name: Self::default_device_name(),
            device_type: DeviceType::current_os(),
            data_dir,
            network: NetworkConfig::default(),
            vfs: VfsConfig::default(),
            sync: SyncConfig::default(),
        };

        fs::create_dir_all(cfg.cache_dir())?;
        cfg.save()?;
        Ok(cfg)
    }

    pub fn save(&self) -> NexusResult<()> {
        fs::create_dir_all(&self.data_dir)?;
        let serialized = serde_json::to_string_pretty(self)?;
        fs::write(self.config_file_path(), serialized)?;
        Ok(())
    }
}
