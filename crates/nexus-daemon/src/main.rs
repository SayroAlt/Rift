use nexus_core::NexusConfig;
use nexus_db::NexusDatabase;
use tracing::info;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "nexus_daemon=info,nexus_db=info".into()),
        )
        .init();

    let config = NexusConfig::load_or_default()?;
    let db = NexusDatabase::connect(&config.database_path()).await?;
    let summary = db.get_mesh_summary().await?;

    info!(
        device = %config.device_name,
        db = %config.database_path().display(),
        nodes = summary.total_nodes,
        pools = summary.total_pools,
        files = summary.indexed_files,
        "NexusMesh headless daemon bootstrapped (Step 1)"
    );

    Ok(())
}
