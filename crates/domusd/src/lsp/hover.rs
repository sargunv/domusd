use std::collections::HashMap;

use domus_core::{DomusConfig, EntityView};
use serde_json::{Value, json};

use super::docs::{CLOCK_KEYS, STARLARK_BUILTINS, TOML_KEY_DOCS};
use super::text::{identifier_at, line_byte_range, quoted_literal_at, utf16_col_to_byte};
use super::{LspPosition, LspRange};

pub(super) fn compute_hover(
    rel_path: &str,
    text: &str,
    pos: LspPosition,
    cfg: &DomusConfig,
    views: &HashMap<String, EntityView>,
) -> Option<Value> {
    let line = text.lines().nth(pos.line as usize)?;
    let col_bytes = utf16_col_to_byte(line, pos.character);

    // 1. Check if hovering inside a string literal matching an entity, room, scene, param, or clock key.
    if let Some((lit, start_b, end_b)) = quoted_literal_at(line, col_bytes) {
        let range = line_byte_range(line, pos.line, start_b, end_b);
        if let Some(spec) = cfg.entities.get(&lit) {
            return Some(hover_markdown(
                format_entity_markdown(&lit, spec, cfg, views.get(&lit)),
                range,
            ));
        }
        if let Some(room) = cfg.rooms.get(&lit) {
            let count = cfg.entities.values().filter(|e| e.room == lit).count();
            return Some(hover_markdown(
                format!(
                    "**{}** (`{lit}`)\n\nRoom with {count} declared devices.",
                    room.name
                ),
                range,
            ));
        }
        if let Some(scene) = cfg.scenes.get(&lit) {
            let desc = scene
                .description
                .as_deref()
                .map(|d| format!("\n\n{d}"))
                .unwrap_or_default();
            return Some(hover_markdown(
                format!(
                    "**Scene: {}** (`{lit}`){desc}\n\nTargets {} entries.",
                    scene.name,
                    scene.actions.len()
                ),
                range,
            ));
        }
        if let Some(spec) = cfg.inputs.get(&lit) {
            let mut details = format!("**Input `{lit}`**\n\nDefault: `{}`", spec.default);
            if let (Some(min), Some(max)) = (spec.min, spec.max) {
                details.push_str(&format!(" · range `{min}..{max}`"));
            }
            if let Some(unit) = &spec.unit {
                details.push_str(&format!(" ({unit})"));
            }
            return Some(hover_markdown(details, range));
        }
        if rel_path.ends_with(".star")
            && let Some((_, doc)) = CLOCK_KEYS.iter().find(|(k, _)| *k == lit)
        {
            return Some(hover_markdown(
                format!("**`clock[\"{lit}\"]`**\n\n{doc}"),
                range,
            ));
        }
    }

    // 2. Check identifier at cursor (Starlark builtins or TOML keys)
    let (ident, start_b, end_b) = identifier_at(line, col_bytes)?;
    let range = line_byte_range(line, pos.line, start_b, end_b);

    if rel_path.ends_with(".star") {
        if let Some(doc) = STARLARK_BUILTINS.iter().find(|b| b.name == ident) {
            return Some(hover_markdown(
                format!(
                    "```python\n{}\n```\n\n{}\n\n*Example:* `{}`",
                    doc.signature, doc.summary, doc.example
                ),
                range,
            ));
        }
    } else if rel_path.ends_with(".toml") {
        if let Some((_, doc)) = TOML_KEY_DOCS.iter().find(|(k, _)| *k == ident) {
            return Some(hover_markdown(format!("**`{ident}`**\n\n{doc}"), range));
        }
        if let Some(spec) = cfg.entities.get(&ident) {
            return Some(hover_markdown(
                format_entity_markdown(&ident, spec, cfg, views.get(&ident)),
                range,
            ));
        }
        if let Some(room) = cfg.rooms.get(&ident) {
            return Some(hover_markdown(
                format!("**Room: {}** (`{ident}`)", room.name),
                range,
            ));
        }
    }

    None
}

fn hover_markdown(md: String, range: LspRange) -> Value {
    json!({
        "contents": {
            "kind": "markdown",
            "value": md,
        },
        "range": range,
    })
}

pub(super) fn format_entity_markdown(
    id: &str,
    spec: &domus_core::config::EntitySpec,
    cfg: &DomusConfig,
    view: Option<&EntityView>,
) -> String {
    let name = spec.name.as_deref().unwrap_or(id);
    let room_name = cfg
        .rooms
        .get(&spec.room)
        .map(|r| r.name.as_str())
        .unwrap_or(&spec.room);
    let mut lines = vec![format!("**{name}** (`{id}`)")];
    lines.push(format!("- **Room:** {room_name} (`{}`)", spec.room));
    if !spec.traits.is_empty() {
        let bindings: Vec<String> = spec
            .traits
            .iter()
            .map(|(k, b)| format!("`{k:?}` → `{}` (`{}`)", b.driver, b.device))
            .collect();
        lines.push(format!("- **Traits:** {}", bindings.join(", ")));
    }
    if let Some(v) = view
        && !v.observed.is_empty()
    {
        let obs: Vec<String> = v
            .observed
            .iter()
            .map(|(k, o)| {
                format!(
                    "`{k:?}`: `{}` ({:?})",
                    serde_json::to_string(&o.value).unwrap_or_default(),
                    o.quality
                )
            })
            .collect();
        lines.push(format!("- **Observed:** {}", obs.join("; ")));
    }
    lines.join("\n")
}
