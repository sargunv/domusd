use std::collections::BTreeMap;

use chrono::{DateTime, Duration, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::config::{DomusConfig, EntitySpec, TraitBinding};
use crate::events::{DiscoveredDevice, DriverHealth, EventPayload, KernelEvent};
use crate::guardrails::{GuardrailDecision, PolicyGuardrails};
use crate::lease::{ExplainReport, Lease, LeaseArbitrator, LeasePriority};
use crate::traits::{ObservedTrait, TraitKind, TraitValue, ValueQuality};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AutomationTrigger {
    Button {
        entity_id: String,
    },
    LeaseExpired {
        entity_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        owner: Option<String>,
    },
    Action {
        name: String,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AutomationManifest {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on: Vec<AutomationTrigger>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reads: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub writes: Vec<String>,
    #[serde(default)]
    pub clock: bool,
}

impl AutomationManifest {
    /// True when the automation is a state/level-triggered reconciler (no `on` triggers).
    pub fn is_state_driven(&self) -> bool {
        self.on.is_empty()
    }

    /// True when the automation is a pure time/virtual-control schedule:
    /// state-driven, reads the clock, and only reads virtual entities (or none).
    pub fn is_deterministic_schedule(&self, config: &DomusConfig) -> bool {
        self.on.is_empty()
            && self.clock
            && self
                .reads
                .iter()
                .all(|eid| config.entities.get(eid).is_some_and(EntitySpec::is_virtual))
    }

    pub fn matches_button(&self, entity_id: &str) -> bool {
        self.on
            .iter()
            .any(|t| matches!(t, AutomationTrigger::Button { entity_id: eid } if eid == entity_id))
    }

    pub fn matches_lease_expired(&self, entity_id: &str, owner: &str) -> bool {
        self.on.iter().any(|t| match t {
            AutomationTrigger::LeaseExpired {
                entity_id: eid,
                owner: filter_owner,
            } => eid == entity_id && filter_owner.as_deref().is_none_or(|o| o == owner),
            _ => false,
        })
    }

    pub fn matches_action(&self, name: &str) -> bool {
        self.on
            .iter()
            .any(|t| matches!(t, AutomationTrigger::Action { name: n } if n == name))
    }

    pub fn reads_entity(&self, entity_id: &str) -> bool {
        self.reads.iter().any(|eid| eid == entity_id)
    }

    pub fn writes_entity(&self, entity_id: &str) -> bool {
        self.writes.iter().any(|eid| eid == entity_id)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TraitMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
}

impl TraitMeta {
    pub fn from_binding(binding: &TraitBinding) -> Option<Self> {
        if binding.default.is_none()
            && binding.min.is_none()
            && binding.max.is_none()
            && binding.step.is_none()
            && binding.unit.is_none()
            && binding.options.is_empty()
        {
            return None;
        }
        Some(Self {
            default: binding.default.clone(),
            min: binding.min,
            max: binding.max,
            step: binding.step,
            unit: binding.unit.clone(),
            options: binding.options.clone(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScheduledChange {
    pub entity_id: String,
    pub desired: TraitValue,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScheduledTransition {
    pub at: DateTime<Utc>,
    pub changes: Vec<ScheduledChange>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SchedulePlan {
    pub computed_at: DateTime<Utc>,
    pub upcoming: Vec<ScheduledTransition>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntityScheduledChange {
    pub automation: String,
    pub at: DateTime<Utc>,
    pub desired: TraitValue,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AutomationState {
    pub enabled: bool,
    pub updated_at: DateTime<Utc>,
    pub updated_by: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntityView {
    pub id: String,
    pub name: String,
    pub room: String,
    pub tags: Vec<String>,
    pub declared_traits: Vec<TraitKind>,
    pub observed: BTreeMap<TraitKind, ObservedTrait>,
    pub active_leases: Vec<Lease>,
    pub matter_expose: bool,
    /// True when every trait on this entity uses the built-in `virtual` driver.
    #[serde(default)]
    pub is_virtual: bool,
    /// Per-trait control metadata (bounds, unit, options, default) for `number`,
    /// `select`, and virtual `switchable` bindings.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub trait_meta: BTreeMap<TraitKind, TraitMeta>,
    /// Desired trait targets currently held by active automation leases.
    /// Empty when no automation manages this entity.
    #[serde(default)]
    pub automation_wants: BTreeMap<TraitKind, TraitValue>,
    /// Earliest upcoming change from any enabled scheduled automation targeting this entity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_scheduled: Option<EntityScheduledChange>,
    /// Enabled scheduled automations that declare this entity in `reads`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub schedule_readers: Vec<String>,
    /// Upcoming transitions from enabled scheduled automations that read this entity.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub schedule_upcoming: Vec<ScheduledTransition>,
    /// Named action keys declared on this entity's `trigger_only` binding, if any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trigger_actions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntitySnapshot {
    pub entities: BTreeMap<String, EntityView>,
    pub rooms: BTreeMap<String, String>,
    pub groups: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StateMutation {
    pub events: Vec<KernelEvent>,
    pub commands: Vec<(String, String, TraitValue)>,
}

#[derive(Debug, Clone)]
pub struct KernelState {
    pub config: DomusConfig,
    pub observed: BTreeMap<String, BTreeMap<TraitKind, ObservedTrait>>,
    pub arbitrator: LeaseArbitrator,
    pub guardrails: PolicyGuardrails,
    pub drivers: BTreeMap<String, DriverHealth>,
    pub discovery_inbox: BTreeMap<(String, String), DiscoveredDevice>,
    /// Runtime enabled/disabled overrides for `automations/*.star` (defaults to enabled).
    pub automation_states: BTreeMap<String, AutomationState>,
    /// Inspected capability manifests (`on`, `reads`, `writes`, `clock`) per automation.
    pub automation_manifests: BTreeMap<String, AutomationManifest>,
    /// Computed upcoming transitions for enabled deterministic scheduled automations.
    pub schedule_plans: BTreeMap<String, SchedulePlan>,
    /// Reverse index `(driver, device_id)` -> list of `(entity_id, trait_kind)`.
    binding_index: BTreeMap<(String, String), Vec<(String, TraitKind)>>,
}

impl KernelState {
    pub fn new(config: DomusConfig) -> Self {
        let guardrails = PolicyGuardrails::new(config.guardrails.clone());
        let binding_index = build_binding_index(&config);
        let mut state = Self {
            config,
            observed: BTreeMap::new(),
            arbitrator: LeaseArbitrator::new(),
            guardrails,
            drivers: BTreeMap::new(),
            discovery_inbox: BTreeMap::new(),
            automation_states: BTreeMap::new(),
            automation_manifests: BTreeMap::new(),
            schedule_plans: BTreeMap::new(),
            binding_index,
        };
        state.seed_virtual_defaults(&BTreeMap::new(), Utc::now());
        state
    }

    /// Seed observed values for all `driver = "virtual"` trait bindings from
    /// persisted state (if still valid) or each binding's declared `default`.
    pub fn seed_virtual_defaults(
        &mut self,
        persisted: &BTreeMap<(String, TraitKind), TraitValue>,
        now: DateTime<Utc>,
    ) {
        for (entity_id, spec) in &self.config.entities {
            for (&kind, binding) in &spec.traits {
                if !binding.is_virtual() {
                    continue;
                }
                let persisted_valid = persisted
                    .get(&(entity_id.clone(), kind))
                    .filter(|v| {
                        v.kind() == kind && binding.validate_trait_value(entity_id, v).is_ok()
                    })
                    .cloned();
                let value = persisted_valid.or_else(|| binding.default_trait_value(kind));
                if let Some(val) = value {
                    let entry = self.observed.entry(entity_id.clone()).or_default();
                    let last_changed = entry
                        .get(&kind)
                        .filter(|cur| cur.value == val)
                        .map_or(now, |cur| cur.last_changed);
                    entry.insert(
                        kind,
                        ObservedTrait {
                            value: val,
                            quality: ValueQuality::Ok,
                            last_reported: now,
                            last_changed,
                            source_driver: "virtual".to_string(),
                        },
                    );
                }
            }
        }
    }

    pub fn reload_config(&mut self, config: DomusConfig) {
        self.observed.retain(|entity_id, traits| {
            let Some(new_entity) = config.entities.get(entity_id) else {
                return false;
            };
            let old_entity = self.config.entities.get(entity_id);
            traits.retain(|kind, obs| {
                let Some(new_binding) = new_entity.traits.get(kind) else {
                    return false;
                };
                if new_binding.is_virtual() {
                    return new_binding
                        .validate_trait_value(entity_id, &obs.value)
                        .is_ok();
                }
                old_entity
                    .and_then(|e| e.traits.get(kind))
                    .is_none_or(|old_binding| old_binding == new_binding)
            });
            !traits.is_empty()
        });
        self.guardrails = PolicyGuardrails::new(config.guardrails.clone());
        self.binding_index = build_binding_index(&config);
        self.discovery_inbox
            .retain(|key, _| !self.binding_index.contains_key(key));
        self.automation_manifests.clear();
        self.schedule_plans.clear();
        self.config = config;
        self.seed_virtual_defaults(&BTreeMap::new(), Utc::now());
    }

    pub fn is_automation_enabled(&self, name: &str) -> bool {
        self.automation_states
            .get(name)
            .map(|s| s.enabled)
            .unwrap_or(true)
    }

    pub fn release_owner_everywhere(
        &mut self,
        owner: &str,
        now: DateTime<Utc>,
        trace_id: Uuid,
    ) -> StateMutation {
        let entity_ids: Vec<String> = self.config.entities.keys().cloned().collect();
        let mut events = Vec::new();
        let mut commands = Vec::new();
        for eid in entity_ids {
            let m = self.release_lease(&eid, owner, now, trace_id);
            events.extend(m.events);
            commands.extend(m.commands);
        }
        StateMutation { events, commands }
    }

    pub fn lookup_bindings(&self, driver: &str, external_device: &str) -> &[(String, TraitKind)] {
        self.binding_index
            .get(&(driver.to_string(), external_device.to_string()))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn record_observation(
        &mut self,
        entity_id: &str,
        driver: &str,
        value: TraitValue,
        quality: ValueQuality,
        now: DateTime<Utc>,
        trace_id: Uuid,
    ) -> Option<KernelEvent> {
        let kind = value.kind();
        let entry = self.observed.entry(entity_id.to_string()).or_default();
        let changed = entry
            .get(&kind)
            .is_none_or(|prev| prev.value != value || prev.quality != quality);
        let last_changed = if changed {
            now
        } else {
            entry.get(&kind).map_or(now, |p| p.last_changed)
        };
        entry.insert(
            kind,
            ObservedTrait {
                value: value.clone(),
                quality,
                last_reported: now,
                last_changed,
                source_driver: driver.to_string(),
            },
        );
        if changed {
            Some(KernelEvent {
                id: Uuid::now_v7(),
                trace_id,
                timestamp: now,
                payload: EventPayload::TraitObserved {
                    entity_id: entity_id.to_string(),
                    driver: driver.to_string(),
                    value,
                    quality,
                },
            })
        } else {
            None
        }
    }

    pub fn record_driver_health(
        &mut self,
        health: DriverHealth,
        trace_id: Uuid,
    ) -> Option<KernelEvent> {
        let changed = self
            .drivers
            .get(&health.driver)
            .is_none_or(|prev| prev.status != health.status || prev.message != health.message);
        let ts = health.last_seen;
        self.drivers.insert(health.driver.clone(), health.clone());
        if changed {
            Some(KernelEvent {
                id: Uuid::now_v7(),
                trace_id,
                timestamp: ts,
                payload: EventPayload::DriverHealthChanged { health },
            })
        } else {
            None
        }
    }

    pub fn record_discovery(&mut self, device: DiscoveredDevice) {
        let key = (device.driver.clone(), device.external_id.clone());
        if self.binding_index.contains_key(&key) {
            self.discovery_inbox.remove(&key);
            return;
        }
        self.discovery_inbox
            .entry(key)
            .and_modify(|existing| {
                existing.last_seen = device.last_seen;
                if !device.name.is_empty() {
                    existing.name = device.name.clone();
                }
            })
            .or_insert(device);
    }

    pub fn mark_quality(
        &mut self,
        entity_id: &str,
        kind: TraitKind,
        driver: &str,
        quality: ValueQuality,
        now: DateTime<Utc>,
        trace_id: Uuid,
    ) -> Option<KernelEvent> {
        let entry = self.observed.get_mut(entity_id)?.get_mut(&kind)?;
        if entry.quality == quality {
            entry.last_reported = now;
            return None;
        }
        entry.quality = quality;
        entry.last_reported = now;
        entry.last_changed = now;
        Some(KernelEvent {
            id: Uuid::now_v7(),
            trace_id,
            timestamp: now,
            payload: EventPayload::TraitObserved {
                entity_id: entity_id.to_string(),
                driver: driver.to_string(),
                value: entry.value.clone(),
                quality,
            },
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn apply_lease_request(
        &mut self,
        entity_id: &str,
        owner: String,
        priority: LeasePriority,
        desired: TraitValue,
        reason: String,
        ttl: Option<Duration>,
        now: DateTime<Utc>,
        trace_id: Uuid,
    ) -> StateMutation {
        let mut events = Vec::new();
        let mut commands = Vec::new();
        let kind = desired.kind();

        if let Some(d) = ttl
            && d <= Duration::zero()
        {
            events.push(KernelEvent {
                id: Uuid::now_v7(),
                trace_id,
                timestamp: now,
                payload: EventPayload::GuardrailDenied {
                    entity_id: entity_id.to_string(),
                    owner,
                    reason: "lease ttl must be positive".to_string(),
                },
            });
            return StateMutation { events, commands };
        }

        if let Some(binding) = self
            .config
            .entities
            .get(entity_id)
            .and_then(|spec| spec.traits.get(&kind))
            && let Err(reason) = binding.validate_trait_value(entity_id, &desired)
        {
            events.push(KernelEvent {
                id: Uuid::now_v7(),
                trace_id,
                timestamp: now,
                payload: EventPayload::GuardrailDenied {
                    entity_id: entity_id.to_string(),
                    owner,
                    reason,
                },
            });
            return StateMutation { events, commands };
        }

        let (final_val, final_ttl) =
            match self.guardrails.evaluate(entity_id, priority, desired, ttl) {
                GuardrailDecision::Allow { value, ttl_seconds } => (value, ttl_seconds),
                GuardrailDecision::Clamp {
                    clamped,
                    ttl_seconds,
                    ..
                } => (clamped, ttl_seconds),
                GuardrailDecision::Deny { reason } => {
                    events.push(KernelEvent {
                        id: Uuid::now_v7(),
                        trace_id,
                        timestamp: now,
                        payload: EventPayload::GuardrailDenied {
                            entity_id: entity_id.to_string(),
                            owner,
                            reason,
                        },
                    });
                    return StateMutation { events, commands };
                }
            };

        if kind == TraitKind::TriggerOnly {
            if let Some(driver) = self
                .driver_for(entity_id, kind)
                .or_else(|| self.driver_for(entity_id, TraitKind::MediaPlayer))
            {
                commands.push((entity_id.to_string(), driver, final_val));
            }
            return StateMutation { events, commands };
        }

        let expires_at = match final_ttl {
            None => None,
            Some(secs) => {
                let checked = Duration::try_seconds(secs)
                    .filter(|d| *d > Duration::zero())
                    .and_then(|d| now.checked_add_signed(d));
                let Some(exp) = checked else {
                    events.push(KernelEvent {
                        id: Uuid::now_v7(),
                        trace_id,
                        timestamp: now,
                        payload: EventPayload::GuardrailDenied {
                            entity_id: entity_id.to_string(),
                            owner,
                            reason: format!("invalid or overflowing ttl ({secs}s)"),
                        },
                    });
                    return StateMutation { events, commands };
                };
                Some(exp)
            }
        };
        let lease = Lease {
            id: Uuid::now_v7(),
            entity_id: entity_id.to_string(),
            trait_kind: kind,
            owner: owner.clone(),
            priority,
            desired: final_val.clone(),
            reason: reason.clone(),
            acquired_at: now,
            expires_at,
            trace_id: Some(trace_id),
        };

        let prev_winner = self.arbitrator.winner(entity_id, kind, now);
        let next_winner = self.arbitrator.acquire(lease, now);

        events.push(KernelEvent {
            id: Uuid::now_v7(),
            trace_id,
            timestamp: now,
            payload: EventPayload::LeaseAcquired {
                entity_id: entity_id.to_string(),
                trait_kind: kind,
                owner,
                priority,
                desired: final_val,
                reason,
                expires_at,
            },
        });

        if let Some(winner) = next_winner {
            let needs_actuate = prev_winner.is_none_or(|p| p.desired != winner.desired)
                || self
                    .observed
                    .get(entity_id)
                    .and_then(|m| m.get(&kind))
                    .is_none_or(|obs| obs.value != winner.desired);
            if needs_actuate && let Some(driver) = self.driver_for(entity_id, kind) {
                commands.push((entity_id.to_string(), driver, winner.desired));
            }
        }

        StateMutation { events, commands }
    }

    pub fn release_lease(
        &mut self,
        entity_id: &str,
        owner: &str,
        now: DateTime<Utc>,
        trace_id: Uuid,
    ) -> StateMutation {
        let mut events = Vec::new();
        let mut commands = Vec::new();
        for (kind, released, new_winner) in
            self.arbitrator.release_entity_owner(entity_id, owner, now)
        {
            for r in released {
                events.push(KernelEvent {
                    id: Uuid::now_v7(),
                    trace_id,
                    timestamp: now,
                    payload: EventPayload::LeaseReleased {
                        entity_id: entity_id.to_string(),
                        trait_kind: kind,
                        owner: r.owner,
                    },
                });
            }
            if let Some(winner) = new_winner
                && let Some(driver) = self.driver_for(entity_id, kind)
            {
                commands.push((entity_id.to_string(), driver, winner.desired));
            }
        }
        StateMutation { events, commands }
    }

    pub fn expire_leases(&mut self, now: DateTime<Utc>, trace_id: Uuid) -> StateMutation {
        let mut events = Vec::new();
        let mut commands = Vec::new();
        for (expired, next_winner) in self.arbitrator.prune_expired(now) {
            events.push(KernelEvent {
                id: Uuid::now_v7(),
                trace_id,
                timestamp: now,
                payload: EventPayload::LeaseExpired {
                    entity_id: expired.entity_id.clone(),
                    trait_kind: expired.trait_kind,
                    owner: expired.owner,
                },
            });
            if let Some(winner) = next_winner
                && let Some(driver) = self.driver_for(&expired.entity_id, expired.trait_kind)
            {
                commands.push((expired.entity_id, driver, winner.desired));
            }
        }
        StateMutation { events, commands }
    }

    pub fn driver_for(&self, entity_id: &str, kind: TraitKind) -> Option<String> {
        self.config
            .entities
            .get(entity_id)?
            .traits
            .get(&kind)
            .map(|b| b.driver.clone())
    }

    pub fn entity_views(&self, now: DateTime<Utc>) -> Vec<EntityView> {
        let all_leases = self.arbitrator.active_leases(now);
        self.config
            .entities
            .iter()
            .map(|(id, spec)| self.build_view(id, spec, &all_leases))
            .collect()
    }

    /// Build `EntityView`s restricted strictly to `entity_ids` (for enforced automation `reads`).
    pub fn scoped_entities(
        &self,
        entity_ids: &[String],
        now: DateTime<Utc>,
    ) -> BTreeMap<String, EntityView> {
        let all_leases = self.arbitrator.active_leases(now);
        let mut out = BTreeMap::new();
        for id in entity_ids {
            if let Some(spec) = self.config.entities.get(id) {
                out.insert(id.clone(), self.build_view(id, spec, &all_leases));
            }
        }
        out
    }

    pub fn snapshot(&self, now: DateTime<Utc>) -> EntitySnapshot {
        let entities = self
            .entity_views(now)
            .into_iter()
            .map(|v| (v.id.clone(), v))
            .collect();
        let rooms = self
            .config
            .rooms
            .iter()
            .map(|(id, r)| (id.clone(), r.name.clone()))
            .collect();
        let groups = self
            .config
            .groups
            .keys()
            .map(|id| (id.clone(), self.config.expand_target(id)))
            .collect();
        EntitySnapshot {
            entities,
            rooms,
            groups,
        }
    }

    pub fn explain(&self, entity_id: &str, now: DateTime<Utc>) -> Option<ExplainReport> {
        let spec = self.config.entities.get(entity_id)?;
        let declared: Vec<TraitKind> = spec.traits.keys().copied().collect();
        let empty = BTreeMap::new();
        let obs = self.observed.get(entity_id).unwrap_or(&empty);
        Some(
            self.arbitrator
                .explain_entity(entity_id, &spec.room, &declared, obs, now),
        )
    }

    fn build_view(&self, id: &str, spec: &EntitySpec, all_leases: &[Lease]) -> EntityView {
        let active_leases: Vec<Lease> = all_leases
            .iter()
            .filter(|l| l.entity_id == id)
            .cloned()
            .collect();
        let trigger_actions = spec
            .traits
            .get(&TraitKind::TriggerOnly)
            .map(|b| b.actions.keys().cloned().collect())
            .unwrap_or_default();
        let trait_meta: BTreeMap<TraitKind, TraitMeta> = spec
            .traits
            .iter()
            .filter_map(|(&kind, binding)| {
                TraitMeta::from_binding(binding).map(|meta| (kind, meta))
            })
            .collect();
        // `active_leases` is ordered winning-first (newest first at equal
        // priority), so keep the first automation lease per trait.
        let mut automation_wants: BTreeMap<TraitKind, TraitValue> = BTreeMap::new();
        for l in &active_leases {
            if l.priority == LeasePriority::Automation {
                automation_wants
                    .entry(l.trait_kind)
                    .or_insert_with(|| l.desired.clone());
            }
        }
        let mut next_scheduled: Option<EntityScheduledChange> = None;
        let mut schedule_readers: Vec<String> = Vec::new();
        let mut schedule_upcoming: Vec<ScheduledTransition> = Vec::new();
        for (auto_name, plan) in &self.schedule_plans {
            if !self.is_automation_enabled(auto_name) {
                continue;
            }
            for tr in &plan.upcoming {
                if let Some(ch) = tr.changes.iter().find(|c| c.entity_id == id) {
                    if next_scheduled.as_ref().is_none_or(|cur| tr.at < cur.at) {
                        next_scheduled = Some(EntityScheduledChange {
                            automation: auto_name.clone(),
                            at: tr.at,
                            desired: ch.desired.clone(),
                            reason: ch.reason.clone(),
                        });
                    }
                    break;
                }
            }
            if self
                .automation_manifests
                .get(auto_name)
                .is_some_and(|m| m.reads_entity(id))
            {
                schedule_readers.push(auto_name.clone());
                schedule_upcoming.extend(plan.upcoming.iter().cloned());
            }
        }
        schedule_upcoming.sort_by_key(|t| t.at);
        schedule_upcoming.truncate(4);
        EntityView {
            id: id.to_string(),
            name: spec.name.clone().unwrap_or_else(|| id.to_string()),
            room: spec.room.clone(),
            tags: spec.tags.clone(),
            declared_traits: spec.traits.keys().copied().collect(),
            observed: self.observed.get(id).cloned().unwrap_or_default(),
            active_leases,
            matter_expose: spec.matter_expose,
            is_virtual: spec.is_virtual(),
            trait_meta,
            automation_wants,
            next_scheduled,
            schedule_readers,
            schedule_upcoming,
            trigger_actions,
        }
    }
}

fn build_binding_index(
    config: &DomusConfig,
) -> BTreeMap<(String, String), Vec<(String, TraitKind)>> {
    let mut index: BTreeMap<(String, String), Vec<(String, TraitKind)>> = BTreeMap::new();
    for (entity_id, spec) in &config.entities {
        for (&kind, binding) in &spec.traits {
            for dev in binding.all_devices() {
                index
                    .entry((binding.driver.clone(), dev.to_string()))
                    .or_default()
                    .push((entity_id.clone(), kind));
            }
        }
    }
    index
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{RoomSpec, TraitBinding};
    use crate::guardrails::GuardrailRule;

    fn sample_config() -> DomusConfig {
        let mut cfg = DomusConfig::default();
        cfg.rooms.insert(
            "bedroom".into(),
            RoomSpec {
                name: "Bedroom".into(),
                floor: None,
            },
        );
        let mut traits = BTreeMap::new();
        traits.insert(
            TraitKind::Switchable,
            TraitBinding {
                driver: "lutron".into(),
                device: "bed_dimmer".into(),
                ..Default::default()
            },
        );
        traits.insert(
            TraitKind::Dimmable,
            TraitBinding {
                driver: "lutron".into(),
                device: "bed_dimmer".into(),
                ..Default::default()
            },
        );
        cfg.entities.insert(
            "bedroom.lights".into(),
            EntitySpec {
                name: Some("Bedroom Lights".into()),
                room: "bedroom".into(),
                tags: vec!["lighting".into()],
                traits,
                matter_expose: true,
            },
        );
        cfg.guardrails.push(GuardrailRule {
            name: "night-brightness-cap".into(),
            entity_pattern: "bedroom.*".into(),
            trait_kind: Some(TraitKind::Dimmable),
            min_value: Some(0.0),
            max_value: Some(80.0),
            max_ttl_seconds: None,
            min_priority: None,
        });
        cfg
    }

    #[test]
    fn manual_lease_preempts_automation_and_reverts_on_expiry() {
        let mut state = KernelState::new(sample_config());
        let t0 = Utc::now();
        let trace = Uuid::now_v7();

        let m1 = state.apply_lease_request(
            "bedroom.lights",
            "auto:schedule".into(),
            LeasePriority::Automation,
            TraitValue::Switchable { on: true },
            "evening schedule".into(),
            None,
            t0,
            trace,
        );
        assert_eq!(m1.commands.len(), 1);
        assert_eq!(m1.commands[0].2, TraitValue::Switchable { on: true });

        // Manual override turns it off for 10 minutes.
        let m2 = state.apply_lease_request(
            "bedroom.lights",
            "manual:wall_switch".into(),
            LeasePriority::Manual,
            TraitValue::Switchable { on: false },
            "wall switch pressed".into(),
            Some(Duration::minutes(10)),
            t0 + Duration::seconds(5),
            trace,
        );
        assert_eq!(m2.commands.len(), 1);
        assert_eq!(m2.commands[0].2, TraitValue::Switchable { on: false });

        let report = state
            .explain("bedroom.lights", t0 + Duration::seconds(10))
            .unwrap();
        let sw = report
            .traits
            .iter()
            .find(|t| t.trait_kind == TraitKind::Switchable)
            .unwrap();
        assert_eq!(
            sw.winning_lease.as_ref().unwrap().owner,
            "manual:wall_switch"
        );
        assert_eq!(sw.suppressed_leases.len(), 1);

        // Expire manual lease -> automatically falls back to automation lease!
        let m3 = state.expire_leases(t0 + Duration::minutes(11), trace);
        assert_eq!(m3.commands.len(), 1);
        assert_eq!(m3.commands[0].2, TraitValue::Switchable { on: true });
    }

    #[test]
    fn guardrail_clamps_dimmable_value() {
        let mut state = KernelState::new(sample_config());
        let t0 = Utc::now();
        let m = state.apply_lease_request(
            "bedroom.lights",
            "auto:test".into(),
            LeasePriority::Automation,
            TraitValue::Dimmable {
                brightness_pct: 100.0,
            },
            "bright".into(),
            None,
            t0,
            Uuid::now_v7(),
        );
        assert_eq!(
            m.commands[0].2,
            TraitValue::Dimmable {
                brightness_pct: 80.0
            }
        );
    }

    #[test]
    fn rejects_non_finite_trait_values_and_non_positive_ttls() {
        let overflow =
            serde_json::from_str::<TraitValue>(r#"{"kind":"dimmable","brightness_pct":1e300}"#);
        assert!(overflow.is_err());

        let mut state = KernelState::new(sample_config());
        let t0 = Utc::now();
        let m = state.apply_lease_request(
            "bedroom.lights",
            "manual:bad".into(),
            LeasePriority::Manual,
            TraitValue::Switchable { on: true },
            "bad ttl".into(),
            Some(Duration::seconds(0)),
            t0,
            Uuid::now_v7(),
        );
        assert!(m.commands.is_empty());
        assert!(matches!(
            m.events.first().map(|e| &e.payload),
            Some(EventPayload::GuardrailDenied { .. })
        ));
    }

    #[test]
    fn trigger_only_multi_action_resolves_devices_and_repeats_without_sticky_lease() {
        let mut cfg = sample_config();
        let mut actions = BTreeMap::new();
        actions.insert("input_1".into(), "ir1:button-avstar_input_1".into());
        actions.insert("input_2".into(), "ir1:button-avstar_input_2".into());
        let mut traits = BTreeMap::new();
        traits.insert(
            TraitKind::TriggerOnly,
            TraitBinding {
                driver: "esphome".into(),
                actions,
                ..Default::default()
            },
        );
        cfg.entities.insert(
            "bedroom.switch".into(),
            EntitySpec {
                name: Some("HDMI Switch".into()),
                room: "bedroom".into(),
                tags: vec![],
                traits,
                matter_expose: false,
            },
        );
        assert!(cfg.validate().is_ok());
        let binding = &cfg.entities["bedroom.switch"].traits[&TraitKind::TriggerOnly];
        let val = TraitValue::TriggerOnly {
            action: Some("input_2".into()),
        };
        assert_eq!(
            binding.resolve_device(&val).as_deref(),
            Some("ir1:button-avstar_input_2")
        );

        let mut state = KernelState::new(cfg);
        let t0 = Utc::now();
        let views = state.entity_views(t0);
        let sw_view = views.iter().find(|v| v.id == "bedroom.switch").unwrap();
        assert_eq!(sw_view.trigger_actions, vec!["input_1", "input_2"]);

        let m1 = state.apply_lease_request(
            "bedroom.switch",
            "web".into(),
            LeasePriority::Manual,
            val.clone(),
            "first press".into(),
            None,
            t0,
            Uuid::now_v7(),
        );
        let m2 = state.apply_lease_request(
            "bedroom.switch",
            "web".into(),
            LeasePriority::Manual,
            val.clone(),
            "second press".into(),
            None,
            t0 + Duration::seconds(1),
            Uuid::now_v7(),
        );
        assert_eq!(m1.commands.len(), 1);
        assert_eq!(m2.commands.len(), 1);
        assert!(state.arbitrator.active_leases(t0).is_empty());
    }
}
