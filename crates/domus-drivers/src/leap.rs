//! Native Lutron Caseta LEAP protocol framing and mTLS client (local TLS port 8081).
//!
//! Reference: LEAP newline-delimited JSON messages (`ReadRequest`,
//! `CreateRequest`, `ReadResponse` / `ZoneStatus`, `ButtonStatus`).

use std::fs::File;
use std::io::BufReader;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::Context;
use chrono::Utc;
use domus_core::{
    ButtonPress, DiscoveredDevice, DriverHealth, DriverStatus, TraitKind, TraitValue, ValueQuality,
};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, Error as TlsError, SignatureScheme};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader as AsyncBufReader};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_rustls::TlsConnector;
use tracing::{info, warn};

use crate::DriverEvent;

#[derive(Debug, Clone)]
pub struct LutronLeapOptions {
    pub host: String,
    pub port: u16,
    pub ca_cert_file: String,
    pub client_cert_file: String,
    pub client_key_file: String,
}

#[derive(Debug, Clone)]
pub struct LeapZoneCommand {
    pub zone_id: u32,
    pub level_pct: u8,
}

#[derive(Clone)]
pub struct LeapCommandHandle {
    tx: mpsc::Sender<LeapZoneCommand>,
    connected: Arc<AtomicBool>,
}

impl LeapCommandHandle {
    pub fn send_zone_level(&self, zone_id: u32, level_pct: u8) -> anyhow::Result<()> {
        if !self.connected.load(Ordering::Acquire) {
            anyhow::bail!("lutron_leap bridge is disconnected");
        }
        self.tx
            .try_send(LeapZoneCommand { zone_id, level_pct })
            .map_err(|err| match err {
                mpsc::error::TrySendError::Full(_) => {
                    anyhow::anyhow!("lutron_leap command queue is full")
                }
                mpsc::error::TrySendError::Closed(_) => {
                    anyhow::anyhow!("lutron_leap command channel closed")
                }
            })
    }
}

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

/// Build a LEAP `SubscribeRequest` for a URL (e.g. `/zone/status` or `/button/status/event`).
pub fn leap_subscribe(url: &str, tag: &str) -> String {
    json!({
        "CommuniqueType": "SubscribeRequest",
        "Header": {
            "ClientTag": tag,
            "Url": url
        }
    })
    .to_string()
}

/// Build a LEAP `ReadRequest` for a single zone's current status.
pub fn leap_read_zone_status(zone_href: &str, tag: &str) -> String {
    json!({
        "CommuniqueType": "ReadRequest",
        "Header": {
            "ClientTag": tag,
            "Url": format!("{}/status", zone_href.trim_end_matches('/'))
        }
    })
    .to_string()
}

/// Build a LEAP keepalive `ReadRequest` (`/server/1/status/ping`).
pub fn leap_ping(tag: &str) -> String {
    json!({
        "CommuniqueType": "ReadRequest",
        "Header": { "ClientTag": tag, "Url": "/server/1/status/ping" }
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
    ZonesList(Vec<(String, String)>),
}

/// Parse a single newline-delimited LEAP JSON frame into a normalized `LeapEvent`.
pub fn parse_leap_frame(line: &str) -> Option<LeapEvent> {
    let v: Value = serde_json::from_str(line).ok()?;
    let body = v.get("Body")?;

    if let Some(zones) = body.get("Zones").and_then(Value::as_array) {
        let mut out = Vec::new();
        for z in zones {
            if let (Some(href), Some(name)) = (
                z.get("href").and_then(Value::as_str),
                z.get("Name").and_then(Value::as_str),
            ) {
                out.push((href.to_string(), name.to_string()));
            }
        }
        return Some(LeapEvent::ZonesList(out));
    }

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

/// Verifies the Lutron Caseta Smart Bridge TLS certificate by exact DER pin
/// against `ca_cert_file`. Caseta L-BDG2 bridges present their self-signed CA
/// certificate (`BasicConstraints: CA:TRUE`, no IP SAN) as the TLS end-entity
/// certificate, which `rustls`'s strict WebPKI verifier rejects with
/// `CaUsedAsEndEntity`.
#[derive(Debug)]
struct PinnedLutronCertVerifier {
    pinned_certs: Vec<Vec<u8>>,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for PinnedLutronCertVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, TlsError> {
        if self
            .pinned_certs
            .iter()
            .any(|pin| pin.as_slice() == end_entity.as_ref())
        {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(TlsError::InvalidCertificate(
                rustls::CertificateError::UnknownIssuer,
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

fn load_leap_tls_config(opts: &LutronLeapOptions) -> anyhow::Result<Arc<ClientConfig>> {
    let mut pinned_certs = Vec::new();
    let mut ca_reader = BufReader::new(
        File::open(&opts.ca_cert_file)
            .with_context(|| format!("opening Lutron CA cert {}", opts.ca_cert_file))?,
    );
    for cert in rustls_pemfile::certs(&mut ca_reader) {
        let cert: CertificateDer<'static> = cert.context("parsing Lutron CA cert")?;
        pinned_certs.push(cert.as_ref().to_vec());
    }
    if pinned_certs.is_empty() {
        anyhow::bail!("no certificates found in {}", opts.ca_cert_file);
    }

    let mut cert_reader = BufReader::new(
        File::open(&opts.client_cert_file)
            .with_context(|| format!("opening Lutron client cert {}", opts.client_cert_file))?,
    );
    let certs: Vec<CertificateDer<'static>> = rustls_pemfile::certs(&mut cert_reader)
        .collect::<Result<_, _>>()
        .context("parsing Lutron client cert chain")?;

    let mut key_reader = BufReader::new(
        File::open(&opts.client_key_file)
            .with_context(|| format!("opening Lutron client key {}", opts.client_key_file))?,
    );
    let key: PrivateKeyDer<'static> = rustls_pemfile::private_key(&mut key_reader)
        .context("parsing Lutron client key")?
        .ok_or_else(|| anyhow::anyhow!("no private key found in {}", opts.client_key_file))?;

    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = Arc::new(PinnedLutronCertVerifier {
        pinned_certs,
        provider: provider.clone(),
    });
    let cfg = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .context("configuring Lutron LEAP TLS protocol versions")?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_client_auth_cert(certs, key)
        .context("building Lutron LEAP mTLS config")?;
    Ok(Arc::new(cfg))
}

/// Spawns a live Lutron Caseta LEAP mTLS client task and returns a command
/// handle for zone level actuation (`GoToLevel`).
pub fn spawn_lutron_leap_driver(
    opts: LutronLeapOptions,
    tx: mpsc::Sender<DriverEvent>,
) -> (tokio::task::JoinHandle<()>, LeapCommandHandle) {
    let (cmd_tx, mut cmd_rx) = mpsc::channel::<LeapZoneCommand>(64);
    let connected = Arc::new(AtomicBool::new(false));
    let connected_task = connected.clone();
    let handle = tokio::spawn(async move {
        let tls_cfg = match load_leap_tls_config(&opts) {
            Ok(c) => c,
            Err(err) => {
                warn!(error = %err, "Lutron Caseta LEAP TLS setup failed");
                let _ = tx
                    .send(DriverEvent::Health(DriverHealth {
                        driver: "lutron_leap".to_string(),
                        status: DriverStatus::AuthExpired,
                        message: Some(err.to_string()),
                        last_seen: Utc::now(),
                    }))
                    .await;
                return;
            }
        };
        let connector = TlsConnector::from(tls_cfg);

        loop {
            connected_task.store(false, Ordering::Release);
            while cmd_rx.try_recv().is_ok() {}
            let addr = format!("{}:{}", opts.host, opts.port);
            match TcpStream::connect(&addr).await {
                Ok(tcp) => {
                    let server_name = match ServerName::try_from(opts.host.clone()) {
                        Ok(sn) => sn,
                        Err(err) => {
                            warn!(host = %opts.host, error = %err, "invalid Lutron host");
                            return;
                        }
                    };
                    match connector.connect(server_name, tcp).await {
                        Ok(tls) => {
                            info!(addr = %addr, "connected to Lutron Caseta Smart Bridge (LEAP)");
                            let (reader, mut writer) = tokio::io::split(tls);
                            let init_frames = [
                                leap_read_zones("init-zones"),
                                leap_subscribe("/zone/status", "sub-zones"),
                                leap_subscribe("/button/status/event", "sub-buttons"),
                            ];
                            let mut init_ok = true;
                            for f in init_frames {
                                if writer
                                    .write_all(format!("{f}\r\n").as_bytes())
                                    .await
                                    .is_err()
                                {
                                    init_ok = false;
                                    break;
                                }
                            }
                            if !init_ok {
                                tokio::time::sleep(Duration::from_secs(5)).await;
                                continue;
                            }
                            while cmd_rx.try_recv().is_ok() {}
                            connected_task.store(true, Ordering::Release);
                            let _ = tx
                                .send(DriverEvent::Health(DriverHealth {
                                    driver: "lutron_leap".to_string(),
                                    status: DriverStatus::Healthy,
                                    message: Some(addr.clone()),
                                    last_seen: Utc::now(),
                                }))
                                .await;

                            let mut lines = AsyncBufReader::new(reader).lines();
                            let mut seq: u64 = 1;
                            let mut ping_ticker = tokio::time::interval(Duration::from_secs(60));
                            ping_ticker.tick().await;
                            loop {
                                tokio::select! {
                                    _ = ping_ticker.tick() => {
                                        seq += 1;
                                        let ping = leap_ping(&format!("ping-{seq}"));
                                        if writer.write_all(format!("{ping}\r\n").as_bytes()).await.is_err() {
                                            break;
                                        }
                                    }
                                    line_res = lines.next_line() => {
                                        match line_res {
                                            Ok(Some(line)) => {
                                                if let Some(ev) = parse_leap_frame(&line) {
                                                    if let LeapEvent::ZonesList(ref zones) = ev {
                                                        for (href, _) in zones {
                                                            seq += 1;
                                                            let req = leap_read_zone_status(href, &format!("init-st-{seq}"));
                                                            if writer.write_all(format!("{req}\r\n").as_bytes()).await.is_err() {
                                                                break;
                                                            }
                                                        }
                                                    }
                                                    handle_leap_event(ev, &tx).await;
                                                }
                                            }
                                            _ => break,
                                        }
                                    }
                                    Some(cmd) = cmd_rx.recv() => {
                                        seq += 1;
                                        let frame = leap_set_zone_level(cmd.zone_id, cmd.level_pct, &format!("cmd-{seq}"));
                                        if writer.write_all(format!("{frame}\r\n").as_bytes()).await.is_err() {
                                            break;
                                        }
                                    }
                                }
                            }
                            connected_task.store(false, Ordering::Release);
                            while cmd_rx.try_recv().is_ok() {}
                        }
                        Err(err) => {
                            warn!(addr = %addr, error = %err, "Lutron LEAP TLS handshake failed");
                            let _ = tx
                                .send(DriverEvent::Health(DriverHealth {
                                    driver: "lutron_leap".to_string(),
                                    status: DriverStatus::Degraded,
                                    message: Some(err.to_string()),
                                    last_seen: Utc::now(),
                                }))
                                .await;
                        }
                    }
                }
                Err(err) => {
                    warn!(addr = %addr, error = %err, "Lutron LEAP TCP connect failed");
                    let _ = tx
                        .send(DriverEvent::Health(DriverHealth {
                            driver: "lutron_leap".to_string(),
                            status: DriverStatus::Unreachable,
                            message: Some(err.to_string()),
                            last_seen: Utc::now(),
                        }))
                        .await;
                }
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });
    (
        handle,
        LeapCommandHandle {
            tx: cmd_tx,
            connected,
        },
    )
}

async fn handle_leap_event(ev: LeapEvent, tx: &mpsc::Sender<DriverEvent>) {
    let now = Utc::now();
    match ev {
        LeapEvent::ZonesList(zones) => {
            for (href, name) in zones {
                let _ = tx
                    .send(DriverEvent::Discovery(DiscoveredDevice {
                        driver: "lutron_leap".to_string(),
                        external_id: href,
                        name,
                        manufacturer: Some("Lutron".to_string()),
                        model: Some("Caseta Zone".to_string()),
                        suggested_traits: vec![TraitKind::Switchable, TraitKind::Dimmable],
                        first_seen: now,
                        last_seen: now,
                    }))
                    .await;
            }
        }
        LeapEvent::ZoneLevel {
            zone_href, traits, ..
        } => {
            let _ = tx
                .send(DriverEvent::Observation {
                    driver: "lutron_leap".to_string(),
                    external_device: zone_href,
                    values: traits,
                    quality: ValueQuality::Ok,
                })
                .await;
        }
        LeapEvent::PicoButton {
            button_href,
            event_type,
        } => {
            let press = if event_type.eq_ignore_ascii_case("Release") {
                ButtonPress::Release
            } else {
                ButtonPress::Short
            };
            let _ = tx
                .send(DriverEvent::Observation {
                    driver: "lutron_leap".to_string(),
                    external_device: button_href.clone(),
                    values: vec![TraitValue::Button {
                        button_id: button_href,
                        press,
                    }],
                    quality: ValueQuality::Ok,
                })
                .await;
        }
    }
}

/// Extract numeric zone ID from a LEAP zone href (`/zone/4` or `"4"`).
pub fn parse_zone_id(external_device: &str) -> Option<u32> {
    external_device
        .trim()
        .strip_prefix("/zone/")
        .unwrap_or(external_device.trim())
        .parse::<u32>()
        .ok()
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

        assert_eq!(parse_zone_id("/zone/4"), Some(4));
        assert_eq!(parse_zone_id("12"), Some(12));

        let cmd = leap_set_zone_level(4, 42, "t1");
        assert!(cmd.contains("GoToLevel"));
        assert!(cmd.contains("/zone/4/commandprocessor"));
    }

    #[test]
    fn leap_command_handle_rejects_when_disconnected() {
        let (tx, mut rx) = mpsc::channel(4);
        let connected = Arc::new(AtomicBool::new(false));
        let handle = LeapCommandHandle {
            tx,
            connected: connected.clone(),
        };
        assert!(handle.send_zone_level(4, 50).is_err());
        assert!(rx.try_recv().is_err());

        connected.store(true, Ordering::Release);
        handle.send_zone_level(4, 50).unwrap();
        let cmd = rx.try_recv().unwrap();
        assert_eq!(cmd.zone_id, 4);
        assert_eq!(cmd.level_pct, 50);
    }
}
