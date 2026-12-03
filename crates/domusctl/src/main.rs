use std::path::PathBuf;

use anyhow::{Context, Result};
use chrono::{Duration, Utc};
use clap::{Parser, Subcommand};
use domus_core::{DomusConfig, LeasePriority, TraitValue};
use domus_starlark::{ScriptEngine, simulate};
use domus_store::Store;
use reqwest::Client;
use serde_json::{Value, json};

#[derive(Debug, Parser)]
#[command(name = "domusctl", about = "CLI for the domusd home automation kernel")]
struct Cli {
    /// Base URL of a running domusd instance.
    #[arg(
        long,
        env = "DOMUSD_URL",
        default_value = "http://127.0.0.1:8080",
        global = true
    )]
    url: String,

    /// Optional bearer token for authenticated domusd instances.
    #[arg(long, env = "DOMUSD_API_TOKEN", global = true)]
    token: Option<String>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Validate declarative config directory (TOML + Starlark + entity refs).
    Check {
        /// Path to config directory containing domusd.toml.
        config: PathBuf,
    },
    /// Replay recorded SQLite events against a config directory with a virtual clock.
    Simulate {
        /// Path to config directory containing domusd.toml.
        config: PathBuf,
        /// Optional SQLite database with recorded events.
        #[arg(long)]
        db: Option<PathBuf>,
        /// Number of hours to step with synthetic 30-minute reconcile ticks.
        #[arg(long, default_value_t = 24)]
        hours: i64,
    },
    /// Show kernel health and summary.
    Health,
    /// List entities (or inspect a single entity).
    Get {
        /// Optional entity id.
        entity_id: Option<String>,
    },
    /// Acquire a manual lease on an entity trait.
    Set {
        entity_id: String,
        /// Turn power on/off.
        #[arg(long)]
        power: Option<bool>,
        /// Set brightness percentage (0-100).
        #[arg(long)]
        brightness: Option<f32>,
        /// Set color temperature in Kelvin.
        #[arg(long)]
        kelvin: Option<u16>,
        /// Lease owner tag.
        #[arg(long, default_value = "cli:domusctl")]
        owner: String,
        /// Optional TTL in seconds.
        #[arg(long)]
        ttl: Option<i64>,
        /// Reason recorded in lease provenance.
        #[arg(long, default_value = "manual cli command")]
        reason: String,
    },
    /// Explain why an entity is in its current state (lease arbitration stack).
    Explain { entity_id: String },
    /// List unadopted devices in the discovery inbox.
    Discover,
    /// List driver health statuses.
    Drivers,
    /// List recent causal traces.
    Traces {
        #[arg(long)]
        entity_id: Option<String>,
        #[arg(long, default_value_t = 25)]
        limit: i64,
    },
    /// Trigger hot-reload of the running daemon's config directory.
    Reload,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let base_url = cli.url.clone();
    let token = cli.token.clone();
    match cli.command {
        Command::Check { config } => {
            let cfg = DomusConfig::load_dir(&config)?;
            ScriptEngine::validate_config(&cfg, Utc::now())?;
            println!(
                "OK: '{}' ({} rooms, {} entities, {} groups, {} scenes, {} automations, {} dashboards)",
                cfg.name,
                cfg.rooms.len(),
                cfg.entities.len(),
                cfg.groups.len(),
                cfg.scenes.len(),
                cfg.automations.len(),
                cfg.dashboards.len(),
            );
            Ok(())
        }
        Command::Simulate { config, db, hours } => {
            let cfg = DomusConfig::load_dir(&config)?;
            ScriptEngine::validate_config(&cfg, Utc::now())?;
            let events = if let Some(db_path) = db {
                let store = Store::open(&db_path).await?;
                store.replay_events(None, None).await?
            } else {
                Vec::new()
            };
            let start = events
                .first()
                .map_or_else(|| Utc::now() - Duration::hours(hours), |e| e.timestamp);
            let steps = (hours * 2).max(1);
            let ticks: Vec<_> = (0..=steps)
                .map(|i| start + Duration::minutes(i * 30))
                .collect();
            let report = simulate(&cfg, &events, &ticks);
            println!("{}", serde_json::to_string_pretty(&report)?);
            if !report.errors.is_empty() {
                anyhow::bail!(
                    "simulation encountered {} script error(s)",
                    report.errors.len()
                );
            }
            Ok(())
        }
        Command::Health => {
            let v = api_get(&base_url, token.as_deref(), "/api/v1/health").await?;
            println!("{}", serde_json::to_string_pretty(&v)?);
            Ok(())
        }
        Command::Get { entity_id } => {
            let path = match entity_id {
                Some(id) => format!("/api/v1/entities/{id}"),
                None => "/api/v1/entities".to_string(),
            };
            let v = api_get(&base_url, token.as_deref(), &path).await?;
            println!("{}", serde_json::to_string_pretty(&v)?);
            Ok(())
        }
        Command::Set {
            entity_id,
            power,
            brightness,
            kelvin,
            owner,
            ttl,
            reason,
        } => {
            let desired = if let Some(on) = power {
                TraitValue::Switchable { on }
            } else if let Some(pct) = brightness {
                TraitValue::Dimmable {
                    brightness_pct: pct,
                }
            } else if let Some(k) = kelvin {
                TraitValue::ColorTemp { kelvin: k }
            } else {
                anyhow::bail!("specify one of --power, --brightness, or --kelvin");
            };
            let body = json!({
                "owner": owner,
                "priority": LeasePriority::Manual,
                "desired": desired,
                "reason": reason,
                "ttl_seconds": ttl,
            });
            let v = api_post(
                &base_url,
                token.as_deref(),
                &format!("/api/v1/entities/{entity_id}/leases"),
                body,
            )
            .await?;
            println!("{}", serde_json::to_string_pretty(&v)?);
            Ok(())
        }
        Command::Explain { entity_id } => {
            let v = api_get(
                &base_url,
                token.as_deref(),
                &format!("/api/v1/entities/{entity_id}/explain"),
            )
            .await?;
            println!("{}", serde_json::to_string_pretty(&v)?);
            Ok(())
        }
        Command::Discover => {
            let v = api_get(&base_url, token.as_deref(), "/api/v1/discovery").await?;
            println!("{}", serde_json::to_string_pretty(&v)?);
            Ok(())
        }
        Command::Drivers => {
            let v = api_get(&base_url, token.as_deref(), "/api/v1/drivers").await?;
            println!("{}", serde_json::to_string_pretty(&v)?);
            Ok(())
        }
        Command::Traces { entity_id, limit } => {
            let path = match entity_id {
                Some(id) => {
                    format!("/api/v1/traces?entity_id={id}&limit={limit}")
                }
                None => format!("/api/v1/traces?limit={limit}"),
            };
            let v = api_get(&base_url, token.as_deref(), &path).await?;
            println!("{}", serde_json::to_string_pretty(&v)?);
            Ok(())
        }
        Command::Reload => {
            let v = api_post(
                &base_url,
                token.as_deref(),
                "/api/v1/config/reload",
                json!({}),
            )
            .await?;
            println!("{}", serde_json::to_string_pretty(&v)?);
            Ok(())
        }
    }
}

fn client_req(
    client: &Client,
    base_url: &str,
    token: Option<&str>,
    method: reqwest::Method,
    path: &str,
) -> reqwest::RequestBuilder {
    let url = format!("{}{path}", base_url.trim_end_matches('/'));
    let mut req = client.request(method, url);
    if let Some(tok) = token {
        req = req.bearer_auth(tok);
    }
    req
}

async fn api_get(base_url: &str, token: Option<&str>, path: &str) -> Result<Value> {
    let client = Client::new();
    let resp = client_req(&client, base_url, token, reqwest::Method::GET, path)
        .send()
        .await
        .with_context(|| format!("GET {path}"))?;
    let status = resp.status();
    let body: Value = resp.json().await?;
    if !status.is_success() {
        anyhow::bail!("HTTP {status}: {body}");
    }
    Ok(body)
}

async fn api_post(base_url: &str, token: Option<&str>, path: &str, body: Value) -> Result<Value> {
    let client = Client::new();
    let resp = client_req(&client, base_url, token, reqwest::Method::POST, path)
        .json(&body)
        .send()
        .await
        .with_context(|| format!("POST {path}"))?;
    let status = resp.status();
    let out: Value = resp.json().await?;
    if !status.is_success() {
        anyhow::bail!("HTTP {status}: {out}");
    }
    Ok(out)
}
