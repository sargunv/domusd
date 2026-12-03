use std::collections::HashMap;
use std::fs;
use std::path::Path;

use domus_agent::validate_declarative_rel_path;
use domus_core::DomusConfig;
use serde_json::{Value, json};

use super::text::{identifier_at, line_byte_range, quoted_literal_at, utf16_col_to_byte};
use super::{LspPosition, MAX_DOC_BYTES, MAX_TOML_FILES_SCAN};
use crate::agent_backend::resolve_safe_config_path;

pub(super) fn compute_definition(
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
