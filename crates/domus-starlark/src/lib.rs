use std::collections::BTreeMap;

use chrono::{DateTime, Datelike, Duration, Timelike, Utc};
use domus_core::config::AutomationMode;
use domus_core::{
    DashboardPage, DashboardSection, DashboardWidget, DomusConfig, EntitySnapshot, EventPayload,
    KernelEvent, KernelState, LeasePriority, MediaPlaybackState, TraitValue,
};
use serde::{Deserialize, Serialize};
use solar_positioning::{Horizon, Location, SolarEvents, delta_t};
use starlark::environment::{Globals, GlobalsBuilder, Module};
use starlark::eval::Evaluator;
use starlark::starlark_module;
use starlark::syntax::{AstModule, Dialect};
use starlark::values::dict::AllocDict;
use starlark::values::list::AllocList;
use starlark::values::none::{NoneOr, NoneType};
use starlark::values::{Heap, Value};
use thiserror::Error;
use uuid::Uuid;

const UNIX_EPOCH_JD: f64 = 2_440_587.5;
const SECONDS_PER_DAY: f64 = 86_400.0;

#[derive(Debug, Error)]
pub enum ScriptError {
    #[error("starlark syntax error in {file}: {message}")]
    Syntax { file: String, message: String },
    #[error("starlark evaluation error in {file}: {message}")]
    Eval { file: String, message: String },
    #[error("invalid return shape in {file}: {message}")]
    ReturnShape { file: String, message: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ScriptAction {
    Intent {
        entity_id: String,
        desired: TraitValue,
        reason: String,
    },
    AcquireLease {
        entity_id: String,
        owner: String,
        priority: LeasePriority,
        ttl_seconds: Option<i64>,
        reason: String,
        desired: TraitValue,
    },
    ReleaseLease {
        entity_id: String,
        owner: String,
    },
    Alert {
        severity: String,
        title: String,
        message: String,
    },
}

#[derive(Debug, Clone, Serialize)]
struct ClockPayload {
    now: i64,
    iso: String,
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    weekday: u32,
    solar_noon: i64,
    sunrise: Option<i64>,
    sunset: Option<i64>,
}

fn unix_to_jd(unix_secs: i64) -> f64 {
    UNIX_EPOCH_JD + (unix_secs as f64 / SECONDS_PER_DAY)
}

fn jd_to_unix(jd: f64) -> i64 {
    ((jd - UNIX_EPOCH_JD) * SECONDS_PER_DAY).round() as i64
}

fn build_clock(now: DateTime<Utc>, lat: f64, lon: f64) -> ClockPayload {
    let dt = delta_t::estimate_from_date(now.year(), now.month()).unwrap_or(69.0);
    let now_jd = unix_to_jd(now.timestamp());
    // Search the 24h window centered on `now` so western timezones never split
    // solar noon across UTC midnight.
    let win_start = now_jd - 0.5;
    let win_end = now_jd + 0.5;
    let events = SolarEvents::new();

    let solar_noon = events
        .next_transit_from_julian(win_start, win_end, lon, dt)
        .ok()
        .flatten()
        .map(jd_to_unix)
        .unwrap_or_else(|| now.timestamp());

    let loc = Location {
        latitude: lat,
        longitude: lon,
    };
    let sunrise = events
        .next_rise_from_julian(win_start, win_end, loc, dt, Horizon::SunriseSunset)
        .ok()
        .flatten()
        .map(jd_to_unix);
    let sunset = events
        .next_set_from_julian(win_start, win_end, loc, dt, Horizon::SunriseSunset)
        .ok()
        .flatten()
        .map(jd_to_unix);

    ClockPayload {
        now: now.timestamp(),
        iso: now.to_rfc3339(),
        year: now.year(),
        month: now.month(),
        day: now.day(),
        hour: now.hour(),
        minute: now.minute(),
        weekday: now.weekday().num_days_from_monday(),
        solar_noon,
        sunrise,
        sunset,
    }
}

fn opt_f64(val: Value<'_>) -> anyhow::Result<Option<f64>> {
    if val.is_none() {
        return Ok(None);
    }
    let json: serde_json::Value = serde_json::from_str(&val.to_json()?)?;
    json.as_f64()
        .map(Some)
        .ok_or_else(|| anyhow::anyhow!("expected number, got {json}"))
}

#[starlark_module]
fn domus_builtins(builder: &mut GlobalsBuilder) {
    fn duration<'v>(
        #[starlark(default = NoneType)] seconds: Value<'v>,
        #[starlark(default = NoneType)] minutes: Value<'v>,
        #[starlark(default = NoneType)] hours: Value<'v>,
    ) -> anyhow::Result<i64> {
        let s = opt_f64(seconds)?.unwrap_or(0.0);
        let m = opt_f64(minutes)?.unwrap_or(0.0);
        let h = opt_f64(hours)?.unwrap_or(0.0);
        Ok((s + m * 60.0 + h * 3600.0).round() as i64)
    }

    fn param<'v>(
        world: Value<'v>,
        key: &str,
        default: Value<'v>,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        let json: serde_json::Value = serde_json::from_str(&world.to_json()?)?;
        if let Some(val) = json
            .get("params")
            .and_then(|p| p.get(key))
            .filter(|v| !v.is_null())
        {
            Ok(json_to_starlark(val, heap))
        } else {
            Ok(default)
        }
    }

    fn has_lease<'v>(world: Value<'v>, entity_id: &str, owner: &str) -> anyhow::Result<bool> {
        let json: serde_json::Value = serde_json::from_str(&world.to_json()?)?;
        let found = json
            .get("entities")
            .and_then(|e| e.get(entity_id))
            .and_then(|ent| ent.get("active_leases"))
            .and_then(|l| l.as_array())
            .is_some_and(|leases| {
                leases
                    .iter()
                    .any(|l| l.get("owner").and_then(|o| o.as_str()) == Some(owner))
            });
        Ok(found)
    }

    fn is_on<'v>(world: Value<'v>, entity_id: &str) -> anyhow::Result<bool> {
        let json: serde_json::Value = serde_json::from_str(&world.to_json()?)?;
        let on = json
            .get("entities")
            .and_then(|e| e.get(entity_id))
            .and_then(|ent| ent.get("observed"))
            .and_then(|obs| obs.get("switchable"))
            .and_then(|sw| sw.get("value"))
            .and_then(|v| v.get("on"))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        Ok(on)
    }

    fn room_entities<'v>(
        world: Value<'v>,
        room_id: &str,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        let json: serde_json::Value = serde_json::from_str(&world.to_json()?)?;
        let mut ids: Vec<String> = json
            .get("entities")
            .and_then(|e| e.as_object())
            .map(|map| {
                map.iter()
                    .filter(|(_, v)| v.get("room").and_then(|r| r.as_str()) == Some(room_id))
                    .map(|(k, _)| k.clone())
                    .collect()
            })
            .unwrap_or_default();
        ids.sort();
        Ok(heap.alloc(AllocList(ids)))
    }

    #[allow(clippy::too_many_arguments)]
    fn intent<'v>(
        entity_id: &str,
        #[starlark(default = NoneOr::None)] power: NoneOr<bool>,
        #[starlark(default = NoneType)] brightness_pct: Value<'v>,
        #[starlark(default = NoneOr::None)] kelvin: NoneOr<i32>,
        #[starlark(default = "automation")] reason: &str,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        let desired = if let NoneOr::Other(on) = power {
            serde_json::json!({ "kind": "switchable", "on": on })
        } else if let Some(pct) = opt_f64(brightness_pct)? {
            serde_json::json!({ "kind": "dimmable", "brightness_pct": pct })
        } else if let NoneOr::Other(k) = kelvin {
            serde_json::json!({ "kind": "color_temp", "kelvin": k })
        } else {
            anyhow::bail!("intent() requires one of power, brightness_pct, or kelvin");
        };
        let payload = serde_json::json!({
            "action": "intent",
            "entity_id": entity_id,
            "desired": desired,
            "reason": reason,
        });
        Ok(json_to_starlark(&payload, heap))
    }

    #[allow(clippy::too_many_arguments)]
    fn acquire_lease<'v>(
        entity_id: &str,
        owner: &str,
        #[starlark(default = "automation")] priority: &str,
        #[starlark(default = NoneOr::None)] ttl_seconds: NoneOr<i64>,
        #[starlark(default = "")] reason: &str,
        #[starlark(default = NoneOr::None)] power: NoneOr<bool>,
        #[starlark(default = NoneType)] brightness_pct: Value<'v>,
        #[starlark(default = NoneOr::None)] kelvin: NoneOr<i32>,
        #[starlark(default = NoneOr::None)] media_state: NoneOr<&str>,
        #[starlark(default = NoneType)] volume: Value<'v>,
        #[starlark(default = NoneOr::None)] content_id: NoneOr<&str>,
        #[starlark(default = NoneOr::None)] repeat: NoneOr<&str>,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        let vol = opt_f64(volume)?;
        let desired = if let NoneOr::Other(on) = power {
            serde_json::json!({ "kind": "switchable", "on": on })
        } else if let Some(pct) = opt_f64(brightness_pct)? {
            serde_json::json!({ "kind": "dimmable", "brightness_pct": pct })
        } else if let NoneOr::Other(k) = kelvin {
            serde_json::json!({ "kind": "color_temp", "kelvin": k })
        } else if media_state.into_option().is_some()
            || vol.is_some()
            || content_id.into_option().is_some()
        {
            let st = match media_state.into_option().unwrap_or("playing") {
                "playing" => MediaPlaybackState::Playing,
                "paused" => MediaPlaybackState::Paused,
                "idle" => MediaPlaybackState::Idle,
                "off" => MediaPlaybackState::Off,
                "buffering" => MediaPlaybackState::Buffering,
                _ => MediaPlaybackState::Unknown,
            };
            serde_json::json!({
                "kind": "media_player",
                "state": st,
                "volume": vol,
                "title": serde_json::Value::Null,
                "content_id": content_id.into_option(),
                "repeat": repeat.into_option(),
                "group_members": [],
            })
        } else {
            anyhow::bail!("acquire_lease() requires a desired trait value");
        };

        let payload = serde_json::json!({
            "action": "acquire_lease",
            "entity_id": entity_id,
            "owner": owner,
            "priority": priority,
            "ttl_seconds": ttl_seconds.into_option(),
            "reason": reason,
            "desired": desired,
        });
        Ok(json_to_starlark(&payload, heap))
    }

    fn release_lease<'v>(
        entity_id: &str,
        owner: &str,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        let payload = serde_json::json!({
            "action": "release_lease",
            "entity_id": entity_id,
            "owner": owner,
        });
        Ok(json_to_starlark(&payload, heap))
    }

    fn alert<'v>(
        title: &str,
        message: &str,
        #[starlark(default = "warning")] severity: &str,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        let payload = serde_json::json!({
            "action": "alert",
            "severity": severity,
            "title": title,
            "message": message,
        });
        Ok(json_to_starlark(&payload, heap))
    }

    // Dashboard DSL constructors
    fn page<'v>(title: &str, sections: Value<'v>, heap: Heap<'v>) -> anyhow::Result<Value<'v>> {
        let secs: serde_json::Value = serde_json::from_str(&sections.to_json()?)?;
        let payload = serde_json::json!({
            "id": title.to_lowercase().replace(' ', "_"),
            "title": title,
            "sections": secs,
        });
        Ok(json_to_starlark(&payload, heap))
    }

    fn section<'v>(
        title: &str,
        widgets: Value<'v>,
        #[starlark(default = NoneOr::None)] layout: NoneOr<&str>,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        let w: serde_json::Value = serde_json::from_str(&widgets.to_json()?)?;
        let payload = serde_json::json!({
            "title": title,
            "layout": layout.into_option(),
            "widgets": w,
        });
        Ok(json_to_starlark(&payload, heap))
    }

    fn card<'v>(title: &str, widgets: Value<'v>, heap: Heap<'v>) -> anyhow::Result<Value<'v>> {
        let w: serde_json::Value = serde_json::from_str(&widgets.to_json()?)?;
        let payload = serde_json::json!({
            "title": title,
            "layout": "card",
            "widgets": w,
        });
        Ok(json_to_starlark(&payload, heap))
    }

    fn scene_button<'v>(label: &str, scene: &str, heap: Heap<'v>) -> anyhow::Result<Value<'v>> {
        let payload = serde_json::json!({
            "type": "scene_button",
            "label": label,
            "scene": scene,
        });
        Ok(json_to_starlark(&payload, heap))
    }

    fn toggle<'v>(
        entity_id: &str,
        #[starlark(default = NoneOr::None)] label: NoneOr<&str>,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        let payload = serde_json::json!({
            "type": "toggle",
            "label": label.into_option(),
            "entity_id": entity_id,
        });
        Ok(json_to_starlark(&payload, heap))
    }

    fn dimmer<'v>(
        entity_id: &str,
        #[starlark(default = NoneOr::None)] label: NoneOr<&str>,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        let payload = serde_json::json!({
            "type": "dimmer",
            "label": label.into_option(),
            "entity_id": entity_id,
        });
        Ok(json_to_starlark(&payload, heap))
    }

    fn room_card<'v>(
        room_id: &str,
        title: &str,
        entity_ids: Value<'v>,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        let eids: serde_json::Value = serde_json::from_str(&entity_ids.to_json()?)?;
        let payload = serde_json::json!({
            "type": "room_card",
            "room_id": room_id,
            "title": title,
            "entity_ids": eids,
        });
        Ok(json_to_starlark(&payload, heap))
    }

    fn metric_card<'v>(
        entity_id: &str,
        metrics: Value<'v>,
        #[starlark(default = NoneOr::None)] label: NoneOr<&str>,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        let m: serde_json::Value = serde_json::from_str(&metrics.to_json()?)?;
        let payload = serde_json::json!({
            "type": "metric_card",
            "label": label.into_option(),
            "entity_id": entity_id,
            "metrics": m,
        });
        Ok(json_to_starlark(&payload, heap))
    }

    fn media_card<'v>(
        entity_id: &str,
        #[starlark(default = NoneOr::None)] label: NoneOr<&str>,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        let payload = serde_json::json!({
            "type": "media_card",
            "label": label.into_option(),
            "entity_id": entity_id,
        });
        Ok(json_to_starlark(&payload, heap))
    }

    fn climate_card<'v>(
        entity_id: &str,
        #[starlark(default = NoneOr::None)] label: NoneOr<&str>,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        let payload = serde_json::json!({
            "type": "climate_card",
            "label": label.into_option(),
            "entity_id": entity_id,
        });
        Ok(json_to_starlark(&payload, heap))
    }

    fn status_badge<'v>(label: &str, entity_id: &str, heap: Heap<'v>) -> anyhow::Result<Value<'v>> {
        let payload = serde_json::json!({
            "type": "status_badge",
            "label": label,
            "entity_id": entity_id,
        });
        Ok(json_to_starlark(&payload, heap))
    }
}

fn json_to_starlark<'v>(val: &serde_json::Value, heap: Heap<'v>) -> Value<'v> {
    match val {
        serde_json::Value::Null => Value::new_none(),
        serde_json::Value::Bool(b) => Value::new_bool(*b),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                heap.alloc(i)
            } else {
                heap.alloc(n.as_f64().unwrap_or(0.0))
            }
        }
        serde_json::Value::String(s) => heap.alloc(s.as_str()),
        serde_json::Value::Array(items) => {
            let vals: Vec<Value<'v>> = items.iter().map(|v| json_to_starlark(v, heap)).collect();
            heap.alloc(AllocList(vals))
        }
        serde_json::Value::Object(map) => {
            let pairs: Vec<(Value<'v>, Value<'v>)> = map
                .iter()
                .map(|(k, v)| (heap.alloc(k.as_str()), json_to_starlark(v, heap)))
                .collect();
            heap.alloc(AllocDict(pairs))
        }
    }
}

fn make_globals() -> Globals {
    GlobalsBuilder::standard().with(domus_builtins).build()
}

const MAX_SCRIPT_BYTES: usize = 256 * 1024;
const MAX_CALLSTACK_DEPTH: usize = 32;

fn prepare_evaluator<'v, 'a>(
    module: &'a Module<'v>,
    file: &str,
) -> Result<Evaluator<'v, 'a, 'a>, ScriptError> {
    let mut eval = Evaluator::new(module);
    eval.set_max_callstack_size(MAX_CALLSTACK_DEPTH)
        .map_err(|e| ScriptError::Eval {
            file: file.to_string(),
            message: e.to_string(),
        })?;
    Ok(eval)
}

pub struct ScriptEngine;

impl ScriptEngine {
    /// Validate Starlark syntax and module evaluation for every automation and
    /// dashboard in `config`.
    pub fn validate_config(config: &DomusConfig, now: DateTime<Utc>) -> Result<(), ScriptError> {
        let state = KernelState::new(config.clone());
        let snap = state.snapshot(now);
        for auto in &config.automations {
            Self::parse_module(&auto.path, &auto.source)?;
            let _ = Self::eval_reconcile(
                &auto.path,
                &auto.source,
                &snap,
                now,
                config.location.latitude,
                config.location.longitude,
            )?;
        }
        for dash in &config.dashboards {
            let page = Self::eval_dashboard(&dash.path, &dash.source, &snap)?;
            validate_dashboard_refs(&dash.path, &page, config)?;
        }
        Ok(())
    }

    pub fn eval_reconcile(
        file: &str,
        source: &str,
        world: &EntitySnapshot,
        now: DateTime<Utc>,
        lat: f64,
        lon: f64,
    ) -> Result<Vec<ScriptAction>, ScriptError> {
        let ast = Self::parse_module(file, source)?;
        let globals = make_globals();
        let world_json = serde_json::to_value(world).map_err(|e| ScriptError::Eval {
            file: file.to_string(),
            message: e.to_string(),
        })?;
        let clock_json =
            serde_json::to_value(build_clock(now, lat, lon)).map_err(|e| ScriptError::Eval {
                file: file.to_string(),
                message: e.to_string(),
            })?;

        Module::with_temp_heap(|module| {
            let mut eval = prepare_evaluator(&module, file)?;
            eval.eval_module(ast, &globals)
                .map_err(|e| ScriptError::Eval {
                    file: file.to_string(),
                    message: e.to_string(),
                })?;

            let Some(func) = module.get("reconcile") else {
                return Ok(Vec::new());
            };

            let w_val = json_to_starlark(&world_json, module.heap());
            let c_val = json_to_starlark(&clock_json, module.heap());
            let res = eval
                .eval_function(func, &[w_val, c_val], &[])
                .map_err(|e| ScriptError::Eval {
                    file: file.to_string(),
                    message: e.to_string(),
                })?;

            decode_actions(file, res)
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn eval_on_event(
        file: &str,
        source: &str,
        event: &EventPayload,
        world: &EntitySnapshot,
        now: DateTime<Utc>,
        lat: f64,
        lon: f64,
    ) -> Result<Vec<ScriptAction>, ScriptError> {
        let ast = Self::parse_module(file, source)?;
        let globals = make_globals();
        let event_json = serde_json::to_value(event).map_err(|e| ScriptError::Eval {
            file: file.to_string(),
            message: e.to_string(),
        })?;
        let world_json = serde_json::to_value(world).map_err(|e| ScriptError::Eval {
            file: file.to_string(),
            message: e.to_string(),
        })?;
        let clock_json =
            serde_json::to_value(build_clock(now, lat, lon)).map_err(|e| ScriptError::Eval {
                file: file.to_string(),
                message: e.to_string(),
            })?;

        Module::with_temp_heap(|module| {
            let mut eval = prepare_evaluator(&module, file)?;
            eval.eval_module(ast, &globals)
                .map_err(|e| ScriptError::Eval {
                    file: file.to_string(),
                    message: e.to_string(),
                })?;

            let Some(func) = module.get("on_event") else {
                return Ok(Vec::new());
            };

            let e_val = json_to_starlark(&event_json, module.heap());
            let w_val = json_to_starlark(&world_json, module.heap());
            let c_val = json_to_starlark(&clock_json, module.heap());
            let res = eval
                .eval_function(func, &[e_val, w_val, c_val], &[])
                .map_err(|e| ScriptError::Eval {
                    file: file.to_string(),
                    message: e.to_string(),
                })?;

            decode_actions(file, res)
        })
    }

    pub fn eval_dashboard(
        file: &str,
        source: &str,
        world: &EntitySnapshot,
    ) -> Result<DashboardPage, ScriptError> {
        let ast = Self::parse_module(file, source)?;
        let globals = make_globals();
        let world_json = serde_json::to_value(world).map_err(|e| ScriptError::Eval {
            file: file.to_string(),
            message: e.to_string(),
        })?;

        Module::with_temp_heap(|module| {
            let mut eval = prepare_evaluator(&module, file)?;
            eval.eval_module(ast, &globals)
                .map_err(|e| ScriptError::Eval {
                    file: file.to_string(),
                    message: e.to_string(),
                })?;

            let func = module
                .get("dashboard")
                .ok_or_else(|| ScriptError::ReturnShape {
                    file: file.to_string(),
                    message: "dashboard file must define def dashboard(world):".to_string(),
                })?;

            let w_val = json_to_starlark(&world_json, module.heap());
            let res = eval
                .eval_function(func, &[w_val], &[])
                .map_err(|e| ScriptError::Eval {
                    file: file.to_string(),
                    message: e.to_string(),
                })?;
            let json_str = res.to_json().map_err(|e| ScriptError::ReturnShape {
                file: file.to_string(),
                message: e.to_string(),
            })?;
            let mut page: DashboardPage =
                serde_json::from_str(&json_str).map_err(|e| ScriptError::ReturnShape {
                    file: file.to_string(),
                    message: format!("expected page() return value: {e}"),
                })?;
            if page.id.is_empty() {
                page.id = file.to_string();
            }
            Ok(page)
        })
    }

    fn parse_module(file: &str, source: &str) -> Result<AstModule, ScriptError> {
        if source.len() > MAX_SCRIPT_BYTES {
            return Err(ScriptError::Syntax {
                file: file.to_string(),
                message: format!("script exceeds maximum allowed size ({MAX_SCRIPT_BYTES} bytes)"),
            });
        }
        AstModule::parse(file, source.to_string(), &Dialect::Standard).map_err(|e| {
            ScriptError::Syntax {
                file: file.to_string(),
                message: e.to_string(),
            }
        })
    }
}

fn decode_actions(file: &str, val: Value<'_>) -> Result<Vec<ScriptAction>, ScriptError> {
    if val.is_none() {
        return Ok(Vec::new());
    }
    let json_str = val.to_json().map_err(|e| ScriptError::ReturnShape {
        file: file.to_string(),
        message: e.to_string(),
    })?;
    let raw: Vec<serde_json::Value> =
        serde_json::from_str(&json_str).map_err(|e| ScriptError::ReturnShape {
            file: file.to_string(),
            message: format!("expected list of actions: {e}"),
        })?;
    let mut actions = Vec::with_capacity(raw.len());
    for item in raw {
        let obj = item.as_object().ok_or_else(|| ScriptError::ReturnShape {
            file: file.to_string(),
            message: "each action must be a dict".to_string(),
        })?;
        let kind = obj
            .get("action")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| ScriptError::ReturnShape {
                file: file.to_string(),
                message: "action dict missing 'action' field".to_string(),
            })?;
        let parse_err = |msg: String| ScriptError::ReturnShape {
            file: file.to_string(),
            message: msg,
        };
        let get_str = |k: &str| {
            obj.get(k)
                .and_then(serde_json::Value::as_str)
                .map(ToString::to_string)
                .ok_or_else(|| parse_err(format!("missing string '{k}'")))
        };
        match kind {
            "intent" => {
                let desired: TraitValue =
                    serde_json::from_value(obj.get("desired").cloned().unwrap_or_default())
                        .map_err(|e| parse_err(e.to_string()))?;
                actions.push(ScriptAction::Intent {
                    entity_id: get_str("entity_id")?,
                    desired,
                    reason: get_str("reason")?,
                });
            }
            "acquire_lease" => {
                let priority: LeasePriority =
                    serde_json::from_value(obj.get("priority").cloned().unwrap_or_default())
                        .map_err(|e| parse_err(e.to_string()))?;
                let desired: TraitValue =
                    serde_json::from_value(obj.get("desired").cloned().unwrap_or_default())
                        .map_err(|e| parse_err(e.to_string()))?;
                let ttl_seconds = match obj.get("ttl_seconds") {
                    None | Some(serde_json::Value::Null) => None,
                    Some(v) => {
                        let secs = v.as_i64().ok_or_else(|| {
                            parse_err(format!("ttl_seconds must be an integer, got {v}"))
                        })?;
                        if secs <= 0 {
                            return Err(parse_err(format!(
                                "ttl_seconds must be positive, got {secs}"
                            )));
                        }
                        Some(secs)
                    }
                };
                actions.push(ScriptAction::AcquireLease {
                    entity_id: get_str("entity_id")?,
                    owner: get_str("owner")?,
                    priority,
                    ttl_seconds,
                    reason: get_str("reason")?,
                    desired,
                });
            }
            "release_lease" => {
                actions.push(ScriptAction::ReleaseLease {
                    entity_id: get_str("entity_id")?,
                    owner: get_str("owner")?,
                });
            }
            "alert" => {
                actions.push(ScriptAction::Alert {
                    severity: get_str("severity")?,
                    title: get_str("title")?,
                    message: get_str("message")?,
                });
            }
            other => {
                return Err(parse_err(format!("unknown action '{other}'")));
            }
        }
    }
    Ok(actions)
}

fn validate_dashboard_refs(
    file: &str,
    page: &DashboardPage,
    config: &DomusConfig,
) -> Result<(), ScriptError> {
    for DashboardSection { widgets, .. } in &page.sections {
        for widget in widgets {
            match widget {
                DashboardWidget::SceneButton { scene, .. } => {
                    if !config.scenes.contains_key(scene) {
                        return Err(ScriptError::ReturnShape {
                            file: file.to_string(),
                            message: format!("scene_button references unknown scene '{scene}'"),
                        });
                    }
                }
                DashboardWidget::Toggle { entity_id, .. }
                | DashboardWidget::Dimmer { entity_id, .. }
                | DashboardWidget::MetricCard { entity_id, .. }
                | DashboardWidget::MediaCard { entity_id, .. }
                | DashboardWidget::ClimateCard { entity_id, .. }
                | DashboardWidget::StatusBadge { entity_id, .. } => {
                    if !config.entities.contains_key(entity_id)
                        && !config.groups.contains_key(entity_id)
                    {
                        return Err(ScriptError::ReturnShape {
                            file: file.to_string(),
                            message: format!("widget references unknown entity '{entity_id}'"),
                        });
                    }
                }
                DashboardWidget::RoomCard { room_id, .. } => {
                    if !config.rooms.contains_key(room_id) {
                        return Err(ScriptError::ReturnShape {
                            file: file.to_string(),
                            message: format!("room_card references unknown room '{room_id}'"),
                        });
                    }
                }
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimulatedAction {
    pub timestamp: DateTime<Utc>,
    pub automation: String,
    pub mode: AutomationMode,
    pub entity_id: String,
    pub driver: Option<String>,
    pub desired: Option<TraitValue>,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimulationReport {
    pub events_replayed: usize,
    pub ticks_evaluated: usize,
    pub actions: Vec<SimulatedAction>,
    pub errors: Vec<String>,
    pub final_leases_by_entity: BTreeMap<String, usize>,
}

/// Deterministic offline simulator that replays recorded `KernelEvent`s (and
/// optional periodic reconcile ticks) through Starlark scripts, the lease
/// arbitrator, and kernel guardrails using a virtual clock.
pub fn simulate(
    config: &DomusConfig,
    events: &[KernelEvent],
    reconcile_ticks: &[DateTime<Utc>],
) -> SimulationReport {
    let mut state = KernelState::new(config.clone());
    let mut actions = Vec::new();
    let mut errors = Vec::new();

    enum Step<'a> {
        Event(&'a KernelEvent),
        Tick(DateTime<Utc>),
    }
    let mut timeline: Vec<(DateTime<Utc>, Step<'_>)> = Vec::new();
    for ev in events {
        timeline.push((ev.timestamp, Step::Event(ev)));
    }
    for &t in reconcile_ticks {
        timeline.push((t, Step::Tick(t)));
    }
    timeline.sort_by_key(|(ts, _)| *ts);

    let lat = config.location.latitude;
    let lon = config.location.longitude;

    for (ts, step) in timeline {
        let trace_id = Uuid::now_v7();
        let _ = state.expire_leases(ts, trace_id);
        match step {
            Step::Event(ev) => {
                let should_trigger_scripts = match &ev.payload {
                    EventPayload::TraitObserved {
                        entity_id,
                        driver,
                        value,
                        quality,
                    } => {
                        state.record_observation(
                            entity_id,
                            driver,
                            value.clone(),
                            *quality,
                            ts,
                            trace_id,
                        );
                        true
                    }
                    EventPayload::ButtonPressed { .. } => true,
                    EventPayload::LeaseAcquired {
                        entity_id,
                        owner,
                        priority,
                        desired,
                        reason,
                        expires_at,
                        ..
                    } if *priority != LeasePriority::Automation => {
                        let ttl = expires_at
                            .map(|exp| exp.signed_duration_since(ts))
                            .filter(|d| *d > Duration::zero());
                        let _ = state.apply_lease_request(
                            entity_id,
                            owner.clone(),
                            *priority,
                            desired.clone(),
                            reason.clone(),
                            ttl,
                            ts,
                            trace_id,
                        );
                        false
                    }
                    EventPayload::LeaseReleased {
                        entity_id, owner, ..
                    } => {
                        let _ = state.release_lease(entity_id, owner, ts, trace_id);
                        false
                    }
                    _ => false,
                };
                if should_trigger_scripts {
                    let snap = state.snapshot(ts);
                    for auto in &config.automations {
                        match ScriptEngine::eval_on_event(
                            &auto.path,
                            &auto.source,
                            &ev.payload,
                            &snap,
                            ts,
                            lat,
                            lon,
                        ) {
                            Ok(list) => apply_sim_actions(
                                &mut state,
                                &auto.name,
                                auto.mode,
                                list,
                                ts,
                                trace_id,
                                &mut actions,
                            ),
                            Err(e) => errors.push(e.to_string()),
                        }
                    }
                }
            }
            Step::Tick(t) => {
                let snap = state.snapshot(t);
                for auto in &config.automations {
                    match ScriptEngine::eval_reconcile(&auto.path, &auto.source, &snap, t, lat, lon)
                    {
                        Ok(list) => apply_sim_actions(
                            &mut state,
                            &auto.name,
                            auto.mode,
                            list,
                            t,
                            trace_id,
                            &mut actions,
                        ),
                        Err(e) => errors.push(e.to_string()),
                    }
                }
            }
        }
    }

    let final_ts = reconcile_ticks
        .last()
        .copied()
        .or_else(|| events.last().map(|e| e.timestamp))
        .unwrap_or_else(Utc::now);
    let mut final_leases_by_entity = BTreeMap::new();
    for lease in state.arbitrator.active_leases(final_ts) {
        *final_leases_by_entity.entry(lease.entity_id).or_insert(0) += 1;
    }

    SimulationReport {
        events_replayed: events.len(),
        ticks_evaluated: reconcile_ticks.len(),
        actions,
        errors,
        final_leases_by_entity,
    }
}

fn apply_sim_actions(
    state: &mut KernelState,
    auto_name: &str,
    mode: AutomationMode,
    list: Vec<ScriptAction>,
    ts: DateTime<Utc>,
    trace_id: Uuid,
    out: &mut Vec<SimulatedAction>,
) {
    for act in list {
        match act {
            ScriptAction::Intent {
                entity_id,
                desired,
                reason,
            } => {
                if mode == AutomationMode::Shadow {
                    out.push(SimulatedAction {
                        timestamp: ts,
                        automation: auto_name.to_string(),
                        mode,
                        driver: state.driver_for(&entity_id, desired.kind()),
                        entity_id,
                        desired: Some(desired),
                        description: format!("shadow intent: {reason}"),
                    });
                } else {
                    let m = state.apply_lease_request(
                        &entity_id,
                        format!("auto:{auto_name}"),
                        LeasePriority::Automation,
                        desired,
                        reason.clone(),
                        None,
                        ts,
                        trace_id,
                    );
                    for (eid, drv, val) in m.commands {
                        out.push(SimulatedAction {
                            timestamp: ts,
                            automation: auto_name.to_string(),
                            mode,
                            entity_id: eid,
                            driver: Some(drv),
                            desired: Some(val),
                            description: reason.clone(),
                        });
                    }
                }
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
                    out.push(SimulatedAction {
                        timestamp: ts,
                        automation: auto_name.to_string(),
                        mode,
                        driver: state.driver_for(&entity_id, desired.kind()),
                        entity_id,
                        desired: Some(desired),
                        description: format!(
                            "shadow lease ({owner}, ttl={ttl_seconds:?}): {reason}"
                        ),
                    });
                } else {
                    let m = state.apply_lease_request(
                        &entity_id,
                        owner.clone(),
                        priority,
                        desired,
                        reason.clone(),
                        ttl_seconds.map(Duration::seconds),
                        ts,
                        trace_id,
                    );
                    for (eid, drv, val) in m.commands {
                        out.push(SimulatedAction {
                            timestamp: ts,
                            automation: auto_name.to_string(),
                            mode,
                            entity_id: eid,
                            driver: Some(drv),
                            desired: Some(val),
                            description: format!("lease {owner}: {reason}"),
                        });
                    }
                }
            }
            ScriptAction::ReleaseLease { entity_id, owner } => {
                if mode == AutomationMode::Enforce {
                    let _ = state.release_lease(&entity_id, &owner, ts, trace_id);
                }
                out.push(SimulatedAction {
                    timestamp: ts,
                    automation: auto_name.to_string(),
                    mode,
                    entity_id,
                    driver: None,
                    desired: None,
                    description: format!("release lease {owner}"),
                });
            }
            ScriptAction::Alert {
                severity,
                title,
                message,
            } => {
                out.push(SimulatedAction {
                    timestamp: ts,
                    automation: auto_name.to_string(),
                    mode,
                    entity_id: String::new(),
                    driver: None,
                    desired: None,
                    description: format!("alert [{severity}] {title}: {message}"),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use chrono::TimeZone;
    use domus_core::ButtonPress;

    use super::*;

    #[test]
    fn validates_and_simulates_demo_home() {
        let demo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/demo-home");
        let mut cfg = DomusConfig::load_dir(&demo).unwrap();
        let noon_seattle_utc = Utc.with_ymd_and_hms(2026, 6, 21, 20, 10, 0).unwrap();
        let midnight_seattle_utc = Utc.with_ymd_and_hms(2026, 6, 21, 8, 0, 0).unwrap();

        ScriptEngine::validate_config(&cfg, noon_seattle_utc).unwrap();

        for a in &mut cfg.automations {
            a.mode = AutomationMode::Enforce;
        }

        let button_press = KernelEvent {
            id: Uuid::now_v7(),
            trace_id: Uuid::now_v7(),
            timestamp: midnight_seattle_utc,
            payload: EventPayload::ButtonPressed {
                entity_id: "bedroom.sound_remote".into(),
                button_id: "button_1".into(),
                press: ButtonPress::Short,
            },
        };

        let report = simulate(
            &cfg,
            &[button_press],
            &[midnight_seattle_utc, noon_seattle_utc],
        );
        assert!(report.errors.is_empty(), "errors: {:?}", report.errors);
        assert!(report.actions.iter().any(|a| {
            a.entity_id == "living_room.grow_light_shelf_2"
                && a.desired == Some(TraitValue::Switchable { on: true })
        }));
        assert!(
            report.actions.iter().any(|a| {
                a.entity_id == "bedroom.speaker" && a.description.contains("sleep_rain")
            })
        );
    }
}
