use std::collections::{BTreeMap, BTreeSet, HashSet};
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
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WebOsTargetConfig {
    pub id: String,
    pub host: String,
    #[serde(default)]
    pub mac: Option<String>,
    #[serde(default)]
    pub client_key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LutronLeapBridgeConfig {
    pub host: String,
    #[serde(default = "default_leap_port")]
    pub port: u16,
    pub ca_cert_file: String,
    pub client_cert_file: String,
    pub client_key_file: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SonosTargetConfig {
    pub id: String,
    pub host: String,
    #[serde(default = "default_poll_secs")]
    pub poll_interval_secs: u64,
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

/// Spotify playback on Sonos through Spotify Soloist (`[spotify]` in `domusd.toml`). The Soloist
/// API key comes from the `DOMUSD_SOLOIST_API_KEY` environment variable, never from config.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SpotifyConfig {
    /// Writable Soloist data dir holding a session paired with `soloist --pair --data-dir`.
    pub soloist_data_dir: String,
    /// LAN-reachable `http://host:port` base URL of this daemon that speakers fetch streams from.
    pub stream_base_url: String,
    /// Soloist audio cache dir (default `<state dir>/spotify/cache`).
    #[serde(default)]
    pub soloist_cache_dir: Option<String>,
}

impl SpotifyConfig {
    fn validate(&self) -> Result<(), String> {
        if self.soloist_data_dir.trim().is_empty() {
            return Err("spotify.soloist_data_dir must not be empty".to_string());
        }
        let base = self.stream_base_url.trim();
        let host = base
            .strip_prefix("http://")
            .map(|rest| rest.split('/').next().unwrap_or(""));
        if host.is_none_or(|h| h.is_empty() || h.contains(['?', '#', '@']))
            || base.contains(char::is_whitespace)
            || base.contains(['?', '#'])
        {
            return Err(format!(
                "spotify.stream_base_url must be a plain http://host:port URL, got '{base}'"
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BridgesConfig {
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

impl BridgesConfig {
    /// Returns the exact set of driver health keys produced by currently
    /// configured bridges, used to prune stale rows when bridges are removed.
    pub fn configured_driver_names(&self) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        for t in &self.awair {
            names.insert(format!("awair:{}", t.id));
        }
        if self.lifx.is_some() {
            names.insert("lifx".to_string());
        }
        if self.zigbee2mqtt.is_some() {
            names.insert("zigbee2mqtt".to_string());
        }
        for t in &self.esphome {
            names.insert(format!("esphome:{}", t.id));
        }
        for t in &self.webos {
            names.insert(format!("webos:{}", t.id));
        }
        if self.lutron_leap.is_some() {
            names.insert("lutron_leap".to_string());
        }
        for t in &self.sonos {
            names.insert(format!("sonos:{}", t.id));
        }
        for t in &self.tuya {
            names.insert(format!("tuya:{}", t.id));
        }
        for t in &self.apple_tv {
            names.insert(format!("apple_tv:{}", t.id));
        }
        if self.nest_sdm.is_some() {
            names.insert("nest_sdm".to_string());
        }
        if self.smarthq.is_some() {
            names.insert("smarthq".to_string());
        }
        names
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RoomSpec {
    pub name: String,
    #[serde(default)]
    pub floor: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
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
    /// Default value for `driver = "virtual"` control traits (`switchable`, `number`, `select`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<serde_json::Value>,
    /// Optional lower bound for `number` traits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    /// Optional upper bound for `number` traits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// Optional UI step size for `number` traits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
    /// Optional unit suffix (e.g. `"h"`, `"min"`, `"%"`) for `number` traits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// Allowed choices for `select` traits.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
}

impl TraitBinding {
    pub fn is_virtual(&self) -> bool {
        self.driver == "virtual"
    }

    /// Resolve the default `TraitValue` for a `driver = "virtual"` binding.
    pub fn default_trait_value(&self, kind: TraitKind) -> Option<TraitValue> {
        let raw = self.default.as_ref()?;
        match kind {
            TraitKind::Switchable => raw.as_bool().map(|on| TraitValue::Switchable { on }),
            TraitKind::Number => raw
                .as_f64()
                .filter(|n| n.is_finite())
                .map(|value| TraitValue::Number { value }),
            TraitKind::Select => raw.as_str().map(|s| TraitValue::Select {
                value: s.to_string(),
            }),
            _ => None,
        }
    }

    /// Validate a desired `TraitValue` against bounds/options declared on this binding.
    pub fn validate_trait_value(&self, entity_id: &str, value: &TraitValue) -> Result<(), String> {
        match value {
            TraitValue::Number { value: n } => {
                if !n.is_finite() {
                    return Err(format!("entity '{entity_id}' number value must be finite"));
                }
                if let Some(min) = self.min
                    && *n < min
                {
                    return Err(format!("entity '{entity_id}' value {n} is below min {min}"));
                }
                if let Some(max) = self.max
                    && *n > max
                {
                    return Err(format!("entity '{entity_id}' value {n} exceeds max {max}"));
                }
                Ok(())
            }
            TraitValue::Select { value: s } => {
                if !self.options.is_empty() && !self.options.iter().any(|o| o == s) {
                    return Err(format!(
                        "entity '{entity_id}' value '{s}' is not one of {:?}",
                        self.options
                    ));
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Validate metadata fields (`default`, `min`, `max`, `step`, `unit`, `options`).
    pub fn validate_binding(&self, entity_id: &str, kind: TraitKind) -> Result<(), String> {
        if self.is_virtual() {
            if !matches!(
                kind,
                TraitKind::Switchable | TraitKind::Number | TraitKind::Select
            ) {
                return Err(format!(
                    "entity '{entity_id}' trait '{}' cannot use driver 'virtual' (supported: switchable, number, select)",
                    kind.as_str()
                ));
            }
            let Some(default_val) = self.default_trait_value(kind) else {
                return Err(format!(
                    "virtual entity '{entity_id}' trait '{}' must specify a valid 'default'",
                    kind.as_str()
                ));
            };
            self.validate_bounds_and_options(entity_id, kind)?;
            self.validate_trait_value(entity_id, &default_val)?;
            return Ok(());
        }

        if self.default.is_some() {
            return Err(format!(
                "entity '{entity_id}' trait '{}' specifies 'default' but driver is '{}' (expected 'virtual')",
                kind.as_str(),
                self.driver
            ));
        }
        if self.device.trim().is_empty() && self.actions.is_empty() {
            return Err(format!(
                "entity '{entity_id}' trait '{}' must specify 'device' or 'actions'",
                kind.as_str()
            ));
        }
        for (act, dev) in &self.actions {
            if act.trim().is_empty() || dev.trim().is_empty() {
                return Err(format!(
                    "entity '{entity_id}' trait '{}' has empty action name or device mapping",
                    kind.as_str()
                ));
            }
        }
        self.validate_bounds_and_options(entity_id, kind)
    }

    fn validate_bounds_and_options(&self, entity_id: &str, kind: TraitKind) -> Result<(), String> {
        if self.min.is_some() || self.max.is_some() || self.step.is_some() || self.unit.is_some() {
            if kind != TraitKind::Number {
                return Err(format!(
                    "entity '{entity_id}' trait '{}' specifies min/max/step/unit which is only valid on 'number'",
                    kind.as_str()
                ));
            }
            if let Some(min) = self.min
                && !min.is_finite()
            {
                return Err(format!("entity '{entity_id}' min must be finite"));
            }
            if let Some(max) = self.max
                && !max.is_finite()
            {
                return Err(format!("entity '{entity_id}' max must be finite"));
            }
            if let (Some(min), Some(max)) = (self.min, self.max)
                && min > max
            {
                return Err(format!(
                    "entity '{entity_id}' min ({min}) exceeds max ({max})"
                ));
            }
            if let Some(step) = self.step
                && (!step.is_finite() || step <= 0.0)
            {
                return Err(format!(
                    "entity '{entity_id}' step must be finite and positive"
                ));
            }
        }
        if kind == TraitKind::Select {
            if self.options.is_empty() {
                return Err(format!(
                    "entity '{entity_id}' select trait must declare non-empty 'options'"
                ));
            }
            if self.options.iter().any(|o| o.trim().is_empty()) {
                return Err(format!(
                    "entity '{entity_id}' select options must be non-empty strings"
                ));
            }
        } else if !self.options.is_empty() {
            return Err(format!(
                "entity '{entity_id}' trait '{}' specifies 'options' which is only valid on 'select'",
                kind.as_str()
            ));
        }
        Ok(())
    }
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

impl EntitySpec {
    /// True when every trait binding on this entity is backed by the built-in `virtual` driver.
    pub fn is_virtual(&self) -> bool {
        !self.traits.is_empty() && self.traits.values().all(TraitBinding::is_virtual)
    }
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
    /// Friendly `content_id` -> URI mappings for local media players (e.g. Sonos).
    #[serde(default)]
    pub media_presets: BTreeMap<String, String>,
    /// Optional Spotify playback through Spotify Soloist.
    #[serde(default)]
    pub spotify: Option<SpotifyConfig>,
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
    #[serde(default)]
    pub media_presets: BTreeMap<String, String>,
    #[serde(default)]
    pub spotify: Option<SpotifyConfig>,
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
            media_presets: BTreeMap::new(),
            spotify: None,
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
            media_presets: root.media_presets,
            spotify: root.spotify,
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
                cfg.automations.push(AutomationFile {
                    name,
                    path: relative_display(dir, &path),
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

        if let Some(spotify) = &self.spotify {
            spotify.validate().map_err(ConfigError::Validation)?;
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
            for (&kind, binding) in &entity.traits {
                binding
                    .validate_binding(id, kind)
                    .map_err(ConfigError::Validation)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_validates_spotify_table() {
        let root: RootFile = toml::from_str(
            r#"
            [media_presets]
            rain_sleep = "spotify:track:4uLU6hMCjMI75M1A2tKUQC"

            [spotify]
            soloist_data_dir = "/var/lib/domusd/soloist"
            stream_base_url = "http://192.0.2.10:8080"
            "#,
        )
        .unwrap();
        let spotify = root.spotify.unwrap();
        assert_eq!(spotify.soloist_cache_dir, None);
        assert!(spotify.validate().is_ok());

        let with_url = |url: &str| SpotifyConfig {
            stream_base_url: url.to_string(),
            ..spotify.clone()
        };
        assert!(
            with_url("http://domusd.example:8080/prefix")
                .validate()
                .is_ok()
        );
        assert!(with_url("https://192.0.2.10:8443").validate().is_err());
        assert!(with_url("192.0.2.10:8080").validate().is_err());
        assert!(with_url("http://").validate().is_err());
        assert!(with_url("http://192.0.2.10:8080/?x=1").validate().is_err());

        let missing: Result<RootFile, _> =
            toml::from_str("[spotify]\nstream_base_url = \"http://192.0.2.10:8080\"\n");
        assert!(missing.is_err());
    }
}
