use nexus_core::config::NexusConfig;
use nexus_core::{ClipboardItem, MeshNode, NodePermission, StoragePool, TransferRecord, TrustStatus};
use nexus_db::NexusDatabase;
use nexus_net::{BandwidthSample, DiscoveredLanPeer, MeshEngine, PairingTicketInfo, RemoteDirEntry};
use nexus_vfs::{is_drive_mounted, mount_virtual_drive, start_webdav_server, unmount_virtual_drive, VfsStatus};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::Manager;
use tauri_plugin_dialog::DialogExt;
use tokio::sync::RwLock;
use tracing::{info, warn};
use uuid::Uuid;

/// Shared application state accessible from all Tauri IPC commands.
pub struct AppState {
    pub config: NexusConfig,
    pub db: Arc<NexusDatabase>,
    pub mesh: Arc<MeshEngine>,
    pub vfs_status: Arc<RwLock<VfsStatus>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalDriveInfo {
    pub path: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DashboardState {
    pub app: String,
    pub version: String,
    pub device_name: String,
    pub local_node_id: String,
    pub local_fingerprint: String,
    pub endpoint_addr_json: String,
    pub summary: nexus_core::MeshSummary,
    pub nodes: Vec<MeshNode>,
    pub pools: Vec<StoragePool>,
    pub lan_peers: Vec<DiscoveredLanPeer>,
    pub bandwidth_samples: Vec<BandwidthSample>,
    pub vfs: VfsStatus,
}

// ----------------------------------------------------------------------------
// Dashboard & Topology
// ----------------------------------------------------------------------------

#[tauri::command]
async fn get_dashboard_state(state: tauri::State<'_, AppState>) -> Result<DashboardState, String> {
    let summary = state.db.get_mesh_summary().await.map_err(|e| e.to_string())?;
    let nodes = state.db.list_nodes().await.map_err(|e| e.to_string())?;
    let pools = state
        .db
        .list_storage_pools()
        .await
        .map_err(|e| e.to_string())?;
    let lan_peers = state.mesh.discovered_lan_peers();
    let bandwidth_samples = state.mesh.bandwidth_samples();
    let endpoint_addr_json = state
        .mesh
        .current_endpoint_addr_json()
        .unwrap_or_default();

    let mut vfs = state.vfs_status.read().await.clone();
    vfs.is_mounted = is_drive_mounted(&vfs.mount_point);

    Ok(DashboardState {
        app: "Rift".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        device_name: state.config.device_name.clone(),
        local_node_id: state.mesh.local_node_id(),
        local_fingerprint: state.mesh.local_fingerprint(),
        endpoint_addr_json,
        summary,
        nodes,
        pools,
        lan_peers,
        bandwidth_samples,
        vfs,
    })
}

#[tauri::command]
async fn list_local_drives() -> Result<Vec<LocalDriveInfo>, String> {
    let mut drives = Vec::new();
    #[cfg(target_os = "windows")]
    {
        for letter in b'C'..=b'Z' {
            let root = format!("{}:\\", letter as char);
            if std::path::Path::new(&root).exists() {
                drives.push(LocalDriveInfo {
                    path: root.clone(),
                    label: format!("Disque local ({}:)", letter as char),
                });
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(home) = std::env::var("HOME") {
            drives.push(LocalDriveInfo {
                path: home,
                label: "Dossier personnel ($HOME)".into(),
            });
        }
        drives.push(LocalDriveInfo {
            path: "/".into(),
            label: "Racine système (/)".into(),
        });
    }
    Ok(drives)
}

#[tauri::command]
async fn pick_folder_dialog(app: tauri::AppHandle) -> Result<Option<String>, String> {
    let picked = tokio::task::spawn_blocking(move || app.dialog().file().blocking_pick_folder())
        .await
        .map_err(|e| e.to_string())?;
    Ok(picked.map(|p| p.to_string()))
}

// ----------------------------------------------------------------------------
// Storage Pooling (Share Real Disks / Folders)
// ----------------------------------------------------------------------------

#[tauri::command]
async fn add_storage_pool(
    state: tauri::State<'_, AppState>,
    name: String,
    local_path: String,
    mount_prefix: String,
    quota_gb: u64,
    auto_offload_target: bool,
) -> Result<StoragePool, String> {
    state
        .mesh
        .add_local_storage_pool(name, local_path, mount_prefix, quota_gb, auto_offload_target)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn remove_storage_pool(
    state: tauri::State<'_, AppState>,
    pool_id: String,
) -> Result<(), String> {
    state
        .db
        .delete_storage_pool(&pool_id)
        .await
        .map_err(|e| e.to_string())
}

// ----------------------------------------------------------------------------
// Zero-Config P2P Pairing & Zero-Trust Security
// ----------------------------------------------------------------------------

#[tauri::command]
async fn generate_pairing_ticket(
    state: tauri::State<'_, AppState>,
) -> Result<PairingTicketInfo, String> {
    state
        .mesh
        .generate_pairing_ticket()
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn pair_with_peer(
    state: tauri::State<'_, AppState>,
    ticket_or_addr: String,
    code_override: Option<String>,
) -> Result<MeshNode, String> {
    state
        .mesh
        .pair_with_peer(&ticket_or_addr, code_override)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn set_peer_trust(
    state: tauri::State<'_, AppState>,
    node_id: String,
    revoked: bool,
) -> Result<(), String> {
    let trust = if revoked {
        TrustStatus::Revoked
    } else {
        TrustStatus::Trusted
    };
    state
        .db
        .update_node_trust(&node_id, trust)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_permissions(state: tauri::State<'_, AppState>) -> Result<Vec<NodePermission>, String> {
    state
        .db
        .list_permissions()
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn set_permission(
    state: tauri::State<'_, AppState>,
    node_id: String,
    pool_id: String,
    can_read: bool,
    can_write: bool,
    can_delete: bool,
    can_pin: bool,
) -> Result<(), String> {
    let perm = NodePermission {
        permission_id: Uuid::new_v4().to_string(),
        node_id,
        pool_id,
        path_pattern: "/*".into(),
        can_read,
        can_write,
        can_delete,
        can_pin,
        created_at: chrono::Utc::now(),
    };
    state
        .db
        .upsert_permission(&perm)
        .await
        .map_err(|e| e.to_string())
}

// ----------------------------------------------------------------------------
// Unified Explorer (Browse, Stream, Download, Upload, Pin, Delete)
// ----------------------------------------------------------------------------

#[tauri::command]
async fn list_directory(
    state: tauri::State<'_, AppState>,
    pool_id: String,
    rel_path: String,
) -> Result<Vec<RemoteDirEntry>, String> {
    state
        .mesh
        .list_pool_dir(&pool_id, &rel_path)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn download_file_dialog(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    pool_id: String,
    rel_path: String,
    file_name: String,
) -> Result<Option<TransferRecord>, String> {
    let picked = tokio::task::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_file_name(&file_name)
            .blocking_save_file()
    })
    .await
    .map_err(|e| e.to_string())?;

    let Some(dest) = picked else {
        return Ok(None);
    };
    let dest_path = PathBuf::from(dest.to_string());
    let tr = state
        .mesh
        .download_file_to_path(&pool_id, &rel_path, &dest_path)
        .await
        .map_err(|e| e.to_string())?;
    Ok(Some(tr))
}

#[tauri::command]
async fn upload_files_dialog(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    pool_id: String,
    current_rel_path: String,
) -> Result<Vec<TransferRecord>, String> {
    let picked = tokio::task::spawn_blocking(move || app.dialog().file().blocking_pick_files())
        .await
        .map_err(|e| e.to_string())?;

    let Some(files) = picked else {
        return Ok(Vec::new());
    };

    let mut results = Vec::new();
    let prefix = current_rel_path.trim().trim_matches('/');
    for f in files {
        let src = PathBuf::from(f.to_string());
        let name = src
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("upload.bin");
        let dest_rel = if prefix.is_empty() {
            name.to_string()
        } else {
            format!("{prefix}/{name}")
        };
        let tr = state
            .mesh
            .upload_file_to_pool(&pool_id, &dest_rel, &src)
            .await
            .map_err(|e| e.to_string())?;
        results.push(tr);
    }
    Ok(results)
}

#[tauri::command]
async fn create_folder(
    state: tauri::State<'_, AppState>,
    pool_id: String,
    rel_path: String,
) -> Result<(), String> {
    state
        .mesh
        .create_dir_in_pool(&pool_id, &rel_path)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn delete_entry(
    state: tauri::State<'_, AppState>,
    pool_id: String,
    rel_path: String,
) -> Result<(), String> {
    state
        .mesh
        .delete_in_pool(&pool_id, &rel_path)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn pin_file_offline(
    state: tauri::State<'_, AppState>,
    pool_id: String,
    rel_path: String,
) -> Result<String, String> {
    let path = state
        .mesh
        .pin_file_offline(&pool_id, &rel_path)
        .await
        .map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().to_string())
}

#[tauri::command]
async fn open_file_in_os(
    state: tauri::State<'_, AppState>,
    pool_id: String,
    rel_path: String,
) -> Result<String, String> {
    let pool = state
        .db
        .get_storage_pool(&pool_id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Pool introuvable".to_string())?;

    let target_path = if pool.is_local {
        let root = pool
            .local_path
            .ok_or_else(|| "Chemin local manquant".to_string())?;
        nexus_net::resolve_safe_path(std::path::Path::new(&root), &rel_path)
            .map_err(|e| e.to_string())?
    } else {
        state
            .mesh
            .pin_file_offline(&pool_id, &rel_path)
            .await
            .map_err(|e| e.to_string())?
    };

    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer.exe")
            .arg(&target_path)
            .spawn();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("xdg-open")
            .arg(&target_path)
            .spawn();
    }
    Ok(target_path.to_string_lossy().to_string())
}

// ----------------------------------------------------------------------------
// Transfers, Quick Drop & Universal Clipboard
// ----------------------------------------------------------------------------

#[tauri::command]
async fn list_transfers(state: tauri::State<'_, AppState>) -> Result<Vec<TransferRecord>, String> {
    state.db.list_transfers(50).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn quick_drop_dialog(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    target_node_id: String,
) -> Result<Vec<TransferRecord>, String> {
    let picked = tokio::task::spawn_blocking(move || app.dialog().file().blocking_pick_files())
        .await
        .map_err(|e| e.to_string())?;
    let Some(files) = picked else {
        return Ok(Vec::new());
    };

    let mut out = Vec::new();
    for f in files {
        let tr = state
            .mesh
            .quick_drop_file(&target_node_id, &PathBuf::from(f.to_string()))
            .await
            .map_err(|e| e.to_string())?;
        out.push(tr);
    }
    Ok(out)
}

#[tauri::command]
async fn list_clipboard(state: tauri::State<'_, AppState>) -> Result<Vec<ClipboardItem>, String> {
    state
        .db
        .list_clipboard_items(30)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn push_clipboard(
    state: tauri::State<'_, AppState>,
    text: String,
) -> Result<ClipboardItem, String> {
    state
        .mesh
        .push_clipboard_text(text)
        .await
        .map_err(|e| e.to_string())
}

// ----------------------------------------------------------------------------
// Local WebDAV Virtual Drive Mount (Z:\)
// ----------------------------------------------------------------------------

#[tauri::command]
async fn mount_vfs(
    state: tauri::State<'_, AppState>,
    mount_point: Option<String>,
) -> Result<VfsStatus, String> {
    let mut vfs = state.vfs_status.write().await;
    if let Some(mp) = mount_point {
        if !mp.trim().is_empty() {
            vfs.mount_point = mp;
        }
    }
    match mount_virtual_drive(&vfs.mount_point, &vfs.webdav_url) {
        Ok(msg) => {
            vfs.is_mounted = true;
            vfs.last_message = msg;
            Ok(vfs.clone())
        }
        Err(e) => {
            vfs.last_message = e.to_string();
            Err(e.to_string())
        }
    }
}

#[tauri::command]
async fn unmount_vfs(state: tauri::State<'_, AppState>) -> Result<VfsStatus, String> {
    let mut vfs = state.vfs_status.write().await;
    match unmount_virtual_drive(&vfs.mount_point) {
        Ok(msg) => {
            vfs.is_mounted = false;
            vfs.last_message = msg;
            Ok(vfs.clone())
        }
        Err(e) => Err(e.to_string()),
    }
}

#[tauri::command]
async fn open_vfs_in_explorer(state: tauri::State<'_, AppState>) -> Result<(), String> {
    let vfs = state.vfs_status.read().await;
    #[cfg(target_os = "windows")]
    {
        let target = if is_drive_mounted(&vfs.mount_point) {
            format!("{}\\", vfs.mount_point.trim_end_matches('\\'))
        } else {
            let port = state.config.vfs.webdav_port;
            format!("\\\\127.0.0.1@{port}\\DavWWWRoot")
        };
        let _ = std::process::Command::new("explorer.exe")
            .arg(target)
            .spawn();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = std::process::Command::new("xdg-open")
            .arg(&vfs.webdav_url)
            .spawn();
    }
    Ok(())
}

// ----------------------------------------------------------------------------
// Tauri Application Bootstrap
// ----------------------------------------------------------------------------

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                "nexus_core=info,nexus_db=info,nexus_net=info,nexus_vfs=info,nexus_app_lib=info"
                    .into()
            }),
        )
        .init();

    let mut builder = tauri::Builder::default();

    #[cfg(desktop)]
    {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }));
    }

    builder
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_os::init())
        .setup(|app| {
            let config = NexusConfig::load_or_default().map_err(|e| {
                Box::new(std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))
                    as Box<dyn std::error::Error>
            })?;

            let db_path = config.database_path();
            info!(?db_path, "Initializing Rift SQLite database");

            let (db, mesh, webdav_url) = tauri::async_runtime::block_on(async {
                let db = Arc::new(NexusDatabase::connect(&db_path).await?);
                let mesh = MeshEngine::start(config.clone(), db.clone()).await?;
                let webdav_url = match start_webdav_server(mesh.clone(), config.vfs.webdav_port).await {
                    Ok(url) => url,
                    Err(e) => {
                        warn!(error = %e, "Preferred WebDAV port busy, binding ephemeral port");
                        start_webdav_server(mesh.clone(), 0).await?
                    }
                };
                Ok::<_, nexus_core::NexusError>((db, mesh, webdav_url))
            })
            .map_err(|e| {
                Box::new(std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))
                    as Box<dyn std::error::Error>
            })?;

            let mount_point = config.vfs.mount_point.clone();
            let vfs_status = Arc::new(RwLock::new(VfsStatus {
                running: true,
                webdav_url,
                mount_point: mount_point.clone(),
                is_mounted: is_drive_mounted(&mount_point),
                last_message: "Serveur WebDAV local prêt".into(),
            }));

            app.manage(AppState {
                config,
                db,
                mesh,
                vfs_status,
            });

            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.set_focus();
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_dashboard_state,
            list_local_drives,
            pick_folder_dialog,
            add_storage_pool,
            remove_storage_pool,
            generate_pairing_ticket,
            pair_with_peer,
            set_peer_trust,
            list_permissions,
            set_permission,
            list_directory,
            download_file_dialog,
            upload_files_dialog,
            create_folder,
            delete_entry,
            pin_file_offline,
            open_file_in_os,
            list_transfers,
            quick_drop_dialog,
            list_clipboard,
            push_clipboard,
            mount_vfs,
            unmount_vfs,
            open_vfs_in_explorer,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Rift Tauri application");
}
