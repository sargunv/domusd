use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use axum::extract::ws::{Message, WebSocket};
use chrono::Utc;
use domus_agent::validate_declarative_rel_path;
use domus_core::config::{RootFile, TopologyFragment};
use domus_core::{DomusConfig, EntityView};
use futures_util::SinkExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use starlark::analysis::AstModuleLint;
use starlark::syntax::{AstModule, Dialect};
use toml_edit::DocumentMut;
use tracing::debug;

use crate::agent_backend::resolve_safe_config_path;
use crate::runtime::KernelRuntime;

const MAX_OPEN_DOCS: usize = 64;
const MAX_DOC_BYTES: usize = 512 * 1024;
const MAX_TOML_FILES_SCAN: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspPosition {
    pub line: u32,
    pub character: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspRange {
    pub start: LspPosition,
    pub end: LspPosition,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspDiagnostic {
    pub range: LspRange,
    pub severity: u8, // 1=Error, 2=Warning, 3=Info, 4=Hint
    pub source: &'static str,
    pub message: String,
}

struct OpenDoc {
    rel_path: String,
    text: String,
}

struct LspSession {
    docs: HashMap<String, OpenDoc>,
    shutdown: bool,
}

impl LspSession {
    fn new() -> Self {
        Self {
            docs: HashMap::new(),
            shutdown: false,
        }
    }
}

/// Handle one authenticated LSP JSON-RPC 2.0 WebSocket session.
pub async fn handle_lsp_ws(mut socket: WebSocket, rt: KernelRuntime) {
    let mut session = LspSession::new();
    while let Some(Ok(msg)) = socket.recv().await {
        match msg {
            Message::Text(text) => {
                let (responses, should_close) =
                    handle_jsonrpc_message(&mut session, &rt, &text).await;
                for resp in responses {
                    if let Ok(payload) = serde_json::to_string(&resp)
                        && socket.send(Message::Text(payload.into())).await.is_err()
                    {
                        return;
                    }
                }
                if should_close {
                    let _ = socket.close().await;
                    break;
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }
}

async fn handle_jsonrpc_message(
    session: &mut LspSession,
    rt: &KernelRuntime,
    raw: &str,
) -> (Vec<Value>, bool) {
    let Ok(msg) = serde_json::from_str::<Value>(raw) else {
        return (Vec::new(), false);
    };
    let id = msg.get("id").cloned();
    let Some(method) = msg.get("method").and_then(Value::as_str) else {
        return (Vec::new(), false);
    };
    let params = msg.get("params").unwrap_or(&Value::Null);

    if method == "exit" {
        return (Vec::new(), true);
    }
    if session.shutdown {
        let out = id
            .map(|req_id| {
                json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "error": { "code": -32600, "message": "server is shutting down" }
                })
            })
            .into_iter()
            .collect();
        return (out, false);
    }

    let responses = match method {
        "initialize" => {
            let result = json!({
                "capabilities": {
                    "textDocumentSync": {
                        "openClose": true,
                        "change": 1
                    },
                    "completionProvider": {
                        "triggerCharacters": [".", "\"", "'", "[", "="]
                    },
                    "hoverProvider": true,
                    "definitionProvider": true
                },
                "serverInfo": {
                    "name": "domusd-lsp",
                    "version": env!("CARGO_PKG_VERSION")
                }
            });
            id.map(|id| jsonrpc_result(id, result))
                .into_iter()
                .collect()
        }
        "shutdown" => {
            session.shutdown = true;
            id.map(|id| jsonrpc_result(id, Value::Null))
                .into_iter()
                .collect()
        }
        "initialized" | "$/cancelRequest" | "$/setTrace" => Vec::new(),
        "textDocument/didOpen" => {
            let uri = params
                .pointer("/textDocument/uri")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let text = params
                .pointer("/textDocument/text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if text.len() > MAX_DOC_BYTES {
                return (Vec::new(), false);
            }
            let Some(rel_path) = uri_to_rel_path(&uri) else {
                return (Vec::new(), false);
            };
            if session.docs.len() >= MAX_OPEN_DOCS && !session.docs.contains_key(&uri) {
                return (Vec::new(), false);
            }
            session.docs.insert(
                uri.clone(),
                OpenDoc {
                    rel_path: rel_path.clone(),
                    text: text.clone(),
                },
            );
            let diags = compute_diagnostics_async(rt, rel_path, text).await;
            vec![publish_diagnostics(&uri, diags)]
        }
        "textDocument/didChange" => {
            let uri = params
                .pointer("/textDocument/uri")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let Some(changes) = params.get("contentChanges").and_then(Value::as_array) else {
                return (Vec::new(), false);
            };
            let Some(last_text) = changes
                .last()
                .and_then(|c| c.get("text"))
                .and_then(Value::as_str)
            else {
                return (Vec::new(), false);
            };
            if last_text.len() > MAX_DOC_BYTES {
                return (Vec::new(), false);
            }
            let rel_path = if let Some(doc) = session.docs.get_mut(&uri) {
                doc.text = last_text.to_string();
                doc.rel_path.clone()
            } else if let Some(rel) = uri_to_rel_path(&uri) {
                if session.docs.len() >= MAX_OPEN_DOCS {
                    return (Vec::new(), false);
                }
                session.docs.insert(
                    uri.clone(),
                    OpenDoc {
                        rel_path: rel.clone(),
                        text: last_text.to_string(),
                    },
                );
                rel
            } else {
                return (Vec::new(), false);
            };
            let diags = compute_diagnostics_async(rt, rel_path, last_text.to_string()).await;
            vec![publish_diagnostics(&uri, diags)]
        }
        "textDocument/didClose" => {
            let uri = params
                .pointer("/textDocument/uri")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            session.docs.remove(&uri);
            vec![publish_diagnostics(&uri, Vec::new())]
        }
        "textDocument/completion" => {
            let Some(req_id) = id else {
                return (Vec::new(), false);
            };
            let Some((uri, pos)) = extract_text_doc_position(params) else {
                return (
                    vec![jsonrpc_result(
                        req_id,
                        json!({ "isIncomplete": false, "items": [] }),
                    )],
                    false,
                );
            };
            let result = if let Some(doc) = session.docs.get(&uri) {
                let (cfg, views) = snapshot_for_lsp(rt).await;
                let items = compute_completions(&doc.rel_path, &doc.text, pos, &cfg, &views);
                json!({ "isIncomplete": false, "items": items })
            } else {
                json!({ "isIncomplete": false, "items": [] })
            };
            vec![jsonrpc_result(req_id, result)]
        }
        "textDocument/hover" => {
            let Some(req_id) = id else {
                return (Vec::new(), false);
            };
            let Some((uri, pos)) = extract_text_doc_position(params) else {
                return (vec![jsonrpc_result(req_id, Value::Null)], false);
            };
            let result = if let Some(doc) = session.docs.get(&uri) {
                let (cfg, views) = snapshot_for_lsp(rt).await;
                compute_hover(&doc.rel_path, &doc.text, pos, &cfg, &views).unwrap_or(Value::Null)
            } else {
                Value::Null
            };
            vec![jsonrpc_result(req_id, result)]
        }
        "textDocument/definition" => {
            let Some(req_id) = id else {
                return (Vec::new(), false);
            };
            let Some((uri, pos)) = extract_text_doc_position(params) else {
                return (vec![jsonrpc_result(req_id, Value::Null)], false);
            };
            let result = if let Some(doc) = session.docs.get(&uri) {
                let Ok(_permit) = rt.lsp_semaphore.acquire().await else {
                    return (vec![jsonrpc_result(req_id, Value::Null)], false);
                };
                let cfg = {
                    let st = rt.state.read().await;
                    st.config.clone()
                };
                let rel_path = doc.rel_path.clone();
                let text = doc.text.clone();
                let config_dir = rt.config_dir.clone();
                let open_toml: HashMap<String, String> = session
                    .docs
                    .values()
                    .filter(|d| d.rel_path.ends_with(".toml"))
                    .map(|d| (d.rel_path.clone(), d.text.clone()))
                    .collect();
                tokio::task::spawn_blocking(move || {
                    compute_definition(&uri, &rel_path, &text, pos, &cfg, &config_dir, &open_toml)
                })
                .await
                .ok()
                .flatten()
                .unwrap_or(Value::Null)
            } else {
                Value::Null
            };
            vec![jsonrpc_result(req_id, result)]
        }
        other => {
            debug!(method = other, "unhandled LSP method");
            id.map(|req_id| {
                json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "error": { "code": -32601, "message": format!("method not supported: {other}") }
                })
            })
            .into_iter()
            .collect()
        }
    };
    (responses, false)
}

fn jsonrpc_result(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn publish_diagnostics(uri: &str, diagnostics: Vec<LspDiagnostic>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "method": "textDocument/publishDiagnostics",
        "params": {
            "uri": uri,
            "diagnostics": diagnostics,
        }
    })
}

fn extract_text_doc_position(params: &Value) -> Option<(String, LspPosition)> {
    let uri = params
        .pointer("/textDocument/uri")
        .and_then(Value::as_str)?
        .to_string();
    let line = params.pointer("/position/line").and_then(Value::as_u64)? as u32;
    let character = params
        .pointer("/position/character")
        .and_then(Value::as_u64)? as u32;
    Some((uri, LspPosition { line, character }))
}

pub fn uri_to_rel_path(uri: &str) -> Option<String> {
    let stripped = uri
        .strip_prefix("file:///")
        .or_else(|| uri.strip_prefix("file://"))
        .unwrap_or(uri);
    let trimmed = stripped.trim_start_matches('/');
    validate_declarative_rel_path(trimmed).ok()?;
    Some(trimmed.to_string())
}

async fn snapshot_for_lsp(rt: &KernelRuntime) -> (DomusConfig, HashMap<String, EntityView>) {
    let st = rt.state.read().await;
    let views = st
        .entity_views(Utc::now())
        .into_iter()
        .map(|v| (v.id.clone(), v))
        .collect();
    (st.config.clone(), views)
}

async fn compute_diagnostics_async(
    rt: &KernelRuntime,
    rel_path: String,
    text: String,
) -> Vec<LspDiagnostic> {
    let Ok(_permit) = rt.lsp_semaphore.acquire().await else {
        return Vec::new();
    };
    let cfg = {
        let st = rt.state.read().await;
        st.config.clone()
    };
    tokio::task::spawn_blocking(move || compute_diagnostics(&rel_path, &text, &cfg))
        .await
        .unwrap_or_default()
}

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
    let known_globals: HashSet<String> = STARLARK_BUILTINS
        .iter()
        .map(|b| b.name.to_string())
        .collect();
    for lint in ast.lint(Some(&known_globals)) {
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
    } else if !text.contains("def reconcile(") && !text.contains("def on_event(") {
        diags.push(LspDiagnostic {
            range: first_line_range(text),
            severity: 2,
            source: "domusd-starlark",
            message: "Automation should define `def reconcile(world, clock):` and/or `def on_event(event, world, clock):`".to_string(),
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
        "intent(",
        "acquire_lease(",
        "release_lease(",
        "has_lease(",
        "is_on(",
        "toggle(",
        "dimmer(",
        "metric_card(",
        "media_card(",
        "climate_card(",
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
                    // Skip `world` first arg for `is_on(world, "...")` and `has_lease(world, "...")`.
                    let arg_slice = &code[after..];
                    let target_slice = if *call == "is_on(" || *call == "has_lease(" {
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
                    "home_assistant",
                    "lifx",
                    "sonos",
                    "awair",
                    "zigbee2mqtt",
                    "esphome",
                    "lutron_leap",
                    "webos",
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

/* ---------------------------------------------------------------------------
 * Completions
 * ------------------------------------------------------------------------- */

struct BuiltinDoc {
    name: &'static str,
    signature: &'static str,
    summary: &'static str,
    example: &'static str,
    is_dashboard: bool,
}

const STARLARK_BUILTINS: &[BuiltinDoc] = &[
    BuiltinDoc {
        name: "intent",
        signature: "intent(entity_id, power=None, brightness_pct=None, kelvin=None, reason=\"automation\")",
        summary: "Declare desired state for an entity during `reconcile(world, clock)`.",
        example: "intent(\"living_room.lamp\", power=True, reason=\"evening schedule\")",
        is_dashboard: false,
    },
    BuiltinDoc {
        name: "acquire_lease",
        signature: "acquire_lease(entity_id, owner, priority=\"automation\", ttl_seconds=None, reason=\"\", power=None, brightness_pct=None, kelvin=None, media_state=None, volume=None)",
        summary: "Acquire a timed or owned override on an entity (e.g., from `on_event`).",
        example: "acquire_lease(\"bedroom.speaker\", \"sleep\", ttl_seconds=3600, media_state=\"playing\", volume=0.2)",
        is_dashboard: false,
    },
    BuiltinDoc {
        name: "release_lease",
        signature: "release_lease(entity_id, owner)",
        summary: "Release a previously acquired override by owner.",
        example: "release_lease(\"bedroom.speaker\", \"sleep\")",
        is_dashboard: false,
    },
    BuiltinDoc {
        name: "is_on",
        signature: "is_on(world, entity_id) -> bool",
        summary: "Return whether an entity's reported `switchable` trait is currently on.",
        example: "if is_on(world, \"living_room.lamp\"):",
        is_dashboard: false,
    },
    BuiltinDoc {
        name: "has_lease",
        signature: "has_lease(world, entity_id, owner) -> bool",
        summary: "Check whether `owner` currently holds an active override on `entity_id`.",
        example: "if has_lease(world, \"kitchen.lights\", \"web:user\"):",
        is_dashboard: false,
    },
    BuiltinDoc {
        name: "room_entities",
        signature: "room_entities(world, room_id) -> list[str]",
        summary: "Return the sorted list of entity IDs declared in `room_id`.",
        example: "for eid in room_entities(world, \"living_room\"):",
        is_dashboard: false,
    },
    BuiltinDoc {
        name: "param",
        signature: "param(world, key, default)",
        summary: "Read a typed parameter from `[params]` in `domusd.toml`, falling back to `default`.",
        example: "hours = param(world, \"grow_light_daily_hours\", 10.0)",
        is_dashboard: false,
    },
    BuiltinDoc {
        name: "duration",
        signature: "duration(seconds=0, minutes=0, hours=0) -> int",
        summary: "Convert seconds/minutes/hours into integer seconds (for `clock[\"now\"]` arithmetic).",
        example: "half = duration(hours=hours / 2.0)",
        is_dashboard: false,
    },
    BuiltinDoc {
        name: "alert",
        signature: "alert(title, message, severity=\"warning\")",
        summary: "Emit an alert event into the kernel event log.",
        example: "alert(\"Door open\", \"Front door open for 15 minutes\", severity=\"info\")",
        is_dashboard: false,
    },
    BuiltinDoc {
        name: "page",
        signature: "page(title, sections)",
        summary: "Root return value of `def dashboard(world):` containing ordered sections/cards.",
        example: "page(\"Home\", [card(\"Living Room\", [dimmer(\"living_room.ceiling\")])])",
        is_dashboard: true,
    },
    BuiltinDoc {
        name: "card",
        signature: "card(title, widgets)",
        summary: "Render a titled card panel of device rows on the dashboard grid.",
        example: "card(\"Living Room\", [dimmer(\"living_room.lamp\"), toggle(\"living_room.fan\")])",
        is_dashboard: true,
    },
    BuiltinDoc {
        name: "section",
        signature: "section(title, widgets, layout=None)",
        summary: "Group widgets into a section (`layout=\"card\"` or `layout=\"header\"`).",
        example: "section(\"Scenes\", [scene_button(\"Evening\", \"evening\")])",
        is_dashboard: true,
    },
    BuiltinDoc {
        name: "toggle",
        signature: "toggle(entity_id, label=None)",
        summary: "Render a switchable device row with live reported state and toggle control.",
        example: "toggle(\"kitchen.under_cabinet\", label=\"Under-cabinet\")",
        is_dashboard: true,
    },
    BuiltinDoc {
        name: "dimmer",
        signature: "dimmer(entity_id, label=None)",
        summary: "Render a dimmable light row with brightness slider and power toggle.",
        example: "dimmer(\"living_room.ceiling\", label=\"Ceiling lights\")",
        is_dashboard: true,
    },
    BuiltinDoc {
        name: "scene_button",
        signature: "scene_button(label, scene)",
        summary: "Render a one-tap scene pill in the Home header bar.",
        example: "scene_button(\"Evening\", \"evening\")",
        is_dashboard: true,
    },
    BuiltinDoc {
        name: "metric_card",
        signature: "metric_card(entity_id, metrics, label=None)",
        summary: "Render live sensor readings (e.g. `[\"co2_ppm\", \"temp_c\", \"humidity_pct\"]`).",
        example: "metric_card(\"living_room.air\", [\"co2_ppm\", \"temp_c\"])",
        is_dashboard: true,
    },
    BuiltinDoc {
        name: "media_card",
        signature: "media_card(entity_id, label=None)",
        summary: "Render a speaker / TV media player row with playback control.",
        example: "media_card(\"living_room.speaker\")",
        is_dashboard: true,
    },
    BuiltinDoc {
        name: "climate_card",
        signature: "climate_card(entity_id, label=None)",
        summary: "Render a thermostat / AC row showing current and target temperature.",
        example: "climate_card(\"bedroom.thermostat\")",
        is_dashboard: true,
    },
    BuiltinDoc {
        name: "room_card",
        signature: "room_card(room_id, title, entity_ids)",
        summary: "Render a room card containing the listed entity IDs.",
        example: "room_card(\"office\", \"Office\", room_entities(world, \"office\"))",
        is_dashboard: true,
    },
    BuiltinDoc {
        name: "status_badge",
        signature: "status_badge(label, entity_id)",
        summary: "Render a compact read-only sensor/contact status row.",
        example: "status_badge(\"Front Door\", \"entry.front_door\")",
        is_dashboard: true,
    },
];

const CLOCK_KEYS: &[(&str, &str)] = &[
    ("now", "Current UTC Unix timestamp in seconds (`int`)."),
    ("iso", "Current UTC timestamp in RFC 3339 format (`str`)."),
    ("year", "Current UTC year (`int`)."),
    ("month", "Current UTC month 1..12 (`int`)."),
    ("day", "Current UTC day of month 1..31 (`int`)."),
    ("hour", "Current UTC hour 0..23 (`int`)."),
    ("minute", "Current UTC minute 0..59 (`int`)."),
    ("weekday", "Day of week, 0 = Monday .. 6 = Sunday (`int`)."),
    (
        "solar_noon",
        "Nearest solar noon Unix timestamp in seconds (`int`).",
    ),
    (
        "sunrise",
        "Nearest sunrise Unix timestamp in seconds (`int | None`).",
    ),
    (
        "sunset",
        "Nearest sunset Unix timestamp in seconds (`int | None`).",
    ),
];

const TOML_KEY_DOCS: &[(&str, &str)] = &[
    ("name", "Human-readable display name (`string`)."),
    (
        "temperature_unit",
        "Display temperature unit: `\"F\"` or `\"C\"` (default `\"C\"`).",
    ),
    (
        "git_mode",
        "Declarative config Git mode: `\"embedded\"`, `\"remote\"`, or `\"readonly\"`.",
    ),
    (
        "latitude",
        "Home latitude in decimal degrees for solar sunrise/sunset/noon calculations.",
    ),
    (
        "longitude",
        "Home longitude in decimal degrees for solar sunrise/sunset/noon calculations.",
    ),
    (
        "timezone",
        "IANA timezone name (e.g. `\"America/Los_Angeles\"`).",
    ),
    (
        "read_only",
        "Shadow mode: when `true`, driver observes state without sending hardware commands.",
    ),
    ("room", "Room ID declared under `[rooms.<id>]`."),
    (
        "tags",
        "Optional list of string tags for grouping or Starlark queries.",
    ),
    (
        "matter_expose",
        "When `true`, expose this entity over the local Matter bridge.",
    ),
    (
        "driver",
        "Driver name: `home_assistant`, `lifx`, `sonos`, `awair`, `zigbee2mqtt`, `esphome`, `lutron_leap`, or `webos`.",
    ),
    (
        "device",
        "Driver-specific external device ID (e.g. HA entity ID, LIFX MAC, Sonos speaker ID).",
    ),
    (
        "poll_interval_secs",
        "Polling interval in seconds for LAN polling drivers (minimum 10s for LIFX).",
    ),
    (
        "hosts",
        "Explicit LAN IPv4 addresses to poll directly via unicast.",
    ),
    (
        "broadcast",
        "Subnet broadcast IPv4 address for LAN discovery (default `255.255.255.255`).",
    ),
    (
        "url",
        "Base HTTP/WebSocket URL for the bridge (e.g. `http://192.168.1.10:8123`).",
    ),
    (
        "token_file",
        "Path to a mounted secret file containing the bridge API token.",
    ),
    (
        "token_env",
        "Environment variable name containing the bridge API token.",
    ),
    (
        "automation_modes",
        "Map of automation stem name -> `\"enforce\"` or `\"shadow\"`.",
    ),
    ("members", "List of entity IDs belonging to this group."),
];

const KNOWN_DRIVERS: &[(&str, &str)] = &[
    (
        "home_assistant",
        "Home Assistant WebSocket & service pass-through bridge",
    ),
    ("lifx", "Native LIFX LAN UDP bulb driver"),
    ("sonos", "Native Sonos UPnP SOAP speaker driver"),
    ("awair", "Native Awair Element Local API air-quality sensor"),
    ("zigbee2mqtt", "Zigbee2MQTT MQTT bridge driver"),
    ("esphome", "ESPHome local HTTP driver"),
    ("lutron_leap", "Lutron Caséta LEAP TLS driver"),
    ("webos", "LG webOS TV LAN driver"),
];

const METRIC_NAMES: &[(&str, &str)] = &[
    ("co2_ppm", "Carbon dioxide concentration (ppm)"),
    (
        "temp_c",
        "Temperature (normalized in °C, rendered in configured unit)",
    ),
    ("humidity_pct", "Relative humidity (%)"),
    ("pm25_ugm3", "Fine particulate matter PM2.5 (µg/m³)"),
    ("voc_ppb", "Volatile organic compounds (ppb)"),
    ("lux", "Ambient illuminance (lx)"),
    ("power_w", "Active electrical power (W)"),
];

fn compute_completions(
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
    // `param(world, "...`
    if prefix.contains("param(") && !prefix[prefix.rfind("param(").unwrap_or(0)..].contains(')') {
        return cfg
            .params
            .iter()
            .map(|(k, v)| {
                json!({
                    "label": k,
                    "kind": 12, // Value
                    "detail": format!("param = {v}"),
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
                (
                    "bridges.home_assistant",
                    "Home Assistant bridge configuration",
                ),
                ("bridges.lifx", "LIFX local UDP driver configuration"),
                (
                    "bridges.sonos",
                    "Sonos UPnP speaker target (array `[[bridges.sonos]]`)",
                ),
                (
                    "bridges.awair",
                    "Awair Element target (array `[[bridges.awair]]`)",
                ),
                (
                    "params",
                    "Typed parameters readable via `param(world, key, default)`",
                ),
                (
                    "automation_modes",
                    "Per-automation `enforce` or `shadow` mode overrides",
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
    let keys: &[&str] = if section.starts_with("entities.") {
        &["name", "room", "tags", "matter_expose", "traits"]
    } else if section.starts_with("rooms.") {
        &["name", "floor"]
    } else if section.starts_with("groups.") {
        &["name", "members"]
    } else if section.starts_with("scenes.") {
        &["name", "description", "actions"]
    } else if section == "location" {
        &["latitude", "longitude", "timezone"]
    } else if section.starts_with("bridges.") {
        &[
            "url",
            "host",
            "hosts",
            "broadcast",
            "read_only",
            "poll_interval_secs",
            "token_file",
            "token_env",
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

/* ---------------------------------------------------------------------------
 * Hover
 * ------------------------------------------------------------------------- */

fn compute_hover(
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
        if let Some(val) = cfg.params.get(&lit) {
            return Some(hover_markdown(
                format!("**Param `{lit}`**\n\nCurrent value: `{val}`"),
                range,
            ));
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

fn format_entity_markdown(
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

/* ---------------------------------------------------------------------------
 * Jump to Definition
 * ------------------------------------------------------------------------- */

fn compute_definition(
    current_uri: &str,
    rel_path: &str,
    text: &str,
    pos: LspPosition,
    cfg: &DomusConfig,
    config_dir: &Path,
    open_toml: &HashMap<String, String>,
) -> Option<Value> {
    let line = text.lines().nth(pos.line as usize)?;
    let col_bytes = utf16_col_to_byte(line, pos.character);

    // 1. String literal -> jump to entity / room / scene / param definition in TOML
    // Build one bounded TOML snapshot per request so disk I/O never repeats.
    if let Some((lit, _, _)) = quoted_literal_at(line, col_bytes) {
        let is_entity = cfg.entities.contains_key(&lit);
        let is_room = cfg.rooms.contains_key(&lit);
        let is_scene = cfg.scenes.contains_key(&lit);
        let is_param = cfg.params.contains_key(&lit);
        if is_entity || is_room || is_scene || is_param {
            let sources = collect_toml_sources(config_dir, open_toml);
            if is_entity && let Some(loc) = find_toml_section_in_sources(&sources, "entities", &lit)
            {
                return Some(loc);
            }
            if is_room && let Some(loc) = find_toml_section_in_sources(&sources, "rooms", &lit) {
                return Some(loc);
            }
            if is_scene && let Some(loc) = find_toml_section_in_sources(&sources, "scenes", &lit) {
                return Some(loc);
            }
            if is_param && let Some(loc) = find_param_in_sources(&sources, &lit) {
                return Some(loc);
            }
        }
    }

    // 2. Local `def <ident>(` jump inside a Starlark file
    if rel_path.ends_with(".star")
        && let Some((ident, _, _)) = identifier_at(line, col_bytes)
    {
        let needle = format!("def {ident}(");
        for (idx, l) in text.lines().enumerate() {
            if let Some(col) = l.find(&needle) {
                let name_start = col + 4;
                let range = line_byte_range(l, idx as u32, name_start, name_start + ident.len());
                return Some(json!({ "uri": current_uri, "range": range }));
            }
        }
    }

    None
}

fn find_toml_section_in_sources(
    sources: &[(String, String)],
    table: &str,
    key: &str,
) -> Option<Value> {
    let quoted_hdr = format!("[{table}.\"{key}\"]");
    let bare_hdr = format!("[{table}.{key}]");
    for (rel, content) in sources {
        for (idx, line) in content.lines().enumerate() {
            let t = line.split('#').next().unwrap_or(line).trim();
            if t == quoted_hdr
                || t == bare_hdr
                || t.starts_with(&format!("[{table}.\"{key}\"."))
                || t.starts_with(&format!("[{table}.{key}."))
            {
                let start = line.find('[').unwrap_or(0);
                let range = line_byte_range(line, idx as u32, start, line.len());
                return Some(json!({
                    "uri": format!("file:///{rel}"),
                    "range": range,
                }));
            }
        }
    }
    None
}

fn find_param_in_sources(sources: &[(String, String)], key: &str) -> Option<Value> {
    for (rel, content) in sources {
        if rel != "domusd.toml" {
            continue;
        }
        let mut in_params = false;
        for (idx, line) in content.lines().enumerate() {
            let t = line.split('#').next().unwrap_or(line).trim();
            if t.starts_with('[') {
                in_params = t == "[params]";
                continue;
            }
            if in_params
                && let Some((lhs, _)) = t.split_once('=')
                && lhs.trim().trim_matches('"') == key
            {
                let start = line.find(key).unwrap_or(0);
                let range = line_byte_range(line, idx as u32, start, start + key.len());
                return Some(json!({
                    "uri": format!("file:///{rel}"),
                    "range": range,
                }));
            }
        }
    }
    None
}

fn collect_toml_sources(
    config_dir: &Path,
    open_toml: &HashMap<String, String>,
) -> Vec<(String, String)> {
    let mut by_rel: HashMap<String, String> = HashMap::new();
    // Disk files first (strictly regular non-symlink declarative TOML files, bounded)
    let mut rels = vec!["domusd.toml".to_string()];
    let topo = config_dir.join("topology");
    if let Ok(meta) = fs::symlink_metadata(&topo)
        && meta.file_type().is_dir()
        && let Ok(rd) = fs::read_dir(&topo)
    {
        for entry in rd.flatten() {
            if rels.len() >= MAX_TOML_FILES_SCAN {
                break;
            }
            let p = entry.path();
            if fs::symlink_metadata(&p)
                .is_ok_and(|m| m.file_type().is_file() && m.len() <= MAX_DOC_BYTES as u64)
                && p.extension().is_some_and(|e| e == "toml")
                && let Some(name) = p.file_name().and_then(|n| n.to_str())
            {
                rels.push(format!("topology/{name}"));
            }
        }
    }
    for rel in rels {
        if open_toml.contains_key(&rel) {
            continue;
        }
        if let Ok(safe) = validate_declarative_rel_path(&rel)
            && let Ok(full) = resolve_safe_config_path(config_dir, &safe)
            && fs::symlink_metadata(&full)
                .is_ok_and(|m| m.file_type().is_file() && m.len() <= MAX_DOC_BYTES as u64)
            && let Ok(content) = fs::read_to_string(&full)
        {
            by_rel.insert(rel, content);
        }
    }
    // Overlay unsaved open editor buffers
    for (rel, text) in open_toml {
        by_rel.insert(rel.clone(), text.clone());
    }
    let mut out: Vec<(String, String)> = by_rel.into_iter().collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/* ---------------------------------------------------------------------------
 * Text & span helpers
 * ------------------------------------------------------------------------- */

fn first_line_range(text: &str) -> LspRange {
    let first_len = text
        .lines()
        .next()
        .map(|l| l.encode_utf16().count() as u32)
        .unwrap_or(1)
        .max(1);
    LspRange {
        start: LspPosition {
            line: 0,
            character: 0,
        },
        end: LspPosition {
            line: 0,
            character: first_len,
        },
    }
}

fn byte_span_to_range(text: &str, start_byte: usize, end_byte: usize) -> LspRange {
    let start_b = start_byte.min(text.len());
    let end_b = end_byte.max(start_b).min(text.len());
    let start = byte_offset_to_pos(text, start_b);
    let mut end = byte_offset_to_pos(text, end_b);
    if end == start {
        end.character += 1;
    }
    LspRange { start, end }
}

fn byte_offset_to_pos(text: &str, byte_offset: usize) -> LspPosition {
    let mut clamped = byte_offset.min(text.len());
    while clamped > 0 && !text.is_char_boundary(clamped) {
        clamped -= 1;
    }
    let prefix = &text[..clamped];
    let line = prefix.bytes().filter(|&b| b == b'\n').count() as u32;
    let line_start = prefix.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let character = text[line_start..clamped].encode_utf16().count() as u32;
    LspPosition { line, character }
}

fn utf16_col_to_byte(line: &str, col: u32) -> usize {
    let mut units = 0u32;
    for (idx, ch) in line.char_indices() {
        if units >= col {
            return idx;
        }
        units += ch.len_utf16() as u32;
    }
    line.len()
}

fn line_byte_range(line: &str, line_idx: u32, start_b: usize, end_b: usize) -> LspRange {
    let s = start_b.min(line.len());
    let e = end_b.max(s).min(line.len());
    LspRange {
        start: LspPosition {
            line: line_idx,
            character: line[..s].encode_utf16().count() as u32,
        },
        end: LspPosition {
            line: line_idx,
            character: line[..e].encode_utf16().count() as u32,
        },
    }
}

fn strip_starlark_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && (in_single || in_double) {
            escaped = true;
            continue;
        }
        if ch == '\'' && !in_double {
            in_single = !in_single;
        } else if ch == '"' && !in_single {
            in_double = !in_double;
        } else if ch == '#' && !in_single && !in_double {
            return &line[..idx];
        }
    }
    line
}

fn extract_first_string_arg(slice: &str) -> Option<(String, usize, usize)> {
    let trimmed_start = slice.len() - slice.trim_start().len();
    let rest = &slice[trimmed_start..];
    let quote = rest.as_bytes().first().copied()?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let after_open = &rest[1..];
    let close = after_open.find(quote as char)?;
    let lit = after_open[..close].to_string();
    Some((lit, trimmed_start + 1, trimmed_start + 1 + close))
}

fn is_inside_quotes(prefix: &str) -> bool {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for ch in prefix.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && (in_single || in_double) {
            escaped = true;
            continue;
        }
        if ch == '\'' && !in_double {
            in_single = !in_single;
        } else if ch == '"' && !in_single {
            in_double = !in_double;
        }
    }
    in_single || in_double
}

fn quoted_literal_at(line: &str, col_bytes: usize) -> Option<(String, usize, usize)> {
    let mut in_quote: Option<(char, usize)> = None;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && in_quote.is_some() {
            escaped = true;
            continue;
        }
        match in_quote {
            None if ch == '"' || ch == '\'' => {
                in_quote = Some((ch, idx + ch.len_utf8()));
            }
            Some((q, start)) if ch == q => {
                if col_bytes >= start && col_bytes <= idx {
                    return Some((line[start..idx].to_string(), start, idx));
                }
                in_quote = None;
            }
            _ => {}
        }
    }
    None
}

fn identifier_at(line: &str, col_bytes: usize) -> Option<(String, usize, usize)> {
    let bytes = line.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut idx = col_bytes.min(bytes.len());
    if idx == bytes.len() && idx > 0 {
        idx -= 1;
    }
    let is_id = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    if !is_id(bytes[idx]) {
        if idx > 0 && is_id(bytes[idx - 1]) {
            idx -= 1;
        } else {
            return None;
        }
    }
    let mut start = idx;
    while start > 0 && is_id(bytes[start - 1]) {
        start -= 1;
    }
    let mut end = idx + 1;
    while end < bytes.len() && is_id(bytes[end]) {
        end += 1;
    }
    Some((line[start..end].to_string(), start, end))
}

fn enclosing_toml_section(text: &str, line_idx: usize) -> String {
    let mut current = String::new();
    for (idx, line) in text.lines().enumerate() {
        if idx > line_idx {
            break;
        }
        let t = line.trim();
        if t.starts_with("[[") && t.ends_with("]]") {
            current = t[2..t.len() - 2].trim().to_string();
        } else if t.starts_with('[') && t.ends_with(']') {
            current = t[1..t.len() - 1].trim().to_string();
        }
    }
    current
}

fn find_value_occurrence(text: &str, key: &str, val: &str) -> Option<LspRange> {
    let quoted = format!("\"{val}\"");
    for (idx, line) in text.lines().enumerate() {
        if line.contains(key)
            && let Some(pos) = line.find(&quoted)
        {
            return Some(line_byte_range(line, idx as u32, pos, pos + quoted.len()));
        }
    }
    None
}

fn find_quoted_literal(text: &str, val: &str) -> Option<LspRange> {
    let quoted = format!("\"{val}\"");
    for (idx, line) in text.lines().enumerate() {
        if let Some(pos) = line.find(&quoted) {
            return Some(line_byte_range(line, idx as u32, pos, pos + quoted.len()));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use domus_core::config::{EntitySpec, RoomSpec, TraitBinding};
    use domus_core::{KernelState, TraitKind};

    use super::*;

    fn sample_config() -> DomusConfig {
        let mut cfg = DomusConfig::default();
        cfg.rooms.insert(
            "living_room".to_string(),
            RoomSpec {
                name: "Living Room".to_string(),
                floor: None,
            },
        );
        let mut traits = BTreeMap::new();
        traits.insert(
            TraitKind::Switchable,
            TraitBinding {
                driver: "lifx".to_string(),
                device: "d0:73:d5:00:00:01".to_string(),
                endpoint: None,
            },
        );
        cfg.entities.insert(
            "living_room.lamp".to_string(),
            EntitySpec {
                name: "Floor Lamp".to_string().into(),
                room: "living_room".to_string(),
                tags: Vec::new(),
                traits,
                matter_expose: false,
            },
        );
        cfg
    }

    #[test]
    fn starlark_diagnostics_flag_syntax_and_unknown_entity() {
        let cfg = sample_config();

        let bad_syntax = "def reconcile(world, clock):\n    return [\n";
        let diags = compute_diagnostics("automations/test.star", bad_syntax, &cfg);
        assert!(diags.iter().any(|d| d.severity == 1));

        let unknown_ent =
            "def reconcile(world, clock):\n    return [intent(\"living_room.typo\", power=True)]\n";
        let diags = compute_diagnostics("automations/test.star", unknown_ent, &cfg);
        assert!(diags.iter().any(|d| {
            d.message
                .contains("Unknown entity or group 'living_room.typo'")
        }));
    }

    #[test]
    fn toml_diagnostics_flag_syntax_and_unknown_room() {
        let cfg = sample_config();

        let bad_toml = "[entities.\"x\"]\nasdadsasd\n";
        let diags = compute_diagnostics("topology/home.toml", bad_toml, &cfg);
        assert!(
            diags
                .iter()
                .any(|d| d.severity == 1 && d.range.start.line == 1)
        );

        let bad_room = "[entities.\"attic.lamp\"]\nname = \"Attic\"\nroom = \"attic\"\n";
        let diags = compute_diagnostics("topology/home.toml", bad_room, &cfg);
        assert!(
            diags
                .iter()
                .any(|d| d.message.contains("unknown room 'attic'"))
        );
    }

    #[test]
    fn completions_hover_and_definition_work_across_starlark_and_toml() {
        let cfg = sample_config();
        let views: HashMap<String, EntityView> = KernelState::new(cfg.clone())
            .entity_views(Utc::now())
            .into_iter()
            .map(|v| (v.id.clone(), v))
            .collect();

        // Completions inside intent("...") suggest live entity IDs
        let src =
            "def reconcile(world, clock):\n    return [intent(\"living_room.lamp\", power=True)]\n";
        let comps = compute_completions(
            "automations/test.star",
            src,
            LspPosition {
                line: 1,
                character: 22,
            },
            &cfg,
            &views,
        );
        assert!(comps.iter().any(|c| c["label"] == "living_room.lamp"));

        // Hover on entity ID returns rich entity Markdown card
        let hover = compute_hover(
            "automations/test.star",
            src,
            LspPosition {
                line: 1,
                character: 22,
            },
            &cfg,
            &views,
        )
        .unwrap();
        assert!(
            hover["contents"]["value"]
                .as_str()
                .unwrap()
                .contains("Floor Lamp")
        );

        // Jump-to-definition resolves entity ID in open topology buffer
        let mut open_toml = HashMap::new();
        open_toml.insert(
            "topology/home.toml".to_string(),
            "[entities.\"living_room.lamp\"]\nname = \"Floor Lamp\"\nroom = \"living_room\"\n"
                .to_string(),
        );
        let dir = std::env::temp_dir().join(format!("domusd-lsp-test-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let def = compute_definition(
            "file:///automations/test.star",
            "automations/test.star",
            src,
            LspPosition {
                line: 1,
                character: 22,
            },
            &cfg,
            &dir,
            &open_toml,
        )
        .unwrap();
        assert_eq!(def["uri"], "file:///topology/home.toml");
        assert_eq!(def["range"]["start"]["line"], 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
