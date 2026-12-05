use std::collections::HashSet;

use anyhow::{Context, Result};
use domus_core::{DiscoveredDevice, TraitKind};
use toml_edit::{DocumentMut, InlineTable, Item, Table, Value, value};

/// Insert a newly discovered device into an existing topology TOML document
/// using `toml_edit` so all comments, whitespace, and existing entries remain
/// untouched. Returns `(entity_id, updated_toml_text)`.
pub fn insert_discovered_entity(
    existing_toml: &str,
    device: &DiscoveredDevice,
    room_id: &str,
    requested_entity_id: Option<&str>,
    known_rooms: &HashSet<String>,
    known_entities: &HashSet<String>,
) -> Result<(String, String)> {
    let mut doc: DocumentMut = existing_toml
        .parse::<DocumentMut>()
        .context("parsing target topology TOML")?;

    // Collect existing entity and room IDs from both runtime config and the
    // document itself (which may already have unsaved or un-reloaded entries).
    let mut used_entities = known_entities.clone();
    if let Some(tbl) = doc.get("entities").and_then(Item::as_table_like) {
        for (k, _) in tbl.iter() {
            used_entities.insert(k.to_string());
        }
    }
    let mut used_rooms = known_rooms.clone();
    if let Some(tbl) = doc.get("rooms").and_then(Item::as_table_like) {
        for (k, _) in tbl.iter() {
            used_rooms.insert(k.to_string());
        }
    }

    let trimmed_room = room_id.trim();
    let safe_room = if !trimmed_room.is_empty() && used_rooms.contains(trimmed_room) {
        trimmed_room.to_string()
    } else {
        slugify(trimmed_room)
    };
    if !used_rooms.contains(&safe_room) {
        let rooms_tbl = ensure_implicit_table(&mut doc, "rooms")?;
        let mut r = Table::new();
        r.insert("name", value(humanize_id(&safe_room)));
        rooms_tbl.insert(&safe_room, Item::Table(r));
    }

    let base_id = requested_entity_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("{safe_room}.{}", slugify(&device.name)));
    let entity_id = deduplicate_id(&base_id, &used_entities);

    let entities_tbl = ensure_implicit_table(&mut doc, "entities")?;
    let mut entity_tbl = Table::new();
    entity_tbl.insert("name", value(device.name.clone()));
    entity_tbl.insert("room", value(safe_room));

    let traits = if device.suggested_traits.is_empty() {
        vec![TraitKind::Sensor]
    } else {
        device.suggested_traits.clone()
    };

    let mut traits_tbl = Table::new();
    traits_tbl.set_dotted(true);
    for kind in traits {
        let mut binding = InlineTable::new();
        binding.insert("driver", Value::from(device.driver.clone()));
        binding.insert("device", Value::from(device.external_id.clone()));
        traits_tbl.insert(trait_kind_key(kind), value(binding));
    }
    entity_tbl.insert("traits", Item::Table(traits_tbl));
    entities_tbl.insert(&entity_id, Item::Table(entity_tbl));

    let mut rendered = doc.to_string();
    if !rendered.ends_with('\n') {
        rendered.push('\n');
    }
    Ok((entity_id, rendered))
}

fn ensure_implicit_table<'a>(doc: &'a mut DocumentMut, key: &str) -> Result<&'a mut Table> {
    if !doc.contains_key(key) {
        let mut tbl = Table::new();
        tbl.set_implicit(true);
        doc.insert(key, Item::Table(tbl));
    } else if !doc[key].is_table() {
        anyhow::bail!(
            "cannot safely edit top-level '{key}' when it is not a standard TOML table; edit this file directly"
        );
    }
    doc[key]
        .as_table_mut()
        .ok_or_else(|| anyhow::anyhow!("'{key}' is not a TOML table"))
}

fn slugify(text: &str) -> String {
    let mut out = String::new();
    let mut prev_sep = false;
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_sep = false;
        } else if !prev_sep && !out.is_empty() {
            out.push('_');
            prev_sep = true;
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "device".to_string()
    } else {
        trimmed.to_string()
    }
}

fn humanize_id(id: &str) -> String {
    id.split(['_', '-', '.'])
        .filter(|s| !s.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn deduplicate_id(base: &str, used: &HashSet<String>) -> String {
    if !used.contains(base) {
        return base.to_string();
    }
    for n in 2..1000 {
        let candidate = format!("{base}_{n}");
        if !used.contains(&candidate) {
            return candidate;
        }
    }
    format!("{base}_new")
}

fn trait_kind_key(kind: TraitKind) -> &'static str {
    match kind {
        TraitKind::Switchable => "switchable",
        TraitKind::Dimmable => "dimmable",
        TraitKind::ColorTemp => "color_temp",
        TraitKind::ColorRgb => "color_rgb",
        TraitKind::ContactSensor => "contact_sensor",
        TraitKind::Button => "button",
        TraitKind::AirQuality => "air_quality",
        TraitKind::MediaPlayer => "media_player",
        TraitKind::Climate => "climate",
        TraitKind::EnergyMeter => "energy_meter",
        TraitKind::Sensor => "sensor",
        TraitKind::BinarySensor => "binary_sensor",
        TraitKind::TriggerOnly => "trigger_only",
        TraitKind::Number => "number",
        TraitKind::Select => "select",
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use domus_core::config::TopologyFragment;

    use super::*;

    #[test]
    fn preserves_comments_and_inserts_valid_topology_entity() {
        let existing = r#"# Main home topology — keep this comment intact!

[rooms.living_room]
name = "Living Room"

# Existing lamp
[entities."living_room.lamp"]
name = "Lamp"
room = "living_room"
traits.switchable = { driver = "lifx", device = "d0:73:d5:00:00:01" }
"#;
        let dev = DiscoveredDevice {
            driver: "lifx".to_string(),
            external_id: "d0:73:d5:00:00:02".to_string(),
            name: "Desk Lamp".to_string(),
            manufacturer: Some("LIFX".to_string()),
            model: None,
            suggested_traits: vec![TraitKind::Switchable, TraitKind::Dimmable],
            first_seen: Utc::now(),
            last_seen: Utc::now(),
        };
        let rooms = HashSet::from(["living_room".to_string()]);
        let entities = HashSet::from(["living_room.lamp".to_string()]);

        let (id, updated) =
            insert_discovered_entity(existing, &dev, "living_room", None, &rooms, &entities)
                .unwrap();

        assert_eq!(id, "living_room.desk_lamp");
        assert!(updated.contains("# Main home topology — keep this comment intact!"));
        assert!(updated.contains("# Existing lamp"));
        assert!(
            updated.contains("traits.switchable = { driver = \"lifx\""),
            "expected dotted traits.* keys instead of separate .traits subtable:\n{updated}"
        );
        assert!(
            !updated.contains(".traits]"),
            "did not expect separate .traits table header:\n{updated}"
        );

        // Ensure the resulting TOML parses cleanly into TopologyFragment!
        let parsed: TopologyFragment = toml::from_str(&updated).unwrap();
        assert!(parsed.entities.contains_key("living_room.lamp"));
        let added = parsed.entities.get("living_room.desk_lamp").unwrap();
        assert_eq!(added.name.as_deref(), Some("Desk Lamp"));
        assert_eq!(added.room, "living_room");
        assert!(added.traits.contains_key(&TraitKind::Switchable));
        assert!(added.traits.contains_key(&TraitKind::Dimmable));
    }

    #[test]
    fn deduplicates_colliding_entity_ids() {
        let dev = DiscoveredDevice {
            driver: "sonos".to_string(),
            external_id: "kitchen".to_string(),
            name: "Lamp".to_string(),
            manufacturer: None,
            model: None,
            suggested_traits: vec![TraitKind::MediaPlayer],
            first_seen: Utc::now(),
            last_seen: Utc::now(),
        };
        let rooms = HashSet::from(["living_room".to_string()]);
        let entities = HashSet::from(["living_room.lamp".to_string()]);

        let (id, _) =
            insert_discovered_entity("", &dev, "living_room", None, &rooms, &entities).unwrap();
        assert_eq!(id, "living_room.lamp_2");
    }
}
