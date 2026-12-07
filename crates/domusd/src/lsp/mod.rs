mod completions;
mod definition;
mod diagnostics;
mod docs;
mod hover;
mod text;

use std::collections::HashMap;

use axum::extract::ws::{Message, WebSocket};
use chrono::Utc;
use domus_agent::validate_declarative_rel_path;
use domus_core::{DomusConfig, EntityView};
use futures_util::SinkExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tracing::debug;

use crate::runtime::KernelRuntime;

use self::completions::compute_completions;
use self::definition::compute_definition;
pub use self::diagnostics::compute_diagnostics;
use self::hover::compute_hover;

const MAX_OPEN_DOCS: usize = 64;
pub(super) const MAX_DOC_BYTES: usize = 512 * 1024;
pub(super) const MAX_TOML_FILES_SCAN: usize = 32;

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
                ..Default::default()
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

        let bad_syntax = "def run(ctx):\n    return [\n";
        let diags = compute_diagnostics("automations/test.star", bad_syntax, &cfg);
        assert!(diags.iter().any(|d| d.severity == 1));

        let unknown_ent = "def run(ctx):\n    return [intent(\"living_room.typo\", power=True)]\nautomation(writes=[\"living_room.typo\"], run=run)\n";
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
        let src = "def run(ctx):\n    return [intent(\"living_room.lamp\", power=True)]\nautomation(writes=[\"living_room.lamp\"], run=run)\n";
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

    #[test]
    fn completes_spotify_table_keys_with_docs() {
        let cfg = sample_config();
        let views = HashMap::new();
        let src = "[spotify]\nso\n";
        let comps = compute_completions(
            "domusd.toml",
            src,
            LspPosition {
                line: 1,
                character: 2,
            },
            &cfg,
            &views,
        );
        let data_dir = comps
            .iter()
            .find(|c| c["label"] == "soloist_data_dir")
            .expect("soloist_data_dir completion");
        assert!(
            data_dir["detail"]
                .as_str()
                .unwrap()
                .contains("soloist --pair")
        );
        assert!(comps.iter().any(|c| c["label"] == "stream_base_url"));
    }

    #[test]
    fn starlark_diagnostics_accepts_action_automation_and_standard_globals() {
        let cfg = sample_config();
        let src = r#"
def run(event, ctx):
    if media_state(ctx, "living_room.lamp") == None:
        return [trigger("living_room.lamp", "power_on", after_secs=8)]
    return []

automation(
    on=[action("ping")],
    reads=["living_room.lamp"],
    writes=["living_room.lamp"],
    run=run,
)
"#;
        let diags = compute_diagnostics("automations/media.star", src, &cfg);
        assert!(
            diags.is_empty(),
            "expected zero diagnostics, got: {diags:?}"
        );
    }
}
