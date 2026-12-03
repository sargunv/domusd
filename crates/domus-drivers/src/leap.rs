//! Native Lutron Caseta LEAP protocol framing (local TLS port 8081).
//!
//! Reference: LEAP newline-delimited JSON messages (`ReadRequest`,
//! `CreateRequest`, `ReadResponse` / `ZoneStatus`, `ButtonStatus`).

use domus_core::TraitValue;
use serde_json::{Value, json};

/// Build a LEAP `ReadRequest` to list all Caseta zones on the Smart Bridge.
pub fn leap_read_zones(tag: &str) -> String {
    json!({
        "CommuniqueType": "ReadRequest",
        "Header": {
            "ClientTag": tag,
            "Url": "/zone"
        }
    })
    .to_string()
}

/// Build a LEAP `CreateRequest` to set a Caseta dimmer/switch zone level (`0..=100`).
pub fn leap_set_zone_level(zone_id: u32, level_pct: u8, tag: &str) -> String {
    json!({
        "CommuniqueType": "CreateRequest",
        "Header": {
            "ClientTag": tag,
            "Url": format!("/zone/{zone_id}/commandprocessor")
        },
        "Body": {
            "Command": {
                "CommandType": "GoToLevel",
                "Parameter": [
                    { "Type": "Level", "Value": level_pct.min(100) }
                ]
            }
        }
    })
    .to_string()
}

#[derive(Debug, Clone, PartialEq)]
pub enum LeapEvent {
    ZoneLevel {
        zone_href: String,
        level_pct: f32,
        traits: Vec<TraitValue>,
    },
    PicoButton {
        button_href: String,
        event_type: String,
    },
}

/// Parse a single newline-delimited LEAP JSON frame into a normalized `LeapEvent`.
pub fn parse_leap_frame(line: &str) -> Option<LeapEvent> {
    let v: Value = serde_json::from_str(line).ok()?;
    let body = v.get("Body")?;

    if let Some(zs) = body.get("ZoneStatus") {
        let href = zs
            .get("Zone")
            .and_then(|z| z.get("href"))
            .and_then(Value::as_str)?
            .to_string();
        let level = zs.get("Level").and_then(Value::as_f64)?;
        if !level.is_finite() {
            return None;
        }
        let pct = level.clamp(0.0, 100.0) as f32;
        return Some(LeapEvent::ZoneLevel {
            zone_href: href,
            level_pct: pct,
            traits: vec![
                TraitValue::Switchable { on: pct > 0.0 },
                TraitValue::Dimmable {
                    brightness_pct: pct,
                },
            ],
        });
    }

    if let Some(bs) = body.get("ButtonStatus") {
        let href = bs
            .get("Button")
            .and_then(|b| b.get("href"))
            .and_then(Value::as_str)?
            .to_string();
        let ev_type = bs
            .get("ButtonEvent")
            .and_then(|e| e.get("EventType"))
            .and_then(Value::as_str)?
            .to_string();
        return Some(LeapEvent::PicoButton {
            button_href: href,
            event_type: ev_type,
        });
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_leap_zone_status_and_pico_button() {
        let zone_line = r#"{"CommuniqueType":"ReadResponse","Header":{"StatusCode":"200 OK","Url":"/zone/4/status"},"Body":{"ZoneStatus":{"Zone":{"href":"/zone/4"},"Level":65}}}"#;
        let ev = parse_leap_frame(zone_line).unwrap();
        assert_eq!(
            ev,
            LeapEvent::ZoneLevel {
                zone_href: "/zone/4".to_string(),
                level_pct: 65.0,
                traits: vec![
                    TraitValue::Switchable { on: true },
                    TraitValue::Dimmable {
                        brightness_pct: 65.0
                    }
                ]
            }
        );

        let pico_line = r#"{"CommuniqueType":"ReadResponse","Header":{"Url":"/button/12/status/event"},"Body":{"ButtonStatus":{"Button":{"href":"/button/12"},"ButtonEvent":{"EventType":"Press"}}}}"#;
        let ev = parse_leap_frame(pico_line).unwrap();
        assert_eq!(
            ev,
            LeapEvent::PicoButton {
                button_href: "/button/12".to_string(),
                event_type: "Press".to_string()
            }
        );

        let cmd = leap_set_zone_level(4, 42, "t1");
        assert!(cmd.contains("GoToLevel"));
        assert!(cmd.contains("/zone/4/commandprocessor"));
    }
}
