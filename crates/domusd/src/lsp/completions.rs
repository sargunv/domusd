use std::collections::HashMap;

use domus_core::{DomusConfig, EntityView};
use serde_json::{Value, json};

use super::LspPosition;
use super::docs::{CLOCK_KEYS, KNOWN_DRIVERS, METRIC_NAMES, STARLARK_BUILTINS, TOML_KEY_DOCS};
use super::hover::format_entity_markdown;
use super::text::{enclosing_toml_section, is_inside_quotes, utf16_col_to_byte};

pub(super) fn compute_completions(
    rel_path: &str,
    text: &str,
    pos: LspPosition,
    cfg: &DomusConfig,
    views: &HashMap<String, EntityView>,
) -> Vec<Value> {
    let line = text.lines().nth(pos.line as usize).unwrap_or("");
    let col_bytes = utf16_col_to_byte(line, pos.character);
    let prefix = &line[..col_bytes];

    if rel_path.ends_with(".star") {
        let is_dashboard = rel_path.starts_with("dashboards/");
        if is_inside_quotes(prefix) {
            return starlark_string_completions(prefix, cfg, views);
        }
        let mut items = Vec::new();
        for doc in STARLARK_BUILTINS {
            if is_dashboard
                && !doc.is_dashboard
                && doc.name != "room_entities"
                && doc.name != "param"
            {
                continue;
            }
            if !is_dashboard && doc.is_dashboard {
                continue;
            }
            items.push(json!({
                "label": doc.name,
                "kind": 3, // Function
                "detail": doc.signature,
                "documentation": {
                    "kind": "markdown",
                    "value": format!("{}\n\n```python\n{}\n```", doc.summary, doc.example)
                }
            }));
        }
        if is_dashboard {
            items.push(json!({
                "label": "def dashboard(world):",
                "kind": 15, // Snippet
                "detail": "Dashboard entrypoint",
                "insertText": "def dashboard(world):\n    return page(\"Home\", [\n        \n    ])\n"
            }));
        } else {
            items.push(json!({
                "label": "def schedule(clock, inputs):",
                "kind": 15,
                "detail": "Deterministic time/solar schedule entrypoint (exact timer + UI forecast)",
                "insertText": "def schedule(clock, inputs):\n    return [\n        \n    ]\n"
            }));
            items.push(json!({
                "label": "def reconcile(world, clock):",
                "kind": 15,
                "detail": "Periodic automation reconcile entrypoint",
                "insertText": "def reconcile(world, clock):\n    return [\n        \n    ]\n"
            }));
            items.push(json!({
                "label": "def on_event(event, world, clock):",
                "kind": 15,
                "detail": "Event-driven automation entrypoint",
                "insertText": "def on_event(event, world, clock):\n    return []\n"
            }));
            items.push(json!({
                "label": "def on_action(action, args, world, clock):",
                "kind": 15,
                "detail": "User-invocable Starlark action entrypoint",
                "insertText": "def on_action(action, args, world, clock):\n    return None\n"
            }));
        }
        return items;
    }

    if rel_path.ends_with(".toml") {
        return toml_completions(rel_path, text, pos.line as usize, prefix, cfg, views);
    }

    Vec::new()
}

fn starlark_string_completions(
    prefix: &str,
    cfg: &DomusConfig,
    views: &HashMap<String, EntityView>,
) -> Vec<Value> {
    // `clock["...`
    if prefix.contains("clock[")
        && prefix
            .rfind("clock[")
            .is_some_and(|p| !prefix[p..].contains(']'))
    {
        return CLOCK_KEYS
            .iter()
            .map(|(k, doc)| {
                json!({
                    "label": k,
                    "kind": 10, // Property
                    "detail": "clock field",
                    "documentation": { "kind": "markdown", "value": doc }
                })
            })
            .collect();
    }
    // `input(world, "...` or `input_slider("...` / `input_toggle("...` / `input_select("...`
    if ["input(", "input_slider(", "input_toggle(", "input_select("]
        .iter()
        .any(|fn_pat| {
            prefix
                .rfind(fn_pat)
                .is_some_and(|p| !prefix[p..].contains(')'))
        })
    {
        return cfg
            .inputs
            .iter()
            .map(|(k, spec)| {
                json!({
                    "label": k,
                    "kind": 12, // Value
                    "detail": format!("default = {}", spec.default),
                })
            })
            .collect();
    }
    // `room_entities(world, "...` or `room_card("...`
    if (prefix.contains("room_entities(")
        && !prefix[prefix.rfind("room_entities(").unwrap_or(0)..].contains(')'))
        || (prefix.contains("room_card(")
            && !prefix[prefix.rfind("room_card(").unwrap_or(0)..].contains(','))
    {
        return room_completion_items(cfg);
    }
    // `scene_button("Label", "...`
    if let Some(p) = prefix.rfind("scene_button(")
        && !prefix[p..].contains(')')
        && prefix[p..].contains(',')
    {
        return cfg
            .scenes
            .iter()
            .map(|(id, sc)| {
                json!({
                    "label": id,
                    "kind": 12,
                    "detail": sc.name,
                    "documentation": sc.description.clone().unwrap_or_default(),
                })
            })
            .collect();
    }
    // `metric_card("id", ["...`
    if let Some(p) = prefix.rfind("metric_card(")
        && !prefix[p..].contains(')')
        && prefix[p..].contains('[')
    {
        return METRIC_NAMES
            .iter()
            .map(|(m, doc)| {
                json!({
                    "label": m,
                    "kind": 12,
                    "detail": doc,
                })
            })
            .collect();
    }

    entity_completion_items(cfg, views)
}

fn entity_completion_items(cfg: &DomusConfig, views: &HashMap<String, EntityView>) -> Vec<Value> {
    cfg.entities
        .iter()
        .map(|(id, spec)| {
            let name = spec.name.as_deref().unwrap_or(id);
            let room_name = cfg
                .rooms
                .get(&spec.room)
                .map(|r| r.name.as_str())
                .unwrap_or(&spec.room);
            let traits: Vec<String> = spec.traits.keys().map(|t| format!("{t:?}")).collect();
            let doc = format_entity_markdown(id, spec, cfg, views.get(id));
            json!({
                "label": id,
                "kind": 12, // Value
                "detail": format!("{name} · {room_name} ({})", traits.join(", ")),
                "documentation": { "kind": "markdown", "value": doc }
            })
        })
        .collect()
}

fn room_completion_items(cfg: &DomusConfig) -> Vec<Value> {
    cfg.rooms
        .iter()
        .map(|(id, room)| {
            let count = cfg.entities.values().filter(|e| e.room == *id).count();
            json!({
                "label": id,
                "kind": 12,
                "detail": format!("{} ({count} devices)", room.name),
            })
        })
        .collect()
}

fn toml_completions(
    rel_path: &str,
    text: &str,
    line_idx: usize,
    prefix: &str,
    cfg: &DomusConfig,
    views: &HashMap<String, EntityView>,
) -> Vec<Value> {
    let trimmed = prefix.trim_start();
    // Completing after `.traits.` in table header or dotted key
    if trimmed.contains(".traits.") || trimmed.starts_with("traits.") {
        const TRAITS: &[&str] = &[
            "switchable",
            "dimmable",
            "color_temp",
            "color_rgb",
            "contact_sensor",
            "button",
            "air_quality",
            "media_player",
            "climate",
            "energy_meter",
            "sensor",
            "binary_sensor",
            "trigger_only",
        ];
        return TRAITS
            .iter()
            .map(|t| json!({ "label": t, "kind": 10, "detail": "TraitKind" }))
            .collect();
    }
    if is_inside_quotes(prefix) {
        if let Some((lhs, _)) = prefix.rsplit_once('=') {
            let key = lhs.trim().rsplit('.').next().unwrap_or("");
            match key {
                "room" => return room_completion_items(cfg),
                "driver" => {
                    return KNOWN_DRIVERS
                        .iter()
                        .map(|(d, doc)| json!({ "label": d, "kind": 12, "detail": doc }))
                        .collect();
                }
                "temperature_unit" => {
                    return vec![
                        json!({ "label": "F", "kind": 12, "detail": "Fahrenheit" }),
                        json!({ "label": "C", "kind": 12, "detail": "Celsius" }),
                    ];
                }
                "git_mode" => {
                    return vec![
                        json!({ "label": "embedded", "kind": 12, "detail": "Local Git repo managed by domusd" }),
                        json!({ "label": "remote", "kind": 12, "detail": "External Git repo" }),
                        json!({ "label": "readonly", "kind": 12, "detail": "Disable config writes and commits" }),
                    ];
                }
                "members" => return entity_completion_items(cfg, views),
                _ => {}
            }
        }
        // Inside an array on a `members = [...]` or scene actions line
        if prefix.contains('[') {
            return entity_completion_items(cfg, views);
        }
    }

    // Section headers when typing `[`
    if trimmed.starts_with('[') && !trimmed.contains(']') {
        let headers: &[(&str, &str)] = if rel_path == "domusd.toml" {
            &[
                ("location", "Home latitude/longitude/timezone"),
                ("bridges.lifx", "LIFX local UDP driver configuration"),
                (
                    "bridges.lutron_leap",
                    "Lutron Caséta Smart Bridge LEAP mTLS configuration",
                ),
                (
                    "bridges.zigbee2mqtt",
                    "Zigbee2MQTT MQTT bridge configuration",
                ),
                (
                    "bridges.esphome",
                    "ESPHome node target (array `[[bridges.esphome]]`)",
                ),
                (
                    "bridges.webos",
                    "LG webOS TV target (array `[[bridges.webos]]`)",
                ),
                (
                    "bridges.sonos",
                    "Sonos UPnP speaker target (array `[[bridges.sonos]]`)",
                ),
                (
                    "bridges.awair",
                    "Awair Element target (array `[[bridges.awair]]`)",
                ),
                (
                    "bridges.tuya",
                    "Local Tuya LAN target (array `[[bridges.tuya]]`)",
                ),
                (
                    "bridges.apple_tv",
                    "Native Apple TV LAN target (array `[[bridges.apple_tv]]`)",
                ),
                (
                    "bridges.nest_sdm",
                    "Google Smart Device Management (SDM) Nest thermostat bridge",
                ),
                (
                    "bridges.smarthq",
                    "GE Profile / SmartHQ cloud WebSocket & ERD bridge",
                ),
                (
                    "media_presets",
                    "Friendly `content_id` -> audio stream URI mappings",
                ),
                (
                    "inputs.",
                    "Mutable automation input `[inputs.<key>]` with explicit `default`",
                ),
            ]
        } else {
            &[
                ("rooms.", "Declare a room `[rooms.<room_id>]`"),
                (
                    "entities.",
                    "Declare an entity `[entities.\"<room>.<name>\"]`",
                ),
                ("groups.", "Declare an entity group `[groups.<group_id>]`"),
                ("scenes.", "Declare a scene `[scenes.<scene_id>]`"),
            ]
        };
        return headers
            .iter()
            .map(|(h, doc)| json!({ "label": h, "kind": 9, "detail": doc }))
            .collect();
    }

    // Key completions based on nearest enclosing `[section]`
    let section = enclosing_toml_section(text, line_idx);
    let keys: &[&str] = if section.contains(".traits.") {
        &["driver", "device", "endpoint", "actions"]
    } else if section.starts_with("entities.") {
        &["name", "room", "tags", "matter_expose", "traits"]
    } else if section.starts_with("rooms.") {
        &["name", "floor"]
    } else if section.starts_with("groups.") {
        &["name", "members"]
    } else if section.starts_with("scenes.") {
        &["name", "description", "actions"]
    } else if section.starts_with("inputs.") {
        &["default", "label", "min", "max", "step", "unit", "options"]
    } else if section == "location" {
        &["latitude", "longitude", "timezone"]
    } else if section.starts_with("bridges.") {
        &[
            "id",
            "host",
            "port",
            "hosts",
            "broadcast",
            "mac",
            "client_key",
            "poll_interval_secs",
            "api_key_env",
            "api_key_file",
            "ca_cert_file",
            "client_cert_file",
            "client_key_file",
            "device_id",
            "local_key_env",
            "local_key_file",
            "version",
            "switch_dp",
            "power_dp",
            "power_scale",
            "energy_dp",
            "energy_scale",
        ]
    } else if rel_path == "domusd.toml" {
        &["name", "temperature_unit", "git_mode"]
    } else {
        &["name", "room", "tags", "matter_expose"]
    };

    keys.iter()
        .map(|k| {
            let doc = TOML_KEY_DOCS
                .iter()
                .find(|(dk, _)| dk == k)
                .map(|(_, d)| *d)
                .unwrap_or("");
            json!({
                "label": k,
                "kind": 10, // Property
                "detail": doc,
            })
        })
        .collect()
}
