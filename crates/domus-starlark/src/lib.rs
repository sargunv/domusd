use std::collections::BTreeMap;

use chrono::{DateTime, Datelike, Duration, Timelike, Utc};
use domus_core::{
    AutomationManifest, AutomationTrigger, DashboardPage, DashboardSection, DashboardWidget,
    DomusConfig, EntitySnapshot, EntityView, EventPayload, KernelEvent, KernelState, LeasePriority,
    MediaPlaybackState, ScheduledChange, ScheduledTransition, TraitKind, TraitValue,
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

const AUTOMATION_MANIFEST_SLOT: &str = "__domus_automation_manifest__";
const AUTOMATION_RUN_SLOT: &str = "__domus_automation_run__";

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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delay_ms: Option<u64>,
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
    let events = SolarEvents::new();

    // Search a wider-than-24h window (±0.6d) and pick the solar transit closest
    // to `now`, so days slightly longer than 24h (e.g. December equation of time)
    // never leave a gap at local solar midnight.
    let win_start = now_jd - 0.6;
    let win_end = now_jd + 0.6;
    let first_transit = events
        .next_transit_from_julian(win_start, win_end, lon, dt)
        .ok()
        .flatten();
    let second_transit = first_transit.and_then(|t1| {
        events
            .next_transit_from_julian(t1 + 0.2, win_end, lon, dt)
            .ok()
            .flatten()
    });
    let solar_noon_jd = match (first_transit, second_transit) {
        (Some(t1), Some(t2)) => {
            if (t1 - now_jd).abs() <= (t2 - now_jd).abs() {
                t1
            } else {
                t2
            }
        }
        (Some(t1), None) => t1,
        (None, Some(t2)) => t2,
        (None, None) => now_jd,
    };
    let solar_noon = jd_to_unix(solar_noon_jd);

    let loc = Location {
        latitude: lat,
        longitude: lon,
    };
    // Anchor sunrise and sunset to the same solar day as `solar_noon` so
    // `sunrise < solar_noon < sunset` always holds.
    let sunrise = events
        .next_rise_from_julian(
            solar_noon_jd - 0.5,
            solar_noon_jd,
            loc,
            dt,
            Horizon::SunriseSunset,
        )
        .ok()
        .flatten()
        .map(jd_to_unix);
    let sunset = events
        .next_set_from_julian(
            solar_noon_jd,
            solar_noon_jd + 0.5,
            loc,
            dt,
            Horizon::SunriseSunset,
        )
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

const MAX_INTENT_DELAY_MS: u64 = 300_000;

fn opt_f64(val: Value<'_>) -> anyhow::Result<Option<f64>> {
    if val.is_none() {
        return Ok(None);
    }
    let json: serde_json::Value = serde_json::from_str(&val.to_json()?)?;
    json.as_f64()
        .map(Some)
        .ok_or_else(|| anyhow::anyhow!("expected number, got {json}"))
}

fn resolve_delay_ms(delay_ms: NoneOr<i64>, after_secs: Value<'_>) -> anyhow::Result<Option<u64>> {
    let from_ms = match delay_ms.into_option() {
        None => None,
        Some(ms) if ms < 0 => anyhow::bail!("delay_ms must be non-negative (got {ms})"),
        Some(ms) => Some(ms as u64),
    };
    let from_secs = match opt_f64(after_secs)? {
        None => None,
        Some(s) if !s.is_finite() || s < 0.0 => {
            anyhow::bail!("after_secs must be a non-negative finite number (got {s})")
        }
        Some(s) => Some((s * 1000.0).round() as u64),
    };
    let total = match (from_ms, from_secs) {
        (None, None) => None,
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (Some(a), Some(b)) => Some(a.saturating_add(b)),
    };
    if let Some(ms) = total {
        if ms > MAX_INTENT_DELAY_MS {
            anyhow::bail!("intent delay {ms}ms exceeds maximum ({MAX_INTENT_DELAY_MS}ms)");
        }
        return Ok((ms > 0).then_some(ms));
    }
    Ok(None)
}

fn require_entity<'a>(
    ctx_json: &'a serde_json::Value,
    entity_id: &str,
) -> anyhow::Result<&'a serde_json::Value> {
    ctx_json
        .get("entities")
        .and_then(|e| e.get(entity_id))
        .ok_or_else(|| {
            anyhow::anyhow!("entity '{entity_id}' is not in this automation's declared reads")
        })
}

fn parse_string_list(val: Value<'_>, field: &str) -> anyhow::Result<Vec<String>> {
    if val.is_none() {
        return Ok(Vec::new());
    }
    let json: serde_json::Value = serde_json::from_str(&val.to_json()?)?;
    let arr = json
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("automation() '{field}' must be a list or tuple"))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let s = item
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("automation() '{field}' entries must be strings"))?;
        if !out.iter().any(|existing| existing == s) {
            out.push(s.to_string());
        }
    }
    Ok(out)
}

fn parse_triggers(val: Value<'_>) -> anyhow::Result<Vec<AutomationTrigger>> {
    if val.is_none() {
        return Ok(Vec::new());
    }
    let json: serde_json::Value = serde_json::from_str(&val.to_json()?)?;
    let arr = json
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("automation() 'on' must be a list or tuple of triggers"))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let trig: AutomationTrigger = serde_json::from_value(item.clone())
            .map_err(|e| anyhow::anyhow!("invalid trigger in automation() 'on': {e}"))?;
        if !out.contains(&trig) {
            out.push(trig);
        }
    }
    Ok(out)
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

    // Automation trigger constructors & declaration primitive
    fn button<'v>(entity_id: &str, heap: Heap<'v>) -> anyhow::Result<Value<'v>> {
        let payload = serde_json::json!({
            "kind": "button",
            "entity_id": entity_id,
        });
        Ok(json_to_starlark(&payload, heap))
    }

    fn lease_expired<'v>(
        entity_id: &str,
        #[starlark(default = NoneOr::None)] owner: NoneOr<&str>,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        let payload = serde_json::json!({
            "kind": "lease_expired",
            "entity_id": entity_id,
            "owner": owner.into_option(),
        });
        Ok(json_to_starlark(&payload, heap))
    }

    fn action<'v>(name: &str, heap: Heap<'v>) -> anyhow::Result<Value<'v>> {
        let payload = serde_json::json!({
            "kind": "action",
            "name": name,
        });
        Ok(json_to_starlark(&payload, heap))
    }

    fn automation<'v>(
        run: Value<'v>,
        #[starlark(default = NoneType)] on: Value<'v>,
        #[starlark(default = NoneType)] reads: Value<'v>,
        #[starlark(default = NoneType)] writes: Value<'v>,
        #[starlark(default = false)] clock: bool,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<NoneType> {
        if run.is_none() {
            anyhow::bail!("automation() requires a callable 'run' function");
        }
        if eval.module().get(AUTOMATION_MANIFEST_SLOT).is_some() {
            anyhow::bail!("automation() may only be called once per file");
        }
        let manifest = AutomationManifest {
            on: parse_triggers(on)?,
            reads: parse_string_list(reads, "reads")?,
            writes: parse_string_list(writes, "writes")?,
            clock,
        };
        let manifest_json = serde_json::to_value(&manifest)?;
        let manifest_val = json_to_starlark(&manifest_json, eval.heap());
        eval.module().set(AUTOMATION_MANIFEST_SLOT, manifest_val);
        eval.module().set(AUTOMATION_RUN_SLOT, run);
        Ok(NoneType)
    }

    // Scoped entity readers (enforce declared `reads`)
    fn entity_state<'v>(
        ctx: Value<'v>,
        entity_id: &str,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        let json: serde_json::Value = serde_json::from_str(&ctx.to_json()?)?;
        let ent = require_entity(&json, entity_id)?;
        Ok(json_to_starlark(ent, heap))
    }

    fn has_lease<'v>(ctx: Value<'v>, entity_id: &str, owner: &str) -> anyhow::Result<bool> {
        let json: serde_json::Value = serde_json::from_str(&ctx.to_json()?)?;
        let ent = require_entity(&json, entity_id)?;
        let found = ent
            .get("active_leases")
            .and_then(|l| l.as_array())
            .is_some_and(|leases| {
                leases
                    .iter()
                    .any(|l| l.get("owner").and_then(|o| o.as_str()) == Some(owner))
            });
        Ok(found)
    }

    fn is_on<'v>(ctx: Value<'v>, entity_id: &str) -> anyhow::Result<bool> {
        let json: serde_json::Value = serde_json::from_str(&ctx.to_json()?)?;
        let ent = require_entity(&json, entity_id)?;
        let on = ent
            .get("observed")
            .and_then(|obs| obs.get("switchable"))
            .and_then(|sw| sw.get("value"))
            .and_then(|v| v.get("on"))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        Ok(on)
    }

    fn number<'v>(ctx: Value<'v>, entity_id: &str, heap: Heap<'v>) -> anyhow::Result<Value<'v>> {
        let json: serde_json::Value = serde_json::from_str(&ctx.to_json()?)?;
        let ent = require_entity(&json, entity_id)?;
        let value = ent
            .get("observed")
            .and_then(|obs| obs.get("number"))
            .and_then(|n| n.get("value"))
            .and_then(|v| v.get("value"))
            .and_then(serde_json::Value::as_f64);
        Ok(match value {
            Some(v) => heap.alloc(v),
            None => Value::new_none(),
        })
    }

    fn select<'v>(ctx: Value<'v>, entity_id: &str, heap: Heap<'v>) -> anyhow::Result<Value<'v>> {
        let json: serde_json::Value = serde_json::from_str(&ctx.to_json()?)?;
        let ent = require_entity(&json, entity_id)?;
        let value = ent
            .get("observed")
            .and_then(|obs| obs.get("select"))
            .and_then(|s| s.get("value"))
            .and_then(|v| v.get("value"))
            .and_then(serde_json::Value::as_str);
        Ok(match value {
            Some(s) => heap.alloc(s),
            None => Value::new_none(),
        })
    }

    fn brightness<'v>(
        ctx: Value<'v>,
        entity_id: &str,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        let json: serde_json::Value = serde_json::from_str(&ctx.to_json()?)?;
        let ent = require_entity(&json, entity_id)?;
        let value = ent
            .get("observed")
            .and_then(|obs| obs.get("dimmable"))
            .and_then(|d| d.get("value"))
            .and_then(|v| v.get("brightness_pct"))
            .and_then(serde_json::Value::as_f64);
        Ok(match value {
            Some(v) => heap.alloc(v),
            None => Value::new_none(),
        })
    }

    fn color_temp<'v>(
        ctx: Value<'v>,
        entity_id: &str,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        let json: serde_json::Value = serde_json::from_str(&ctx.to_json()?)?;
        let ent = require_entity(&json, entity_id)?;
        let value = ent
            .get("observed")
            .and_then(|obs| obs.get("color_temp"))
            .and_then(|c| c.get("value"))
            .and_then(|v| v.get("kelvin"))
            .and_then(serde_json::Value::as_i64);
        Ok(match value {
            Some(v) => heap.alloc(v),
            None => Value::new_none(),
        })
    }

    fn contact_open<'v>(ctx: Value<'v>, entity_id: &str) -> anyhow::Result<Value<'v>> {
        let json: serde_json::Value = serde_json::from_str(&ctx.to_json()?)?;
        let ent = require_entity(&json, entity_id)?;
        let value = ent
            .get("observed")
            .and_then(|obs| obs.get("contact_sensor"))
            .and_then(|c| c.get("value"))
            .and_then(|v| v.get("open"))
            .and_then(serde_json::Value::as_bool);
        Ok(match value {
            Some(b) => Value::new_bool(b),
            None => Value::new_none(),
        })
    }

    fn media_state<'v>(
        ctx: Value<'v>,
        entity_id: &str,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        let json: serde_json::Value = serde_json::from_str(&ctx.to_json()?)?;
        let ent = require_entity(&json, entity_id)?;
        let state = ent
            .get("observed")
            .and_then(|obs| obs.get("media_player"))
            .and_then(|mp| mp.get("value"))
            .and_then(|v| v.get("state"))
            .and_then(serde_json::Value::as_str);
        Ok(match state {
            Some(s) => heap.alloc(s),
            None => Value::new_none(),
        })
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
        #[starlark(default = NoneType)] number: Value<'v>,
        #[starlark(default = NoneOr::None)] select: NoneOr<&str>,
        #[starlark(default = NoneOr::None)] action: NoneOr<&str>,
        #[starlark(default = "automation")] reason: &str,
        #[starlark(default = NoneOr::None)] delay_ms: NoneOr<i64>,
        #[starlark(default = NoneType)] after_secs: Value<'v>,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        let desired = if let NoneOr::Other(on) = power {
            serde_json::json!({ "kind": "switchable", "on": on })
        } else if let Some(pct) = opt_f64(brightness_pct)? {
            serde_json::json!({ "kind": "dimmable", "brightness_pct": pct })
        } else if let NoneOr::Other(k) = kelvin {
            serde_json::json!({ "kind": "color_temp", "kelvin": k })
        } else if let Some(val) = opt_f64(number)? {
            serde_json::json!({ "kind": "number", "value": val })
        } else if let NoneOr::Other(val) = select {
            serde_json::json!({ "kind": "select", "value": val })
        } else if let NoneOr::Other(act) = action {
            serde_json::json!({ "kind": "trigger_only", "action": act })
        } else {
            anyhow::bail!(
                "intent() requires one of power, brightness_pct, kelvin, number, select, or action"
            );
        };
        let delay = resolve_delay_ms(delay_ms, after_secs)?;
        let payload = serde_json::json!({
            "action": "intent",
            "entity_id": entity_id,
            "desired": desired,
            "reason": reason,
            "delay_ms": delay,
        });
        Ok(json_to_starlark(&payload, heap))
    }

    #[allow(clippy::too_many_arguments)]
    fn trigger<'v>(
        entity_id: &str,
        #[starlark(default = NoneOr::None)] action: NoneOr<&str>,
        #[starlark(default = "trigger")] reason: &str,
        #[starlark(default = NoneOr::None)] delay_ms: NoneOr<i64>,
        #[starlark(default = NoneType)] after_secs: Value<'v>,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        let delay = resolve_delay_ms(delay_ms, after_secs)?;
        let payload = serde_json::json!({
            "action": "intent",
            "entity_id": entity_id,
            "desired": { "kind": "trigger_only", "action": action.into_option() },
            "reason": reason,
            "delay_ms": delay,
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
        #[starlark(default = NoneType)] number: Value<'v>,
        #[starlark(default = NoneOr::None)] select: NoneOr<&str>,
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
        } else if let Some(val) = opt_f64(number)? {
            serde_json::json!({ "kind": "number", "value": val })
        } else if let NoneOr::Other(val) = select {
            serde_json::json!({ "kind": "select", "value": val })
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
        #[starlark(default = NoneOr::None)] columns: NoneOr<i32>,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        let w: serde_json::Value = serde_json::from_str(&widgets.to_json()?)?;
        let cols = match columns.into_option() {
            None => None,
            Some(c) if (1..=6).contains(&c) => Some(c as u8),
            Some(c) => anyhow::bail!("section columns must be between 1 and 6 (got {c})"),
        };
        let payload = serde_json::json!({
            "title": title,
            "layout": layout.into_option(),
            "columns": cols,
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

    fn action_button<'v>(
        label: &str,
        action: &str,
        #[starlark(default = NoneType)] args: Value<'v>,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        let args_json: serde_json::Value = if args.is_none() {
            serde_json::json!({})
        } else {
            let v: serde_json::Value = serde_json::from_str(&args.to_json()?)?;
            if !v.is_object() {
                anyhow::bail!("action_button() args must be a dict");
            }
            v
        };
        let payload = serde_json::json!({
            "type": "action_button",
            "label": label,
            "action": action,
            "args": args_json,
        });
        Ok(json_to_starlark(&payload, heap))
    }

    fn trigger_button<'v>(
        label: &str,
        entity_id: &str,
        #[starlark(default = NoneOr::None)] action: NoneOr<&str>,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        let payload = serde_json::json!({
            "type": "trigger_button",
            "label": label,
            "entity_id": entity_id,
            "action": action.into_option(),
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

    fn entity<'v>(
        entity_id: &str,
        #[starlark(default = NoneOr::None)] label: NoneOr<&str>,
        heap: Heap<'v>,
    ) -> anyhow::Result<Value<'v>> {
        let payload = serde_json::json!({
            "type": "entity",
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

/// Returns every global symbol name available in the Starlark runtime
/// (standard Starlark globals + `domus_builtins`), used by the LSP linter
/// so static checks never drift from the runtime environment.
pub fn global_names() -> Vec<String> {
    make_globals()
        .names()
        .map(|n| n.as_str().to_string())
        .collect()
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

fn build_ctx_json(
    file: &str,
    entities: &BTreeMap<String, EntityView>,
    clock: Option<(DateTime<Utc>, f64, f64)>,
) -> Result<serde_json::Value, ScriptError> {
    let mut map = serde_json::Map::new();
    map.insert(
        "entities".to_string(),
        serde_json::to_value(entities).map_err(|e| ScriptError::Eval {
            file: file.to_string(),
            message: e.to_string(),
        })?,
    );
    if let Some((now, lat, lon)) = clock {
        map.insert(
            "clock".to_string(),
            serde_json::to_value(build_clock(now, lat, lon)).map_err(|e| ScriptError::Eval {
                file: file.to_string(),
                message: e.to_string(),
            })?,
        );
    }
    Ok(serde_json::Value::Object(map))
}

fn enforce_writes(
    file: &str,
    manifest: &AutomationManifest,
    actions: &[ScriptAction],
) -> Result<(), ScriptError> {
    for act in actions {
        let eid = match act {
            ScriptAction::Intent { entity_id, .. }
            | ScriptAction::AcquireLease { entity_id, .. }
            | ScriptAction::ReleaseLease { entity_id, .. } => entity_id.as_str(),
            ScriptAction::Alert { .. } => continue,
        };
        if !manifest.writes_entity(eid) {
            return Err(ScriptError::Eval {
                file: file.to_string(),
                message: format!("entity '{eid}' is not in this automation's declared writes"),
            });
        }
    }
    Ok(())
}

fn validate_manifest_refs(
    file: &str,
    manifest: &AutomationManifest,
    config: &DomusConfig,
) -> Result<(), ScriptError> {
    for trig in &manifest.on {
        match trig {
            AutomationTrigger::Button { entity_id } => {
                if !config.entities.contains_key(entity_id) {
                    return Err(ScriptError::ReturnShape {
                        file: file.to_string(),
                        message: format!(
                            "button() trigger references unknown entity '{entity_id}'"
                        ),
                    });
                }
            }
            AutomationTrigger::LeaseExpired { entity_id, .. } => {
                if !config.entities.contains_key(entity_id) {
                    return Err(ScriptError::ReturnShape {
                        file: file.to_string(),
                        message: format!(
                            "lease_expired() trigger references unknown entity '{entity_id}'"
                        ),
                    });
                }
            }
            AutomationTrigger::Action { name } => {
                if name.trim().is_empty() {
                    return Err(ScriptError::ReturnShape {
                        file: file.to_string(),
                        message: "action() trigger requires a non-empty action name".to_string(),
                    });
                }
            }
        }
    }
    for eid in &manifest.reads {
        if !config.entities.contains_key(eid) {
            return Err(ScriptError::ReturnShape {
                file: file.to_string(),
                message: format!("automation() reads references unknown entity '{eid}'"),
            });
        }
    }
    for eid in &manifest.writes {
        if !config.entities.contains_key(eid) {
            return Err(ScriptError::ReturnShape {
                file: file.to_string(),
                message: format!("automation() writes references unknown entity '{eid}'"),
            });
        }
    }
    Ok(())
}

fn load_automation<'v>(
    file: &str,
    ast: AstModule,
    globals: &Globals,
    module: &Module<'v>,
    eval: &mut Evaluator<'v, '_, '_>,
) -> Result<(AutomationManifest, Value<'v>), ScriptError> {
    eval.eval_module(ast, globals)
        .map_err(|e| ScriptError::Eval {
            file: file.to_string(),
            message: e.to_string(),
        })?;
    let manifest_val =
        module
            .get(AUTOMATION_MANIFEST_SLOT)
            .ok_or_else(|| ScriptError::ReturnShape {
                file: file.to_string(),
                message: "automation file must register an automation with automation(...)"
                    .to_string(),
            })?;
    let manifest_str = manifest_val
        .to_json()
        .map_err(|e| ScriptError::ReturnShape {
            file: file.to_string(),
            message: e.to_string(),
        })?;
    let manifest: AutomationManifest =
        serde_json::from_str(&manifest_str).map_err(|e| ScriptError::ReturnShape {
            file: file.to_string(),
            message: format!("invalid automation manifest: {e}"),
        })?;
    let run_fn = module
        .get(AUTOMATION_RUN_SLOT)
        .ok_or_else(|| ScriptError::ReturnShape {
            file: file.to_string(),
            message: "automation() did not register a runnable function".to_string(),
        })?;
    Ok((manifest, run_fn))
}

pub struct ScriptEngine;

/// Result of evaluating and forward-probing a deterministic scheduled automation.
#[derive(Debug, Clone)]
pub struct PlannedSchedule {
    pub current: Vec<ScriptAction>,
    pub upcoming: Vec<ScheduledTransition>,
}

impl ScriptEngine {
    /// Inspect an automation file and return its declared `AutomationManifest`
    /// (`on`, `reads`, `writes`, `clock`) without running its handler.
    pub fn inspect_automation(file: &str, source: &str) -> Result<AutomationManifest, ScriptError> {
        let ast = Self::parse_module(file, source)?;
        let globals = make_globals();
        Module::with_temp_heap(|module| {
            let mut eval = prepare_evaluator(&module, file)?;
            let (manifest, _) = load_automation(file, ast, &globals, &module, &mut eval)?;
            Ok(manifest)
        })
    }

    /// Validate Starlark syntax, declared entity references, and dry-run every
    /// state automation and dashboard in `config`.
    pub fn validate_config(config: &DomusConfig, now: DateTime<Utc>) -> Result<(), ScriptError> {
        let state = KernelState::new(config.clone());
        let snap = state.snapshot(now);
        for auto in &config.automations {
            let manifest = Self::inspect_automation(&auto.path, &auto.source)?;
            validate_manifest_refs(&auto.path, &manifest, config)?;
            if manifest.is_state_driven() {
                let scoped = state.scoped_entities(&manifest.reads, now);
                let clock = manifest.clock.then_some((
                    now,
                    config.location.latitude,
                    config.location.longitude,
                ));
                let _ = Self::eval_state_automation(&auto.path, &auto.source, &scoped, clock)?;
            }
        }
        for dash in &config.dashboards {
            let page = Self::eval_dashboard(&dash.path, &dash.source, &snap)?;
            validate_dashboard_refs(&dash.path, &page, config)?;
        }
        Ok(())
    }

    /// Evaluate a state-driven automation (`on = []`) with its scoped `entities`
    /// and optional `clock`. Enforces declared `reads`, `clock`, and `writes`.
    pub fn eval_state_automation(
        file: &str,
        source: &str,
        entities: &BTreeMap<String, EntityView>,
        clock: Option<(DateTime<Utc>, f64, f64)>,
    ) -> Result<Vec<ScriptAction>, ScriptError> {
        let ast = Self::parse_module(file, source)?;
        let globals = make_globals();
        Module::with_temp_heap(|module| {
            let mut eval = prepare_evaluator(&module, file)?;
            let (manifest, run_fn) = load_automation(file, ast, &globals, &module, &mut eval)?;
            if !manifest.is_state_driven() {
                return Ok(Vec::new());
            }
            let ctx_json = build_ctx_json(file, entities, manifest.clock.then_some(()).and(clock))?;
            let ctx_val = json_to_starlark(&ctx_json, module.heap());
            let res =
                eval.eval_function(run_fn, &[ctx_val], &[])
                    .map_err(|e| ScriptError::Eval {
                        file: file.to_string(),
                        message: e.to_string(),
                    })?;
            let actions = decode_actions(file, res)?;
            enforce_writes(file, &manifest, &actions)?;
            Ok(actions)
        })
    }

    /// Evaluate a triggered automation (`on = [...]`) for a matching event/action
    /// payload with its scoped `entities` and optional `clock`. Enforces declared
    /// `reads`, `clock`, and `writes`.
    pub fn eval_triggered_automation(
        file: &str,
        source: &str,
        event: &serde_json::Value,
        entities: &BTreeMap<String, EntityView>,
        clock: Option<(DateTime<Utc>, f64, f64)>,
    ) -> Result<Vec<ScriptAction>, ScriptError> {
        let ast = Self::parse_module(file, source)?;
        let globals = make_globals();
        Module::with_temp_heap(|module| {
            let mut eval = prepare_evaluator(&module, file)?;
            let (manifest, run_fn) = load_automation(file, ast, &globals, &module, &mut eval)?;
            let ctx_json = build_ctx_json(file, entities, manifest.clock.then_some(()).and(clock))?;
            let ev_val = json_to_starlark(event, module.heap());
            let ctx_val = json_to_starlark(&ctx_json, module.heap());
            let res = eval
                .eval_function(run_fn, &[ev_val, ctx_val], &[])
                .map_err(|e| ScriptError::Eval {
                    file: file.to_string(),
                    message: e.to_string(),
                })?;
            let actions = decode_actions(file, res)?;
            enforce_writes(file, &manifest, &actions)?;
            Ok(actions)
        })
    }

    /// Evaluate a deterministic scheduled automation at `now` and probe forward
    /// up to `horizon_hours` to locate up to `max_transitions` exact (1-second
    /// precision) future state changes via coarse stepping + binary search.
    #[allow(clippy::too_many_arguments)]
    pub fn plan_schedule(
        file: &str,
        source: &str,
        entities: &BTreeMap<String, EntityView>,
        now: DateTime<Utc>,
        lat: f64,
        lon: f64,
        horizon_hours: i64,
        max_transitions: usize,
    ) -> Result<PlannedSchedule, ScriptError> {
        let ast = Self::parse_module(file, source)?;
        let globals = make_globals();
        let entities_json = serde_json::to_value(entities).map_err(|e| ScriptError::Eval {
            file: file.to_string(),
            message: e.to_string(),
        })?;

        Module::with_temp_heap(|module| {
            let mut eval = prepare_evaluator(&module, file)?;
            let (manifest, run_fn) = load_automation(file, ast, &globals, &module, &mut eval)?;

            let e_val = json_to_starlark(&entities_json, module.heap());
            let k_entities = module.heap().alloc("entities");
            let k_clock = module.heap().alloc("clock");

            let mut eval_at = |ts: i64| -> Result<Vec<ScriptAction>, ScriptError> {
                let dt = DateTime::<Utc>::from_timestamp(ts, 0).unwrap_or(now);
                let clock_json = serde_json::to_value(build_clock(dt, lat, lon)).map_err(|e| {
                    ScriptError::Eval {
                        file: file.to_string(),
                        message: e.to_string(),
                    }
                })?;
                let c_val = json_to_starlark(&clock_json, module.heap());
                let ctx_val = module
                    .heap()
                    .alloc(AllocDict([(k_entities, e_val), (k_clock, c_val)]));
                let res =
                    eval.eval_function(run_fn, &[ctx_val], &[])
                        .map_err(|e| ScriptError::Eval {
                            file: file.to_string(),
                            message: e.to_string(),
                        })?;
                let actions = decode_actions(file, res)?;
                enforce_writes(file, &manifest, &actions)?;
                Ok(actions)
            };

            let start_ts = now.timestamp();
            let end_ts = start_ts + horizon_hours.max(1) * 3600;
            let current_actions = eval_at(start_ts)?;
            let mut prev_state = schedule_state_map(&current_actions);
            let mut prev_ts = start_ts;

            let step_secs: i64 = 5 * 60;
            let mut upcoming = Vec::new();
            let mut probe_ts = start_ts + step_secs;

            while prev_ts < end_ts && upcoming.len() < max_transitions {
                let sample_ts = probe_ts.min(end_ts);
                let sample_actions = eval_at(sample_ts)?;
                let sample_state = schedule_state_map(&sample_actions);

                if sample_state != prev_state {
                    // Binary search (lo, hi] for the exact second where output flips.
                    let mut lo = prev_ts;
                    let mut hi = sample_ts;
                    let mut hi_actions = sample_actions;
                    let mut hi_state = sample_state;

                    while hi - lo > 1 {
                        let mid = lo + (hi - lo) / 2;
                        let mid_actions = eval_at(mid)?;
                        let mid_state = schedule_state_map(&mid_actions);
                        if mid_state != prev_state {
                            hi = mid;
                            hi_actions = mid_actions;
                            hi_state = mid_state;
                        } else {
                            lo = mid;
                        }
                    }

                    let changes = diff_schedule_changes(&prev_state, &hi_actions);
                    if !changes.is_empty()
                        && let Some(at) = DateTime::<Utc>::from_timestamp(hi, 0)
                    {
                        upcoming.push(ScheduledTransition { at, changes });
                    }
                    prev_state = hi_state;
                    prev_ts = hi;
                    probe_ts = hi + step_secs;
                } else {
                    prev_ts = sample_ts;
                    probe_ts = sample_ts + step_secs;
                }
            }

            Ok(PlannedSchedule {
                current: current_actions,
                upcoming,
            })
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
                let delay_ms = match obj.get("delay_ms") {
                    None | Some(serde_json::Value::Null) => None,
                    Some(v) => {
                        let ms = v.as_u64().ok_or_else(|| {
                            parse_err(format!("delay_ms must be a non-negative integer, got {v}"))
                        })?;
                        if ms > MAX_INTENT_DELAY_MS {
                            return Err(parse_err(format!(
                                "delay_ms {ms} exceeds maximum ({MAX_INTENT_DELAY_MS})"
                            )));
                        }
                        (ms > 0).then_some(ms)
                    }
                };
                actions.push(ScriptAction::Intent {
                    entity_id: get_str("entity_id")?,
                    desired,
                    reason: get_str("reason")?,
                    delay_ms,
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
                | DashboardWidget::Entity { entity_id, .. }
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
                DashboardWidget::ActionButton { action, .. } => {
                    if action.trim().is_empty() {
                        return Err(ScriptError::ReturnShape {
                            file: file.to_string(),
                            message: "action_button requires a non-empty action name".to_string(),
                        });
                    }
                }
                DashboardWidget::TriggerButton {
                    entity_id, action, ..
                } => {
                    let Some(spec) = config.entities.get(entity_id) else {
                        return Err(ScriptError::ReturnShape {
                            file: file.to_string(),
                            message: format!(
                                "trigger_button references unknown entity '{entity_id}'"
                            ),
                        });
                    };
                    if let Some(binding) = spec.traits.get(&domus_core::TraitKind::TriggerOnly)
                        && let Some(act) = action
                        && !binding.actions.is_empty()
                        && !binding.actions.contains_key(act)
                    {
                        return Err(ScriptError::ReturnShape {
                            file: file.to_string(),
                            message: format!(
                                "trigger_button references unknown action '{act}' on '{entity_id}'"
                            ),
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

    let mut manifests: BTreeMap<String, AutomationManifest> = BTreeMap::new();
    for auto in &config.automations {
        match ScriptEngine::inspect_automation(&auto.path, &auto.source) {
            Ok(m) => {
                manifests.insert(auto.name.clone(), m);
            }
            Err(e) => errors.push(e.to_string()),
        }
    }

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
        let exp = state.expire_leases(ts, trace_id);
        for exp_ev in &exp.events {
            if let EventPayload::LeaseExpired {
                entity_id, owner, ..
            } = &exp_ev.payload
                && let Ok(ev_json) = serde_json::to_value(&exp_ev.payload)
            {
                for auto in &config.automations {
                    let Some(m) = manifests.get(&auto.name) else {
                        continue;
                    };
                    if !m.matches_lease_expired(entity_id, owner) {
                        continue;
                    }
                    let scoped = state.scoped_entities(&m.reads, ts);
                    let clock = m.clock.then_some((ts, lat, lon));
                    match ScriptEngine::eval_triggered_automation(
                        &auto.path,
                        &auto.source,
                        &ev_json,
                        &scoped,
                        clock,
                    ) {
                        Ok(list) => apply_sim_actions(
                            &mut state,
                            &auto.name,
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
        match step {
            Step::Event(ev) => match &ev.payload {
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
                    for auto in &config.automations {
                        let Some(m) = manifests.get(&auto.name) else {
                            continue;
                        };
                        if !m.is_state_driven() || !m.reads_entity(entity_id) {
                            continue;
                        }
                        let scoped = state.scoped_entities(&m.reads, ts);
                        let clock = m.clock.then_some((ts, lat, lon));
                        match ScriptEngine::eval_state_automation(
                            &auto.path,
                            &auto.source,
                            &scoped,
                            clock,
                        ) {
                            Ok(list) => apply_sim_actions(
                                &mut state,
                                &auto.name,
                                list,
                                ts,
                                trace_id,
                                &mut actions,
                            ),
                            Err(e) => errors.push(e.to_string()),
                        }
                    }
                }
                EventPayload::ButtonPressed { entity_id, .. } => {
                    if let Ok(ev_json) = serde_json::to_value(&ev.payload) {
                        for auto in &config.automations {
                            let Some(m) = manifests.get(&auto.name) else {
                                continue;
                            };
                            if !m.matches_button(entity_id) {
                                continue;
                            }
                            let scoped = state.scoped_entities(&m.reads, ts);
                            let clock = m.clock.then_some((ts, lat, lon));
                            match ScriptEngine::eval_triggered_automation(
                                &auto.path,
                                &auto.source,
                                &ev_json,
                                &scoped,
                                clock,
                            ) {
                                Ok(list) => apply_sim_actions(
                                    &mut state,
                                    &auto.name,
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
                }
                EventPayload::LeaseReleased {
                    entity_id, owner, ..
                } => {
                    let _ = state.release_lease(entity_id, owner, ts, trace_id);
                }
                _ => {}
            },
            Step::Tick(t) => {
                for auto in &config.automations {
                    let Some(m) = manifests.get(&auto.name) else {
                        continue;
                    };
                    if !m.is_state_driven() {
                        continue;
                    }
                    let scoped = state.scoped_entities(&m.reads, t);
                    let clock = m.clock.then_some((t, lat, lon));
                    match ScriptEngine::eval_state_automation(
                        &auto.path,
                        &auto.source,
                        &scoped,
                        clock,
                    ) {
                        Ok(list) => apply_sim_actions(
                            &mut state,
                            &auto.name,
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
                delay_ms,
            } => {
                let effective_ts = match delay_ms {
                    Some(ms) if ms > 0 => ts + Duration::milliseconds(ms as i64),
                    _ => ts,
                };
                let m = state.apply_lease_request(
                    &entity_id,
                    format!("auto:{auto_name}"),
                    LeasePriority::Automation,
                    desired,
                    reason.clone(),
                    None,
                    effective_ts,
                    trace_id,
                );
                for (eid, drv, val) in m.commands {
                    out.push(SimulatedAction {
                        timestamp: ts,
                        automation: auto_name.to_string(),
                        entity_id: eid,
                        driver: Some(drv),
                        desired: Some(val),
                        description: reason.clone(),
                    });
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
                        entity_id: eid,
                        driver: Some(drv),
                        desired: Some(val),
                        description: format!("lease {owner}: {reason}"),
                    });
                }
            }
            ScriptAction::ReleaseLease { entity_id, owner } => {
                let _ = state.release_lease(&entity_id, &owner, ts, trace_id);
                out.push(SimulatedAction {
                    timestamp: ts,
                    automation: auto_name.to_string(),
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
                    entity_id: String::new(),
                    driver: None,
                    desired: None,
                    description: format!("alert [{severity}] {title}: {message}"),
                });
            }
        }
    }
}

fn schedule_state_map(actions: &[ScriptAction]) -> BTreeMap<(String, TraitKind), TraitValue> {
    let mut map = BTreeMap::new();
    for act in actions {
        match act {
            ScriptAction::Intent {
                entity_id, desired, ..
            }
            | ScriptAction::AcquireLease {
                entity_id, desired, ..
            } => {
                map.insert((entity_id.clone(), desired.kind()), desired.clone());
            }
            ScriptAction::ReleaseLease { .. } | ScriptAction::Alert { .. } => {}
        }
    }
    map
}

fn diff_schedule_changes(
    prev: &BTreeMap<(String, TraitKind), TraitValue>,
    next_actions: &[ScriptAction],
) -> Vec<ScheduledChange> {
    let mut out = Vec::new();
    for act in next_actions {
        match act {
            ScriptAction::Intent {
                entity_id,
                desired,
                reason,
                ..
            }
            | ScriptAction::AcquireLease {
                entity_id,
                desired,
                reason,
                ..
            } => {
                if prev.get(&(entity_id.clone(), desired.kind())) != Some(desired) {
                    out.push(ScheduledChange {
                        entity_id: entity_id.clone(),
                        desired: desired.clone(),
                        reason: reason.clone(),
                    });
                }
            }
            ScriptAction::ReleaseLease { .. } | ScriptAction::Alert { .. } => {}
        }
    }
    out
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
        let cfg = DomusConfig::load_dir(&demo).unwrap();
        let noon_seattle_utc = Utc.with_ymd_and_hms(2026, 6, 21, 20, 10, 0).unwrap();
        let midnight_seattle_utc = Utc.with_ymd_and_hms(2026, 6, 21, 8, 0, 0).unwrap();

        ScriptEngine::validate_config(&cfg, noon_seattle_utc).unwrap();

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

    #[test]
    fn evaluates_action_automation_and_enforces_reads_writes_clock() {
        let src = r#"
def run(event, ctx):
    target = event["args"].get("input", "")
    if target != "ps5":
        return []
    steps = [
        trigger("living_room.avstar", "input_1", reason = "select ps5"),
        trigger("living_room.tv", "hdmi_3", delay_ms = 250),
    ]
    if media_state(ctx, "living_room.tv") != "playing":
        steps.append(trigger("living_room.tv", "power_on", delay_ms = 500))
        steps.append(trigger("living_room.tv", "hdmi_3", after_secs = 8))
    return steps

automation(
    on = [action("select_input")],
    reads = ["living_room.tv"],
    writes = ["living_room.avstar", "living_room.tv"],
    run = run,
)
"#;
        let manifest = ScriptEngine::inspect_automation("media.star", src).unwrap();
        assert!(manifest.matches_action("select_input"));
        assert!(!manifest.matches_action("other"));
        assert_eq!(manifest.reads, vec!["living_room.tv"]);
        assert_eq!(
            manifest.writes,
            vec!["living_room.avstar", "living_room.tv"]
        );
        assert!(!manifest.clock);

        let now = Utc.with_ymd_and_hms(2026, 6, 21, 20, 0, 0).unwrap();
        let mut entities = BTreeMap::new();
        entities.insert(
            "living_room.tv".to_string(),
            EntityView {
                id: "living_room.tv".into(),
                name: "TV".into(),
                room: "living_room".into(),
                tags: vec![],
                declared_traits: vec![TraitKind::MediaPlayer, TraitKind::TriggerOnly],
                observed: BTreeMap::new(),
                active_leases: vec![],
                matter_expose: false,
                is_virtual: false,
                trait_meta: BTreeMap::new(),
                automation_wants: BTreeMap::new(),
                next_scheduled: None,
                schedule_readers: vec![],
                schedule_upcoming: vec![],
                trigger_actions: vec![],
            },
        );
        let ev = serde_json::json!({
            "type": "action",
            "action": "select_input",
            "args": { "input": "ps5" },
        });
        let actions =
            ScriptEngine::eval_triggered_automation("media.star", src, &ev, &entities, None)
                .unwrap();
        assert_eq!(actions.len(), 4);
        assert_eq!(
            actions[0],
            ScriptAction::Intent {
                entity_id: "living_room.avstar".into(),
                desired: TraitValue::TriggerOnly {
                    action: Some("input_1".into()),
                },
                reason: "select ps5".into(),
                delay_ms: None,
            }
        );
        assert_eq!(
            actions[3],
            ScriptAction::Intent {
                entity_id: "living_room.tv".into(),
                desired: TraitValue::TriggerOnly {
                    action: Some("hdmi_3".into()),
                },
                reason: "trigger".into(),
                delay_ms: Some(8000),
            }
        );

        // Enforces declared reads: reading an undeclared entity errors.
        let bad_read = r#"
def run(ctx):
    return [intent("living_room.tv", power = is_on(ctx, "secret.door"))]
automation(reads = [], writes = ["living_room.tv"], run = run)
"#;
        let err =
            ScriptEngine::eval_state_automation("bad_read.star", bad_read, &BTreeMap::new(), None)
                .unwrap_err();
        assert!(err.to_string().contains("declared reads"), "got: {err}");

        // Enforces declared writes: emitting an intent for an undeclared entity errors.
        let bad_write = r#"
def run(ctx):
    return [intent("secret.lock", power = False)]
automation(reads = [], writes = ["living_room.tv"], run = run)
"#;
        let err = ScriptEngine::eval_state_automation(
            "bad_write.star",
            bad_write,
            &BTreeMap::new(),
            None,
        )
        .unwrap_err();
        assert!(err.to_string().contains("declared writes"), "got: {err}");

        // Enforces declared clock: reading ctx["clock"] without clock = True errors.
        let bad_clock = r#"
def run(ctx):
    _ = ctx["clock"]["now"]
    return []
automation(reads = [], writes = [], run = run)
"#;
        let err = ScriptEngine::eval_state_automation(
            "bad_clock.star",
            bad_clock,
            &BTreeMap::new(),
            Some((now, 47.6, -122.3)),
        )
        .unwrap_err();
        assert!(err.to_string().contains("clock"), "got: {err}");
    }

    #[test]
    fn evaluates_dashboard_grid_action_and_trigger_buttons() {
        let src = r#"
def dashboard(world):
    return page("Media Center", [
        section("Inputs", [
            action_button("PS5", "select_input", {"input": "ps5"}),
            trigger_button("Power", "living_room.tv", "power_on"),
        ], layout = "grid", columns = 5),
    ])
"#;
        let snap = EntitySnapshot {
            entities: BTreeMap::new(),
            rooms: BTreeMap::new(),
            groups: BTreeMap::new(),
        };
        let page = ScriptEngine::eval_dashboard("media.star", src, &snap).unwrap();
        assert_eq!(page.id, "media_center");
        assert_eq!(page.sections.len(), 1);
        assert_eq!(page.sections[0].layout.as_deref(), Some("grid"));
        assert_eq!(page.sections[0].columns, Some(5));
        assert_eq!(page.sections[0].widgets.len(), 2);
        assert!(matches!(
            &page.sections[0].widgets[0],
            DashboardWidget::ActionButton { label, action, args }
                if label == "PS5" && action == "select_input" && args.get("input") == Some(&serde_json::json!("ps5"))
        ));
        assert!(matches!(
            &page.sections[0].widgets[1],
            DashboardWidget::TriggerButton { label, entity_id, action }
                if label == "Power" && entity_id == "living_room.tv" && action.as_deref() == Some("power_on")
        ));
    }

    #[test]
    fn plans_exact_schedule_transitions_and_tracks_reads() {
        let demo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/demo-home");
        let cfg = DomusConfig::load_dir(&demo).unwrap();
        let grow = cfg
            .automations
            .iter()
            .find(|a| a.name == "grow_lights")
            .unwrap();
        let manifest = ScriptEngine::inspect_automation(&grow.path, &grow.source).unwrap();
        assert!(manifest.is_deterministic_schedule(&cfg));
        assert_eq!(manifest.reads, vec!["living_room.grow_light_daily_hours"]);

        let morning_utc = Utc.with_ymd_and_hms(2026, 6, 21, 15, 0, 0).unwrap();
        let mut state = KernelState::new(cfg.clone());
        let mut overrides = BTreeMap::new();
        overrides.insert(
            (
                "living_room.grow_light_daily_hours".into(),
                TraitKind::Number,
            ),
            TraitValue::Number { value: 6.0 },
        );
        state.seed_virtual_defaults(&overrides, morning_utc);
        let scoped = state.scoped_entities(&manifest.reads, morning_utc);

        let PlannedSchedule { current, upcoming } = ScriptEngine::plan_schedule(
            &grow.path,
            &grow.source,
            &scoped,
            morning_utc,
            cfg.location.latitude,
            cfg.location.longitude,
            48,
            4,
        )
        .unwrap();

        // Morning (8 AM PDT) is before the 6h solar-noon window -> currently off.
        assert_eq!(current.len(), 2);
        assert!(upcoming.len() >= 2);
        assert_eq!(upcoming[0].changes.len(), 2);
        assert!(
            upcoming[0]
                .changes
                .iter()
                .all(|c| c.desired == TraitValue::Switchable { on: true })
        );
        assert_eq!(upcoming[1].changes.len(), 2);
        assert!(
            upcoming[1]
                .changes
                .iter()
                .all(|c| c.desired == TraitValue::Switchable { on: false })
        );
        let span_secs = (upcoming[1].at - upcoming[0].at).num_seconds();
        assert!(
            (span_secs - 6 * 3600).abs() <= 2,
            "expected ~6h window, got {span_secs}s"
        );

        // Regression test: December apparent solar days exceed 24h by ~28s;
        // probing across local solar midnight must never produce a bogus flash.
        let dec_evening_utc = DateTime::parse_from_rfc3339("2026-12-05T02:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let dec_plan = ScriptEngine::plan_schedule(
            &grow.path,
            &grow.source,
            &scoped,
            dec_evening_utc,
            cfg.location.latitude,
            cfg.location.longitude,
            24,
            4,
        )
        .unwrap();
        assert!(dec_plan.upcoming.len() >= 2);
        let dec_span = (dec_plan.upcoming[1].at - dec_plan.upcoming[0].at).num_seconds();
        assert!(
            (dec_span - 6 * 3600).abs() <= 2,
            "expected ~6h window across December solar midnight, got {dec_span}s (first={})",
            dec_plan.upcoming[0].at
        );
    }
}
