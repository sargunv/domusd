use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::guardrails::GuardrailRule;
use crate::traits::{TraitKind, TraitValue};

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("failed to read config path {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse TOML in {path}: {source}")]
    Toml {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },
    #[error("validation error: {0}")]
    Validation(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GitMode {
    #[default]
    Embedded,
    Remote,
    Readonly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AutomationMode {
    #[default]
    Enforce,
    Shadow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub enum TemperatureUnit {
    #[default]
    #[serde(alias = "c", alias = "celsius", alias = "Celsius")]
    C,
    #[serde(alias = "f", alias = "fahrenheit", alias = "Fahrenheit")]
    F,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HomeLocation {
    pub latitude: f64,
    pub longitude: f64,
    #[serde(default = "default_timezone")]
    pub timezone: String,
}

fn default_timezone() -> String {
    "UTC".to_string()
}

impl Default for HomeLocation {
    fn default() -> Self {
        Self {
            latitude: 47.6062,
            longitude: -122.3321,
            timezone: "America/Los_Angeles".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HomeAssistantBridgeConfig {
    pub url: String,
    #[serde(default = "default_true")]
    pub read_only: bool,
    /// Optional env var name holding the Home Assistant long-lived access token.
    #[serde(default = "default_ha_token_env")]
    pub token_env: String,
    /// Optional path to a file holding the token (e.g., mounted secret).
    pub token_file: Option<String>,
}

fn default_true() -> bool {
    true
}

fn default_ha_token_env() -> String {
    "DOMUSD_HA_TOKEN".to_string()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AwairTargetConfig {
    pub id: String,
    pub host: String,
    #[serde(default = "default_poll_secs")]
    pub poll_interval_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LifxBridgeConfig {
    #[serde(default = "default_lifx_broadcast")]
    pub broadcast: String,
    /// Optional explicit LAN bulb IPs polled via unicast UDP (reliable across
    /// firewalls and rootless containers where broadcast replies are dropped).
    #[serde(default)]
    pub hosts: Vec<String>,
    #[serde(default = "default_poll_secs")]
    pub poll_interval_secs: u64,
    #[serde(default = "default_true")]
    pub read_only: bool,
}

fn default_poll_secs() -> u64 {
    30
}

fn default_lifx_broadcast() -> String {
    "255.255.255.255".to_string()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Zigbee2MqttBridgeConfig {
    pub broker_host: String,
    #[serde(default = "default_mqtt_port")]
    pub broker_port: u16,
    #[serde(default = "default_z2m_base_topic")]
    pub base_topic: String,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub password_env: Option<String>,
    #[serde(default = "default_true")]
    pub read_only: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EspHomeTargetConfig {
    pub id: String,
    pub host: String,
    /// Optional TCP port (defaults to `6053` when `api_key_env`/`api_key_file` is set,
    /// otherwise HTTP SSE on port 80).
    #[serde(default)]
    pub port: Option<u16>,
    /// Environment variable containing the base64 32-byte ESPHome Noise API encryption key.
    #[serde(default)]
    pub api_key_env: Option<String>,
    /// Path to a file containing the base64 32-byte ESPHome Noise API encryption key.
    #[serde(default)]
    pub api_key_file: Option<String>,
    #[serde(default = "default_poll_secs")]
    pub poll_interval_secs: u64,
    #[serde(default = "default_true")]
    pub read_only: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WebOsTargetConfig {
    pub id: String,
    pub host: String,
    #[serde(default)]
    pub mac: Option<String>,
    #[serde(default)]
    pub client_key: Option<String>,
    #[serde(default = "default_true")]
    pub read_only: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LutronLeapBridgeConfig {
    pub host: String,
    #[serde(default = "default_leap_port")]
    pub port: u16,
    pub ca_cert_file: String,
    pub client_cert_file: String,
    pub client_key_file: String,
    #[serde(default = "default_true")]
    pub read_only: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SonosTargetConfig {
    pub id: String,
    pub host: String,
    #[serde(default = "default_poll_secs")]
    pub poll_interval_secs: u64,
    #[serde(default = "default_true")]
    pub read_only: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TuyaTargetConfig {
    pub id: String,
    pub host: String,
    #[serde(default = "default_tuya_port")]
    pub port: u16,
    pub device_id: String,
    #[serde(default)]
    pub local_key_env: Option<String>,
    #[serde(default)]
    pub local_key_file: Option<String>,
    /// Tuya LAN protocol version: `"3.3"`, `"3.4"`, `"3.5"`, or `"auto"` (default).
    #[serde(default = "default_tuya_version")]
    pub version: String,
    #[serde(default = "default_poll_secs")]
    pub poll_interval_secs: u64,
    /// Primary boolean DPS ID mapped to `switchable` for `device = "<id>"`.
    #[serde(default = "default_tuya_switch_dp")]
    pub switch_dp: String,
    /// Optional numeric DPS ID mapped to `energy_meter.power_w`.
    #[serde(default)]
    pub power_dp: Option<String>,
    /// Scale factor applied to `power_dp` (Tuya plugs commonly report tenths of a watt: `0.1`).
    #[serde(default = "default_tuya_power_scale")]
    pub power_scale: f64,
    /// Optional numeric DPS ID mapped to `energy_meter.energy_kwh`.
    #[serde(default)]
    pub energy_dp: Option<String>,
    /// Scale factor applied to `energy_dp` (default `0.01`).
    #[serde(default = "default_tuya_energy_scale")]
    pub energy_scale: f64,
    #[serde(default = "default_true")]
    pub read_only: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AppleTvTargetConfig {
    pub id: String,
    pub host: String,
    /// Optional fixed Companion Link TCP port. When omitted, `domusd` resolves
    /// the ephemeral `_companion-link._tcp` port via mDNS on each connect.
    #[serde(default)]
    pub companion_port: Option<u16>,
    /// AirPlay 2 TCP port (default `7000`).
    #[serde(default = "default_airplay_port")]
    pub airplay_port: u16,
    /// Environment variable holding Companion Link HAP credentials (`ltpk:ltsk:atv_id:client_id`).
    #[serde(default)]
    pub companion_credentials_env: Option<String>,
    /// Optional path to a file containing Companion Link HAP credentials.
    #[serde(default)]
    pub companion_credentials_file: Option<String>,
    /// Environment variable holding AirPlay 2 HAP credentials (`ltpk:ltsk:atv_id:client_id`).
    #[serde(default)]
    pub airplay_credentials_env: Option<String>,
    /// Optional path to a file containing AirPlay 2 HAP credentials.
    #[serde(default)]
    pub airplay_credentials_file: Option<String>,
    /// Client display name announced to Apple TV (default `"domusd"`).
    #[serde(default = "default_atv_client_name")]
    pub client_name: String,
    /// Periodic Companion power-state refresh interval in seconds (default `30`).
    #[serde(default = "default_poll_secs")]
    pub poll_interval_secs: u64,
    #[serde(default = "default_true")]
    pub read_only: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NestSdmBridgeConfig {
    /// Google Device Access Project ID (UUID from console.nest.google.com/device-access).
    pub project_id: String,
    #[serde(default)]
    pub client_id_env: Option<String>,
    #[serde(default)]
    pub client_id_file: Option<String>,
    #[serde(default)]
    pub client_secret_env: Option<String>,
    #[serde(default)]
    pub client_secret_file: Option<String>,
    #[serde(default)]
    pub refresh_token_env: Option<String>,
    #[serde(default)]
    pub refresh_token_file: Option<String>,
    /// REST polling interval in seconds (default `60`, minimum `15`).
    #[serde(default = "default_nest_poll_secs")]
    pub poll_interval_secs: u64,
    #[serde(default = "default_true")]
    pub read_only: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SmartHqBridgeConfig {
    /// SmartHQ account region: `"US"` (default) or `"EU"`.
    #[serde(default = "default_smarthq_region")]
    pub region: String,
    #[serde(default)]
    pub refresh_token_env: Option<String>,
    #[serde(default)]
    pub refresh_token_file: Option<String>,
    #[serde(default = "default_true")]
    pub read_only: bool,
}

fn default_smarthq_region() -> String {
    "US".to_string()
}

fn default_nest_poll_secs() -> u64 {
    60
}

fn default_airplay_port() -> u16 {
    7000
}

fn default_atv_client_name() -> String {
    "domusd".to_string()
}

fn default_tuya_port() -> u16 {
    6668
}

fn default_tuya_version() -> String {
    "auto".to_string()
}

fn default_tuya_switch_dp() -> String {
    "1".to_string()
}

fn default_tuya_power_scale() -> f64 {
    0.1
}

fn default_tuya_energy_scale() -> f64 {
    0.01
}

fn default_mqtt_port() -> u16 {
    1883
}

fn default_z2m_base_topic() -> String {
    "zigbee2mqtt".to_string()
}

fn default_leap_port() -> u16 {
    8081
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BridgesConfig {
    pub home_assistant: Option<HomeAssistantBridgeConfig>,
    #[serde(default)]
    pub awair: Vec<AwairTargetConfig>,
    pub lifx: Option<LifxBridgeConfig>,
    pub zigbee2mqtt: Option<Zigbee2MqttBridgeConfig>,
    #[serde(default)]
    pub esphome: Vec<EspHomeTargetConfig>,
    #[serde(default)]
    pub webos: Vec<WebOsTargetConfig>,
    pub lutron_leap: Option<LutronLeapBridgeConfig>,
    #[serde(default)]
    pub sonos: Vec<SonosTargetConfig>,
    #[serde(default)]
    pub tuya: Vec<TuyaTargetConfig>,
    #[serde(default)]
    pub apple_tv: Vec<AppleTvTargetConfig>,
    pub nest_sdm: Option<NestSdmBridgeConfig>,
    pub smarthq: Option<SmartHqBridgeConfig>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RoomSpec {
    pub name: String,
    #[serde(default)]
    pub floor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TraitBinding {
    pub driver: String,
    #[serde(default)]
    pub device: String,
    #[serde(default)]
    pub endpoint: Option<String>,
    /// Optional map of named actions -> external driver device IDs for
    /// multi-action `trigger_only` bindings (e.g. IR remotes or HDMI switches).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub actions: BTreeMap<String, String>,
}

impl TraitBinding {
    /// Resolve the external driver device ID for a desired trait value.
    pub fn resolve_device(&self, desired: &TraitValue) -> Option<String> {
        if let TraitValue::TriggerOnly {
            action: Some(action),
        } = desired
            && let Some(mapped) = self.actions.get(action)
        {
            return Some(mapped.clone());
        }
        if !self.device.is_empty() {
            Some(self.device.clone())
        } else {
            None
        }
    }

    /// Primary external device identifier (for read-only checks and fallback).
    pub fn primary_device(&self) -> &str {
        if !self.device.is_empty() {
            &self.device
        } else {
            self.actions
                .values()
                .next()
                .map(String::as_str)
                .unwrap_or("")
        }
    }

    /// All external device identifiers bound by this trait.
    pub fn all_devices(&self) -> impl Iterator<Item = &str> {
        let primary = (!self.device.is_empty()).then_some(self.device.as_str());
        primary
            .into_iter()
            .chain(self.actions.values().map(String::as_str))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntitySpec {
    pub name: Option<String>,
    pub room: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub traits: BTreeMap<TraitKind, TraitBinding>,
    #[serde(default)]
    pub matter_expose: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GroupSpec {
    pub name: String,
    pub members: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SceneSpec {
    pub name: String,
    pub description: Option<String>,
    pub actions: BTreeMap<String, Vec<TraitValue>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AutomationFile {
    pub name: String,
    pub path: String,
    pub mode: AutomationMode,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DashboardFile {
    pub name: String,
    pub path: String,
    pub source: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RootFile {
    #[serde(default = "default_home_name")]
    pub name: String,
    #[serde(default)]
    pub location: HomeLocation,
    #[serde(default)]
    pub temperature_unit: TemperatureUnit,
    #[serde(default)]
    pub git_mode: GitMode,
    #[serde(default)]
    pub bridges: BridgesConfig,
    #[serde(default)]
    pub params: BTreeMap<String, serde_json::Value>,
    /// Friendly `content_id` -> URI mappings for local media players (e.g. Sonos).
    #[serde(default)]
    pub media_presets: BTreeMap<String, String>,
    #[serde(default)]
    pub rooms: BTreeMap<String, RoomSpec>,
    #[serde(default)]
    pub entities: BTreeMap<String, EntitySpec>,
    #[serde(default)]
    pub groups: BTreeMap<String, GroupSpec>,
    #[serde(default)]
    pub scenes: BTreeMap<String, SceneSpec>,
    #[serde(default)]
    pub guardrails: Vec<GuardrailRule>,
    #[serde(default)]
    pub automation_modes: BTreeMap<String, AutomationMode>,
}

fn default_home_name() -> String {
    "Home".to_string()
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct TopologyFragment {
    #[serde(default)]
    pub rooms: BTreeMap<String, RoomSpec>,
    #[serde(default)]
    pub entities: BTreeMap<String, EntitySpec>,
    #[serde(default)]
    pub groups: BTreeMap<String, GroupSpec>,
    #[serde(default)]
    pub scenes: BTreeMap<String, SceneSpec>,
    #[serde(default)]
    pub guardrails: Vec<GuardrailRule>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DomusConfig {
    pub name: String,
    pub location: HomeLocation,
    pub temperature_unit: TemperatureUnit,
    pub git_mode: GitMode,
    pub bridges: BridgesConfig,
    pub params: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    pub media_presets: BTreeMap<String, String>,
    pub rooms: BTreeMap<String, RoomSpec>,
    pub entities: BTreeMap<String, EntitySpec>,
    pub groups: BTreeMap<String, GroupSpec>,
    pub scenes: BTreeMap<String, SceneSpec>,
    pub guardrails: Vec<GuardrailRule>,
    pub automations: Vec<AutomationFile>,
    pub dashboards: Vec<DashboardFile>,
}

impl Default for DomusConfig {
    fn default() -> Self {
        Self {
            name: default_home_name(),
            location: HomeLocation::default(),
            temperature_unit: TemperatureUnit::default(),
            git_mode: GitMode::Embedded,
            bridges: BridgesConfig::default(),
            params: BTreeMap::new(),
            media_presets: BTreeMap::new(),
            rooms: BTreeMap::new(),
            entities: BTreeMap::new(),
            groups: BTreeMap::new(),
            scenes: BTreeMap::new(),
            guardrails: Vec::new(),
            automations: Vec::new(),
            dashboards: Vec::new(),
        }
    }
}

impl DomusConfig {
    /// Load and validate a declarative config directory (`domusd.toml`,
    /// `topology/*.toml`, `automations/*.star`, `dashboards/*.star`).
    pub fn load_dir(dir: &Path) -> Result<Self, ConfigError> {
        let root_path = dir.join("domusd.toml");
        let root: RootFile = if is_regular_non_symlink(&root_path) {
            let raw = fs::read_to_string(&root_path).map_err(|source| ConfigError::Io {
                path: root_path.clone(),
                source,
            })?;
            toml::from_str(&raw).map_err(|source| ConfigError::Toml {
                path: root_path.clone(),
                source,
            })?
        } else {
            return Err(ConfigError::Validation(format!(
                "missing or non-regular domusd.toml in {}",
                dir.display()
            )));
        };

        let mut cfg = Self {
            name: root.name,
            location: root.location,
            temperature_unit: root.temperature_unit,
            git_mode: root.git_mode,
            bridges: root.bridges,
            params: root.params,
            media_presets: root.media_presets,
            rooms: root.rooms,
            entities: root.entities,
            groups: root.groups,
            scenes: root.scenes,
            guardrails: root.guardrails,
            automations: Vec::new(),
            dashboards: Vec::new(),
        };

        let topo_dir = dir.join("topology");
        if is_dir_non_symlink(&topo_dir) {
            let mut files = collect_files_with_ext(&topo_dir, "toml")?;
            files.sort();
            for path in files {
                let raw = fs::read_to_string(&path).map_err(|source| ConfigError::Io {
                    path: path.clone(),
                    source,
                })?;
                let frag: TopologyFragment =
                    toml::from_str(&raw).map_err(|source| ConfigError::Toml {
                        path: path.clone(),
                        source,
                    })?;
                merge_unique("room", &mut cfg.rooms, frag.rooms)?;
                merge_unique("entity", &mut cfg.entities, frag.entities)?;
                merge_unique("group", &mut cfg.groups, frag.groups)?;
                merge_unique("scene", &mut cfg.scenes, frag.scenes)?;
                cfg.guardrails.extend(frag.guardrails);
            }
        }

        let auto_dir = dir.join("automations");
        if is_dir_non_symlink(&auto_dir) {
            let mut files = collect_files_with_ext(&auto_dir, "star")?;
            files.sort();
            for path in files {
                let source = fs::read_to_string(&path).map_err(|source| ConfigError::Io {
                    path: path.clone(),
                    source,
                })?;
                let name = file_stem(&path);
                let mode = root
                    .automation_modes
                    .get(&name)
                    .copied()
                    .unwrap_or(AutomationMode::Enforce);
                cfg.automations.push(AutomationFile {
                    name,
                    path: relative_display(dir, &path),
                    mode,
                    source,
                });
            }
        }

        let dash_dir = dir.join("dashboards");
        if is_dir_non_symlink(&dash_dir) {
            let mut files = collect_files_with_ext(&dash_dir, "star")?;
            files.sort();
            for path in files {
                let source = fs::read_to_string(&path).map_err(|source| ConfigError::Io {
                    path: path.clone(),
                    source,
                })?;
                cfg.dashboards.push(DashboardFile {
                    name: file_stem(&path),
                    path: relative_display(dir, &path),
                    source,
                });
            }
        }

        cfg.validate()?;
        Ok(cfg)
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if !(-90.0..=90.0).contains(&self.location.latitude) {
            return Err(ConfigError::Validation(format!(
                "invalid latitude: {}",
                self.location.latitude
            )));
        }
        if !(-180.0..=180.0).contains(&self.location.longitude) {
            return Err(ConfigError::Validation(format!(
                "invalid longitude: {}",
                self.location.longitude
            )));
        }

        for (id, entity) in &self.entities {
            if !self.rooms.contains_key(&entity.room) {
                return Err(ConfigError::Validation(format!(
                    "entity '{id}' references unknown room '{}'",
                    entity.room
                )));
            }
            if entity.traits.is_empty() {
                return Err(ConfigError::Validation(format!(
                    "entity '{id}' must declare at least one trait binding"
                )));
            }
            for (kind, binding) in &entity.traits {
                if binding.device.trim().is_empty() && binding.actions.is_empty() {
                    return Err(ConfigError::Validation(format!(
                        "entity '{id}' trait '{}' must specify 'device' or 'actions'",
                        kind.as_str()
                    )));
                }
                for (act, dev) in &binding.actions {
                    if act.trim().is_empty() || dev.trim().is_empty() {
                        return Err(ConfigError::Validation(format!(
                            "entity '{id}' trait '{}' has empty action name or device mapping",
                            kind.as_str()
                        )));
                    }
                }
            }
        }

        for (gid, group) in &self.groups {
            if self.entities.contains_key(gid) {
                return Err(ConfigError::Validation(format!(
                    "group '{gid}' collides with an entity of the same id"
                )));
            }
            for member in &group.members {
                if !self.entities.contains_key(member) && !self.groups.contains_key(member) {
                    return Err(ConfigError::Validation(format!(
                        "group '{gid}' references unknown member '{member}'"
                    )));
                }
            }
            // Cycle check via DFS.
            let mut visiting = HashSet::new();
            let mut visited = HashSet::new();
            self.check_group_cycle(gid, &mut visiting, &mut visited)?;
        }

        for (sid, scene) in &self.scenes {
            for target in scene.actions.keys() {
                if !self.entities.contains_key(target) && !self.groups.contains_key(target) {
                    return Err(ConfigError::Validation(format!(
                        "scene '{sid}' references unknown target '{target}'"
                    )));
                }
            }
        }

        for rule in &self.guardrails {
            rule.validate().map_err(ConfigError::Validation)?;
        }

        Ok(())
    }

    fn check_group_cycle(
        &self,
        gid: &str,
        visiting: &mut HashSet<String>,
        visited: &mut HashSet<String>,
    ) -> Result<(), ConfigError> {
        if visited.contains(gid) {
            return Ok(());
        }
        if !visiting.insert(gid.to_string()) {
            return Err(ConfigError::Validation(format!(
                "cyclic group reference involving '{gid}'"
            )));
        }
        if let Some(group) = self.groups.get(gid) {
            for member in &group.members {
                if self.groups.contains_key(member) {
                    self.check_group_cycle(member, visiting, visited)?;
                }
            }
        }
        visiting.remove(gid);
        visited.insert(gid.to_string());
        Ok(())
    }

    /// Returns true if the configured driver for `(driver, device)` will not
    /// dispatch live hardware commands (either `read_only = true` or sensor-only).
    pub fn binding_is_read_only(&self, driver: &str, device: &str) -> bool {
        match driver {
            "home_assistant" => self
                .bridges
                .home_assistant
                .as_ref()
                .is_none_or(|b| b.read_only),
            "lifx" => self.bridges.lifx.as_ref().is_none_or(|b| b.read_only),
            "zigbee2mqtt" => self
                .bridges
                .zigbee2mqtt
                .as_ref()
                .is_none_or(|b| b.read_only),
            "lutron_leap" => self
                .bridges
                .lutron_leap
                .as_ref()
                .is_none_or(|b| b.read_only),
            "sonos" => self
                .bridges
                .sonos
                .iter()
                .find(|t| t.id == device)
                .is_none_or(|t| t.read_only),
            "esphome" => device
                .split_once(':')
                .and_then(|(node_id, _)| self.bridges.esphome.iter().find(|t| t.id == node_id))
                .is_none_or(|t| t.read_only),
            "webos" => self
                .bridges
                .webos
                .iter()
                .find(|t| t.id == device)
                .is_none_or(|t| t.read_only),
            "tuya" => {
                let target_id = device.split_once(':').map_or(device, |(id, _)| id);
                self.bridges
                    .tuya
                    .iter()
                    .find(|t| t.id == target_id)
                    .is_none_or(|t| t.read_only)
            }
            "apple_tv" => {
                let target_id = device.split_once(':').map_or(device, |(id, _)| id);
                self.bridges
                    .apple_tv
                    .iter()
                    .find(|t| t.id == target_id)
                    .is_none_or(|t| t.read_only)
            }
            "nest_sdm" => self.bridges.nest_sdm.as_ref().is_none_or(|b| b.read_only),
            "smarthq" => self.bridges.smarthq.as_ref().is_none_or(|b| b.read_only),
            _ => true,
        }
    }

    /// Returns true ONLY if a controllable driver health entry (e.g.
    /// `"home_assistant"`, `"lifx"`, `"sonos:living_room"`) is explicitly
    /// configured in read-only shadow mode. Sensor-only drivers (`awair:*`) and
    /// HA diagnostic sub-entries (`ha:*`) return `false`.
    pub fn driver_health_is_read_only(&self, driver_name: &str) -> bool {
        if let Some((prefix, id)) = driver_name.split_once(':') {
            match prefix {
                "sonos" => self
                    .bridges
                    .sonos
                    .iter()
                    .find(|t| t.id == id)
                    .is_some_and(|t| t.read_only),
                "esphome" => self
                    .bridges
                    .esphome
                    .iter()
                    .find(|t| t.id == id)
                    .is_some_and(|t| t.read_only),
                "webos" => self
                    .bridges
                    .webos
                    .iter()
                    .find(|t| t.id == id)
                    .is_some_and(|t| t.read_only),
                "tuya" => self
                    .bridges
                    .tuya
                    .iter()
                    .find(|t| t.id == id)
                    .is_some_and(|t| t.read_only),
                "apple_tv" => self
                    .bridges
                    .apple_tv
                    .iter()
                    .find(|t| t.id == id)
                    .is_some_and(|t| t.read_only),
                _ => false,
            }
        } else {
            match driver_name {
                "home_assistant" => self
                    .bridges
                    .home_assistant
                    .as_ref()
                    .is_some_and(|b| b.read_only),
                "lifx" => self.bridges.lifx.as_ref().is_some_and(|b| b.read_only),
                "zigbee2mqtt" => self
                    .bridges
                    .zigbee2mqtt
                    .as_ref()
                    .is_some_and(|b| b.read_only),
                "lutron_leap" => self
                    .bridges
                    .lutron_leap
                    .as_ref()
                    .is_some_and(|b| b.read_only),
                "nest_sdm" => self.bridges.nest_sdm.as_ref().is_some_and(|b| b.read_only),
                "smarthq" => self.bridges.smarthq.as_ref().is_some_and(|b| b.read_only),
                _ => false,
            }
        }
    }

    /// Expand a target (either a direct entity id or a group id) into concrete
    /// entity ids in deterministic order.
    pub fn expand_target(&self, target: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        self.expand_into(target, &mut seen, &mut out);
        out
    }

    fn expand_into(&self, target: &str, seen: &mut HashSet<String>, out: &mut Vec<String>) {
        if !seen.insert(target.to_string()) {
            return;
        }
        if self.entities.contains_key(target) {
            out.push(target.to_string());
        } else if let Some(group) = self.groups.get(target) {
            for member in &group.members {
                self.expand_into(member, seen, out);
            }
        }
    }
}

fn merge_unique<V>(
    label: &str,
    dst: &mut BTreeMap<String, V>,
    src: BTreeMap<String, V>,
) -> Result<(), ConfigError> {
    for (k, v) in src {
        if dst.contains_key(&k) {
            return Err(ConfigError::Validation(format!(
                "duplicate {label} id '{k}'"
            )));
        }
        dst.insert(k, v);
    }
    Ok(())
}

fn is_regular_non_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|m| m.file_type().is_file())
        .unwrap_or(false)
}

fn is_dir_non_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|m| m.file_type().is_dir())
        .unwrap_or(false)
}

fn collect_files_with_ext(dir: &Path, ext: &str) -> Result<Vec<PathBuf>, ConfigError> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).map_err(|source| ConfigError::Io {
        path: dir.to_path_buf(),
        source,
    })? {
        let entry = entry.map_err(|source| ConfigError::Io {
            path: dir.to_path_buf(),
            source,
        })?;
        let path = entry.path();
        if is_regular_non_symlink(&path) && path.extension().is_some_and(|e| e == ext) {
            out.push(path);
        }
    }
    Ok(out)
}

fn file_stem(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("unnamed")
        .to_string()
}

fn relative_display(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}
