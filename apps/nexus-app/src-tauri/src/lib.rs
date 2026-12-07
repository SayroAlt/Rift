use nexus_core::config::NexusConfig;
use nexus_db::NexusDatabase;
use std::sync::Arc;
use tauri::Manager;
use tracing::info;

/// Application state shared across all Tauri IPC commands.
pub struct AppState {
    pub config: NexusConfig,
    pub db: Arc<NexusDatabase>,
}

#[tauri::command]
async fn get_app_status(state: tauri::State<'_, AppState>) -> Result<serde_json::Value, String> {
    let summary = state
        .db
        .get_mesh_summary()
        .await
        .map_err(|e| e.to_string())?;

    Ok(serde_json::json!({
        "app": "NexusMesh",
        "version": env!("CARGO_PKG_VERSION"),
        "device_name": state.config.device_name,
        "webdav_port": state.config.vfs.webdav_port,
        "summary": summary
    }))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "nexus_core=info,nexus_db=info,nexus_app_lib=info".into()),
        )
        .init();

    tauri::Builder::default()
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
            info!(?db_path, "Initializing NexusMesh SQLite database");

            let db = tauri::async_runtime::block_on(async {
                NexusDatabase::connect(&db_path).await
            })
            .map_err(|e| {
                Box::new(std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))
                    as Box<dyn std::error::Error>
            })?;

            app.manage(AppState {
                config,
                db: Arc::new(db),
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![get_app_status])
        .run(tauri::generate_context!())
        .expect("error while running NexusMesh Tauri application");
}
