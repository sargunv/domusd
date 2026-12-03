use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::traits::{ObservedTrait, TraitKind, TraitValue};

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum LeasePriority {
    Automation = 20,
    Agent = 50,
    #[serde(alias = "safety")]
    Manual = 100,
}

impl LeasePriority {
    pub fn rank(self) -> u16 {
        self as u16
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Lease {
    pub id: Uuid,
    pub entity_id: String,
    pub trait_kind: TraitKind,
    pub owner: String,
    pub priority: LeasePriority,
    pub desired: TraitValue,
    pub reason: String,
    pub acquired_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
    pub trace_id: Option<Uuid>,
}

impl Lease {
    pub fn is_expired(&self, now: DateTime<Utc>) -> bool {
        self.expires_at.is_some_and(|exp| exp <= now)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TraitExplanation {
    pub trait_kind: TraitKind,
    pub observed: Option<ObservedTrait>,
    pub winning_lease: Option<Lease>,
    pub suppressed_leases: Vec<Lease>,
    pub converged: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ExplainReport {
    pub entity_id: String,
    pub room: String,
    pub traits: Vec<TraitExplanation>,
    pub evaluated_at: DateTime<Utc>,
}

#[derive(Debug, Default, Clone)]
pub struct LeaseArbitrator {
    /// Active leases keyed by `(entity_id, trait_kind)`.
    slots: BTreeMap<(String, TraitKind), Vec<Lease>>,
}

impl LeaseArbitrator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn load_leases(&mut self, leases: Vec<Lease>) {
        self.slots.clear();
        for lease in leases {
            self.slots
                .entry((lease.entity_id.clone(), lease.trait_kind))
                .or_default()
                .push(lease);
        }
        for list in self.slots.values_mut() {
            sort_leases(list);
        }
    }

    /// Acquire or replace the lease held by `lease.owner` on `(entity_id, trait_kind)`.
    /// Rejects already-expired leases without mutating existing leases.
    /// Returns the winning unexpired lease after arbitration.
    pub fn acquire(&mut self, lease: Lease, now: DateTime<Utc>) -> Option<Lease> {
        let key = (lease.entity_id.clone(), lease.trait_kind);
        if lease.is_expired(now) {
            return self.winner(&key.0, key.1, now);
        }
        let list = self.slots.entry(key).or_default();
        list.retain(|existing| !existing.is_expired(now) && existing.owner != lease.owner);
        list.push(lease);
        sort_leases(list);
        list.first().cloned()
    }

    /// Release all leases held by `owner` on `(entity_id, trait_kind)`.
    /// Returns `(released, new_winner)`.
    pub fn release(
        &mut self,
        entity_id: &str,
        trait_kind: TraitKind,
        owner: &str,
        now: DateTime<Utc>,
    ) -> (Vec<Lease>, Option<Lease>) {
        let key = (entity_id.to_string(), trait_kind);
        let Some(list) = self.slots.get_mut(&key) else {
            return (Vec::new(), None);
        };
        list.retain(|l| !l.is_expired(now));
        let mut released = Vec::new();
        list.retain(|l| {
            if l.owner == owner {
                released.push(l.clone());
                false
            } else {
                true
            }
        });
        sort_leases(list);
        let winner = list.first().cloned();
        if list.is_empty() {
            self.slots.remove(&key);
        }
        (released, winner)
    }

    /// Release all leases held by `owner` across all traits of `entity_id`.
    pub fn release_entity_owner(
        &mut self,
        entity_id: &str,
        owner: &str,
        now: DateTime<Utc>,
    ) -> Vec<(TraitKind, Vec<Lease>, Option<Lease>)> {
        let kinds: Vec<TraitKind> = self
            .slots
            .keys()
            .filter(|(eid, _)| eid == entity_id)
            .map(|(_, k)| *k)
            .collect();
        let mut results = Vec::new();
        for kind in kinds {
            let (released, winner) = self.release(entity_id, kind, owner, now);
            if !released.is_empty() {
                results.push((kind, released, winner));
            }
        }
        results
    }

    /// Prune expired leases across all slots, returning `(expired_lease, next_winner)`.
    pub fn prune_expired(&mut self, now: DateTime<Utc>) -> Vec<(Lease, Option<Lease>)> {
        let mut expired = Vec::new();
        let keys: Vec<(String, TraitKind)> = self.slots.keys().cloned().collect();
        for key in keys {
            if let Some(list) = self.slots.get_mut(&key) {
                let mut removed = Vec::new();
                list.retain(|l| {
                    if l.is_expired(now) {
                        removed.push(l.clone());
                        false
                    } else {
                        true
                    }
                });
                if !removed.is_empty() {
                    sort_leases(list);
                    let winner = list.first().cloned();
                    for lease in removed {
                        expired.push((lease, winner.clone()));
                    }
                }
                if list.is_empty() {
                    self.slots.remove(&key);
                }
            }
        }
        expired
    }

    pub fn winner(
        &self,
        entity_id: &str,
        trait_kind: TraitKind,
        now: DateTime<Utc>,
    ) -> Option<Lease> {
        self.slots
            .get(&(entity_id.to_string(), trait_kind))?
            .iter()
            .find(|l| !l.is_expired(now))
            .cloned()
    }

    pub fn has_lease(&self, entity_id: &str, owner: &str, now: DateTime<Utc>) -> bool {
        self.slots.iter().any(|((eid, _), list)| {
            eid == entity_id && list.iter().any(|l| l.owner == owner && !l.is_expired(now))
        })
    }

    pub fn active_leases(&self, now: DateTime<Utc>) -> Vec<Lease> {
        self.slots
            .values()
            .flat_map(|list| list.iter())
            .filter(|l| !l.is_expired(now))
            .cloned()
            .collect()
    }

    pub fn explain_entity(
        &self,
        entity_id: &str,
        room: &str,
        declared_traits: &[TraitKind],
        observed: &BTreeMap<TraitKind, ObservedTrait>,
        now: DateTime<Utc>,
    ) -> ExplainReport {
        let mut traits = Vec::new();
        for &kind in declared_traits {
            let active: Vec<Lease> = self
                .slots
                .get(&(entity_id.to_string(), kind))
                .map(|list| {
                    list.iter()
                        .filter(|l| !l.is_expired(now))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            let winning = active.first().cloned();
            let suppressed = if active.len() > 1 {
                active[1..].to_vec()
            } else {
                Vec::new()
            };
            let obs = observed.get(&kind).cloned();
            let converged = match (&winning, &obs) {
                (Some(w), Some(o)) => w.desired == o.value,
                (None, _) => true,
                (Some(_), None) => false,
            };
            traits.push(TraitExplanation {
                trait_kind: kind,
                observed: obs,
                winning_lease: winning,
                suppressed_leases: suppressed,
                converged,
            });
        }
        ExplainReport {
            entity_id: entity_id.to_string(),
            room: room.to_string(),
            traits,
            evaluated_at: now,
        }
    }
}

fn sort_leases(list: &mut [Lease]) {
    // Higher priority wins; tie-breaker is most recently acquired lease.
    list.sort_by(|a, b| {
        b.priority
            .rank()
            .cmp(&a.priority.rank())
            .then_with(|| b.acquired_at.cmp(&a.acquired_at))
    });
}
