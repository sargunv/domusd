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
    pub widgets: Vec<DashboardWidget>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DashboardWidget {
    SceneButton {
        label: String,
        scene: String,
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
    StatusBadge {
        label: String,
        entity_id: String,
    },
}
