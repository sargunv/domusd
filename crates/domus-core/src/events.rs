use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::lease::LeasePriority;
use crate::traits::{ButtonPress, TraitKind, TraitValue, ValueQuality};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DriverStatus {
    Healthy,
    Degraded,
    AuthExpired,
    Unreachable,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DriverHealth {
    pub driver: String,
    pub status: DriverStatus,
    pub message: Option<String>,
    pub last_seen: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DiscoveredDevice {
    pub driver: String,
    pub external_id: String,
    pub name: String,
    pub manufacturer: Option<String>,
    pub model: Option<String>,
    pub suggested_traits: Vec<TraitKind>,
    pub first_seen: DateTime<Utc>,
    pub last_seen: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub enum BridgeMessage {
    DriverHealth(DriverHealth),
    Discovery(DiscoveredDevice),
    Observation {
        driver: String,
        external_device: String,
        values: Vec<TraitValue>,
        quality: ValueQuality,
    },
    ButtonEvent {
        driver: String,
        external_device: String,
        button_id: String,
        press: ButtonPress,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EventPayload {
    TraitObserved {
        entity_id: String,
        driver: String,
        value: TraitValue,
        quality: ValueQuality,
    },
    ButtonPressed {
        entity_id: String,
        button_id: String,
        press: ButtonPress,
    },
    DriverHealthChanged {
        health: DriverHealth,
    },
    LeaseAcquired {
        entity_id: String,
        trait_kind: TraitKind,
        owner: String,
        priority: LeasePriority,
        desired: TraitValue,
        reason: String,
        expires_at: Option<DateTime<Utc>>,
    },
    LeaseReleased {
        entity_id: String,
        trait_kind: TraitKind,
        owner: String,
    },
    LeaseExpired {
        entity_id: String,
        trait_kind: TraitKind,
        owner: String,
    },
    CommandEmitted {
        entity_id: String,
        driver: String,
        desired: TraitValue,
        /// Why the driver couldn't deliver the command, e.g. its device is offline.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    AutomationToggled {
        name: String,
        enabled: bool,
        updated_by: String,
    },
    GuardrailDenied {
        entity_id: String,
        owner: String,
        reason: String,
    },
    AlertEmitted {
        severity: String,
        title: String,
        message: String,
    },
}

impl<'de> Deserialize<'de> for EventPayload {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error;
        let v = serde_json::Value::deserialize(deserializer)?;
        let obj = v
            .as_object()
            .ok_or_else(|| D::Error::custom("expected object for EventPayload"))?;
        let tag = obj
            .get("type")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| D::Error::missing_field("type"))?;
        let field = |k: &str| {
            obj.get(k)
                .cloned()
                .ok_or_else(|| D::Error::missing_field("field"))
        };
        let req_str = |k: &str| {
            obj.get(k)
                .and_then(serde_json::Value::as_str)
                .map(ToString::to_string)
                .ok_or_else(|| D::Error::custom(format!("missing string '{k}'")))
        };

        match tag {
            "trait_observed" => Ok(Self::TraitObserved {
                entity_id: req_str("entity_id")?,
                driver: req_str("driver")?,
                value: serde_json::from_value(field("value")?).map_err(D::Error::custom)?,
                quality: serde_json::from_value(field("quality")?).map_err(D::Error::custom)?,
            }),
            "button_pressed" => Ok(Self::ButtonPressed {
                entity_id: req_str("entity_id")?,
                button_id: req_str("button_id")?,
                press: serde_json::from_value(field("press")?).map_err(D::Error::custom)?,
            }),
            "driver_health_changed" => Ok(Self::DriverHealthChanged {
                health: serde_json::from_value(field("health")?).map_err(D::Error::custom)?,
            }),
            "lease_acquired" => Ok(Self::LeaseAcquired {
                entity_id: req_str("entity_id")?,
                trait_kind: serde_json::from_value(field("trait_kind")?)
                    .map_err(D::Error::custom)?,
                owner: req_str("owner")?,
                priority: serde_json::from_value(field("priority")?).map_err(D::Error::custom)?,
                desired: serde_json::from_value(field("desired")?).map_err(D::Error::custom)?,
                reason: req_str("reason")?,
                expires_at: obj
                    .get("expires_at")
                    .filter(|v| !v.is_null())
                    .cloned()
                    .map(serde_json::from_value)
                    .transpose()
                    .map_err(D::Error::custom)?,
            }),
            "lease_released" => Ok(Self::LeaseReleased {
                entity_id: req_str("entity_id")?,
                trait_kind: serde_json::from_value(field("trait_kind")?)
                    .map_err(D::Error::custom)?,
                owner: req_str("owner")?,
            }),
            "lease_expired" => Ok(Self::LeaseExpired {
                entity_id: req_str("entity_id")?,
                trait_kind: serde_json::from_value(field("trait_kind")?)
                    .map_err(D::Error::custom)?,
                owner: req_str("owner")?,
            }),
            "command_emitted" => Ok(Self::CommandEmitted {
                entity_id: req_str("entity_id")?,
                driver: req_str("driver")?,
                desired: serde_json::from_value(field("desired")?).map_err(D::Error::custom)?,
                error: obj
                    .get("error")
                    .and_then(serde_json::Value::as_str)
                    .map(ToString::to_string),
            }),
            "automation_toggled" => Ok(Self::AutomationToggled {
                name: req_str("name")?,
                enabled: obj
                    .get("enabled")
                    .and_then(serde_json::Value::as_bool)
                    .ok_or_else(|| D::Error::custom("missing bool 'enabled'"))?,
                updated_by: req_str("updated_by")?,
            }),
            "guardrail_denied" => Ok(Self::GuardrailDenied {
                entity_id: req_str("entity_id")?,
                owner: req_str("owner")?,
                reason: req_str("reason")?,
            }),
            "alert_emitted" => Ok(Self::AlertEmitted {
                severity: req_str("severity")?,
                title: req_str("title")?,
                message: req_str("message")?,
            }),
            other => Err(D::Error::custom(format!("unknown event type '{other}'"))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KernelEvent {
    pub id: Uuid,
    pub trace_id: Uuid,
    pub timestamp: DateTime<Utc>,
    pub payload: EventPayload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TraceSpan {
    pub trace_id: Uuid,
    pub span_id: Uuid,
    pub parent_span_id: Option<Uuid>,
    pub name: String,
    pub entity_id: Option<String>,
    pub started_at: DateTime<Utc>,
    pub duration_us: i64,
    pub status: String,
    pub attributes: serde_json::Value,
}
