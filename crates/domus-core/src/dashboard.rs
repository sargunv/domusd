use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DashboardPage {
    pub id: String,
    pub title: String,
    pub sections: Vec<DashboardSection>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DashboardSection {
    pub title: String,
    /// Optional layout hint: `"card"` (default) renders as a card panel in the
    /// responsive grid; `"strip"` renders as a compact horizontal chip bar;
    /// `"grid"` renders widgets in a compact button grid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<String>,
    /// Optional preferred column count for `"grid"` layout sections (1..=6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub columns: Option<u8>,
    pub widgets: Vec<DashboardWidget>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DashboardWidget {
    SceneButton {
        label: String,
        scene: String,
    },
    ActionButton {
        label: String,
        action: String,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        args: BTreeMap<String, serde_json::Value>,
    },
    TriggerButton {
        label: String,
        entity_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<String>,
    },
    Toggle {
        label: Option<String>,
        entity_id: String,
    },
    Dimmer {
        label: Option<String>,
        entity_id: String,
    },
    RoomCard {
        room_id: String,
        title: String,
        entity_ids: Vec<String>,
    },
    MetricCard {
        label: Option<String>,
        entity_id: String,
        metrics: Vec<String>,
    },
    MediaCard {
        label: Option<String>,
        entity_id: String,
    },
    ClimateCard {
        label: Option<String>,
        entity_id: String,
    },
    StatusBadge {
        label: String,
        entity_id: String,
    },
    InputSlider {
        key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    InputToggle {
        key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    InputSelect {
        key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
}
