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
    /// Discover Apple TVs on the local network via mDNS (`_companion-link._tcp` & `_airplay._tcp`).
    AtvDiscover {
        /// Discovery window in seconds.
        #[arg(long, default_value_t = 3)]
        timeout_secs: u64,
    },
    /// Interactively pair with an Apple TV (Companion Link and/or AirPlay 2) and print credentials.
    AtvPair {
        /// Apple TV IPv4 address or hostname.
        host: String,
        /// Protocol to pair: `companion`, `airplay`, or `both`.
        #[arg(long, default_value = "both")]
        protocol: String,
        /// Optional explicit Companion Link port (resolved via mDNS if omitted).
        #[arg(long)]
        companion_port: Option<u16>,
        /// AirPlay 2 port (default 7000).
        #[arg(long, default_value_t = 7000)]
        airplay_port: u16,
        /// Display name shown on the Apple TV during pairing.
        #[arg(long, default_value = "domusd")]
        name: String,
    },
    /// Authorize Google Smart Device Management (SDM) for Nest thermostats and print a durable refresh token.
    NestAuth {
        /// Google Device Access Project ID (UUID).
        #[arg(long, env = "DOMUSD_NEST_PROJECT_ID")]
        project_id: String,
        /// Google OAuth 2.0 Client ID.
        #[arg(long, env = "DOMUSD_NEST_CLIENT_ID")]
        client_id: String,
        /// Google OAuth 2.0 Client Secret.
        #[arg(long, env = "DOMUSD_NEST_CLIENT_SECRET")]
        client_secret: String,
        /// Authorized OAuth redirect URI configured on the GCP OAuth client.
        #[arg(long, default_value = "https://www.google.com")]
        redirect_uri: String,
        /// Optional authorization code or full redirected URL (if omitted, prompts interactively).
        #[arg(long)]
        code: Option<String>,
    },
    /// Authenticate with GE SmartHQ (supports MFA) and print a durable refresh token.
    SmarthqAuth {
        /// SmartHQ account email address (prompts if omitted).
        #[arg(long)]
        email: Option<String>,
        /// SmartHQ account region (`US` or `EU`).
        #[arg(long, default_value = "US")]
        region: String,
    },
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
        Command::AtvDiscover { timeout_secs } => {
            let found = atv::discover(std::time::Duration::from_secs(timeout_secs.max(1))).await?;
            println!("{}", serde_json::to_string_pretty(&found)?);
            Ok(())
        }
        Command::AtvPair {
            host,
            protocol,
            companion_port,
            airplay_port,
            name,
        } => {
            let proto = protocol.trim().to_ascii_lowercase();
            let do_companion = matches!(proto.as_str(), "companion" | "both");
            let do_airplay = matches!(proto.as_str(), "airplay" | "both");
            if !do_companion && !do_airplay {
                anyhow::bail!("--protocol must be 'companion', 'airplay', or 'both'");
            }
            if do_companion {
                let port = match companion_port {
                    Some(p) => p,
                    None => {
                        let ip: std::net::IpAddr = host.parse().with_context(|| {
                            format!("pass an IPv4 address or --companion-port (got '{host}')")
                        })?;
                        atv::resolve_companion_port(ip, std::time::Duration::from_secs(3))
                            .await?
                            .ok_or_else(|| {
                                anyhow::anyhow!(
                                    "could not discover _companion-link._tcp port for {host}; pass --companion-port"
                                )
                            })?
                    }
                };
                println!("Starting Companion Link pairing with {host}:{port}...");
                let pairing = atv::CompanionPairing::start(&host, port).await?;
                let pin = prompt_pin("Enter the 4-digit Companion PIN shown on your Apple TV: ")?;
                let creds = pairing.finish(&pin, &name).await?;
                println!("COMPANION_CREDENTIALS={}", creds.to_credential_string());
            }
            if do_airplay {
                println!("Starting AirPlay 2 pairing with {host}:{airplay_port}...");
                let pairing = atv::AirPlayPairing::start(&host, airplay_port).await?;
                let pin = prompt_pin("Enter the 4-digit AirPlay PIN shown on your Apple TV: ")?;
                let creds = pairing.finish(&pin, Some(&name)).await?;
                println!("AIRPLAY_CREDENTIALS={}", creds.to_credential_string());
            }
            Ok(())
        }
        Command::NestAuth {
            project_id,
            client_id,
            client_secret,
            redirect_uri,
            code,
        } => {
            let auth_url =
                domus_drivers::nest_oauth_authorize_url(&project_id, &client_id, &redirect_uri);
            let raw_code = match code {
                Some(c) => c,
                None => {
                    println!(
                        "1. Verify your GCP OAuth app is set to 'In Production' (not 'Testing')"
                    );
                    println!("   so Google issues a non-expiring refresh token.");
                    println!("2. Open this URL in your browser and approve access:\n");
                    println!("   {auth_url}\n");
                    prompt_pin(
                        "3. Paste the full redirected URL (or just the `code=` parameter): ",
                    )?
                }
            };
            let auth_code = domus_drivers::extract_oauth_code(&raw_code)?;
            let (access_token, refresh_token) = domus_drivers::nest_oauth_exchange_code(
                &client_id,
                &client_secret,
                &redirect_uri,
                &auth_code,
            )
            .await?;

            println!("\nOAuth token exchange succeeded! Verifying SDM device list...");
            let http = Client::new();
            let devices =
                domus_drivers::sdm_list_devices(&http, &project_id, &access_token).await?;
            for dev in &devices {
                println!(
                    "  - {} ({})",
                    domus_drivers::short_device_id(&dev.name),
                    dev.device_type
                );
            }
            println!("\nAdd to domusd.env:");
            println!("DOMUSD_NEST_CLIENT_ID={client_id}");
            println!("DOMUSD_NEST_CLIENT_SECRET={client_secret}");
            println!("DOMUSD_NEST_REFRESH_TOKEN={refresh_token}");
            Ok(())
        }
        Command::SmarthqAuth { email, region } => {
            let username = match email {
                Some(e) => e,
                None => prompt_pin("SmartHQ email: ")?,
            };
            let password = prompt_pin("SmartHQ password: ")?;
            let token =
                match domus_drivers::smarthq_login_start(&username, &password, &region).await? {
                    domus_drivers::SmartHqLoginOutcome::Authenticated(tok) => tok,
                    domus_drivers::SmartHqLoginOutcome::MfaRequired {
                        mut session,
                        methods,
                    } => {
                        let method = methods.first().map(String::as_str).unwrap_or("email");
                        println!("MFA required — sending verification code via '{method}'...");
                        session.send_code(method).await?;
                        let code = prompt_pin("Enter the SmartHQ MFA verification code: ")?;
                        session.submit_code(&code).await?
                    }
                };
            let rt = token.refresh_token.ok_or_else(|| {
                anyhow::anyhow!("SmartHQ did not return a refresh_token in OAuth response")
            })?;
            println!("\nAdd to domusd.env:");
            println!("DOMUSD_SMARTHQ_REFRESH_TOKEN={rt}");
            Ok(())
        }
    }
}

fn prompt_pin(prompt: &str) -> Result<String> {
    use std::io::{self, Write};
    print!("{prompt}");
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    let trimmed = line.trim().to_string();
    if trimmed.is_empty() {
        anyhow::bail!("empty PIN");
    }
    Ok(trimmed)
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
