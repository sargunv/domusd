use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use anyhow::{Context, Result};
use chrono::{Duration, Utc};
use domus_agent::AgentConfig;
use domus_core::config::{AutomationFile, BridgesConfig, SpotifyConfig};
use domus_core::{
    AutomationManifest, AutomationState, BridgeMessage, DashboardPage, DiscoveredDevice,
    DomusConfig, DriverHealth, EventPayload, ExplainReport, KernelEvent, KernelState,
    LeasePriority, ObservedTrait, SchedulePlan, TraceSpan, TraitKind, TraitValue, ValueQuality,
};
use domus_drivers::{
    AppleTvCredentials, AppleTvDeviceTarget, AwairDeviceTarget, DriverDispatcher, DriverEvent,
    EspHomeDeviceTarget, EspHomeNativeTarget, LutronLeapOptions, NestSdmOptions,
    SOLOIST_API_KEY_ENV, SmartHqOptions, SonosDeviceTarget, SpotifySettings, TuyaDeviceTarget,
    TuyaVersionPref, WebOsDeviceTarget, Zigbee2MqttOptions, parse_tuya_local_key,
    spawn_apple_tv_driver, spawn_awair_pollers, spawn_esphome_drivers, spawn_esphome_native_driver,
    spawn_lifx_poller, spawn_lutron_leap_driver, spawn_nest_sdm_driver, spawn_smarthq_driver,
    spawn_sonos_drivers, spawn_tuya_driver, spawn_webos_drivers, spawn_zigbee2mqtt_driver,
};
use domus_matter::{MatterBridge, MatterBridgeConfig};
use domus_starlark::{ScriptAction, ScriptEngine};
use domus_store::Store;
use metrics::{counter, gauge};
use metrics_exporter_prometheus::PrometheusHandle;
use serde_json::json;
use tokio::sync::{Mutex, Notify, RwLock, Semaphore, broadcast, mpsc};
use tracing::{info, warn};
use uuid::Uuid;

use crate::agent_runs::AgentRunRegistry;
use crate::config_git::{
    ConfigCommitDiff, ConfigHistoryResponse, commit_diff, ensure_git_initialized, list_commits,
};
use crate::oidc::OidcAuth;

/// What a lease, lease release, or scene activation did.
pub struct MutationOutcome {
    pub events_recorded: usize,
    pub commands_emitted: usize,
    pub trace_id: Uuid,
    /// Commands a driver couldn't deliver, so clients can say so instead of
    /// waiting for a change that won't come.
    pub command_failures: Vec<CommandFailure>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct CommandFailure {
    pub entity_id: String,
    pub driver: String,
    pub error: String,
}

fn command_failures(events: &[KernelEvent]) -> Vec<CommandFailure> {
    events
        .iter()
        .filter_map(|ev| match &ev.payload {
            EventPayload::CommandEmitted {
                entity_id,
                driver,
                error: Some(error),
                ..
            } => Some(CommandFailure {
                entity_id: entity_id.clone(),
                driver: driver.clone(),
                error: error.clone(),
            }),
            _ => None,
        })
        .collect()
}

/// Resolve `[spotify]` against the state dir; the API key only ever comes from the environment.
fn spotify_settings(cfg: &SpotifyConfig, state_dir: &Path) -> SpotifySettings {
    let absolute = |p: PathBuf| std::path::absolute(&p).unwrap_or(p);
    let base = state_dir.join("spotify");
    SpotifySettings {
        data_dir: absolute(PathBuf::from(cfg.soloist_data_dir.trim())),
        cache_dir: absolute(
            cfg.soloist_cache_dir
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map_or_else(|| base.join("cache"), PathBuf::from),
        ),
        install_dir: absolute(base.join("bin")),
        run_dir: absolute(base.join("run")),
        stream_base_url: cfg.stream_base_url.trim().trim_end_matches('/').to_string(),
        api_key: std::env::var(SOLOIST_API_KEY_ENV)
            .ok()
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty()),
    }
}

#[derive(Default)]
pub struct PairingSessions {
    pub apple_tv: HashMap<String, (Instant, AppleTvPairingSession)>,
    pub smarthq_mfa: HashMap<String, (Instant, domus_drivers::SmartHqMfaSession)>,
}

pub enum AppleTvPairingSession {
    Companion(atv::CompanionPairing),
    AirPlay(atv::AirPlayPairing),
}

impl PairingSessions {
    pub fn prune_expired(&mut self) {
        let ttl = std::time::Duration::from_secs(600);
        let now = Instant::now();
        self.apple_tv
            .retain(|_, (created, _)| now.saturating_duration_since(*created) < ttl);
        self.smarthq_mfa
            .retain(|_, (created, _)| now.saturating_duration_since(*created) < ttl);
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ActionInvokeResult {
    pub action: String,
    pub handled_by: Vec<String>,
    pub immediate_actions: usize,
    pub delayed_actions: usize,
    pub trace_id: Uuid,
}

#[derive(Clone, Default)]
struct CachedDeviceObservation {
    values: HashMap<TraitKind, (TraitValue, chrono::DateTime<Utc>)>,
    quality: Option<ValueQuality>,
}

type DriverObservationCache = HashMap<(String, String), CachedDeviceObservation>;

#[derive(Clone)]
pub struct KernelRuntime {
    pub config_dir: PathBuf,
    /// Persistent local state dir (the database's directory).
    pub state_dir: PathBuf,
    pub state: Arc<RwLock<KernelState>>,
    /// Serializes lease snapshot persistence so older snapshots never overwrite
    /// newer state in SQLite under concurrent writes.
    pub lease_persist_lock: Arc<Mutex<()>>,
    /// Serializes declarative config writes, git commits, rollbacks, and reloads.
    pub config_mutation_lock: Arc<Mutex<()>>,
    /// Caps concurrent `git` diff subprocesses for `/api/v1/config/diff`.
    diff_semaphore: Arc<Semaphore>,
    /// Caps concurrent LSP diagnostic and definition blocking jobs across sockets.
    pub lsp_semaphore: Arc<Semaphore>,
    /// Per-session locks serializing concurrent user turns in an agent session.
    session_locks: Arc<Mutex<HashMap<Uuid, Arc<Mutex<()>>>>>,
    /// Tracks detached streaming agent runs per session.
    pub agent_runs: AgentRunRegistry,
    /// Pending delayed intent tasks keyed by automation name, cancelled when a
    /// newer invocation supersedes them or config reloads.
    pending_delays: Arc<Mutex<HashMap<String, Vec<tokio::task::AbortHandle>>>>,
    /// Wakes the deterministic `schedule(clock, inputs)` timer loop when inputs,
    /// automation state, or config change.
    schedule_wake: Arc<Notify>,
    /// Handles for native driver background tasks restarted on bridge/secret changes.
    native_driver_tasks: Arc<Mutex<Vec<tokio::task::JoinHandle<()>>>>,
    /// Last active `[bridges]` config snapshot so topology-only edits do not tear down
    /// healthy live driver connections.
    last_bridges: Arc<Mutex<Option<BridgesConfig>>>,
    /// Set whenever admin secrets or pairing flows update credentials, forcing driver restart on reload.
    bridges_dirty: Arc<AtomicBool>,
    /// Optional freshly minted SmartHQ `(access_token, expires_at)` from interactive
    /// login/MFA so the driver starts without burning an immediate `/oauth2/token` refresh.
    seeded_smarthq_token: Arc<Mutex<Option<(String, Instant)>>>,
    /// Latest per-trait observations cached by `(driver, external_device)` so newly adopted
    /// entities receive their initial state immediately after a topology reload.
    raw_driver_observations: Arc<RwLock<DriverObservationCache>>,
    /// Dispatches live hardware commands across native LAN drivers.
    pub dispatcher: DriverDispatcher,
    /// Short-lived interactive pairing / MFA sessions for Web UI onboarding.
    pub pairing_sessions: Arc<Mutex<PairingSessions>>,
    pub store: Store,
    pub events_tx: broadcast::Sender<KernelEvent>,
    pub prometheus: PrometheusHandle,
    pub started_at: Instant,
    pub api_token: Option<String>,
    pub trusted_proxies: Arc<HashSet<IpAddr>>,
    pub admin_users: Arc<Vec<String>>,
    pub agent_config: Option<AgentConfig>,
    pub oidc: Option<OidcAuth>,
    pub matter: MatterBridge,
}

impl KernelRuntime {
    #[allow(clippy::too_many_arguments)]
    pub async fn boot(
        config_dir: PathBuf,
        state_dir: PathBuf,
        store: Store,
        prometheus: PrometheusHandle,
        api_token: Option<String>,
        trusted_proxies: HashSet<IpAddr>,
        admin_users: Vec<String>,
        agent_config: Option<AgentConfig>,
        oidc: Option<OidcAuth>,
        matter_config: MatterBridgeConfig,
    ) -> Result<Self> {
        let config = DomusConfig::load_dir(&config_dir)
            .with_context(|| format!("loading config from {}", config_dir.display()))?;
        let now = Utc::now();
        let cfg_check = config.clone();
        let manifests =
            tokio::task::spawn_blocking(move || -> Result<BTreeMap<String, AutomationManifest>> {
                ScriptEngine::validate_config(&cfg_check, now)?;
                let mut map = BTreeMap::new();
                for auto in &cfg_check.automations {
                    let m = ScriptEngine::inspect_automation(&auto.path, &auto.source)?;
                    map.insert(auto.name.clone(), m);
                }
                Ok(map)
            })
            .await
            .context("starlark validation task panicked")?
            .context("validating Starlark automations and dashboards")?;

        ensure_git_initialized(&config_dir, config.git_mode);

        let mut kernel_state = KernelState::new(config.clone());
        kernel_state.automation_manifests = manifests;
        let saved_leases = store.load_leases().await?;
        kernel_state.arbitrator.load_leases(saved_leases);
        let configured_drivers = config.bridges.configured_driver_names();
        let pruned_drivers = store.prune_driver_health(&configured_drivers).await?;
        if pruned_drivers > 0 {
            info!(
                pruned = pruned_drivers,
                "pruned stale driver_health rows for unconfigured bridges"
            );
        }
        for health in store.load_driver_health().await? {
            kernel_state.drivers.insert(health.driver.clone(), health);
        }
        let persisted_virtual = store.load_virtual_states().await?;
        kernel_state.seed_virtual_defaults(&persisted_virtual, now);
        kernel_state.automation_states = store.load_automation_states().await?;

        let (matter, mut matter_cmd_rx) = MatterBridge::start(matter_config, &config);
        let (events_tx, _) = broadcast::channel(512);
        let runtime = Self {
            config_dir,
            state_dir,
            state: Arc::new(RwLock::new(kernel_state)),
            lease_persist_lock: Arc::new(Mutex::new(())),
            config_mutation_lock: Arc::new(Mutex::new(())),
            diff_semaphore: Arc::new(Semaphore::new(4)),
            lsp_semaphore: Arc::new(Semaphore::new(4)),
            session_locks: Arc::new(Mutex::new(HashMap::new())),
            agent_runs: AgentRunRegistry::new(),
            pending_delays: Arc::new(Mutex::new(HashMap::new())),
            schedule_wake: Arc::new(Notify::new()),
            native_driver_tasks: Arc::new(Mutex::new(Vec::new())),
            last_bridges: Arc::new(Mutex::new(None)),
            bridges_dirty: Arc::new(AtomicBool::new(false)),
            seeded_smarthq_token: Arc::new(Mutex::new(None)),
            raw_driver_observations: Arc::new(RwLock::new(HashMap::new())),
            dispatcher: DriverDispatcher::new(),
            pairing_sessions: Arc::new(Mutex::new(PairingSessions::default())),
            store,
            events_tx,
            prometheus,
            started_at: Instant::now(),
            api_token,
            trusted_proxies: Arc::new(trusted_proxies),
            admin_users: Arc::new(admin_users),
            agent_config,
            oidc,
            matter,
        };

        let rt_matter = runtime.clone();
        tokio::spawn(async move {
            while let Some(cmd) = matter_cmd_rx.recv().await {
                if let Err(err) = rt_matter
                    .acquire_lease_api(
                        &cmd.entity_id,
                        "matter".to_string(),
                        LeasePriority::Manual,
                        cmd.desired,
                        cmd.reason,
                        Some(3600),
                    )
                    .await
                {
                    warn!(
                        entity_id = %cmd.entity_id,
                        error = %err,
                        "failed to apply inbound Matter command"
                    );
                }
            }
        });

        runtime.configure_spotify(&config).await;
        runtime.refresh_schedules().await;
        runtime.run_state_automations(false).await;
        runtime.spawn_background_tasks(&config).await;
        Ok(runtime)
    }

    /// Stop work that outlives the process otherwise (Spotify's Soloist and PulseAudio).
    pub async fn shutdown(&self) {
        self.dispatcher.spotify().shutdown().await;
    }

    async fn configure_spotify(&self, config: &DomusConfig) {
        let settings = config
            .spotify
            .as_ref()
            .map(|cfg| spotify_settings(cfg, &self.state_dir));
        self.dispatcher.spotify().configure(settings).await;
    }

    pub async fn session_lock(&self, session_id: Uuid) -> Arc<Mutex<()>> {
        let mut map = self.session_locks.lock().await;
        map.entry(session_id)
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    /// Mark stored bridge credentials dirty so the next `reload_config()` restarts drivers.
    pub fn mark_bridges_dirty(&self) {
        self.bridges_dirty.store(true, Ordering::Release);
    }

    /// Seed a freshly minted SmartHQ access token from interactive login/MFA so the
    /// SmartHQ driver uses it immediately without an extra refresh round-trip.
    pub async fn seed_smarthq_access_token(&self, access_token: String, expires_in: u64) {
        let expires_at =
            Instant::now() + std::time::Duration::from_secs(expires_in.saturating_sub(120).max(60));
        *self.seeded_smarthq_token.lock().await = Some((access_token, expires_at));
    }

    async fn spawn_background_tasks(&self, config: &DomusConfig) {
        // 1. Lease expiry ticker (1s)
        let rt_exp = self.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
            loop {
                interval.tick().await;
                rt_exp.tick_lease_expiry().await;
            }
        });

        // 2. Deterministic `schedule(clock, inputs)` exact timer loop
        let rt_sched = self.clone();
        tokio::spawn(async move {
            loop {
                let wait = match rt_sched.next_schedule_wake().await {
                    Some(at) => {
                        let delta = (at - Utc::now())
                            .to_std()
                            .unwrap_or(std::time::Duration::from_millis(50));
                        // Sleep slightly past the exact second boundary so `clock["now"] >= at`.
                        delta + std::time::Duration::from_millis(100)
                    }
                    None => std::time::Duration::from_secs(3600),
                };
                tokio::select! {
                    _ = tokio::time::sleep(wait) => {
                        rt_sched.refresh_schedules().await;
                    }
                    _ = rt_sched.schedule_wake.notified() => {
                        // Callers already ran `refresh_schedules()`; re-arm the timer.
                    }
                }
            }
        });

        // 3. Clock ticker (30s) for non-schedule state automations that declare `clock = True`
        let rt_rec = self.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(30));
            loop {
                interval.tick().await;
                rt_rec.run_state_automations(true).await;
            }
        });

        // 4. Native local LAN & cloud drivers (restarted on config reload)
        self.restart_native_drivers(config).await;
    }

    async fn restart_native_drivers(&self, config: &DomusConfig) {
        *self.last_bridges.lock().await = Some(config.bridges.clone());
        self.bridges_dirty.store(false, Ordering::Release);
        self.raw_driver_observations.write().await.clear();
        let configured_drivers = config.bridges.configured_driver_names();
        {
            let mut st = self.state.write().await;
            st.drivers.retain(|k, _| configured_drivers.contains(k));
        }
        let _ = self.store.prune_driver_health(&configured_drivers).await;
        let mut handles = self.native_driver_tasks.lock().await;
        for h in handles.drain(..) {
            h.abort();
        }
        self.dispatcher.reset().await;

        let db_secrets = self.store.load_all_secrets().await.unwrap_or_default();
        let resolve_secret = |file: Option<&str>, env_var: Option<&str>| -> Option<String> {
            file.and_then(|p| std::fs::read_to_string(p).ok())
                .or_else(|| env_var.and_then(|k| db_secrets.get(k).cloned()))
                .or_else(|| env_var.and_then(|k| std::env::var(k).ok()))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        };

        let has_any = !config.bridges.awair.is_empty()
            || config.bridges.lifx.is_some()
            || config.bridges.zigbee2mqtt.is_some()
            || !config.bridges.esphome.is_empty()
            || !config.bridges.webos.is_empty()
            || config.bridges.lutron_leap.is_some()
            || !config.bridges.sonos.is_empty()
            || !config.bridges.tuya.is_empty()
            || !config.bridges.apple_tv.is_empty()
            || config.bridges.nest_sdm.is_some()
            || config.bridges.smarthq.is_some();
        if !has_any {
            return;
        }
        let (dtx, mut drx) = mpsc::channel(512);
        if !config.bridges.awair.is_empty() {
            let targets = config
                .bridges
                .awair
                .iter()
                .map(|t| AwairDeviceTarget {
                    id: t.id.clone(),
                    host: t.host.clone(),
                    poll_interval_secs: t.poll_interval_secs,
                })
                .collect();
            handles.extend(spawn_awair_pollers(targets, dtx.clone()));
        }
        if let Some(lifx_cfg) = &config.bridges.lifx {
            let bcast = lifx_cfg
                .broadcast
                .parse::<Ipv4Addr>()
                .unwrap_or(Ipv4Addr::BROADCAST);
            let explicit_hosts: Vec<Ipv4Addr> = lifx_cfg
                .hosts
                .iter()
                .filter_map(|h| match h.trim().parse::<Ipv4Addr>() {
                    Ok(ip) => Some(ip),
                    Err(err) => {
                        warn!(host = %h, error = %err, "ignoring non-IPv4 LIFX host");
                        None
                    }
                })
                .collect();
            let (h, bulbs, poll_now) = spawn_lifx_poller(
                bcast,
                explicit_hosts,
                lifx_cfg.poll_interval_secs,
                dtx.clone(),
            );
            handles.push(h);
            self.dispatcher.register_lifx(bulbs, poll_now).await;
        }
        if let Some(z2m) = &config.bridges.zigbee2mqtt {
            let password = resolve_secret(None, z2m.password_env.as_deref());
            let (h, cmd) = spawn_zigbee2mqtt_driver(
                Zigbee2MqttOptions {
                    broker_host: z2m.broker_host.clone(),
                    broker_port: z2m.broker_port,
                    base_topic: z2m.base_topic.clone(),
                    username: z2m.username.clone(),
                    password,
                },
                dtx.clone(),
            );
            handles.push(h);
            self.dispatcher.register_z2m(cmd).await;
        }
        if let Some(leap) = &config.bridges.lutron_leap {
            let (h, cmd_tx) = spawn_lutron_leap_driver(
                LutronLeapOptions {
                    host: leap.host.clone(),
                    port: leap.port,
                    ca_cert_file: leap.ca_cert_file.clone(),
                    client_cert_file: leap.client_cert_file.clone(),
                    client_key_file: leap.client_key_file.clone(),
                },
                dtx.clone(),
            );
            handles.push(h);
            self.dispatcher.register_leap(cmd_tx).await;
        }
        self.dispatcher
            .set_media_presets(config.media_presets.clone())
            .await;
        if !config.bridges.sonos.is_empty() {
            let targets = config
                .bridges
                .sonos
                .iter()
                .map(|t| SonosDeviceTarget {
                    id: t.id.clone(),
                    host: t.host.clone(),
                    poll_interval_secs: t.poll_interval_secs,
                })
                .collect();
            let (sonos_handles, mut sonos_notifies, sonos_uuids) =
                spawn_sonos_drivers(targets, dtx.clone());
            handles.extend(sonos_handles);
            self.dispatcher.register_sonos_uuids(sonos_uuids).await;
            for t in &config.bridges.sonos {
                self.dispatcher
                    .register_sonos(t.id.clone(), t.host.clone(), sonos_notifies.remove(&t.id))
                    .await;
            }
        }
        if !config.bridges.esphome.is_empty() {
            let mut http_targets = Vec::new();
            for t in &config.bridges.esphome {
                let api_key = resolve_secret(t.api_key_file.as_deref(), t.api_key_env.as_deref());

                if let Some(api_key_b64) = api_key {
                    let (task, handle) = spawn_esphome_native_driver(
                        EspHomeNativeTarget {
                            id: t.id.clone(),
                            host: t.host.clone(),
                            port: t.port.unwrap_or(6053),
                            api_key_b64,
                            poll_interval_secs: t.poll_interval_secs,
                        },
                        dtx.clone(),
                    );
                    handles.push(task);
                    self.dispatcher
                        .register_esphome_native(t.id.clone(), handle)
                        .await;
                } else {
                    self.dispatcher
                        .register_esphome(t.id.clone(), t.host.clone())
                        .await;
                    http_targets.push(EspHomeDeviceTarget {
                        id: t.id.clone(),
                        host: t.host.clone(),
                        poll_interval_secs: t.poll_interval_secs,
                    });
                }
            }
            if !http_targets.is_empty() {
                handles.extend(spawn_esphome_drivers(http_targets, dtx.clone()));
            }
        }
        if !config.bridges.webos.is_empty() {
            let targets = config
                .bridges
                .webos
                .iter()
                .map(|t| WebOsDeviceTarget {
                    id: t.id.clone(),
                    host: t.host.clone(),
                    mac: t.mac.clone(),
                    client_key: t.client_key.clone(),
                })
                .collect();
            let (webos_handles, mut webos_cmds) = spawn_webos_drivers(targets, dtx.clone());
            handles.extend(webos_handles);
            for t in &config.bridges.webos {
                if let Some(cmd_handle) = webos_cmds.remove(&t.id) {
                    self.dispatcher
                        .register_webos(t.id.clone(), cmd_handle)
                        .await;
                }
            }
        }
        if !config.bridges.tuya.is_empty() {
            for t in &config.bridges.tuya {
                let raw_key =
                    resolve_secret(t.local_key_file.as_deref(), t.local_key_env.as_deref());

                let Some(raw_key) = raw_key else {
                    warn!(
                        target = %t.id,
                        env = t.local_key_env.as_deref().unwrap_or(""),
                        "tuya target configured without local_key_env or local_key_file; skipping"
                    );
                    continue;
                };
                let local_key = match parse_tuya_local_key(&raw_key) {
                    Ok(k) => k,
                    Err(err) => {
                        warn!(target = %t.id, error = %err, "invalid Tuya local_key; skipping");
                        continue;
                    }
                };
                let version = match TuyaVersionPref::parse(&t.version) {
                    Ok(v) => v,
                    Err(err) => {
                        warn!(target = %t.id, error = %err, "invalid Tuya protocol version; skipping");
                        continue;
                    }
                };
                let (task, handle) = spawn_tuya_driver(
                    TuyaDeviceTarget {
                        id: t.id.clone(),
                        host: t.host.clone(),
                        port: t.port,
                        device_id: t.device_id.clone(),
                        local_key,
                        version,
                        poll_interval_secs: t.poll_interval_secs,
                        switch_dp: t.switch_dp.clone(),
                        power_dp: t.power_dp.clone(),
                        power_scale: t.power_scale,
                        energy_dp: t.energy_dp.clone(),
                        energy_scale: t.energy_scale,
                    },
                    dtx.clone(),
                );
                handles.push(task);
                self.dispatcher.register_tuya(t.id.clone(), handle).await;
            }
        }
        if !config.bridges.apple_tv.is_empty() {
            let load_creds = |label: &str,
                              target_id: &str,
                              file: Option<&str>,
                              env_var: Option<&str>|
             -> Option<AppleTvCredentials> {
                let raw = resolve_secret(file, env_var)?;
                match AppleTvCredentials::parse(&raw) {
                    Ok(c) => Some(c),
                    Err(err) => {
                        warn!(
                            target = %target_id,
                            protocol = label,
                            error = %err,
                            "invalid Apple TV HAP credentials; ignoring protocol"
                        );
                        None
                    }
                }
            };
            for t in &config.bridges.apple_tv {
                let companion_credentials = load_creds(
                    "companion",
                    &t.id,
                    t.companion_credentials_file.as_deref(),
                    t.companion_credentials_env.as_deref(),
                );
                let airplay_credentials = load_creds(
                    "airplay",
                    &t.id,
                    t.airplay_credentials_file.as_deref(),
                    t.airplay_credentials_env.as_deref(),
                );
                if companion_credentials.is_none() && airplay_credentials.is_none() {
                    warn!(
                        target = %t.id,
                        "apple_tv target has neither companion nor airplay credentials configured; skipping"
                    );
                    continue;
                }
                let (task, handle) = spawn_apple_tv_driver(
                    AppleTvDeviceTarget {
                        id: t.id.clone(),
                        host: t.host.clone(),
                        companion_port: t.companion_port,
                        airplay_port: t.airplay_port,
                        companion_credentials,
                        airplay_credentials,
                        client_name: t.client_name.clone(),
                        poll_interval_secs: t.poll_interval_secs,
                    },
                    dtx.clone(),
                );
                handles.push(task);
                self.dispatcher
                    .register_apple_tv(t.id.clone(), handle)
                    .await;
            }
        }
        if let Some(nest) = &config.bridges.nest_sdm {
            let client_id = resolve_secret(
                nest.client_id_file.as_deref(),
                nest.client_id_env.as_deref(),
            );
            let client_secret = resolve_secret(
                nest.client_secret_file.as_deref(),
                nest.client_secret_env.as_deref(),
            );
            let refresh_token = resolve_secret(
                nest.refresh_token_file.as_deref(),
                nest.refresh_token_env.as_deref(),
            );
            match (client_id, client_secret, refresh_token) {
                (Some(client_id), Some(client_secret), Some(refresh_token)) => {
                    let (task, handle) = spawn_nest_sdm_driver(
                        NestSdmOptions {
                            project_id: nest.project_id.clone(),
                            client_id,
                            client_secret,
                            refresh_token,
                            refresh_token_file: nest
                                .refresh_token_file
                                .as_deref()
                                .map(PathBuf::from),
                            poll_interval_secs: nest.poll_interval_secs,
                        },
                        dtx.clone(),
                    );
                    handles.push(task);
                    self.dispatcher.register_nest_sdm(handle).await;
                }
                _ => {
                    warn!(
                        "nest_sdm bridge missing client_id, client_secret, or refresh_token; skipping"
                    );
                }
            }
        }
        if let Some(shq) = &config.bridges.smarthq {
            let refresh_token = resolve_secret(
                shq.refresh_token_file.as_deref(),
                shq.refresh_token_env.as_deref(),
            );
            if let Some(refresh_token) = refresh_token {
                let on_refresh_token_rotated = shq.refresh_token_env.as_ref().map(|env_name| {
                    let store = self.store.clone();
                    let secret_name = env_name.clone();
                    Arc::new(move |new_rt: String| {
                        let store = store.clone();
                        let secret_name = secret_name.clone();
                        Box::pin(async move {
                            if let Err(err) = store.set_secret(&secret_name, &new_rt, "").await {
                                warn!(
                                    secret = %secret_name,
                                    error = %err,
                                    "failed to persist rotated SmartHQ refresh token to secrets store"
                                );
                            } else {
                                info!(
                                    secret = %secret_name,
                                    "persisted rotated SmartHQ refresh token to secrets store"
                                );
                            }
                        })
                            as std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>
                    }) as domus_drivers::TokenRotateCallback
                });
                let initial_access_token = self.seeded_smarthq_token.lock().await.take();
                let saved_email = resolve_secret(None, Some("DOMUSD_SMARTHQ_EMAIL"));
                let saved_password = resolve_secret(None, Some("DOMUSD_SMARTHQ_PASSWORD"));
                let (task, handle) = spawn_smarthq_driver(
                    SmartHqOptions {
                        region: shq.region.clone(),
                        refresh_token,
                        refresh_token_file: shq.refresh_token_file.as_deref().map(PathBuf::from),
                        credentials: saved_email.zip(saved_password),
                        initial_access_token,
                        on_refresh_token_rotated,
                    },
                    dtx.clone(),
                );
                handles.push(task);
                self.dispatcher.register_smarthq(handle).await;
            } else {
                warn!("smarthq bridge missing refresh_token_env or refresh_token_file; skipping");
            }
        }
        drop(dtx);
        let rt_drv = self.clone();
        handles.push(tokio::spawn(async move {
            while let Some(ev) = drx.recv().await {
                let msg = match ev {
                    DriverEvent::Health(h) => BridgeMessage::DriverHealth(h),
                    DriverEvent::Discovery(d) => BridgeMessage::Discovery(d),
                    DriverEvent::Observation {
                        driver,
                        external_device,
                        values,
                        quality,
                    } => BridgeMessage::Observation {
                        driver,
                        external_device,
                        values,
                        quality,
                    },
                };
                rt_drv.handle_bridge_message(msg).await;
            }
        }));
    }

    pub async fn handle_bridge_message(&self, msg: BridgeMessage) {
        let now = Utc::now();
        let trace_id = Uuid::now_v7();
        let started = Instant::now();

        match msg {
            BridgeMessage::DriverHealth(health) => {
                let _ = self.store.upsert_driver_health(&health).await;
                let ev = {
                    let mut st = self.state.write().await;
                    st.record_driver_health(health.clone(), trace_id)
                };
                if let Some(ev) = ev {
                    self.publish_event(ev).await;
                }
            }
            BridgeMessage::Discovery(dev) => {
                let should_persist = {
                    let mut st = self.state.write().await;
                    st.record_discovery(dev.clone());
                    st.discovery_inbox
                        .contains_key(&(dev.driver.clone(), dev.external_id.clone()))
                };
                if should_persist {
                    let _ = self.store.upsert_discovery(&dev).await;
                }
            }
            BridgeMessage::Observation {
                driver,
                external_device,
                values,
                quality,
            } => {
                {
                    let mut cache = self.raw_driver_observations.write().await;
                    let entry = cache
                        .entry((driver.clone(), external_device.clone()))
                        .or_default();
                    entry.quality = Some(quality);
                    for val in &values {
                        // Never cache stateless event pulses (e.g. button presses).
                        if !matches!(val.kind(), TraitKind::Button | TraitKind::TriggerOnly) {
                            entry.values.insert(val.kind(), (val.clone(), now));
                        }
                    }
                }
                let mut emitted_events = Vec::new();
                let mut metrics_to_record = Vec::new();
                {
                    let mut st = self.state.write().await;
                    let bindings = st.lookup_bindings(&driver, &external_device).to_vec();
                    for (entity_id, declared_kind) in bindings {
                        if values.is_empty() {
                            self.matter.sync_reachability(&entity_id, quality);
                            if let Some(ev) = st.mark_quality(
                                &entity_id,
                                declared_kind,
                                &driver,
                                quality,
                                now,
                                trace_id,
                            ) {
                                emitted_events.push(ev);
                            }
                            continue;
                        }
                        for val in &values {
                            if val.kind() != declared_kind {
                                continue;
                            }
                            if let TraitValue::Button { button_id, press } = val {
                                emitted_events.push(KernelEvent {
                                    id: Uuid::now_v7(),
                                    trace_id,
                                    timestamp: now,
                                    payload: EventPayload::ButtonPressed {
                                        entity_id: entity_id.clone(),
                                        button_id: button_id.clone(),
                                        press: *press,
                                    },
                                });
                                continue;
                            }
                            self.matter.sync_observation(&entity_id, val, quality);
                            if quality == ValueQuality::Ok
                                && let Some((mname, mval)) = val.primary_metric()
                            {
                                metrics_to_record.push((entity_id.clone(), mname, mval));
                            }
                            if let Some(ev) = st.record_observation(
                                &entity_id,
                                &driver,
                                val.clone(),
                                quality,
                                now,
                                trace_id,
                            ) {
                                emitted_events.push(ev);
                            }
                        }
                    }
                }

                for (eid, mname, mval) in metrics_to_record {
                    gauge!(
                        "domusd_entity_metric",
                        "entity" => eid.clone(),
                        "metric" => mname
                    )
                    .set(mval);
                    let _ = self.store.record_metric(&eid, mname, now, mval).await;
                }

                for ev in emitted_events {
                    let eid = match &ev.payload {
                        EventPayload::TraitObserved { entity_id, .. }
                        | EventPayload::ButtonPressed { entity_id, .. } => Some(entity_id.clone()),
                        _ => None,
                    };
                    self.record_span(TraceSpan {
                        trace_id,
                        span_id: Uuid::now_v7(),
                        parent_span_id: None,
                        name: "driver.observation".to_string(),
                        entity_id: eid,
                        started_at: now,
                        duration_us: started.elapsed().as_micros() as i64,
                        status: "ok".to_string(),
                        attributes: json!({
                            "driver": driver,
                            "external_device": external_device,
                        }),
                    })
                    .await;
                    let payload = ev.payload.clone();
                    self.publish_event(ev).await;
                    self.eval_event_automations(&payload, now, trace_id).await;
                }
            }
            BridgeMessage::ButtonEvent {
                driver,
                external_device,
                button_id,
                press,
            } => {
                let bindings = {
                    let st = self.state.read().await;
                    st.lookup_bindings(&driver, &external_device).to_vec()
                };
                for (entity_id, _) in bindings {
                    let payload = EventPayload::ButtonPressed {
                        entity_id: entity_id.clone(),
                        button_id: button_id.clone(),
                        press,
                    };
                    let ev = KernelEvent {
                        id: Uuid::now_v7(),
                        trace_id,
                        timestamp: now,
                        payload: payload.clone(),
                    };
                    self.publish_event(ev).await;
                    self.eval_event_automations(&payload, now, trace_id).await;
                }
            }
        }
    }

    async fn eval_event_automations(
        &self,
        payload: &EventPayload,
        now: chrono::DateTime<Utc>,
        trace_id: Uuid,
    ) {
        if let EventPayload::TraitObserved { entity_id, .. } = payload {
            self.react_to_entity_change(entity_id, now, trace_id).await;
            return;
        }
        let Ok(event_json) = serde_json::to_value(payload) else {
            return;
        };
        struct TriggeredWork {
            auto: AutomationFile,
            manifest: AutomationManifest,
            scoped: BTreeMap<String, domus_core::EntityView>,
        }
        let (work, lat, lon): (Vec<TriggeredWork>, f64, f64) = {
            let st = self.state.read().await;
            let lat = st.config.location.latitude;
            let lon = st.config.location.longitude;
            let items = st
                .config
                .automations
                .iter()
                .filter_map(|auto| {
                    if !st.is_automation_enabled(&auto.name) {
                        return None;
                    }
                    let manifest = st.automation_manifests.get(&auto.name)?;
                    let matched = match payload {
                        EventPayload::ButtonPressed { entity_id, .. } => {
                            manifest.matches_button(entity_id)
                        }
                        EventPayload::LeaseExpired {
                            entity_id, owner, ..
                        } => manifest.matches_lease_expired(entity_id, owner),
                        _ => false,
                    };
                    if !matched {
                        return None;
                    }
                    let scoped = st.scoped_entities(&manifest.reads, now);
                    Some(TriggeredWork {
                        auto: auto.clone(),
                        manifest: manifest.clone(),
                        scoped,
                    })
                })
                .collect();
            (items, lat, lon)
        };
        for TriggeredWork {
            auto,
            manifest,
            scoped,
        } in work
        {
            let started = Instant::now();
            let path = auto.path.clone();
            let source = auto.source.clone();
            let ev_cloned = event_json.clone();
            let clock = manifest.clock.then_some((now, lat, lon));
            let eval_res = tokio::task::spawn_blocking(move || {
                ScriptEngine::eval_triggered_automation(&path, &source, &ev_cloned, &scoped, clock)
            })
            .await;
            match eval_res {
                Ok(Ok(actions)) if !actions.is_empty() => {
                    self.apply_script_actions(
                        &auto.name,
                        false,
                        actions,
                        now,
                        trace_id,
                        started.elapsed().as_micros() as i64,
                    )
                    .await;
                }
                Ok(Ok(_)) => {}
                Ok(Err(err)) => {
                    warn!(automation = %auto.name, error = %err, "triggered automation script error");
                }
                Err(err) => {
                    warn!(automation = %auto.name, error = %err, "triggered automation blocking task failed");
                }
            }
        }
    }

    /// React immediately to an entity's observed state changing: re-plan any
    /// deterministic scheduled automation reading it, and re-evaluate any
    /// reactive state automation reading it.
    async fn react_to_entity_change(
        &self,
        entity_id: &str,
        now: chrono::DateTime<Utc>,
        trace_id: Uuid,
    ) {
        let (needs_schedule_refresh, reactive_work) = {
            let st = self.state.read().await;
            let lat = st.config.location.latitude;
            let lon = st.config.location.longitude;
            let mut sched_hit = false;
            let mut reactive = Vec::new();
            for auto in &st.config.automations {
                if !st.is_automation_enabled(&auto.name) {
                    continue;
                }
                let Some(manifest) = st.automation_manifests.get(&auto.name) else {
                    continue;
                };
                if !manifest.is_state_driven() || !manifest.reads_entity(entity_id) {
                    continue;
                }
                if manifest.is_deterministic_schedule(&st.config) {
                    sched_hit = true;
                } else {
                    let scoped = st.scoped_entities(&manifest.reads, now);
                    reactive.push((auto.clone(), manifest.clone(), scoped, lat, lon));
                }
            }
            (sched_hit, reactive)
        };

        if needs_schedule_refresh {
            self.refresh_schedules().await;
            self.schedule_wake.notify_one();
        }

        for (auto, manifest, scoped, lat, lon) in reactive_work {
            self.run_one_state_automation(&auto, &manifest, scoped, now, lat, lon, trace_id)
                .await;
        }
    }

    /// Evaluate all enabled non-schedule state automations (optionally restricted
    /// to those declaring `clock = True` for the periodic clock ticker).
    pub async fn run_state_automations(&self, clock_only: bool) {
        let now = Utc::now();
        let trace_id = Uuid::now_v7();
        let work = {
            let st = self.state.read().await;
            let lat = st.config.location.latitude;
            let lon = st.config.location.longitude;
            st.config
                .automations
                .iter()
                .filter_map(|auto| {
                    if !st.is_automation_enabled(&auto.name) {
                        return None;
                    }
                    let manifest = st.automation_manifests.get(&auto.name)?;
                    if !manifest.is_state_driven() || manifest.is_deterministic_schedule(&st.config)
                    {
                        return None;
                    }
                    if clock_only && !manifest.clock {
                        return None;
                    }
                    let scoped = st.scoped_entities(&manifest.reads, now);
                    Some((auto.clone(), manifest.clone(), scoped, lat, lon))
                })
                .collect::<Vec<_>>()
        };
        for (auto, manifest, scoped, lat, lon) in work {
            self.run_one_state_automation(&auto, &manifest, scoped, now, lat, lon, trace_id)
                .await;
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_one_state_automation(
        &self,
        auto: &AutomationFile,
        manifest: &AutomationManifest,
        scoped: BTreeMap<String, domus_core::EntityView>,
        now: chrono::DateTime<Utc>,
        lat: f64,
        lon: f64,
        trace_id: Uuid,
    ) {
        let started = Instant::now();
        let path = auto.path.clone();
        let source = auto.source.clone();
        let clock = manifest.clock.then_some((now, lat, lon));
        let eval_res = tokio::task::spawn_blocking(move || {
            ScriptEngine::eval_state_automation(&path, &source, &scoped, clock)
        })
        .await;
        match eval_res {
            Ok(Ok(actions)) => {
                if !actions.is_empty() {
                    self.apply_script_actions(
                        &auto.name,
                        true,
                        actions,
                        now,
                        trace_id,
                        started.elapsed().as_micros() as i64,
                    )
                    .await;
                }
            }
            Ok(Err(err)) => {
                warn!(automation = %auto.name, error = %err, "state automation script error");
            }
            Err(err) => {
                warn!(automation = %auto.name, error = %err, "state automation blocking task failed");
            }
        }
    }

    async fn cancel_pending_delays(&self, scope: &str) {
        let mut map = self.pending_delays.lock().await;
        if let Some(handles) = map.remove(scope) {
            for h in handles {
                h.abort();
            }
        }
    }

    async fn cancel_all_pending_delays(&self) {
        let mut map = self.pending_delays.lock().await;
        for (_, handles) in map.drain() {
            for h in handles {
                h.abort();
            }
        }
    }

    pub async fn invoke_action_api(
        &self,
        action: &str,
        args: BTreeMap<String, serde_json::Value>,
    ) -> Result<Option<ActionInvokeResult>> {
        let now = Utc::now();
        let trace_id = Uuid::now_v7();
        let event_json = json!({
            "type": "action",
            "action": action,
            "args": args,
        });
        let work = {
            let st = self.state.read().await;
            let lat = st.config.location.latitude;
            let lon = st.config.location.longitude;
            st.config
                .automations
                .iter()
                .filter_map(|auto| {
                    if !st.is_automation_enabled(&auto.name) {
                        return None;
                    }
                    let manifest = st.automation_manifests.get(&auto.name)?;
                    if !manifest.matches_action(action) {
                        return None;
                    }
                    let scoped = st.scoped_entities(&manifest.reads, now);
                    Some((auto.clone(), manifest.clone(), scoped, lat, lon))
                })
                .collect::<Vec<_>>()
        };
        let mut handled_by = Vec::new();
        let mut immediate_actions = 0usize;
        let mut delayed_actions = 0usize;

        for (auto, manifest, scoped, lat, lon) in work {
            let started = Instant::now();
            let path = auto.path.clone();
            let source = auto.source.clone();
            let ev_cloned = event_json.clone();
            let clock = manifest.clock.then_some((now, lat, lon));
            let eval_res = tokio::task::spawn_blocking(move || {
                ScriptEngine::eval_triggered_automation(&path, &source, &ev_cloned, &scoped, clock)
            })
            .await
            .context("action automation blocking task panicked")?;

            match eval_res {
                Ok(actions) => {
                    handled_by.push(auto.name.clone());
                    let (imm, del) = self
                        .apply_script_actions(
                            &auto.name,
                            false,
                            actions,
                            now,
                            trace_id,
                            started.elapsed().as_micros() as i64,
                        )
                        .await;
                    immediate_actions += imm;
                    delayed_actions += del;
                }
                Err(err) => {
                    anyhow::bail!(
                        "automation '{}' failed on action '{}': {err}",
                        auto.name,
                        action
                    );
                }
            }
        }

        if handled_by.is_empty() {
            return Ok(None);
        }

        Ok(Some(ActionInvokeResult {
            action: action.to_string(),
            handled_by,
            immediate_actions,
            delayed_actions,
            trace_id,
        }))
    }

    async fn apply_script_actions(
        &self,
        auto_name: &str,
        is_reconcile: bool,
        actions: Vec<ScriptAction>,
        now: chrono::DateTime<Utc>,
        trace_id: Uuid,
        eval_us: i64,
    ) -> (usize, usize) {
        let mut events = Vec::new();
        let mut leases_changed = false;
        let mut immediate_count = 0usize;
        let mut delayed_count = 0usize;

        if !is_reconcile {
            self.cancel_pending_delays(auto_name).await;
        }

        let mut new_delay_handles = Vec::new();

        for action in actions {
            match action {
                ScriptAction::Intent {
                    entity_id,
                    desired,
                    reason,
                    delay_ms,
                } => {
                    if let Some(ms) = delay_ms.filter(|&ms| ms > 0) {
                        delayed_count += 1;
                        let rt = self.clone();
                        let auto_owned = auto_name.to_string();
                        let eid = entity_id.clone();
                        let val = desired.clone();
                        let rsn = reason.clone();
                        let handle = tokio::spawn(async move {
                            tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
                            let fire_now = Utc::now();
                            let m = {
                                let mut st = rt.state.write().await;
                                if !st.is_automation_enabled(&auto_owned) {
                                    return;
                                }
                                st.apply_lease_request(
                                    &eid,
                                    format!("auto:{auto_owned}"),
                                    LeasePriority::Automation,
                                    val,
                                    rsn,
                                    None,
                                    fire_now,
                                    trace_id,
                                )
                            };
                            if !m.events.is_empty()
                                && let Err(err) = rt.sync_leases(fire_now).await
                            {
                                warn!(error = %err, "failed to persist leases after delayed intent");
                            }
                            let mut evs = m.events;
                            evs.extend(
                                rt.dispatch_commands_to_events(m.commands, fire_now, trace_id)
                                    .await,
                            );
                            for ev in evs {
                                rt.publish_event(ev).await;
                            }
                            rt.record_span(TraceSpan {
                                trace_id,
                                span_id: Uuid::now_v7(),
                                parent_span_id: None,
                                name: format!("script.{auto_owned}.delayed"),
                                entity_id: Some(eid),
                                started_at: fire_now,
                                duration_us: 0,
                                status: "ok".to_string(),
                                attributes: json!({ "delay_ms": ms }),
                            })
                            .await;
                        });
                        new_delay_handles.push(handle.abort_handle());
                    } else {
                        immediate_count += 1;
                        let m = {
                            let mut st = self.state.write().await;
                            st.apply_lease_request(
                                &entity_id,
                                format!("auto:{auto_name}"),
                                LeasePriority::Automation,
                                desired,
                                reason,
                                None,
                                now,
                                trace_id,
                            )
                        };
                        if !m.events.is_empty() {
                            leases_changed = true;
                        }
                        events.extend(m.events);
                        events.extend(
                            self.dispatch_commands_to_events(m.commands, now, trace_id)
                                .await,
                        );
                    }
                    self.record_span(TraceSpan {
                        trace_id,
                        span_id: Uuid::now_v7(),
                        parent_span_id: None,
                        name: format!("script.{auto_name}"),
                        entity_id: Some(entity_id),
                        started_at: now,
                        duration_us: eval_us,
                        status: "ok".to_string(),
                        attributes: json!({ "delay_ms": delay_ms }),
                    })
                    .await;
                }
                ScriptAction::AcquireLease {
                    entity_id,
                    owner,
                    priority,
                    ttl_seconds,
                    reason,
                    desired,
                } => {
                    immediate_count += 1;
                    let ttl = ttl_seconds
                        .and_then(Duration::try_seconds)
                        .filter(|d| *d > Duration::zero());
                    let m = {
                        let mut st = self.state.write().await;
                        st.apply_lease_request(
                            &entity_id, owner, priority, desired, reason, ttl, now, trace_id,
                        )
                    };
                    if !m.events.is_empty() {
                        leases_changed = true;
                    }
                    events.extend(m.events);
                    events.extend(
                        self.dispatch_commands_to_events(m.commands, now, trace_id)
                            .await,
                    );
                }
                ScriptAction::ReleaseLease { entity_id, owner } => {
                    immediate_count += 1;
                    let m = {
                        let mut st = self.state.write().await;
                        st.release_lease(&entity_id, &owner, now, trace_id)
                    };
                    if !m.events.is_empty() {
                        leases_changed = true;
                    }
                    events.extend(m.events);
                    events.extend(
                        self.dispatch_commands_to_events(m.commands, now, trace_id)
                            .await,
                    );
                }
                ScriptAction::Alert {
                    severity,
                    title,
                    message,
                } => {
                    immediate_count += 1;
                    events.push(KernelEvent {
                        id: Uuid::now_v7(),
                        trace_id,
                        timestamp: now,
                        payload: EventPayload::AlertEmitted {
                            severity,
                            title,
                            message,
                        },
                    });
                }
            }
        }

        if !new_delay_handles.is_empty() {
            self.pending_delays
                .lock()
                .await
                .insert(auto_name.to_string(), new_delay_handles);
        }

        if leases_changed && let Err(err) = self.sync_leases(now).await {
            warn!(error = %err, "failed to persist leases after script evaluation");
        }
        for ev in events {
            self.publish_event(ev).await;
        }
        (immediate_count, delayed_count)
    }

    /// Evaluate all enabled deterministic scheduled automations at `now`,
    /// apply their current intents, cache their upcoming exact transitions over
    /// the next 48 hours, and return the earliest upcoming transition timestamp.
    pub async fn refresh_schedules(&self) -> Option<chrono::DateTime<Utc>> {
        let now = Utc::now();
        let trace_id = Uuid::now_v7();
        let work = {
            let st = self.state.read().await;
            let lat = st.config.location.latitude;
            let lon = st.config.location.longitude;
            st.config
                .automations
                .iter()
                .filter_map(|auto| {
                    if !st.is_automation_enabled(&auto.name) {
                        return None;
                    }
                    let manifest = st.automation_manifests.get(&auto.name)?;
                    if !manifest.is_deterministic_schedule(&st.config) {
                        return None;
                    }
                    let scoped = st.scoped_entities(&manifest.reads, now);
                    Some((auto.clone(), scoped, lat, lon))
                })
                .collect::<Vec<_>>()
        };

        let mut new_plans: BTreeMap<String, SchedulePlan> = BTreeMap::new();
        let mut earliest: Option<chrono::DateTime<Utc>> = None;

        for (auto, scoped, lat, lon) in work {
            let started = Instant::now();
            let path = auto.path.clone();
            let source = auto.source.clone();
            let eval_res = tokio::task::spawn_blocking(move || {
                ScriptEngine::plan_schedule(&path, &source, &scoped, now, lat, lon, 48, 4)
            })
            .await;

            match eval_res {
                Ok(Ok(domus_starlark::PlannedSchedule {
                    current: current_actions,
                    upcoming,
                })) => {
                    if let Some(first) = upcoming.first()
                        && earliest.is_none_or(|cur| first.at < cur)
                    {
                        earliest = Some(first.at);
                    }
                    new_plans.insert(
                        auto.name.clone(),
                        SchedulePlan {
                            computed_at: now,
                            upcoming,
                        },
                    );
                    if !current_actions.is_empty() {
                        self.apply_script_actions(
                            &auto.name,
                            true,
                            current_actions,
                            now,
                            trace_id,
                            started.elapsed().as_micros() as i64,
                        )
                        .await;
                    }
                }
                Ok(Err(err)) => {
                    warn!(automation = %auto.name, error = %err, "schedule script error");
                }
                Err(err) => {
                    warn!(automation = %auto.name, error = %err, "schedule blocking task failed");
                }
            }
        }

        self.state.write().await.schedule_plans = new_plans;
        earliest
    }

    async fn next_schedule_wake(&self) -> Option<chrono::DateTime<Utc>> {
        let st = self.state.read().await;
        st.schedule_plans
            .values()
            .filter_map(|plan| plan.upcoming.first().map(|t| t.at))
            .min()
    }

    pub async fn set_automation_enabled_api(
        &self,
        name: &str,
        enabled: bool,
        updated_by: String,
    ) -> Result<Option<AutomationState>> {
        let now = Utc::now();
        let trace_id = Uuid::now_v7();
        let next = AutomationState {
            enabled,
            updated_at: now,
            updated_by: updated_by.clone(),
        };
        let release_mutation = {
            let mut st = self.state.write().await;
            if !st.config.automations.iter().any(|a| a.name == name) {
                return Ok(None);
            }
            st.automation_states.insert(name.to_string(), next.clone());
            if !enabled {
                st.schedule_plans.remove(name);
                Some(st.release_owner_everywhere(&format!("auto:{name}"), now, trace_id))
            } else {
                None
            }
        };
        self.store.upsert_automation_state(name, &next).await?;
        if !enabled {
            self.cancel_pending_delays(name).await;
        }
        if let Some(m) = release_mutation {
            if !m.events.is_empty()
                && let Err(err) = self.sync_leases(now).await
            {
                warn!(error = %err, "failed to persist leases after disabling automation");
            }
            let mut evs = m.events;
            evs.extend(
                self.dispatch_commands_to_events(m.commands, now, trace_id)
                    .await,
            );
            for ev in evs {
                self.publish_event(ev).await;
            }
        }
        if enabled {
            self.refresh_schedules().await;
            self.run_state_automations(false).await;
        }
        self.schedule_wake.notify_one();
        self.publish_event(KernelEvent {
            id: Uuid::now_v7(),
            trace_id,
            timestamp: now,
            payload: EventPayload::AutomationToggled {
                name: name.to_string(),
                enabled,
                updated_by,
            },
        })
        .await;
        Ok(Some(next))
    }

    async fn tick_lease_expiry(&self) {
        let now = Utc::now();
        let trace_id = Uuid::now_v7();
        let mutation = {
            let mut st = self.state.write().await;
            st.expire_leases(now, trace_id)
        };
        if !mutation.events.is_empty() || !mutation.commands.is_empty() {
            if let Err(err) = self.sync_leases(now).await {
                warn!(error = %err, "failed to persist leases after expiry");
            }
            let mut evs = mutation.events;
            evs.extend(
                self.dispatch_commands_to_events(mutation.commands, now, trace_id)
                    .await,
            );
            for ev in evs {
                let payload = ev.payload.clone();
                self.publish_event(ev).await;
                if matches!(payload, EventPayload::LeaseExpired { .. }) {
                    self.eval_event_automations(&payload, now, trace_id).await;
                }
            }
        }
    }

    pub async fn acquire_lease_api(
        &self,
        entity_id: &str,
        owner: String,
        priority: LeasePriority,
        desired: TraitValue,
        reason: String,
        ttl_seconds: Option<i64>,
    ) -> Result<MutationOutcome> {
        let ttl = match ttl_seconds {
            None => None,
            Some(secs) if secs <= 0 => {
                anyhow::bail!("ttl_seconds must be positive (got {secs})");
            }
            Some(secs) => {
                let d = Duration::try_seconds(secs)
                    .ok_or_else(|| anyhow::anyhow!("ttl_seconds out of range ({secs})"))?;
                if Utc::now().checked_add_signed(d).is_none() {
                    anyhow::bail!("ttl_seconds overflows timestamp ({secs})");
                }
                Some(d)
            }
        };
        let now = Utc::now();
        let trace_id = Uuid::now_v7();
        let started = Instant::now();
        {
            let st = self.state.read().await;
            if let Some(binding) = st
                .config
                .entities
                .get(entity_id)
                .and_then(|spec| spec.traits.get(&desired.kind()))
            {
                binding
                    .validate_trait_value(entity_id, &desired)
                    .map_err(|msg| anyhow::anyhow!("{msg}"))?;
            }
        }
        let _persist_guard = self.lease_persist_lock.lock().await;
        let mutation = {
            let mut st = self.state.write().await;
            st.apply_lease_request(
                entity_id,
                owner.clone(),
                priority,
                desired,
                reason.clone(),
                ttl,
                now,
                trace_id,
            )
        };
        let cmds_count = mutation.commands.len();
        let mut all_events = mutation.events;
        self.sync_leases_locked(now).await?;
        drop(_persist_guard);
        all_events.extend(
            self.dispatch_commands_to_events(mutation.commands, now, trace_id)
                .await,
        );
        let events_count = all_events.len();
        let command_failures = command_failures(&all_events);
        let mut observed_entities = Vec::new();
        for ev in all_events {
            if let EventPayload::TraitObserved {
                entity_id: ref eid, ..
            } = ev.payload
            {
                observed_entities.push(eid.clone());
            }
            self.publish_event(ev).await;
        }
        for eid in observed_entities {
            self.react_to_entity_change(&eid, now, trace_id).await;
        }
        self.record_span(TraceSpan {
            trace_id,
            span_id: Uuid::now_v7(),
            parent_span_id: None,
            name: "api.acquire_lease".to_string(),
            entity_id: Some(entity_id.to_string()),
            started_at: now,
            duration_us: started.elapsed().as_micros() as i64,
            status: "ok".to_string(),
            attributes: json!({ "owner": owner, "reason": reason }),
        })
        .await;
        Ok(MutationOutcome {
            events_recorded: events_count,
            commands_emitted: cmds_count,
            trace_id,
            command_failures,
        })
    }

    pub async fn release_lease_api(&self, entity_id: &str, owner: &str) -> Result<MutationOutcome> {
        let now = Utc::now();
        let trace_id = Uuid::now_v7();
        let _persist_guard = self.lease_persist_lock.lock().await;
        let mutation = {
            let mut st = self.state.write().await;
            st.release_lease(entity_id, owner, now, trace_id)
        };
        let cmds_count = mutation.commands.len();
        let mut all_events = mutation.events;
        self.sync_leases_locked(now).await?;
        drop(_persist_guard);
        all_events.extend(
            self.dispatch_commands_to_events(mutation.commands, now, trace_id)
                .await,
        );
        let events_count = all_events.len();
        let command_failures = command_failures(&all_events);
        let mut observed_entities = Vec::new();
        for ev in all_events {
            if let EventPayload::TraitObserved {
                entity_id: ref eid, ..
            } = ev.payload
            {
                observed_entities.push(eid.clone());
            }
            self.publish_event(ev).await;
        }
        for eid in observed_entities {
            self.react_to_entity_change(&eid, now, trace_id).await;
        }
        Ok(MutationOutcome {
            events_recorded: events_count,
            commands_emitted: cmds_count,
            trace_id,
            command_failures,
        })
    }

    pub async fn activate_scene_api(&self, scene_id: &str) -> Result<MutationOutcome> {
        let now = Utc::now();
        let trace_id = Uuid::now_v7();
        let mut total_cmds = 0;
        let mut collected = Vec::new();
        let _persist_guard = self.lease_persist_lock.lock().await;
        let mut pending_cmds = Vec::new();
        {
            let mut st = self.state.write().await;
            let scene = st
                .config
                .scenes
                .get(scene_id)
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("unknown scene '{scene_id}'"))?;
            for (target, values) in &scene.actions {
                let entity_ids = st.config.expand_target(target);
                for eid in entity_ids {
                    for val in values {
                        let m = st.apply_lease_request(
                            &eid,
                            format!("scene:{scene_id}"),
                            LeasePriority::Manual,
                            val.clone(),
                            format!("activated scene '{}'", scene.name),
                            Some(Duration::hours(2)),
                            now,
                            trace_id,
                        );
                        total_cmds += m.commands.len();
                        collected.extend(m.events);
                        pending_cmds.extend(m.commands);
                    }
                }
            }
        }
        self.sync_leases_locked(now).await?;
        drop(_persist_guard);
        collected.extend(
            self.dispatch_commands_to_events(pending_cmds, now, trace_id)
                .await,
        );
        let total_events = collected.len();
        let command_failures = command_failures(&collected);
        let mut observed_entities = Vec::new();
        for ev in collected {
            if let EventPayload::TraitObserved {
                entity_id: ref eid, ..
            } = ev.payload
            {
                observed_entities.push(eid.clone());
            }
            self.publish_event(ev).await;
        }
        for eid in observed_entities {
            self.react_to_entity_change(&eid, now, trace_id).await;
        }
        Ok(MutationOutcome {
            events_recorded: total_events,
            commands_emitted: total_cmds,
            trace_id,
            command_failures,
        })
    }

    pub async fn evaluate_dashboards(&self) -> Vec<DashboardPage> {
        let now = Utc::now();
        let (snap, dash_files) = {
            let st = self.state.read().await;
            (st.snapshot(now), st.config.dashboards.clone())
        };
        tokio::task::spawn_blocking(move || {
            let mut pages = Vec::new();
            for dash in dash_files {
                match ScriptEngine::eval_dashboard(&dash.path, &dash.source, &snap) {
                    Ok(page) => pages.push(page),
                    Err(err) => {
                        warn!(dashboard = %dash.name, error = %err, "dashboard eval failed");
                    }
                }
            }
            pages
        })
        .await
        .unwrap_or_default()
    }

    pub async fn explain_entity(&self, entity_id: &str) -> Option<ExplainReport> {
        let st = self.state.read().await;
        st.explain(entity_id, Utc::now())
    }

    pub async fn list_drivers(&self) -> Vec<DriverHealth> {
        let st = self.state.read().await;
        st.drivers.values().cloned().collect()
    }

    pub async fn list_discovery(&self) -> Vec<DiscoveredDevice> {
        let st = self.state.read().await;
        st.discovery_inbox.values().cloned().collect()
    }

    pub async fn config_history(&self) -> ConfigHistoryResponse {
        let mode = {
            let st = self.state.read().await;
            st.config.git_mode
        };
        let dir = self.config_dir.clone();
        tokio::task::spawn_blocking(move || list_commits(&dir, mode, 50))
            .await
            .unwrap_or(ConfigHistoryResponse {
                mode,
                commits: Vec::new(),
            })
    }

    pub async fn config_diff(&self, hash: String) -> Result<ConfigCommitDiff> {
        let _permit = self
            .diff_semaphore
            .acquire()
            .await
            .context("config diff semaphore closed")?;
        let dir = self.config_dir.clone();
        tokio::task::spawn_blocking(move || commit_diff(&dir, &hash))
            .await
            .context("config diff task panicked")?
    }

    pub async fn reload_config(&self) -> Result<()> {
        let _guard = self.config_mutation_lock.lock().await;
        self.reload_config_locked().await
    }

    pub async fn reload_config_locked(&self) -> Result<()> {
        let cfg = DomusConfig::load_dir(&self.config_dir)?;
        let cfg_check = cfg.clone();
        let now = Utc::now();
        let manifests =
            tokio::task::spawn_blocking(move || -> Result<BTreeMap<String, AutomationManifest>> {
                ScriptEngine::validate_config(&cfg_check, now)?;
                let mut map = BTreeMap::new();
                for auto in &cfg_check.automations {
                    let m = ScriptEngine::inspect_automation(&auto.path, &auto.source)?;
                    map.insert(auto.name.clone(), m);
                }
                Ok(map)
            })
            .await
            .context("starlark validation task panicked")??;
        let persisted_virtual = self.store.load_virtual_states().await?;
        let bridges_changed = self.bridges_dirty.load(Ordering::Acquire)
            || self.last_bridges.lock().await.as_ref() != Some(&cfg.bridges);

        if bridges_changed {
            // Disable previous write handles before publishing the new config so
            // commands cannot hit a stale bridge mid-reload.
            self.dispatcher.reset().await;
        } else {
            // Keep media presets current even when `[bridges]` didn't change.
            self.dispatcher
                .set_media_presets(cfg.media_presets.clone())
                .await;
        }
        {
            let mut st = self.state.write().await;
            st.reload_config(cfg.clone());
            st.automation_manifests = manifests;
            st.seed_virtual_defaults(&persisted_virtual, now);
            if !bridges_changed {
                // Seed newly bound `(entity_id, trait_kind)` entries directly from
                // the raw driver observation cache without overwriting existing
                // observations, duplicating metrics, or triggering automations.
                let cache = self.raw_driver_observations.read().await;
                for ((driver, external_device), cached) in cache.iter() {
                    let quality = cached.quality.unwrap_or(ValueQuality::Ok);
                    let bindings = st.lookup_bindings(driver, external_device).to_vec();
                    for (entity_id, declared_kind) in bindings {
                        let already_present = st
                            .observed
                            .get(&entity_id)
                            .is_some_and(|m| m.contains_key(&declared_kind));
                        if already_present {
                            continue;
                        }
                        if let Some((val, reported_at)) = cached.values.get(&declared_kind) {
                            st.observed.entry(entity_id).or_default().insert(
                                declared_kind,
                                ObservedTrait {
                                    value: val.clone(),
                                    quality,
                                    last_reported: *reported_at,
                                    last_changed: *reported_at,
                                    source_driver: driver.clone(),
                                },
                            );
                        }
                    }
                }
            }
        }
        self.cancel_all_pending_delays().await;
        self.configure_spotify(&cfg).await;
        self.matter.reload_endpoints(&cfg).await;
        {
            let st = self.state.read().await;
            for (entity_id, traits) in &st.observed {
                for obs in traits.values() {
                    self.matter
                        .sync_observation(entity_id, &obs.value, obs.quality);
                }
            }
        }
        if bridges_changed {
            self.restart_native_drivers(&cfg).await;
            info!("reloaded declarative config (restarted drivers)");
        } else {
            info!("reloaded declarative config (kept live drivers connected)");
        }
        self.refresh_schedules().await;
        self.run_state_automations(false).await;
        self.schedule_wake.notify_one();
        Ok(())
    }

    async fn dispatch_commands_to_events(
        &self,
        commands: Vec<(String, String, TraitValue)>,
        now: chrono::DateTime<Utc>,
        trace_id: Uuid,
    ) -> Vec<KernelEvent> {
        let mut out = Vec::with_capacity(commands.len());
        for (eid, drv, val) in commands {
            if drv == "virtual" {
                if let Err(err) = self.store.upsert_virtual_state(&eid, &val, now).await {
                    warn!(entity_id = %eid, error = %err, "failed to persist virtual entity state");
                }
                let obs_ev = {
                    let mut st = self.state.write().await;
                    st.record_observation(
                        &eid,
                        "virtual",
                        val.clone(),
                        ValueQuality::Ok,
                        now,
                        trace_id,
                    )
                };
                self.matter.sync_observation(&eid, &val, ValueQuality::Ok);
                if let Some(ev) = obs_ev {
                    out.push(ev);
                }
                out.push(KernelEvent {
                    id: Uuid::now_v7(),
                    trace_id,
                    timestamp: now,
                    payload: EventPayload::CommandEmitted {
                        entity_id: eid,
                        driver: drv,
                        desired: val,
                        error: None,
                    },
                });
                continue;
            }
            let ext_device = {
                let st = self.state.read().await;
                st.config
                    .entities
                    .get(&eid)
                    .and_then(|e| {
                        e.traits.get(&val.kind()).or_else(|| {
                            (val.kind() == TraitKind::TriggerOnly)
                                .then(|| e.traits.get(&TraitKind::MediaPlayer))
                                .flatten()
                        })
                    })
                    .and_then(|b| b.resolve_device(&val))
            };
            let error = if let Some(dev) = ext_device {
                match self.dispatcher.dispatch(&drv, &dev, &val).await {
                    Ok(()) => None,
                    Err(err) => {
                        warn!(entity_id = %eid, driver = %drv, error = %err, "native driver command failed");
                        Some(err.to_string())
                    }
                }
            } else {
                warn!(entity_id = %eid, driver = %drv, kind = ?val.kind(), "no external device binding for command");
                Some(format!("no {drv} device is bound for this command"))
            };
            out.push(KernelEvent {
                id: Uuid::now_v7(),
                trace_id,
                timestamp: now,
                payload: EventPayload::CommandEmitted {
                    entity_id: eid,
                    driver: drv,
                    desired: val,
                    error,
                },
            });
        }
        out
    }

    async fn sync_leases(&self, now: chrono::DateTime<Utc>) -> Result<()> {
        let _guard = self.lease_persist_lock.lock().await;
        self.sync_leases_locked(now).await
    }

    async fn sync_leases_locked(&self, now: chrono::DateTime<Utc>) -> Result<()> {
        let leases = {
            let st = self.state.read().await;
            st.arbitrator.active_leases(now)
        };
        gauge!("domusd_active_leases").set(leases.len() as f64);
        self.store.sync_leases(&leases).await?;
        Ok(())
    }

    async fn publish_event(&self, event: KernelEvent) {
        counter!("domusd_events_total").increment(1);
        if let Err(err) = self.store.append_event(&event).await {
            warn!(error = %err, "failed to persist event");
        }
        let _ = self.events_tx.send(event);
    }

    async fn record_span(&self, span: TraceSpan) {
        if let Err(err) = self.store.record_span(&span).await {
            warn!(error = %err, "failed to persist trace span");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(entity_id: &str, error: Option<&str>) -> KernelEvent {
        KernelEvent {
            id: Uuid::now_v7(),
            trace_id: Uuid::now_v7(),
            timestamp: Utc::now(),
            payload: EventPayload::CommandEmitted {
                entity_id: entity_id.to_string(),
                driver: "tuya".to_string(),
                desired: TraitValue::Switchable { on: true },
                error: error.map(ToString::to_string),
            },
        }
    }

    #[test]
    fn command_failures_lists_only_undelivered_commands() {
        let failures = command_failures(&[
            command("kitchen.kettle", None),
            command("bathroom.towel_warmer", Some("device offline")),
        ]);
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].entity_id, "bathroom.towel_warmer");
        assert_eq!(failures[0].error, "device offline");
    }
}
