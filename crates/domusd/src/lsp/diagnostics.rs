use std::collections::HashSet;
use std::sync::LazyLock;

use domus_core::DomusConfig;
use domus_core::config::{RootFile, TopologyFragment};
use starlark::analysis::AstModuleLint;
use starlark::syntax::{AstModule, Dialect};
use toml_edit::DocumentMut;

use super::text::{
    byte_span_to_range, extract_first_string_arg, find_quoted_literal, find_value_occurrence,
    first_line_range, line_byte_range, strip_starlark_comment,
};
use super::{LspDiagnostic, LspPosition, LspRange};

static KNOWN_STARLARK_GLOBALS: LazyLock<HashSet<String>> =
    LazyLock::new(|| domus_starlark::global_names().into_iter().collect());

pub fn compute_diagnostics(rel_path: &str, text: &str, cfg: &DomusConfig) -> Vec<LspDiagnostic> {
    if rel_path.ends_with(".star") {
        diagnose_starlark(rel_path, text, cfg)
    } else if rel_path.ends_with(".toml") {
        diagnose_toml(rel_path, text, cfg)
    } else {
        Vec::new()
    }
}

fn diagnose_starlark(rel_path: &str, text: &str, cfg: &DomusConfig) -> Vec<LspDiagnostic> {
    let mut diags = Vec::new();
    // Static AST parsing + linting only (never execute arbitrary unsaved
    // Starlark on every keystroke; full evaluation & 24h simulation run on
    // Admin-only PUT /api/v1/config/file).
    let ast = match AstModule::parse(rel_path, text.to_string(), &Dialect::Standard) {
        Ok(ast) => ast,
        Err(err) => {
            let range = err
                .span()
                .map(|sp| resolved_span_to_lsp_range(text, sp.resolve_span()))
                .unwrap_or_else(|| first_line_range(text));
            diags.push(LspDiagnostic {
                range,
                severity: 1,
                source: "domusd-starlark",
                message: err.to_string(),
            });
            return diags;
        }
    };

    // Built-in static Starlark linter (unreachable code, missing names, etc.)
    // Uses the exact runtime globals (Standard library + domus_builtins) so
    // `None`, `True`, `False`, `len`, etc. and all DSL helpers stay in sync.
    const ENTRYPOINT_PARAMS: &[&str] = &[
        "Unused argument `world`",
        "Unused argument `ctx`",
        "Unused argument `event`",
    ];
    for lint in ast.lint(Some(&KNOWN_STARLARK_GLOBALS)) {
        if ENTRYPOINT_PARAMS.contains(&lint.problem.as_str()) {
            continue;
        }
        let range = resolved_span_to_lsp_range(text, lint.location.resolve_span());
        diags.push(LspDiagnostic {
            range,
            severity: 2,
            source: "domusd-starlark",
            message: lint.problem,
        });
    }

    let is_dashboard = rel_path.starts_with("dashboards/");
    if is_dashboard {
        if !text.contains("def dashboard(") {
            diags.push(LspDiagnostic {
                range: first_line_range(text),
                severity: 2,
                source: "domusd-starlark",
                message: "Dashboard files must define `def dashboard(world):`".to_string(),
            });
        }
    } else if !text.contains("automation(") {
        diags.push(LspDiagnostic {
            range: first_line_range(text),
            severity: 2,
            source: "domusd-starlark",
            message: "Automation must register itself with `automation(reads=[...], writes=[...], on=[...], clock=..., run=...)`".to_string(),
        });
    }

    // Check referenced entity / room / scene string arguments in DSL calls.
    check_starlark_dsl_refs(text, cfg, &mut diags);
    diags
}

fn resolved_span_to_lsp_range(text: &str, span: starlark::codemap::ResolvedSpan) -> LspRange {
    let start_line = span.begin.line as u32;
    let end_line = span.end.line as u32;
    let start_char = char_col_to_utf16(
        text.lines().nth(span.begin.line).unwrap_or(""),
        span.begin.column,
    );
    let mut end_char = char_col_to_utf16(
        text.lines().nth(span.end.line).unwrap_or(""),
        span.end.column,
    );
    if start_line == end_line && end_char <= start_char {
        end_char = start_char + 1;
    }
    LspRange {
        start: LspPosition {
            line: start_line,
            character: start_char,
        },
        end: LspPosition {
            line: end_line,
            character: end_char,
        },
    }
}

fn char_col_to_utf16(line: &str, char_col: usize) -> u32 {
    line.chars()
        .take(char_col)
        .map(|c| c.len_utf16() as u32)
        .sum()
}

fn check_starlark_dsl_refs(text: &str, cfg: &DomusConfig, diags: &mut Vec<LspDiagnostic>) {
    const ENTITY_CALLS: &[&str] = &[
        "button(",
        "lease_expired(",
        "intent(",
        "trigger(",
        "acquire_lease(",
        "release_lease(",
        "has_lease(",
        "is_on(",
        "number(",
        "select(",
        "brightness(",
        "color_temp(",
        "contact_open(",
        "media_state(",
        "entity_state(",
        "entity(",
        "toggle(",
        "dimmer(",
        "metric_card(",
        "media_card(",
        "climate_card(",
        "trigger_button(",
    ];
    for (line_idx, line) in text.lines().enumerate() {
        let code = strip_starlark_comment(line);
        for call in ENTITY_CALLS {
            let mut search_from = 0;
            while let Some(rel) = code[search_from..].find(call) {
                let abs = search_from + rel;
                let after = abs + call.len();
                if abs == 0
                    || !code.as_bytes()[abs - 1].is_ascii_alphanumeric()
                        && code.as_bytes()[abs - 1] != b'_'
                {
                    let arg_slice = &code[after..];
                    let target_slice = if matches!(
                        *call,
                        "is_on("
                            | "number("
                            | "select("
                            | "brightness("
                            | "color_temp("
                            | "contact_open("
                            | "has_lease("
                            | "media_state("
                            | "entity_state("
                            | "trigger_button("
                    ) {
                        arg_slice
                            .find(',')
                            .map(|c| (after + c + 1, &arg_slice[c + 1..]))
                    } else {
                        Some((after, arg_slice))
                    };
                    if let Some((base_col, slice)) = target_slice
                        && let Some((lit, start_rel, end_rel)) = extract_first_string_arg(slice)
                        && !cfg.entities.contains_key(&lit)
                        && !cfg.groups.contains_key(&lit)
                    {
                        diags.push(LspDiagnostic {
                            range: line_byte_range(
                                line,
                                line_idx as u32,
                                base_col + start_rel,
                                base_col + end_rel,
                            ),
                            severity: 2,
                            source: "domusd-lsp",
                            message: format!("Unknown entity or group '{lit}'"),
                        });
                    }
                }
                search_from = after;
            }
        }
        // Check `room_entities(world, "room")` and `room_card("room", ...)`
        for (call, skip_first) in [("room_entities(", true), ("room_card(", false)] {
            let mut search_from = 0;
            while let Some(rel) = code[search_from..].find(call) {
                let abs = search_from + rel;
                let after = abs + call.len();
                let arg_slice = &code[after..];
                let target_slice = if skip_first {
                    arg_slice
                        .find(',')
                        .map(|c| (after + c + 1, &arg_slice[c + 1..]))
                } else {
                    Some((after, arg_slice))
                };
                if let Some((base_col, slice)) = target_slice
                    && let Some((lit, start_rel, end_rel)) = extract_first_string_arg(slice)
                    && !cfg.rooms.contains_key(&lit)
                {
                    diags.push(LspDiagnostic {
                        range: line_byte_range(
                            line,
                            line_idx as u32,
                            base_col + start_rel,
                            base_col + end_rel,
                        ),
                        severity: 2,
                        source: "domusd-lsp",
                        message: format!("Unknown room '{lit}'"),
                    });
                }
                search_from = after;
            }
        }
        // Check `scene_button("Label", "scene_id")`
        if let Some(pos) = code.find("scene_button(") {
            let after = pos + "scene_button(".len();
            if let Some(comma) = code[after..].find(',') {
                let base_col = after + comma + 1;
                if let Some((lit, start_rel, end_rel)) = extract_first_string_arg(&code[base_col..])
                    && !cfg.scenes.contains_key(&lit)
                {
                    diags.push(LspDiagnostic {
                        range: line_byte_range(
                            line,
                            line_idx as u32,
                            base_col + start_rel,
                            base_col + end_rel,
                        ),
                        severity: 2,
                        source: "domusd-lsp",
                        message: format!("Unknown scene '{lit}'"),
                    });
                }
            }
        }
    }
}

fn diagnose_toml(rel_path: &str, text: &str, cfg: &DomusConfig) -> Vec<LspDiagnostic> {
    let mut diags = Vec::new();
    if let Err(err) = text.parse::<DocumentMut>() {
        let range = err
            .span()
            .map(|sp| byte_span_to_range(text, sp.start, sp.end))
            .unwrap_or_else(|| first_line_range(text));
        diags.push(LspDiagnostic {
            range,
            severity: 1,
            source: "domusd-toml",
            message: err.message().to_string(),
        });
        return diags;
    }

    if rel_path == "domusd.toml" {
        match toml::from_str::<RootFile>(text) {
            Ok(_) => {}
            Err(err) => {
                let range = err
                    .span()
                    .map(|sp| byte_span_to_range(text, sp.start, sp.end))
                    .unwrap_or_else(|| first_line_range(text));
                diags.push(LspDiagnostic {
                    range,
                    severity: 1,
                    source: "domusd-toml",
                    message: err.message().to_string(),
                });
            }
        }
    } else if rel_path.starts_with("topology/") {
        match toml::from_str::<TopologyFragment>(text) {
            Ok(frag) => {
                let mut valid_rooms: HashSet<&str> = cfg.rooms.keys().map(String::as_str).collect();
                for r in frag.rooms.keys() {
                    valid_rooms.insert(r.as_str());
                }
                let mut valid_entities: HashSet<&str> =
                    cfg.entities.keys().map(String::as_str).collect();
                for e in frag.entities.keys() {
                    valid_entities.insert(e.as_str());
                }
                const KNOWN_DRIVERS: &[&str] = &[
                    "lifx",
                    "sonos",
                    "awair",
                    "zigbee2mqtt",
                    "esphome",
                    "lutron_leap",
                    "webos",
                    "tuya",
                    "apple_tv",
                    "nest_sdm",
                    "smarthq",
                    "mock",
                ];

                for (eid, spec) in &frag.entities {
                    if !valid_rooms.contains(spec.room.as_str()) {
                        let range = find_value_occurrence(text, "room", &spec.room)
                            .unwrap_or_else(|| first_line_range(text));
                        diags.push(LspDiagnostic {
                            range,
                            severity: 1,
                            source: "domusd-toml",
                            message: format!(
                                "Entity '{eid}' references unknown room '{}'",
                                spec.room
                            ),
                        });
                    }
                    for (kind, binding) in &spec.traits {
                        if binding.device.trim().is_empty() && binding.actions.is_empty() {
                            let range = find_quoted_literal(text, eid)
                                .unwrap_or_else(|| first_line_range(text));
                            diags.push(LspDiagnostic {
                                range,
                                severity: 1,
                                source: "domusd-toml",
                                message: format!(
                                    "Entity '{eid}' trait '{}' must specify 'device' or 'actions'",
                                    kind.as_str()
                                ),
                            });
                        }
                        if !KNOWN_DRIVERS.contains(&binding.driver.as_str()) {
                            let range = find_value_occurrence(text, "driver", &binding.driver)
                                .unwrap_or_else(|| first_line_range(text));
                            diags.push(LspDiagnostic {
                                range,
                                severity: 2,
                                source: "domusd-toml",
                                message: format!(
                                    "Unrecognized driver '{}' on {eid}.{kind:?}",
                                    binding.driver
                                ),
                            });
                        }
                    }
                }
                for (gid, grp) in &frag.groups {
                    for member in &grp.members {
                        if !valid_entities.contains(member.as_str()) {
                            let range = find_quoted_literal(text, member)
                                .unwrap_or_else(|| first_line_range(text));
                            diags.push(LspDiagnostic {
                                range,
                                severity: 2,
                                source: "domusd-toml",
                                message: format!(
                                    "Group '{gid}' references unknown entity '{member}'"
                                ),
                            });
                        }
                    }
                }
            }
            Err(err) => {
                let range = err
                    .span()
                    .map(|sp| byte_span_to_range(text, sp.start, sp.end))
                    .unwrap_or_else(|| first_line_range(text));
                diags.push(LspDiagnostic {
                    range,
                    severity: 1,
                    source: "domusd-toml",
                    message: err.message().to_string(),
                });
            }
        }
    }

    diags
}
