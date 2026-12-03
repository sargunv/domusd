//! Embedded Rust Matter bridge (`rs-matter`) exposing `domusd` entities over
//! local LAN for Alexa, Apple Home, and Google Home voice control.

use std::sync::Arc;

use anyhow::Result;
use domus_core::{DomusConfig, TraitKind, TraitValue};
use rs_matter::pairing::qr::{CommFlowType, QrPayload, no_optional_data};
use rs_matter::pairing::{BasicCommData, DiscoveryCapabilities, Spake2pVerifierPassword};
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;
use tracing::{info, warn};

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
    pub pairing: Option<MatterPairingInfo>,
    pub endpoints: Vec<MatterEndpoint>,
}

/// Command received from a Matter controller (Alexa / Apple Home / Google Home)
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
}

impl MatterBridge {
    pub fn start(cfg: MatterBridgeConfig, domus_cfg: &DomusConfig) -> Self {
        let endpoints = build_endpoints(domus_cfg);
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
            pairing: pairing.clone(),
            endpoints: endpoints.clone(),
        }));

        if cfg.enabled
            && let Some(p) = &pairing
        {
            info!(
                port = cfg.port,
                endpoints = endpoints.len(),
                manual_code = %p.manual_code,
                qr_payload = %p.qr_payload,
                "Matter bridge pairing catalog ready (UDP commissioning transport not yet active)"
            );
        }

        Self {
            config: cfg,
            status,
        }
    }

    pub async fn reload_endpoints(&self, domus_cfg: &DomusConfig) {
        let endpoints = build_endpoints(domus_cfg);
        let mut st = self.status.write().await;
        st.endpoints = endpoints;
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
}
