//! Unified local hardware command dispatcher across all native LAN drivers.
//!
//! Enforces per-driver `read_only` safety so Strangler-Fig migration off Home
//! Assistant can proceed one native protocol at a time.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use atv::MrpCommand;
use domus_core::{MediaPlaybackState, TraitValue};
use tokio::sync::{Notify, RwLock};

use crate::apple_tv::AppleTvCommandHandle;
use crate::esphome::{esphome_press_button, esphome_set_climate, esphome_set_switch};
use crate::esphome_api::EspHomeNativeHandle;
use crate::leap::{LeapCommandHandle, parse_zone_id};
use crate::nest_sdm::NestSdmCommandHandle;
use crate::smarthq::SmartHqCommandHandle;
use crate::sonos::{
    SonosMediaCommand, SonosUuidMap, sonos_apply_media_player, sonos_transport_action,
};
use crate::tuya::{TuyaCommandHandle, parse_tuya_device_selector};
use crate::webos::{WebOsCommand, WebOsCommandHandle};
use crate::zigbee2mqtt::Z2mCommandHandle;
use crate::{LifxBulbState, lifx_set_color_temp, lifx_set_power, parse_mac_bytes};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DispatchOutcome {
    /// Command was dispatched to live hardware.
    Executed,
    /// Driver is configured `read_only = true` or has no native write backend;
    /// command logged as dry-run only.
    DryRun,
}

#[derive(Default)]
struct DispatcherState {
    lifx_read_only: bool,
    lifx_bulbs: Arc<RwLock<HashMap<String, LifxBulbState>>>,
    lifx_poll_now: Option<Arc<Notify>>,
    z2m_read_only: bool,
    z2m: Option<Z2mCommandHandle>,
    leap_read_only: bool,
    leap: Option<LeapCommandHandle>,
    sonos_targets: HashMap<String, (String, bool, Option<Arc<Notify>>)>,
    sonos_uuids: SonosUuidMap,
    media_presets: BTreeMap<String, String>,
    esphome_targets: HashMap<String, (String, bool)>,
    esphome_native_targets: HashMap<String, (bool, EspHomeNativeHandle)>,
    webos_targets: HashMap<String, (bool, WebOsCommandHandle)>,
    tuya_targets: HashMap<String, (bool, TuyaCommandHandle)>,
    apple_tv_targets: HashMap<String, (bool, AppleTvCommandHandle)>,
    nest_sdm_read_only: bool,
    nest_sdm: Option<NestSdmCommandHandle>,
    smarthq_read_only: bool,
    smarthq: Option<SmartHqCommandHandle>,
}

#[derive(Clone, Default)]
pub struct DriverDispatcher {
    state: Arc<RwLock<DispatcherState>>,
}

impl DriverDispatcher {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn reset(&self) {
        let mut st = self.state.write().await;
        *st = DispatcherState::default();
    }

    pub async fn set_media_presets(&self, presets: BTreeMap<String, String>) {
        let mut st = self.state.write().await;
        st.media_presets = presets;
    }

    pub async fn register_lifx(
        &self,
        read_only: bool,
        bulbs: Arc<RwLock<HashMap<String, LifxBulbState>>>,
        poll_now: Arc<Notify>,
    ) {
        let mut st = self.state.write().await;
        st.lifx_read_only = read_only;
        st.lifx_bulbs = bulbs;
        st.lifx_poll_now = Some(poll_now);
    }

    pub async fn register_z2m(&self, read_only: bool, handle: Z2mCommandHandle) {
        let mut st = self.state.write().await;
        st.z2m_read_only = read_only;
        st.z2m = Some(handle);
    }

    pub async fn register_leap(&self, read_only: bool, handle: LeapCommandHandle) {
        let mut st = self.state.write().await;
        st.leap_read_only = read_only;
        st.leap = Some(handle);
    }

    pub async fn register_sonos_uuids(&self, uuids: SonosUuidMap) {
        let mut st = self.state.write().await;
        st.sonos_uuids = uuids;
    }

    pub async fn register_sonos(
        &self,
        id: String,
        host: String,
        read_only: bool,
        poll_now: Option<Arc<Notify>>,
    ) {
        let mut st = self.state.write().await;
        st.sonos_targets.insert(id, (host, read_only, poll_now));
    }

    pub async fn register_esphome(&self, id: String, host: String, read_only: bool) {
        let mut st = self.state.write().await;
        st.esphome_targets.insert(id, (host, read_only));
    }

    pub async fn register_esphome_native(
        &self,
        id: String,
        read_only: bool,
        handle: EspHomeNativeHandle,
    ) {
        let mut st = self.state.write().await;
        st.esphome_native_targets.insert(id, (read_only, handle));
    }

    pub async fn register_webos(&self, id: String, read_only: bool, handle: WebOsCommandHandle) {
        let mut st = self.state.write().await;
        st.webos_targets.insert(id, (read_only, handle));
    }

    pub async fn register_apple_tv(
        &self,
        id: String,
        read_only: bool,
        handle: AppleTvCommandHandle,
    ) {
        let mut st = self.state.write().await;
        st.apple_tv_targets.insert(id, (read_only, handle));
    }

    pub async fn register_nest_sdm(&self, read_only: bool, handle: NestSdmCommandHandle) {
        let mut st = self.state.write().await;
        st.nest_sdm_read_only = read_only;
        st.nest_sdm = Some(handle);
    }

    pub async fn register_smarthq(&self, read_only: bool, handle: SmartHqCommandHandle) {
        let mut st = self.state.write().await;
        st.smarthq_read_only = read_only;
        st.smarthq = Some(handle);
    }

    pub async fn register_tuya(&self, id: String, read_only: bool, handle: TuyaCommandHandle) {
        let mut st = self.state.write().await;
        st.tuya_targets.insert(id, (read_only, handle));
    }

    pub async fn dispatch(
        &self,
        driver: &str,
        external_device: &str,
        desired: &TraitValue,
    ) -> anyhow::Result<DispatchOutcome> {
        match driver {
            "lifx" => {
                let (read_only, bulbs, poll_now) = {
                    let st = self.state.read().await;
                    (
                        st.lifx_read_only,
                        st.lifx_bulbs.clone(),
                        st.lifx_poll_now.clone(),
                    )
                };
                if read_only {
                    return Ok(DispatchOutcome::DryRun);
                }
                let mac_norm = external_device.trim().to_ascii_lowercase();
                let bulb = {
                    let map = bulbs.read().await;
                    map.get(&mac_norm).copied()
                }
                .ok_or_else(|| anyhow::anyhow!("LIFX bulb {mac_norm} IP not discovered yet"))?;
                let mac_bytes = parse_mac_bytes(&mac_norm)
                    .ok_or_else(|| anyhow::anyhow!("invalid LIFX MAC {mac_norm}"))?;
                match desired {
                    TraitValue::Switchable { on } => {
                        lifx_set_power(bulb.ip, mac_bytes, *on, 120).await?;
                    }
                    TraitValue::Dimmable { brightness_pct } => {
                        lifx_set_color_temp(bulb.ip, mac_bytes, *brightness_pct, bulb.kelvin, 120)
                            .await?;
                        if let Some(entry) = bulbs.write().await.get_mut(&mac_norm) {
                            entry.brightness_pct = brightness_pct.clamp(0.0, 100.0);
                        }
                    }
                    TraitValue::ColorTemp { kelvin } => {
                        lifx_set_color_temp(bulb.ip, mac_bytes, bulb.brightness_pct, *kelvin, 120)
                            .await?;
                        if let Some(entry) = bulbs.write().await.get_mut(&mac_norm) {
                            entry.kelvin = (*kelvin).clamp(1500, 9000);
                        }
                    }
                    _ => anyhow::bail!("LIFX driver cannot actuate {desired:?}"),
                }
                if let Some(notify) = poll_now {
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(160)).await;
                        notify.notify_one();
                    });
                }
                Ok(DispatchOutcome::Executed)
            }
            "zigbee2mqtt" => {
                let (read_only, handle) = {
                    let st = self.state.read().await;
                    (st.z2m_read_only, st.z2m.clone())
                };
                if read_only {
                    return Ok(DispatchOutcome::DryRun);
                }
                let handle = handle.ok_or_else(|| anyhow::anyhow!("zigbee2mqtt not connected"))?;
                handle.apply_trait(external_device, desired).await?;
                Ok(DispatchOutcome::Executed)
            }
            "lutron_leap" => {
                let (read_only, leap) = {
                    let st = self.state.read().await;
                    (st.leap_read_only, st.leap.clone())
                };
                if read_only {
                    return Ok(DispatchOutcome::DryRun);
                }
                let leap = leap.ok_or_else(|| anyhow::anyhow!("lutron_leap not connected"))?;
                let zone_id = parse_zone_id(external_device)
                    .ok_or_else(|| anyhow::anyhow!("invalid Lutron zone '{external_device}'"))?;
                let level_pct: u8 = match desired {
                    TraitValue::Switchable { on } => {
                        if *on {
                            100
                        } else {
                            0
                        }
                    }
                    TraitValue::Dimmable { brightness_pct } => {
                        brightness_pct.clamp(0.0, 100.0).round() as u8
                    }
                    _ => anyhow::bail!("lutron_leap cannot actuate {desired:?}"),
                };
                leap.send_zone_level(zone_id, level_pct)?;
                Ok(DispatchOutcome::Executed)
            }
            "sonos" => {
                let (target, presets, uuids, all_hosts) = {
                    let st = self.state.read().await;
                    let all_hosts: Vec<(String, String)> = st
                        .sonos_targets
                        .iter()
                        .map(|(id, (host, _, _))| (id.clone(), host.clone()))
                        .collect();
                    (
                        st.sonos_targets.get(external_device).cloned(),
                        st.media_presets.clone(),
                        st.sonos_uuids.clone(),
                        all_hosts,
                    )
                };
                let Some((host, read_only, poll_now)) = target else {
                    return Ok(DispatchOutcome::DryRun);
                };
                if read_only {
                    return Ok(DispatchOutcome::DryRun);
                }
                let res = match desired {
                    TraitValue::MediaPlayer {
                        state,
                        volume,
                        content_id,
                        repeat,
                        group_members,
                        ..
                    } => {
                        let coordinator_uuid = uuids.read().await.get(external_device).cloned();
                        sonos_apply_media_player(
                            &host,
                            SonosMediaCommand {
                                state: Some(*state),
                                volume: *volume,
                                content_id: content_id.as_deref(),
                                repeat: repeat.as_deref(),
                                group_members,
                            },
                            &presets,
                            coordinator_uuid.as_deref(),
                            &all_hosts,
                        )
                        .await
                    }
                    TraitValue::TriggerOnly {
                        action: Some(action),
                    } => {
                        let coordinator_uuid = uuids.read().await.get(external_device).cloned();
                        sonos_transport_action(
                            &host,
                            action,
                            coordinator_uuid.as_deref(),
                            &all_hosts,
                        )
                        .await
                    }
                    _ => anyhow::bail!("sonos driver cannot actuate {desired:?}"),
                };
                if let Some(notify) = poll_now {
                    notify.notify_one();
                }
                res?;
                Ok(DispatchOutcome::Executed)
            }
            "esphome" => {
                // external_device format: "<node_id>:<domain>-<object_id>"
                let Some((node_id, entity_part)) = external_device.split_once(':') else {
                    return Ok(DispatchOutcome::DryRun);
                };
                let (native, http_target) = {
                    let st = self.state.read().await;
                    (
                        st.esphome_native_targets.get(node_id).cloned(),
                        st.esphome_targets.get(node_id).cloned(),
                    )
                };
                if let Some((read_only, handle)) = native {
                    if read_only {
                        return Ok(DispatchOutcome::DryRun);
                    }
                    if let Some(btn_id) = entity_part.strip_prefix("button-") {
                        handle.press_button(btn_id).await?;
                        return Ok(DispatchOutcome::Executed);
                    } else if let Some(climate_id) = entity_part.strip_prefix("climate-") {
                        let TraitValue::Climate {
                            mode,
                            target_temp_c,
                            ..
                        } = desired
                        else {
                            anyhow::bail!("esphome climate entity cannot actuate {desired:?}");
                        };
                        handle.set_climate(climate_id, mode, *target_temp_c).await?;
                        return Ok(DispatchOutcome::Executed);
                    } else if let Some(sw_id) = entity_part.strip_prefix("switch-") {
                        let TraitValue::Switchable { on } = desired else {
                            anyhow::bail!("esphome switch entity cannot actuate {desired:?}");
                        };
                        handle.set_switch(sw_id, *on).await?;
                        return Ok(DispatchOutcome::Executed);
                    } else if let Some(light_id) = entity_part.strip_prefix("light-") {
                        let TraitValue::Switchable { on } = desired else {
                            anyhow::bail!("esphome light entity cannot actuate {desired:?}");
                        };
                        handle.set_light(light_id, *on).await?;
                        return Ok(DispatchOutcome::Executed);
                    }
                    return Ok(DispatchOutcome::DryRun);
                }
                let Some((host, read_only)) = http_target else {
                    return Ok(DispatchOutcome::DryRun);
                };
                if read_only {
                    return Ok(DispatchOutcome::DryRun);
                }
                if let Some(btn_id) = entity_part.strip_prefix("button-") {
                    esphome_press_button(&host, btn_id).await?;
                    Ok(DispatchOutcome::Executed)
                } else if let Some(climate_id) = entity_part.strip_prefix("climate-") {
                    let TraitValue::Climate {
                        mode,
                        target_temp_c,
                        ..
                    } = desired
                    else {
                        anyhow::bail!("esphome climate entity cannot actuate {desired:?}");
                    };
                    esphome_set_climate(&host, climate_id, mode, *target_temp_c).await?;
                    Ok(DispatchOutcome::Executed)
                } else if let Some(sw_id) = entity_part.strip_prefix("switch-") {
                    let TraitValue::Switchable { on } = desired else {
                        anyhow::bail!("esphome switch entity cannot actuate {desired:?}");
                    };
                    esphome_set_switch(&host, "switch", sw_id, *on).await?;
                    Ok(DispatchOutcome::Executed)
                } else if let Some(light_id) = entity_part.strip_prefix("light-") {
                    let TraitValue::Switchable { on } = desired else {
                        anyhow::bail!("esphome light entity cannot actuate {desired:?}");
                    };
                    esphome_set_switch(&host, "light", light_id, *on).await?;
                    Ok(DispatchOutcome::Executed)
                } else {
                    Ok(DispatchOutcome::DryRun)
                }
            }
            "webos" => {
                let target = {
                    let st = self.state.read().await;
                    st.webos_targets.get(external_device).cloned()
                };
                let Some((read_only, handle)) = target else {
                    return Ok(DispatchOutcome::DryRun);
                };
                if read_only {
                    return Ok(DispatchOutcome::DryRun);
                }
                match desired {
                    TraitValue::MediaPlayer {
                        state,
                        volume,
                        content_id,
                        ..
                    } => {
                        if let Some(vol) = volume.filter(|v| v.is_finite())
                            && handle.is_connected()
                        {
                            let v = (vol.clamp(0.0, 1.0) * 100.0).round() as u8;
                            handle.send(WebOsCommand::SetVolume(v))?;
                        }
                        if let Some(app_id) = content_id
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            && handle.is_connected()
                        {
                            handle.send(WebOsCommand::LaunchApp(app_id.to_string()))?;
                        }
                        match state {
                            MediaPlaybackState::Off if handle.is_connected() => {
                                handle.send(WebOsCommand::PowerOff)?;
                            }
                            MediaPlaybackState::Playing => {
                                if handle.is_connected() {
                                    if content_id.is_none() {
                                        handle.send(WebOsCommand::MediaPlay)?;
                                    }
                                } else {
                                    handle.wake_on_lan().await?;
                                }
                            }
                            MediaPlaybackState::Paused if handle.is_connected() => {
                                handle.send(WebOsCommand::MediaPause)?;
                            }
                            MediaPlaybackState::Idle if handle.is_connected() => {
                                handle.send(WebOsCommand::MediaStop)?;
                            }
                            _ => {}
                        }
                        Ok(DispatchOutcome::Executed)
                    }
                    TraitValue::Switchable { on } => {
                        if *on {
                            if !handle.is_connected() {
                                handle.wake_on_lan().await?;
                            }
                        } else if handle.is_connected() {
                            handle.send(WebOsCommand::PowerOff)?;
                        }
                        Ok(DispatchOutcome::Executed)
                    }
                    _ => anyhow::bail!("webos driver cannot actuate {desired:?}"),
                }
            }
            "tuya" => {
                let (target_id, dp_override) = parse_tuya_device_selector(external_device);
                let target = {
                    let st = self.state.read().await;
                    st.tuya_targets.get(target_id).cloned()
                };
                let Some((read_only, handle)) = target else {
                    return Ok(DispatchOutcome::DryRun);
                };
                if read_only {
                    return Ok(DispatchOutcome::DryRun);
                }
                match desired {
                    TraitValue::Switchable { on } => {
                        handle.set_switch(dp_override, *on).await?;
                        Ok(DispatchOutcome::Executed)
                    }
                    _ => anyhow::bail!("tuya driver cannot actuate {desired:?}"),
                }
            }
            "apple_tv" => {
                let (target_id, default_action) = external_device
                    .split_once(':')
                    .map_or((external_device, None), |(id, act)| (id, Some(act)));
                let target = {
                    let st = self.state.read().await;
                    st.apple_tv_targets.get(target_id).cloned()
                };
                let Some((read_only, handle)) = target else {
                    return Ok(DispatchOutcome::DryRun);
                };
                if read_only {
                    return Ok(DispatchOutcome::DryRun);
                }
                match desired {
                    TraitValue::MediaPlayer {
                        state, content_id, ..
                    } => {
                        if let Some(app_id) = content_id
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            handle.launch_app(app_id).await?;
                            return Ok(DispatchOutcome::Executed);
                        }
                        match state {
                            MediaPlaybackState::Off => handle.sleep().await?,
                            MediaPlaybackState::Playing => {
                                handle.wake().await?;
                                let _ = handle.send_playback(MrpCommand::Play).await;
                            }
                            MediaPlaybackState::Paused => {
                                handle.send_playback(MrpCommand::Pause).await?;
                            }
                            MediaPlaybackState::Idle => {
                                handle.send_playback(MrpCommand::Stop).await?;
                            }
                            MediaPlaybackState::Buffering | MediaPlaybackState::Unknown => {}
                        }
                        Ok(DispatchOutcome::Executed)
                    }
                    TraitValue::Switchable { on } => {
                        if *on {
                            handle.wake().await?;
                        } else {
                            handle.sleep().await?;
                        }
                        Ok(DispatchOutcome::Executed)
                    }
                    TraitValue::TriggerOnly { action } => {
                        let act = action.as_deref().or(default_action).unwrap_or("select");
                        handle.trigger_action(act).await?;
                        Ok(DispatchOutcome::Executed)
                    }
                    _ => anyhow::bail!("apple_tv driver cannot actuate {desired:?}"),
                }
            }
            "nest_sdm" => {
                let (read_only, handle) = {
                    let st = self.state.read().await;
                    (st.nest_sdm_read_only, st.nest_sdm.clone())
                };
                if read_only {
                    return Ok(DispatchOutcome::DryRun);
                }
                let Some(handle) = handle else {
                    return Ok(DispatchOutcome::DryRun);
                };
                let TraitValue::Climate {
                    mode,
                    target_temp_c,
                    ..
                } = desired
                else {
                    anyhow::bail!("nest_sdm driver cannot actuate {desired:?}");
                };
                handle
                    .set_climate(external_device, mode, *target_temp_c)
                    .await?;
                Ok(DispatchOutcome::Executed)
            }
            "smarthq" => {
                let (read_only, handle) = {
                    let st = self.state.read().await;
                    (st.smarthq_read_only, st.smarthq.clone())
                };
                if read_only {
                    return Ok(DispatchOutcome::DryRun);
                }
                let Some(handle) = handle else {
                    return Ok(DispatchOutcome::DryRun);
                };
                match desired {
                    TraitValue::Climate {
                        mode,
                        target_temp_c,
                        ..
                    } => {
                        handle
                            .set_oven_climate(external_device, mode, *target_temp_c)
                            .await?;
                        Ok(DispatchOutcome::Executed)
                    }
                    TraitValue::Switchable { on } => {
                        handle.set_oven_light(external_device, *on).await?;
                        Ok(DispatchOutcome::Executed)
                    }
                    _ => anyhow::bail!("smarthq driver cannot actuate {desired:?}"),
                }
            }
            _ => Ok(DispatchOutcome::DryRun),
        }
    }
}
