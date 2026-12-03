use chrono::Duration;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::lease::LeasePriority;
use crate::traits::{TraitKind, TraitValue};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GuardrailRule {
    pub name: String,
    /// Exact entity id or prefix ending with `*` (e.g. `"bedroom.*"`).
    pub entity_pattern: String,
    pub trait_kind: Option<TraitKind>,
    /// Optional numeric lower bound (applies to brightness, kelvin, volume, climate target).
    pub min_value: Option<f64>,
    /// Optional numeric upper bound.
    pub max_value: Option<f64>,
    /// Optional maximum lease TTL in seconds (prevents indefinite runtime for heaters/warmers).
    pub max_ttl_seconds: Option<i64>,
    /// If set, denies leases whose priority is below this threshold.
    pub min_priority: Option<LeasePriority>,
}

impl GuardrailRule {
    pub fn validate(&self) -> Result<(), String> {
        if let (Some(lo), Some(hi)) = (self.min_value, self.max_value)
            && lo > hi
        {
            return Err(format!(
                "guardrail '{}' has min_value ({lo}) > max_value ({hi})",
                self.name
            ));
        }
        if let Some(ttl) = self.max_ttl_seconds
            && ttl <= 0
        {
            return Err(format!(
                "guardrail '{}' must have positive max_ttl_seconds",
                self.name
            ));
        }
        Ok(())
    }

    pub fn matches(&self, entity_id: &str, kind: TraitKind) -> bool {
        if let Some(expected_kind) = self.trait_kind
            && expected_kind != kind
        {
            return false;
        }
        if let Some(prefix) = self.entity_pattern.strip_suffix('*') {
            entity_id.starts_with(prefix)
        } else {
            self.entity_pattern == entity_id
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum GuardrailDecision {
    Allow {
        value: TraitValue,
        ttl_seconds: Option<i64>,
    },
    Clamp {
        original: TraitValue,
        clamped: TraitValue,
        ttl_seconds: Option<i64>,
        reason: String,
    },
    Deny {
        reason: String,
    },
}

#[derive(Debug, Default, Clone)]
pub struct PolicyGuardrails {
    rules: Vec<GuardrailRule>,
}

impl PolicyGuardrails {
    pub fn new(rules: Vec<GuardrailRule>) -> Self {
        Self { rules }
    }

    pub fn evaluate(
        &self,
        entity_id: &str,
        priority: LeasePriority,
        desired: TraitValue,
        ttl: Option<Duration>,
    ) -> GuardrailDecision {
        let kind = desired.kind();
        let original = desired.clone();
        let mut current = desired;
        let mut ttl_secs = ttl.map(|d| d.num_seconds());
        let mut clamp_reasons = Vec::new();

        for rule in &self.rules {
            if !rule.matches(entity_id, kind) {
                continue;
            }
            if let Some(min_prio) = rule.min_priority
                && priority < min_prio
            {
                return GuardrailDecision::Deny {
                    reason: format!(
                        "guardrail '{}' requires at least {:?} priority (got {:?})",
                        rule.name, min_prio, priority
                    ),
                };
            }
            if let Some(max_ttl) = rule.max_ttl_seconds {
                let needs_clamp = ttl_secs.is_none_or(|existing| existing > max_ttl);
                if needs_clamp {
                    ttl_secs = Some(max_ttl);
                    clamp_reasons.push(format!("{}: ttl clamped to {max_ttl}s", rule.name));
                }
            }
            if rule.min_value.is_some() || rule.max_value.is_some() {
                clamp_value(
                    &mut current,
                    rule.min_value,
                    rule.max_value,
                    &rule.name,
                    &mut clamp_reasons,
                );
            }
        }

        if clamp_reasons.is_empty() {
            GuardrailDecision::Allow {
                value: current,
                ttl_seconds: ttl_secs,
            }
        } else {
            GuardrailDecision::Clamp {
                original,
                clamped: current,
                ttl_seconds: ttl_secs,
                reason: clamp_reasons.join("; "),
            }
        }
    }
}

fn clamp_f64(val: f64, lo: Option<f64>, hi: Option<f64>) -> (f64, bool) {
    let mut out = val;
    if let Some(min) = lo
        && out < min
    {
        out = min;
    }
    if let Some(max) = hi
        && out > max
    {
        out = max;
    }
    (out, (out - val).abs() > f64::EPSILON)
}

fn clamp_value(
    value: &mut TraitValue,
    lo: Option<f64>,
    hi: Option<f64>,
    rule_name: &str,
    reasons: &mut Vec<String>,
) {
    match value {
        TraitValue::Dimmable { brightness_pct } => {
            let (next, changed) = clamp_f64(f64::from(*brightness_pct), lo, hi);
            if changed {
                *brightness_pct = next as f32;
                reasons.push(format!("{rule_name}: brightness clamped to {next}"));
            }
        }
        TraitValue::ColorTemp { kelvin } => {
            let (next, changed) = clamp_f64(f64::from(*kelvin), lo, hi);
            if changed {
                *kelvin = next.round() as u16;
                reasons.push(format!("{rule_name}: kelvin clamped to {}", *kelvin));
            }
        }
        TraitValue::MediaPlayer {
            volume: Some(vol), ..
        } => {
            let (next, changed) = clamp_f64(f64::from(*vol), lo, hi);
            if changed {
                *vol = next as f32;
                reasons.push(format!("{rule_name}: volume clamped to {next}"));
            }
        }
        TraitValue::Climate {
            target_temp_c: Some(temp),
            ..
        } => {
            let (next, changed) = clamp_f64(f64::from(*temp), lo, hi);
            if changed {
                *temp = next as f32;
                reasons.push(format!("{rule_name}: target_temp_c clamped to {next}"));
            }
        }
        _ => {}
    }
}
