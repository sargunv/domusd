//! Embedded Rust Matter bridge (`rs-matter`) exposing `domusd` entities over
//! local LAN (UDP + mDNS) for Apple Home, Google Home, and Alexa voice control.

mod stack;

use std::path::PathBuf;
use std::sync::{Arc, RwLock as StdRwLock};

use anyhow::Result;
use domus_core::{DomusConfig, TraitKind, TraitValue, ValueQuality};
use rs_matter::pairing::qr::{CommFlowType, QrPayload, no_optional_data};
use rs_matter::pairing::{BasicCommData, DiscoveryCapabilities, Spake2pVerifierPassword};
use serde::{Deserialize, Serialize};
use tokio::sync::{RwLock, mpsc, oneshot};
use tracing::{info, warn};

use crate::stack::{
    BridgeControl, SharedBridgeState, apply_observation_to_state, apply_reachability_to_state,
    spawn_matter_stack,
};

/// Default Matter UDP port (per Matter Core Spec).
pub const DEFAULT_MATTER_PORT: u16 = 5540;
/// CSA test Vendor ID (standard for local/DIY Matter bridges).
pub const DEFAULT_VENDOR_ID: u16 = 0xFFF1;
pub const DEFAULT_PRODUCT_ID: u16 = 0x8000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatterBridgeConfig {
    pub enabled: bool,
    pub port: u16,
    pub discriminator: u16,
    pub passcode: u32,
    pub vendor_id: u16,
    pub product_id: u16,
    pub device_name: String,
    /// Directory where Matter fabrics, NOCs, ACLs, and subscriptions are persisted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_dir: Option<PathBuf>,
    /// Optional network interface name to advertise over mDNS (e.g. `enp0s31f6`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interface: Option<String>,
}

impl Default for MatterBridgeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_MATTER_PORT,
            discriminator: 3840,
            passcode: 2020_2021,
            vendor_id: DEFAULT_VENDOR_ID,
            product_id: DEFAULT_PRODUCT_ID,
            device_name: "domusd Bridge".to_string(),
            storage_dir: None,
            interface: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatterDeviceType {
    OnOffLight,
    DimmableLight,
    ColorTemperatureLight,
    OnOffPlugInUnit,
    ContactSensor,
    Thermostat,
    AirQualitySensor,
}

impl MatterDeviceType {
    /// Matter Device Library device type ID.
    pub const fn device_type_id(self) -> u32 {
        match self {
            Self::OnOffLight => 0x0100,
            Self::DimmableLight => 0x0101,
            Self::ColorTemperatureLight => 0x010C,
            Self::OnOffPlugInUnit => 0x010A,
            Self::ContactSensor => 0x0015,
            Self::Thermostat => 0x0301,
            Self::AirQualitySensor => 0x002C,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatterEndpoint {
    pub endpoint_id: u16,
    pub entity_id: String,
    pub name: String,
    pub room: String,
    pub device_type: MatterDeviceType,
    pub device_type_id: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatterPairingInfo {
    pub manual_code: String,
    pub qr_payload: String,
    pub discriminator: u16,
    pub passcode: u32,
    pub vendor_id: u16,
    pub product_id: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatterBridgeStatus {
    pub enabled: bool,
    pub listening: bool,
    pub port: u16,
    pub device_name: String,
    pub commissioned_fabrics: u8,
    pub commissioning_open: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interface: Option<String>,
    pub pairing: Option<MatterPairingInfo>,
    pub endpoints: Vec<MatterEndpoint>,
}

/// Command received from a Matter controller (Apple Home / Google Home / Alexa)
/// targeting a bridged `domusd` entity.
#[derive(Debug, Clone)]
pub struct MatterInboundCommand {
    pub entity_id: String,
    pub desired: TraitValue,
    pub reason: String,
}

/// Computes the CSA-compliant Matter QR payload (`MT:...`) and 11-digit
/// Verhoeff-checked manual pairing code using `rs-matter`.
pub fn compute_pairing_info(cfg: &MatterBridgeConfig) -> Result<MatterPairingInfo> {
    if cfg.discriminator > 0x0FFF {
        anyhow::bail!("matter discriminator must be 12-bit (0..=4095)");
    }
    if cfg.passcode == 0 || cfg.passcode >= (1 << 27) {
        anyhow::bail!("matter passcode out of 27-bit range");
    }
    let mut password = Spake2pVerifierPassword::new();
    password
        .access_mut()
        .copy_from_slice(&cfg.passcode.to_le_bytes());
    let comm_data = BasicCommData {
        password,
        discriminator: cfg.discriminator,
    };
    let manual_code = comm_data.compute_pretty_pairing_code().to_string();
    let payload = QrPayload::new(
        DiscoveryCapabilities::IP,
        CommFlowType::Standard,
        comm_data,
        cfg.vendor_id,
        cfg.product_id,
        "DOMUSD-01",
        no_optional_data,
    );
    if !payload.is_valid() {
        anyhow::bail!("invalid Matter onboarding parameters (check passcode/discriminator)");
    }
    let mut buf = [0u8; 128];
    let (qr_str, _) = payload
        .as_str(&mut buf)
        .map_err(|e| anyhow::anyhow!("encoding Matter QR payload: {e:?}"))?;
    Ok(MatterPairingInfo {
        manual_code,
        qr_payload: qr_str.to_string(),
        discriminator: cfg.discriminator,
        passcode: cfg.passcode,
        vendor_id: cfg.vendor_id,
        product_id: cfg.product_id,
    })
}

/// Builds deterministic bridged Matter endpoints (starting at endpoint 2;
/// endpoint 0 is Root Node and endpoint 1 is the Aggregator) for all entities
/// marked `matter_expose = true`.
pub fn build_endpoints(config: &DomusConfig) -> Vec<MatterEndpoint> {
    let mut endpoints = Vec::new();
    let mut next_ep: u16 = 2;
    for (entity_id, entity) in &config.entities {
        if !entity.matter_expose {
            continue;
        }
        let trait_kinds: Vec<TraitKind> = entity.traits.keys().copied().collect();
        let Some(device_type) = classify_matter_device(&trait_kinds, &entity.tags) else {
            continue;
        };
        endpoints.push(MatterEndpoint {
            endpoint_id: next_ep,
            entity_id: entity_id.clone(),
            name: entity.name.clone().unwrap_or_else(|| entity_id.clone()),
            room: entity.room.clone(),
            device_type,
            device_type_id: device_type.device_type_id(),
        });
        next_ep = next_ep.saturating_add(1);
    }
    endpoints
}

fn classify_matter_device(traits: &[TraitKind], tags: &[String]) -> Option<MatterDeviceType> {
    let has = |k: TraitKind| traits.contains(&k);
    if has(TraitKind::ColorTemp) && has(TraitKind::Dimmable) {
        Some(MatterDeviceType::ColorTemperatureLight)
    } else if has(TraitKind::Dimmable) {
        Some(MatterDeviceType::DimmableLight)
    } else if has(TraitKind::Switchable) {
        if tags.iter().any(|t| t == "lighting" || t == "light") {
            Some(MatterDeviceType::OnOffLight)
        } else {
            Some(MatterDeviceType::OnOffPlugInUnit)
        }
    } else if has(TraitKind::Climate) {
        Some(MatterDeviceType::Thermostat)
    } else if has(TraitKind::ContactSensor) {
        Some(MatterDeviceType::ContactSensor)
    } else if has(TraitKind::AirQuality) {
        Some(MatterDeviceType::AirQualitySensor)
    } else {
        None
    }
}

#[derive(Clone)]
pub struct MatterBridge {
    config: MatterBridgeConfig,
    status: Arc<RwLock<MatterBridgeStatus>>,
    shared_state: Arc<StdRwLock<SharedBridgeState>>,
    control_tx: Option<mpsc::UnboundedSender<BridgeControl>>,
}

impl MatterBridge {
    /// Start the Matter bridge (binding UDP + mDNS when `cfg.enabled` is true)
    /// and return a handle plus an inbound command receiver for `KernelRuntime`.
    pub fn start(
        cfg: MatterBridgeConfig,
        domus_cfg: &DomusConfig,
    ) -> (Self, mpsc::Receiver<MatterInboundCommand>) {
        let (cmd_tx, cmd_rx) = mpsc::channel(128);
        let endpoints = build_endpoints(domus_cfg);
        let shared_state = Arc::new(StdRwLock::new(SharedBridgeState::from_endpoints(
            &endpoints,
        )));

        let pairing = if cfg.enabled {
            match compute_pairing_info(&cfg) {
                Ok(p) => Some(p),
                Err(err) => {
                    warn!(error = %err, "failed to compute Matter pairing payload");
                    None
                }
            }
        } else {
            None
        };

        let status = Arc::new(RwLock::new(MatterBridgeStatus {
            enabled: cfg.enabled,
            listening: false,
            port: cfg.port,
            device_name: cfg.device_name.clone(),
            commissioned_fabrics: 0,
            commissioning_open: false,
            interface: None,
            pairing: pairing.clone(),
            endpoints: endpoints.clone(),
        }));

        let control_tx = if cfg.enabled && pairing.is_some() {
            let (ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
            if let Some(p) = &pairing {
                info!(
                    port = cfg.port,
                    endpoints = endpoints.len(),
                    manual_code = %p.manual_code,
                    qr_payload = %p.qr_payload,
                    "starting live Matter bridge (UDP + mDNS)"
                );
            }
            spawn_matter_stack(
                cfg.clone(),
                shared_state.clone(),
                status.clone(),
                cmd_tx,
                ctrl_rx,
            );
            Some(ctrl_tx)
        } else {
            None
        };

        (
            Self {
                config: cfg,
                status,
                shared_state,
                control_tx,
            },
            cmd_rx,
        )
    }

    /// Update bridged endpoints on config reload and notify subscribed Matter controllers.
    pub async fn reload_endpoints(&self, domus_cfg: &DomusConfig) {
        let endpoints = build_endpoints(domus_cfg);
        {
            let mut guard = self
                .shared_state
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.merge_endpoints(&endpoints);
        }
        {
            let mut st = self.status.write().await;
            st.endpoints = endpoints;
        }
        if let Some(tx) = &self.control_tx {
            let _ = tx.send(BridgeControl::EndpointsReloaded);
        }
    }

    /// Push a live `domusd` observation into the bridged Matter endpoint state
    /// and notify subscribed Matter controllers (Apple Home, Google Home, Alexa).
    pub fn sync_observation(&self, entity_id: &str, value: &TraitValue, quality: ValueQuality) {
        let notifs = apply_observation_to_state(&self.shared_state, entity_id, value, quality);
        if let Some(tx) = &self.control_tx {
            for (endpoint_id, cluster_id, attr_id) in notifs {
                let _ = tx.send(BridgeControl::AttrChanged {
                    endpoint_id,
                    cluster_id,
                    attr_id,
                });
            }
        }
    }

    /// Update only reachability for a bridged entity when no trait payload is present.
    pub fn sync_reachability(&self, entity_id: &str, quality: ValueQuality) {
        if let Some((endpoint_id, cluster_id, attr_id)) =
            apply_reachability_to_state(&self.shared_state, entity_id, quality)
            && let Some(tx) = &self.control_tx
        {
            let _ = tx.send(BridgeControl::AttrChanged {
                endpoint_id,
                cluster_id,
                attr_id,
            });
        }
    }

    /// Re-open the Matter Basic Commissioning Window (15 minutes) so a new
    /// controller (e.g. Apple Home or Google Home) can commission the bridge.
    pub async fn open_commissioning_window(&self) -> Result<MatterBridgeStatus> {
        let Some(tx) = &self.control_tx else {
            anyhow::bail!("Matter bridge is not enabled");
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        tx.send(BridgeControl::OpenCommissioningWindow(reply_tx))
            .map_err(|_| anyhow::anyhow!("Matter bridge task is not running"))?;
        match reply_rx.await {
            Ok(Ok(())) => Ok(self.status().await),
            Ok(Err(err)) => anyhow::bail!("failed to open commissioning window: {err}"),
            Err(_) => anyhow::bail!("Matter bridge dropped commissioning window request"),
        }
    }

    pub async fn status(&self) -> MatterBridgeStatus {
        self.status.read().await.clone()
    }

    pub fn config(&self) -> &MatterBridgeConfig {
        &self.config
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stack::{
        kelvin_to_mireds, matter_level_to_pct, mireds_to_kelvin, pct_to_matter_level,
    };

    #[test]
    fn generates_valid_matter_qr_and_manual_pairing_code() {
        let cfg = MatterBridgeConfig {
            enabled: true,
            ..Default::default()
        };
        let info = compute_pairing_info(&cfg).unwrap();
        assert!(info.qr_payload.starts_with("MT:"));
        assert_eq!(info.manual_code.len(), 13); // XXXX-XXX-XXXX
        assert_eq!(info.manual_code, "3497-011-2332");
    }

    #[test]
    fn converts_brightness_and_color_temp_units_cleanly() {
        assert_eq!(pct_to_matter_level(0.0), 1);
        assert_eq!(pct_to_matter_level(50.0), 127);
        assert_eq!(pct_to_matter_level(100.0), 254);
        assert_eq!(matter_level_to_pct(127), 50.0);
        assert_eq!(matter_level_to_pct(254), 100.0);

        let mireds_2700 = kelvin_to_mireds(2700);
        assert!((369..=371).contains(&mireds_2700));
        assert!((2690..=2710).contains(&mireds_to_kelvin(mireds_2700)));
    }

    #[test]
    fn filters_virtual_and_vpn_interfaces() {
        use crate::stack::is_virtual_or_vpn_interface;
        assert!(!is_virtual_or_vpn_interface("enp0s31f6"));
        assert!(!is_virtual_or_vpn_interface("eth0"));
        assert!(!is_virtual_or_vpn_interface("wlan0"));
        assert!(is_virtual_or_vpn_interface("lo"));
        assert!(is_virtual_or_vpn_interface("tailscale0"));
        assert!(is_virtual_or_vpn_interface("podman0"));
        assert!(is_virtual_or_vpn_interface("docker0"));
        assert!(is_virtual_or_vpn_interface("veth1234"));
    }

    #[test]
    fn observation_sync_updates_state_and_bumps_datavers() {
        let ep = MatterEndpoint {
            endpoint_id: 2,
            entity_id: "living_room.lamp".to_string(),
            name: "Lamp".to_string(),
            room: "living_room".to_string(),
            device_type: MatterDeviceType::ColorTemperatureLight,
            device_type_id: MatterDeviceType::ColorTemperatureLight.device_type_id(),
        };
        let state = StdRwLock::new(SharedBridgeState::from_endpoints(&[ep]));

        let n1 = apply_observation_to_state(
            &state,
            "living_room.lamp",
            &TraitValue::Switchable { on: true },
            ValueQuality::Ok,
        );
        assert_eq!(n1.len(), 1);
        assert_eq!(state.read().unwrap().dataver_on_off, 2);

        // Redundant observation should not emit a notification or bump dataver.
        let n_dup = apply_observation_to_state(
            &state,
            "living_room.lamp",
            &TraitValue::Switchable { on: true },
            ValueQuality::Ok,
        );
        assert!(n_dup.is_empty());
        assert_eq!(state.read().unwrap().dataver_on_off, 2);

        // Brightness + Unavailable should emit two notifications and bump both datavers.
        let n2 = apply_observation_to_state(
            &state,
            "living_room.lamp",
            &TraitValue::Dimmable {
                brightness_pct: 50.0,
            },
            ValueQuality::Unavailable,
        );
        assert_eq!(n2.len(), 2);
        {
            let g = state.read().unwrap();
            assert_eq!(g.endpoints[0].level, 127);
            assert!(!g.endpoints[0].reachable);
            assert_eq!(g.dataver_level, 2);
            assert_eq!(g.dataver_bridged_info, 2);
        }
    }

    #[tokio::test]
    async fn live_matter_stack_starts_and_opens_commissioning_window() {
        let sock = std::net::UdpSocket::bind("[::]:0").expect("bind ephemeral udp port");
        let port = sock.local_addr().unwrap().port();
        drop(sock);

        let dir = std::env::temp_dir().join(format!(
            "domusd-matter-test-{}-{}",
            std::process::id(),
            port
        ));
        let cfg = MatterBridgeConfig {
            enabled: true,
            port,
            storage_dir: Some(dir.clone()),
            ..Default::default()
        };
        let (bridge, _rx) = MatterBridge::start(cfg, &DomusConfig::default());

        // Wait up to 5s for the background stack thread to reach listening=true.
        let mut status = bridge.status().await;
        for _ in 0..50 {
            if status.listening {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            status = bridge.status().await;
        }

        assert!(
            status.listening,
            "Matter stack should report listening=true"
        );
        assert!(
            status.commissioning_open,
            "uncommissioned bridge should auto-open commissioning window"
        );
        assert_eq!(status.commissioned_fabrics, 0);
        assert_eq!(status.port, port);

        // Re-opening when already open should succeed idempotently.
        let status2 = bridge.open_commissioning_window().await.unwrap();
        assert!(status2.commissioning_open);

        if let Some(tx) = &bridge.control_tx {
            let _ = tx.send(BridgeControl::Shutdown);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
