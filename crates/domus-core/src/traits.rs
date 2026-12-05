use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum TraitKind {
    Switchable,
    Dimmable,
    ColorTemp,
    ColorRgb,
    ContactSensor,
    Button,
    AirQuality,
    MediaPlayer,
    Climate,
    EnergyMeter,
    Sensor,
    BinarySensor,
    TriggerOnly,
    Number,
    Select,
}

impl TraitKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Switchable => "switchable",
            Self::Dimmable => "dimmable",
            Self::ColorTemp => "color_temp",
            Self::ColorRgb => "color_rgb",
            Self::ContactSensor => "contact_sensor",
            Self::Button => "button",
            Self::AirQuality => "air_quality",
            Self::MediaPlayer => "media_player",
            Self::Climate => "climate",
            Self::EnergyMeter => "energy_meter",
            Self::Sensor => "sensor",
            Self::BinarySensor => "binary_sensor",
            Self::TriggerOnly => "trigger_only",
            Self::Number => "number",
            Self::Select => "select",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ButtonPress {
    Short,
    Double,
    Long,
    Release,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MediaPlaybackState {
    Idle,
    Playing,
    Paused,
    Off,
    Buffering,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TraitValue {
    Switchable {
        on: bool,
    },
    Dimmable {
        brightness_pct: f32,
    },
    ColorTemp {
        kelvin: u16,
    },
    ColorRgb {
        r: u8,
        g: u8,
        b: u8,
    },
    ContactSensor {
        open: bool,
    },
    Button {
        button_id: String,
        press: ButtonPress,
    },
    AirQuality {
        temp_c: Option<f32>,
        humidity_pct: Option<f32>,
        co2_ppm: Option<f32>,
        voc_ppb: Option<f32>,
        pm25_ugm3: Option<f32>,
    },
    MediaPlayer {
        state: MediaPlaybackState,
        volume: Option<f32>,
        title: Option<String>,
        content_id: Option<String>,
        repeat: Option<String>,
        group_members: Vec<String>,
    },
    Climate {
        mode: String,
        current_temp_c: Option<f32>,
        target_temp_c: Option<f32>,
    },
    EnergyMeter {
        power_w: Option<f64>,
        energy_kwh: Option<f64>,
    },
    Sensor {
        value: f64,
        unit: String,
    },
    BinarySensor {
        active: bool,
    },
    TriggerOnly {
        action: Option<String>,
    },
    Number {
        value: f64,
    },
    Select {
        value: String,
    },
}

/// Custom Deserialize avoids serde's internal `Content` buffer, which fails on
/// floats inside internally-tagged enums when `serde_json/arbitrary_precision`
/// is enabled in the workspace (e.g., via `starlark`).
impl<'de> Deserialize<'de> for TraitValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error;
        let v = serde_json::Value::deserialize(deserializer)?;
        let obj = v
            .as_object()
            .ok_or_else(|| D::Error::custom("expected object for TraitValue"))?;
        let kind = obj
            .get("kind")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| D::Error::missing_field("kind"))?;

        let req_bool = |k: &str| {
            obj.get(k)
                .and_then(serde_json::Value::as_bool)
                .ok_or_else(|| D::Error::custom(format!("expected bool '{k}'")))
        };
        let req_f64 = |k: &str| {
            obj.get(k)
                .and_then(serde_json::Value::as_f64)
                .filter(|n| n.is_finite())
                .ok_or_else(|| D::Error::custom(format!("expected finite number '{k}'")))
        };
        let req_f32 = |k: &str| {
            let n = req_f64(k)?;
            let f = n as f32;
            if f.is_finite() {
                Ok(f)
            } else {
                Err(D::Error::custom(format!("f32 overflow for '{k}'")))
            }
        };
        let opt_f64 = |k: &str| -> Result<Option<f64>, D::Error> {
            match obj.get(k) {
                None | Some(serde_json::Value::Null) => Ok(None),
                Some(v) => v
                    .as_f64()
                    .filter(|n| n.is_finite())
                    .map(Some)
                    .ok_or_else(|| D::Error::custom(format!("expected finite number '{k}'"))),
            }
        };
        let opt_f32 = |k: &str| -> Result<Option<f32>, D::Error> {
            match opt_f64(k)? {
                None => Ok(None),
                Some(n) => {
                    let f = n as f32;
                    if f.is_finite() {
                        Ok(Some(f))
                    } else {
                        Err(D::Error::custom(format!("f32 overflow for '{k}'")))
                    }
                }
            }
        };
        let req_u64 = |k: &str| {
            obj.get(k)
                .and_then(serde_json::Value::as_u64)
                .ok_or_else(|| D::Error::custom(format!("expected uint '{k}'")))
        };
        let req_str = |k: &str| {
            obj.get(k)
                .and_then(serde_json::Value::as_str)
                .map(ToString::to_string)
                .ok_or_else(|| D::Error::custom(format!("expected string '{k}'")))
        };
        let opt_str = |k: &str| {
            obj.get(k)
                .and_then(serde_json::Value::as_str)
                .map(ToString::to_string)
        };

        match kind {
            "switchable" => Ok(Self::Switchable {
                on: req_bool("on")?,
            }),
            "dimmable" => Ok(Self::Dimmable {
                brightness_pct: req_f32("brightness_pct")?,
            }),
            "color_temp" => Ok(Self::ColorTemp {
                kelvin: req_u64("kelvin")? as u16,
            }),
            "color_rgb" => Ok(Self::ColorRgb {
                r: req_u64("r")? as u8,
                g: req_u64("g")? as u8,
                b: req_u64("b")? as u8,
            }),
            "contact_sensor" => Ok(Self::ContactSensor {
                open: req_bool("open")?,
            }),
            "button" => {
                let press_v = obj
                    .get("press")
                    .cloned()
                    .ok_or_else(|| D::Error::missing_field("press"))?;
                let press: ButtonPress =
                    serde_json::from_value(press_v).map_err(D::Error::custom)?;
                Ok(Self::Button {
                    button_id: req_str("button_id")?,
                    press,
                })
            }
            "air_quality" => Ok(Self::AirQuality {
                temp_c: opt_f32("temp_c")?,
                humidity_pct: opt_f32("humidity_pct")?,
                co2_ppm: opt_f32("co2_ppm")?,
                voc_ppb: opt_f32("voc_ppb")?,
                pm25_ugm3: opt_f32("pm25_ugm3")?,
            }),
            "media_player" => {
                let st_v = obj
                    .get("state")
                    .cloned()
                    .ok_or_else(|| D::Error::missing_field("state"))?;
                let state: MediaPlaybackState =
                    serde_json::from_value(st_v).map_err(D::Error::custom)?;
                let group_members = obj
                    .get("group_members")
                    .and_then(serde_json::Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(serde_json::Value::as_str)
                            .map(ToString::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                Ok(Self::MediaPlayer {
                    state,
                    volume: opt_f32("volume")?,
                    title: opt_str("title"),
                    content_id: opt_str("content_id"),
                    repeat: opt_str("repeat"),
                    group_members,
                })
            }
            "climate" => Ok(Self::Climate {
                mode: req_str("mode")?,
                current_temp_c: opt_f32("current_temp_c")?,
                target_temp_c: opt_f32("target_temp_c")?,
            }),
            "energy_meter" => Ok(Self::EnergyMeter {
                power_w: opt_f64("power_w")?,
                energy_kwh: opt_f64("energy_kwh")?,
            }),
            "sensor" => Ok(Self::Sensor {
                value: req_f64("value")?,
                unit: opt_str("unit").unwrap_or_default(),
            }),
            "binary_sensor" => Ok(Self::BinarySensor {
                active: req_bool("active")?,
            }),
            "trigger_only" => Ok(Self::TriggerOnly {
                action: opt_str("action"),
            }),
            "number" => Ok(Self::Number {
                value: req_f64("value")?,
            }),
            "select" => Ok(Self::Select {
                value: req_str("value")?,
            }),
            other => Err(D::Error::custom(format!("unknown trait kind '{other}'"))),
        }
    }
}

impl TraitValue {
    pub fn kind(&self) -> TraitKind {
        match self {
            Self::Switchable { .. } => TraitKind::Switchable,
            Self::Dimmable { .. } => TraitKind::Dimmable,
            Self::ColorTemp { .. } => TraitKind::ColorTemp,
            Self::ColorRgb { .. } => TraitKind::ColorRgb,
            Self::ContactSensor { .. } => TraitKind::ContactSensor,
            Self::Button { .. } => TraitKind::Button,
            Self::AirQuality { .. } => TraitKind::AirQuality,
            Self::MediaPlayer { .. } => TraitKind::MediaPlayer,
            Self::Climate { .. } => TraitKind::Climate,
            Self::EnergyMeter { .. } => TraitKind::EnergyMeter,
            Self::Sensor { .. } => TraitKind::Sensor,
            Self::BinarySensor { .. } => TraitKind::BinarySensor,
            Self::TriggerOnly { .. } => TraitKind::TriggerOnly,
            Self::Number { .. } => TraitKind::Number,
            Self::Select { .. } => TraitKind::Select,
        }
    }

    /// Numeric sample for built-in metric ring buffer and Prometheus export.
    pub fn primary_metric(&self) -> Option<(&'static str, f64)> {
        match self {
            Self::Switchable { on } => Some(("on", if *on { 1.0 } else { 0.0 })),
            Self::Dimmable { brightness_pct } => {
                Some(("brightness_pct", f64::from(*brightness_pct)))
            }
            Self::ColorTemp { kelvin } => Some(("kelvin", f64::from(*kelvin))),
            Self::ContactSensor { open } => Some(("open", if *open { 1.0 } else { 0.0 })),
            Self::AirQuality { co2_ppm, .. } => co2_ppm.map(|v| ("co2_ppm", f64::from(v))),
            Self::Climate { current_temp_c, .. } => {
                current_temp_c.map(|v| ("temp_c", f64::from(v)))
            }
            Self::EnergyMeter { power_w, .. } => power_w.map(|v| ("power_w", v)),
            Self::Sensor { value, .. } => Some(("value", *value)),
            Self::BinarySensor { active } => Some(("active", if *active { 1.0 } else { 0.0 })),
            Self::Number { value } => Some(("value", *value)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ValueQuality {
    Ok,
    Stale,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ObservedTrait {
    pub value: TraitValue,
    pub quality: ValueQuality,
    pub last_reported: DateTime<Utc>,
    pub last_changed: DateTime<Utc>,
    pub source_driver: String,
}
