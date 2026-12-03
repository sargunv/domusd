mod api;
mod config_git;
mod runtime;

use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use domus_store::Store;
use metrics_exporter_prometheus::PrometheusBuilder;
use tracing::info;
use tracing_subscriber::EnvFilter;

use crate::api::build_router;
use crate::runtime::KernelRuntime;

#[derive(Debug, Parser)]
#[command(name = "domusd", about = "Declarative home automation microkernel")]
struct Args {
    /// Path to declarative config directory (containing domusd.toml).
    #[arg(long, env = "DOMUSD_CONFIG_DIR")]
    config: PathBuf,

    /// Path to SQLite WAL database file.
    #[arg(long, env = "DOMUSD_DB", default_value = "domusd.db")]
    db: PathBuf,

    /// HTTP listen address.
    #[arg(long, env = "DOMUSD_ADDR", default_value = "127.0.0.1:8080")]
    addr: SocketAddr,

    /// Optional directory containing built web SPA assets.
    #[arg(long, env = "DOMUSD_WEB_DIR")]
    web_dir: Option<PathBuf>,

    /// Optional bearer API token for API protection.
    #[arg(long, env = "DOMUSD_API_TOKEN")]
    api_token: Option<String>,

    /// Comma-separated IP addresses of trusted reverse proxies allowed to pass
    /// `Remote-User` identity headers (e.g. Caddy + Authelia).
    #[arg(long, env = "DOMUSD_TRUSTED_PROXY_IPS", value_delimiter = ',')]
    trusted_proxy_ips: Vec<IpAddr>,

    /// Log format: text or json.
    #[arg(long, env = "DOMUSD_LOG_FORMAT", default_value = "text")]
    log_format: String,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    init_tracing(&args.log_format);

    let prometheus = PrometheusBuilder::new().install_recorder()?;
    let store = Store::open(&args.db).await?;
    let trusted: HashSet<IpAddr> = args.trusted_proxy_ips.into_iter().collect();
    let runtime = KernelRuntime::boot(
        args.config.clone(),
        store,
        prometheus,
        args.api_token.clone(),
        trusted,
    )
    .await?;

    let app = build_router(runtime, args.web_dir.clone());
    let listener = tokio::net::TcpListener::bind(args.addr).await?;
    info!(
        addr = %args.addr,
        config = %args.config.display(),
        db = %args.db.display(),
        "domusd listening"
    );
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}

fn init_tracing(format: &str) {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,domusd=debug,domus_bridge_ha=info"));
    if format == "json" {
        tracing_subscriber::fmt()
            .with_env_filter(filter)
            .json()
            .init();
    } else {
        tracing_subscriber::fmt().with_env_filter(filter).init();
    }
}
