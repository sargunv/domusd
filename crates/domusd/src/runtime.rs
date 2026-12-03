use std::collections::HashSet;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result};
use chrono::{Duration, Utc};
use domus_bridge_ha::{BridgeMessage, HaBridgeOptions, spawn_ha_bridge};
use domus_core::config::AutomationMode;
use domus_core::{
    DashboardPage, DiscoveredDevice, DomusConfig, DriverHealth, EventPayload, ExplainReport,
    KernelEvent, KernelState, LeasePriority, TraceSpan, TraitValue, ValueQuality,
};
use domus_starlark::{ScriptAction, ScriptEngine};
use domus_store::Store;
use metrics::{counter, gauge};
use metrics_exporter_prometheus::PrometheusHandle;
use serde_json::json;
use tokio::sync::{Mutex, RwLock, broadcast, mpsc};
use tracing::{info, warn};
use uuid::Uuid;

use crate::config_git::{ConfigHistoryResponse, ensure_git_initialized, list_commits};

#[derive(Clone)]
pub struct KernelRuntime {
    pub config_dir: PathBuf,
    pub state: Arc<RwLock<KernelState>>,
    /// Serializes lease snapshot persistence so older snapshots never overwrite
    /// newer state in SQLite under concurrent writes.
    pub lease_persist_lock: Arc<Mutex<()>>,
    pub store: Store,
    pub events_tx: broadcast::Sender<KernelEvent>,
    pub prometheus: PrometheusHandle,
    pub started_at: Instant,
    pub api_token: Option<String>,
    pub trusted_proxies: Arc<HashSet<IpAddr>>,
}

impl KernelRuntime {
    pub async fn boot(
        config_dir: PathBuf,
        store: Store,
        prometheus: PrometheusHandle,
        api_token: Option<String>,
        trusted_proxies: HashSet<IpAddr>,
    ) -> Result<Self> {
        let config = DomusConfig::load_dir(&config_dir)
            .with_context(|| format!("loading config from {}", config_dir.display()))?;
        let now = Utc::now();
        let cfg_check = config.clone();
        tokio::task::spawn_blocking(move || ScriptEngine::validate_config(&cfg_check, now))
            .await
            .context("starlark validation task panicked")?
            .context("validating Starlark automations and dashboards")?;

        ensure_git_initialized(&config_dir, config.git_mode);

        let mut kernel_state = KernelState::new(config.clone());
        let saved_leases = store.load_leases().await?;
        kernel_state.arbitrator.load_leases(saved_leases);
        for health in store.load_driver_health().await? {
            kernel_state.drivers.insert(health.driver.clone(), health);
        }

        let (events_tx, _) = broadcast::channel(512);
        let runtime = Self {
            config_dir,
            state: Arc::new(RwLock::new(kernel_state)),
            lease_persist_lock: Arc::new(Mutex::new(())),
            store,
            events_tx,
            prometheus,
            started_at: Instant::now(),
            api_token,
            trusted_proxies: Arc::new(trusted_proxies),
        };

        runtime.spawn_background_tasks(&config).await;
        Ok(runtime)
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

        // 2. Reconciliation ticker (30s)
        let rt_rec = self.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(30));
            loop {
                interval.tick().await;
                rt_rec.run_reconcile_pass().await;
            }
        });

        // 3. Optional Home Assistant WebSocket bridge
        if let Some(ha_cfg) = &config.bridges.home_assistant {
            let token = ha_cfg
                .token_file
                .as_ref()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .map(|s| s.trim().to_string())
                .or_else(|| std::env::var(&ha_cfg.token_env).ok());

            if let Some(token) = token.filter(|t| !t.is_empty()) {
                let (tx, mut rx) = mpsc::channel(1024);
                let _handle = spawn_ha_bridge(
                    HaBridgeOptions {
                        url: ha_cfg.url.clone(),
                        token,
                        read_only: ha_cfg.read_only,
                    },
                    tx,
                );
                let rt_ha = self.clone();
                tokio::spawn(async move {
                    while let Some(msg) = rx.recv().await {
                        rt_ha.handle_bridge_message(msg).await;
                    }
                });
            } else {
                warn!(
                    env = %ha_cfg.token_env,
                    "home_assistant bridge configured without token; skipping connection"
                );
            }
        }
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
                let mut emitted_events = Vec::new();
                let mut metrics_to_record = Vec::new();
                {
                    let mut st = self.state.write().await;
                    let bindings = st.lookup_bindings(&driver, &external_device).to_vec();
                    for (entity_id, declared_kind) in bindings {
                        if values.is_empty() && quality != ValueQuality::Ok {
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
                        EventPayload::TraitObserved { entity_id, .. } => Some(entity_id.clone()),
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
        let (snap, autos, lat, lon) = {
            let st = self.state.read().await;
            (
                st.snapshot(now),
                st.config.automations.clone(),
                st.config.location.latitude,
                st.config.location.longitude,
            )
        };
        for auto in autos {
            let started = Instant::now();
            let path = auto.path.clone();
            let source = auto.source.clone();
            let payload_cloned = payload.clone();
            let snap_cloned = snap.clone();
            let eval_res = tokio::task::spawn_blocking(move || {
                ScriptEngine::eval_on_event(
                    &path,
                    &source,
                    &payload_cloned,
                    &snap_cloned,
                    now,
                    lat,
                    lon,
                )
            })
            .await;
            match eval_res {
                Ok(Ok(actions)) if !actions.is_empty() => {
                    self.apply_script_actions(
                        &auto.name,
                        auto.mode,
                        actions,
                        now,
                        trace_id,
                        started.elapsed().as_micros() as i64,
                    )
                    .await;
                }
                Ok(Ok(_)) => {}
                Ok(Err(err)) => {
                    warn!(automation = %auto.name, error = %err, "on_event script error");
                }
                Err(err) => {
                    warn!(automation = %auto.name, error = %err, "on_event blocking task failed");
                }
            }
        }
    }

    pub async fn run_reconcile_pass(&self) {
        let now = Utc::now();
        let trace_id = Uuid::now_v7();
        let (snap, autos, lat, lon) = {
            let st = self.state.read().await;
            (
                st.snapshot(now),
                st.config.automations.clone(),
                st.config.location.latitude,
                st.config.location.longitude,
            )
        };
        for auto in autos {
            let started = Instant::now();
            let path = auto.path.clone();
            let source = auto.source.clone();
            let snap_cloned = snap.clone();
            let eval_res = tokio::task::spawn_blocking(move || {
                ScriptEngine::eval_reconcile(&path, &source, &snap_cloned, now, lat, lon)
            })
            .await;
            match eval_res {
                Ok(Ok(actions)) if !actions.is_empty() => {
                    self.apply_script_actions(
                        &auto.name,
                        auto.mode,
                        actions,
                        now,
                        trace_id,
                        started.elapsed().as_micros() as i64,
                    )
                    .await;
                }
                Ok(Ok(_)) => {}
                Ok(Err(err)) => {
                    warn!(automation = %auto.name, error = %err, "reconcile script error");
                }
                Err(err) => {
                    warn!(automation = %auto.name, error = %err, "reconcile blocking task failed");
                }
            }
        }
    }

    async fn apply_script_actions(
        &self,
        auto_name: &str,
        mode: AutomationMode,
        actions: Vec<ScriptAction>,
        now: chrono::DateTime<Utc>,
        trace_id: Uuid,
        eval_us: i64,
    ) {
        let mut events = Vec::new();
        let mut leases_changed = false;

        for action in actions {
            match action {
                ScriptAction::Intent {
                    entity_id,
                    desired,
                    reason,
                } => {
                    if mode == AutomationMode::Shadow {
                        events.push(KernelEvent {
                            id: Uuid::now_v7(),
                            trace_id,
                            timestamp: now,
                            payload: EventPayload::ShadowIntent {
                                automation: auto_name.to_string(),
                                entity_id: entity_id.clone(),
                                desired,
                                reason,
                            },
                        });
                        counter!("domusd_shadow_intents_total").increment(1);
                    } else {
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
                        leases_changed = true;
                        events.extend(m.events);
                        for (eid, drv, val) in m.commands {
                            events.push(KernelEvent {
                                id: Uuid::now_v7(),
                                trace_id,
                                timestamp: now,
                                payload: EventPayload::CommandEmitted {
                                    entity_id: eid,
                                    driver: drv,
                                    desired: val,
                                    dry_run: true,
                                },
                            });
                        }
                    }
                    self.record_span(TraceSpan {
                        trace_id,
                        span_id: Uuid::now_v7(),
                        parent_span_id: None,
                        name: format!("script.{auto_name}"),
                        entity_id: Some(entity_id),
                        started_at: now,
                        duration_us: eval_us,
                        status: if mode == AutomationMode::Shadow {
                            "shadow".to_string()
                        } else {
                            "ok".to_string()
                        },
                        attributes: json!({ "mode": mode }),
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
                    if mode == AutomationMode::Shadow {
                        events.push(KernelEvent {
                            id: Uuid::now_v7(),
                            trace_id,
                            timestamp: now,
                            payload: EventPayload::ShadowIntent {
                                automation: auto_name.to_string(),
                                entity_id,
                                desired,
                                reason: format!("lease({owner}): {reason}"),
                            },
                        });
                    } else {
                        let ttl = ttl_seconds
                            .and_then(Duration::try_seconds)
                            .filter(|d| *d > Duration::zero());
                        let m = {
                            let mut st = self.state.write().await;
                            st.apply_lease_request(
                                &entity_id, owner, priority, desired, reason, ttl, now, trace_id,
                            )
                        };
                        leases_changed = true;
                        events.extend(m.events);
                    }
                }
                ScriptAction::ReleaseLease { entity_id, owner } => {
                    if mode == AutomationMode::Enforce {
                        let m = {
                            let mut st = self.state.write().await;
                            st.release_lease(&entity_id, &owner, now, trace_id)
                        };
                        leases_changed = true;
                        events.extend(m.events);
                    }
                }
                ScriptAction::Alert {
                    severity,
                    title,
                    message,
                } => {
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

        if leases_changed && let Err(err) = self.sync_leases(now).await {
            warn!(error = %err, "failed to persist leases after script evaluation");
        }
        for ev in events {
            self.publish_event(ev).await;
        }
    }

    async fn tick_lease_expiry(&self) {
        let now = Utc::now();
        let trace_id = Uuid::now_v7();
        let mutation = {
            let mut st = self.state.write().await;
            st.expire_leases(now, trace_id)
        };
        if !mutation.events.is_empty() {
            if let Err(err) = self.sync_leases(now).await {
                warn!(error = %err, "failed to persist leases after expiry");
            }
            for ev in mutation.events {
                self.publish_event(ev).await;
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
    ) -> Result<(usize, usize, Uuid)> {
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
        for (eid, drv, val) in mutation.commands {
            all_events.push(KernelEvent {
                id: Uuid::now_v7(),
                trace_id,
                timestamp: now,
                payload: EventPayload::CommandEmitted {
                    entity_id: eid,
                    driver: drv,
                    desired: val,
                    dry_run: true,
                },
            });
        }
        let events_count = all_events.len();
        self.sync_leases_locked(now).await?;
        drop(_persist_guard);
        for ev in all_events {
            self.publish_event(ev).await;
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
        Ok((events_count, cmds_count, trace_id))
    }

    pub async fn release_lease_api(
        &self,
        entity_id: &str,
        owner: &str,
    ) -> Result<(usize, usize, Uuid)> {
        let now = Utc::now();
        let trace_id = Uuid::now_v7();
        let _persist_guard = self.lease_persist_lock.lock().await;
        let mutation = {
            let mut st = self.state.write().await;
            st.release_lease(entity_id, owner, now, trace_id)
        };
        let cmds_count = mutation.commands.len();
        let mut all_events = mutation.events;
        for (eid, drv, val) in mutation.commands {
            all_events.push(KernelEvent {
                id: Uuid::now_v7(),
                trace_id,
                timestamp: now,
                payload: EventPayload::CommandEmitted {
                    entity_id: eid,
                    driver: drv,
                    desired: val,
                    dry_run: true,
                },
            });
        }
        let events_count = all_events.len();
        self.sync_leases_locked(now).await?;
        drop(_persist_guard);
        for ev in all_events {
            self.publish_event(ev).await;
        }
        Ok((events_count, cmds_count, trace_id))
    }

    pub async fn activate_scene_api(&self, scene_id: &str) -> Result<(usize, usize, Uuid)> {
        let now = Utc::now();
        let trace_id = Uuid::now_v7();
        let mut total_cmds = 0;
        let mut collected = Vec::new();
        let _persist_guard = self.lease_persist_lock.lock().await;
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
                        for (ceid, drv, cval) in m.commands {
                            collected.push(KernelEvent {
                                id: Uuid::now_v7(),
                                trace_id,
                                timestamp: now,
                                payload: EventPayload::CommandEmitted {
                                    entity_id: ceid,
                                    driver: drv,
                                    desired: cval,
                                    dry_run: true,
                                },
                            });
                        }
                    }
                }
            }
        }
        let total_events = collected.len();
        self.sync_leases_locked(now).await?;
        drop(_persist_guard);
        for ev in collected {
            self.publish_event(ev).await;
        }
        Ok((total_events, total_cmds, trace_id))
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
        list_commits(&self.config_dir, mode, 50)
    }

    pub async fn reload_config(&self) -> Result<()> {
        let cfg = DomusConfig::load_dir(&self.config_dir)?;
        let cfg_check = cfg.clone();
        let now = Utc::now();
        tokio::task::spawn_blocking(move || ScriptEngine::validate_config(&cfg_check, now))
            .await
            .context("starlark validation task panicked")??;
        let mut st = self.state.write().await;
        st.reload_config(cfg);
        info!("reloaded declarative config");
        Ok(())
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
