mod agent_backend;
mod agent_runs;
mod api;
mod config_git;
mod discovery_draft;
mod lsp;
mod oidc;
mod runtime;

use std::collections::HashSet;
use std::future::IntoFuture;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use domus_agent::{AgentAutonomy, AgentConfig};
use domus_matter::{DEFAULT_MATTER_PORT, MatterBridgeConfig};
use domus_store::Store;
use metrics_exporter_prometheus::PrometheusBuilder;
use tracing::info;
use tracing_subscriber::EnvFilter;

use crate::api::{build_media_router, build_router};
use crate::oidc::{OidcAuth, OidcConfig};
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

    /// Optional listen address for a LAN-facing listener that serves only the public
    /// `/media` and `/stream` routes, so speakers can fetch audio without the API
    /// being exposed. Point `spotify.stream_base_url` at it.
    #[arg(long, env = "DOMUSD_STREAM_ADDR")]
    stream_addr: Option<SocketAddr>,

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

    /// Comma-separated usernames automatically provisioned with the `admin` role.
    #[arg(long, env = "DOMUSD_ADMIN_USERS", value_delimiter = ',')]
    admin_users: Vec<String>,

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

    /// Optional fast/tiny model for generating Steward thread titles.
    #[arg(long, env = "DOMUSD_AGENT_TITLE_MODEL")]
    agent_title_model: Option<String>,

    /// Agent config autonomy mode: direct (default) or propose.
    #[arg(long, env = "DOMUSD_AGENT_AUTONOMY", default_value = "direct")]
    agent_autonomy: String,

    /// Maximum multi-turn tool calls per agent prompt (0 = unlimited).
    #[arg(long, env = "DOMUSD_AGENT_MAX_TURNS", default_value_t = 0)]
    agent_max_turns: usize,

    /// Optional OIDC issuer URL (enables native OIDC login, e.g. Authelia).
    #[arg(long, env = "DOMUSD_OIDC_ISSUER")]
    oidc_issuer: Option<String>,

    /// OIDC client ID.
    #[arg(long, env = "DOMUSD_OIDC_CLIENT_ID")]
    oidc_client_id: Option<String>,

    /// OIDC client secret.
    #[arg(long, env = "DOMUSD_OIDC_CLIENT_SECRET")]
    oidc_client_secret: Option<String>,

    /// External public URL for OIDC redirects (e.g. https://domusd.example.com).
    #[arg(long, env = "DOMUSD_PUBLIC_URL")]
    public_url: Option<String>,

    /// Secret key for signing OIDC session cookies (32+ bytes recommended).
    #[arg(long, env = "DOMUSD_SESSION_SECRET")]
    session_secret: Option<String>,

    /// Set the Secure attribute on auth cookies. Defaults to whether
    /// `--public-url` is https, so a plain-HTTP dev setup works without it.
    #[arg(long, env = "DOMUSD_SECURE_COOKIES", action = clap::ArgAction::Set)]
    secure_cookies: Option<bool>,

    /// Enable embedded Rust Matter bridge (rs-matter) for local LAN voice control.
    #[arg(long, env = "DOMUSD_MATTER_ENABLED", default_value_t = false)]
    matter_enabled: bool,

    /// Matter bridge UDP port.
    #[arg(long, env = "DOMUSD_MATTER_PORT", default_value_t = DEFAULT_MATTER_PORT)]
    matter_port: u16,

    /// 12-bit Matter commissioning discriminator (0..=4095).
    #[arg(long, env = "DOMUSD_MATTER_DISCRIMINATOR", default_value_t = 3840)]
    matter_discriminator: u16,

    /// 27-bit Matter setup passcode.
    #[arg(long, env = "DOMUSD_MATTER_PASSCODE", default_value_t = 2020_2021)]
    matter_passcode: u32,

    /// Optional LAN network interface name for Matter mDNS (e.g. enp0s31f6).
    #[arg(long, env = "DOMUSD_MATTER_INTERFACE")]
    matter_interface: Option<String>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let _ = rustls::crypto::ring::default_provider().install_default();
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
                title_model: args.agent_title_model.filter(|s| !s.trim().is_empty()),
                autonomy,
                max_turns: args.agent_max_turns,
            })
        }
        _ => None,
    };

    let oidc_auth = if let Some(issuer) = args.oidc_issuer.filter(|s| !s.trim().is_empty()) {
        let client_id = args
            .oidc_client_id
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                anyhow::anyhow!("DOMUSD_OIDC_CLIENT_ID is required when DOMUSD_OIDC_ISSUER is set")
            })?;
        let client_secret = args
            .oidc_client_secret
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "DOMUSD_OIDC_CLIENT_SECRET is required when DOMUSD_OIDC_ISSUER is set"
                )
            })?;
        let public_url = args
            .public_url
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                anyhow::anyhow!("DOMUSD_PUBLIC_URL is required when DOMUSD_OIDC_ISSUER is set")
            })?;
        Some(OidcAuth::new(OidcConfig {
            issuer,
            client_id,
            client_secret,
            secure_cookies: args
                .secure_cookies
                .unwrap_or_else(|| public_url.starts_with("https://")),
            public_url,
            session_secret: args
                .session_secret
                .map(String::into_bytes)
                .unwrap_or_default(),
        })?)
    } else {
        None
    };

    let state_dir = args
        .db
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."))
        .to_path_buf();
    let matter_storage_dir = state_dir.join("matter");
    let matter_config = MatterBridgeConfig {
        enabled: args.matter_enabled,
        port: args.matter_port,
        discriminator: args.matter_discriminator,
        passcode: args.matter_passcode,
        storage_dir: Some(matter_storage_dir),
        interface: args.matter_interface.filter(|s| !s.trim().is_empty()),
        ..Default::default()
    };

    let runtime = KernelRuntime::boot(
        args.config.clone(),
        state_dir,
        store,
        prometheus,
        args.api_token.clone(),
        trusted,
        args.admin_users,
        agent_config,
        oidc_auth,
        matter_config,
    )
    .await?;

    let app = build_router(runtime.clone(), args.web_dir.clone());
    let listener = tokio::net::TcpListener::bind(args.addr).await?;
    info!(
        addr = %args.addr,
        config = %args.config.display(),
        db = %args.db.display(),
        "domusd listening"
    );
    let server = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    );
    let media_server = match args.stream_addr {
        Some(addr) => {
            let listener = tokio::net::TcpListener::bind(addr).await?;
            info!(addr = %addr, "domusd media/stream listener");
            Some(axum::serve(listener, build_media_router(runtime.clone())))
        }
        None => None,
    };
    let media = async {
        match media_server {
            Some(s) => s.into_future().await,
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        res = server.into_future() => res?,
        res = media => res?,
        () = shutdown_signal() => info!("shutting down"),
    }
    runtime.shutdown().await;
    // Exit without waiting on long-lived blocking driver tasks, as the default signal handling did.
    std::process::exit(0);
}

/// SIGINT or SIGTERM.
async fn shutdown_signal() {
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sig) => {
                sig.recv().await;
            }
            Err(_) => std::future::pending().await,
        }
    };
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        () = terminate => {}
    }
}

fn init_tracing(format: &str) {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,domusd=debug"));
    if format == "json" {
        tracing_subscriber::fmt()
            .with_env_filter(filter)
            .json()
            .init();
    } else {
        tracing_subscriber::fmt().with_env_filter(filter).init();
    }
}
