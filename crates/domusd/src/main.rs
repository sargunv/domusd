mod agent_backend;
mod api;
mod config_git;
mod runtime;

use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use domus_agent::{AgentAutonomy, AgentConfig};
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

    /// Optional OpenAI-compatible base URL for the embedded agent harness
    /// (e.g. http://litellm:4000/v1).
    #[arg(long, env = "DOMUSD_AGENT_BASE_URL")]
    agent_base_url: Option<String>,

    /// API key for the embedded agent harness.
    #[arg(long, env = "DOMUSD_AGENT_API_KEY")]
    agent_api_key: Option<String>,

    /// Model name for the embedded agent harness (e.g. deepseek-chat).
    #[arg(long, env = "DOMUSD_AGENT_MODEL")]
    agent_model: Option<String>,

    /// Agent config autonomy mode: direct (default) or propose.
    #[arg(long, env = "DOMUSD_AGENT_AUTONOMY", default_value = "direct")]
    agent_autonomy: String,

    /// Maximum multi-turn tool calls per agent prompt.
    #[arg(long, env = "DOMUSD_AGENT_MAX_TURNS", default_value_t = 12)]
    agent_max_turns: usize,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    init_tracing(&args.log_format);

    let prometheus = PrometheusBuilder::new().install_recorder()?;
    let store = Store::open(&args.db).await?;
    let trusted: HashSet<IpAddr> = args.trusted_proxy_ips.into_iter().collect();

    let agent_config = match (args.agent_base_url, args.agent_api_key, args.agent_model) {
        (Some(base_url), Some(api_key), Some(model))
            if !base_url.trim().is_empty()
                && !api_key.trim().is_empty()
                && !model.trim().is_empty() =>
        {
            let autonomy = match args.agent_autonomy.trim().to_ascii_lowercase().as_str() {
                "direct" => AgentAutonomy::Direct,
                "propose" => AgentAutonomy::Propose,
                other => anyhow::bail!(
                    "invalid DOMUSD_AGENT_AUTONOMY '{other}': expected 'direct' or 'propose'"
                ),
            };
            Some(AgentConfig {
                base_url,
                api_key,
                model,
                autonomy,
                max_turns: args.agent_max_turns.max(1),
            })
        }
        _ => None,
    };

    let runtime = KernelRuntime::boot(
        args.config.clone(),
        store,
        prometheus,
        args.api_token.clone(),
        trusted,
        agent_config,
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
