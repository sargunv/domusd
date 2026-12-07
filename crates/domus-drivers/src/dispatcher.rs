//! Unified local hardware command dispatcher across all native LAN drivers.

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
    SonosMediaCommand, SonosUuidMap, as_radio_uri, resolve_media_uri, sonos_apply_media_player,
    sonos_transport_action,
};
use crate::spotify::{SpotifyStreamer, is_spotify_uri};
use crate::tuya::{TuyaCommandHandle, parse_tuya_device_selector};
use crate::webos::{WebOsCommand, WebOsCommandHandle};
use crate::zigbee2mqtt::Z2mCommandHandle;
use crate::{LifxBulbState, lifx_set_color_temp, lifx_set_power, parse_mac_bytes};

#[derive(Default)]
struct DispatcherState {
    lifx_bulbs: Arc<RwLock<HashMap<String, LifxBulbState>>>,
    lifx_poll_now: Option<Arc<Notify>>,
    z2m: Option<Z2mCommandHandle>,
    leap: Option<LeapCommandHandle>,
    sonos_targets: HashMap<String, (String, Option<Arc<Notify>>)>,
    sonos_uuids: SonosUuidMap,
    media_presets: BTreeMap<String, String>,
    esphome_targets: HashMap<String, String>,
    esphome_native_targets: HashMap<String, EspHomeNativeHandle>,
    webos_targets: HashMap<String, WebOsCommandHandle>,
    tuya_targets: HashMap<String, TuyaCommandHandle>,
    apple_tv_targets: HashMap<String, AppleTvCommandHandle>,
    nest_sdm: Option<NestSdmCommandHandle>,
    smarthq: Option<SmartHqCommandHandle>,
}

#[derive(Clone, Default)]
pub struct DriverDispatcher {
    state: Arc<RwLock<DispatcherState>>,
    /// Lives outside `state` so driver restarts do not cut a playing Spotify stream.
    spotify: SpotifyStreamer,
}

/// How a Sonos `media_player` command relates to Spotify playback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpotifyRoute<'a> {
    /// Not Spotify content: plain Sonos control.
    None,
    /// Start (or keep) streaming this Spotify URI to the speaker.
    Play(&'a str),
    /// Spotify content without a playing intent: control the speaker, load nothing.
    Hold,
}

fn spotify_route(state: MediaPlaybackState, resolved_uri: Option<&str>) -> SpotifyRoute<'_> {
    match resolved_uri {
        Some(uri) if is_spotify_uri(uri) => {
            if state == MediaPlaybackState::Playing {
                SpotifyRoute::Play(uri.trim())
            } else {
                SpotifyRoute::Hold
            }
        }
        _ => SpotifyRoute::None,
    }
}

/// Whether a command ends the Spotify stream feeding the speaker it targets.
fn ends_spotify_stream(
    state: MediaPlaybackState,
    route: SpotifyRoute<'_>,
    loads_content: bool,
) -> bool {
    let stopping = matches!(state, MediaPlaybackState::Idle | MediaPlaybackState::Off);
    match route {
        SpotifyRoute::Play(_) => false,
        SpotifyRoute::Hold => stopping,
        SpotifyRoute::None => stopping || loads_content,
    }
}

impl DriverDispatcher {
    pub fn new() -> Self {
        Self::default()
    }

    /// The Spotify playback session shared with the HTTP stream route.
    pub fn spotify(&self) -> &SpotifyStreamer {
        &self.spotify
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
        bulbs: Arc<RwLock<HashMap<String, LifxBulbState>>>,
        poll_now: Arc<Notify>,
    ) {
        let mut st = self.state.write().await;
        st.lifx_bulbs = bulbs;
        st.lifx_poll_now = Some(poll_now);
    }

    pub async fn register_z2m(&self, handle: Z2mCommandHandle) {
        let mut st = self.state.write().await;
        st.z2m = Some(handle);
    }

    pub async fn register_leap(&self, handle: LeapCommandHandle) {
        let mut st = self.state.write().await;
        st.leap = Some(handle);
    }

    pub async fn register_sonos_uuids(&self, uuids: SonosUuidMap) {
        let mut st = self.state.write().await;
        st.sonos_uuids = uuids;
    }

    pub async fn register_sonos(&self, id: String, host: String, poll_now: Option<Arc<Notify>>) {
        let mut st = self.state.write().await;
        st.sonos_targets.insert(id, (host, poll_now));
    }

    pub async fn register_esphome(&self, id: String, host: String) {
        let mut st = self.state.write().await;
        st.esphome_targets.insert(id, host);
    }

    pub async fn register_esphome_native(&self, id: String, handle: EspHomeNativeHandle) {
        let mut st = self.state.write().await;
        st.esphome_native_targets.insert(id, handle);
    }

    pub async fn register_webos(&self, id: String, handle: WebOsCommandHandle) {
        let mut st = self.state.write().await;
        st.webos_targets.insert(id, handle);
    }

    pub async fn register_apple_tv(&self, id: String, handle: AppleTvCommandHandle) {
        let mut st = self.state.write().await;
        st.apple_tv_targets.insert(id, handle);
    }

    pub async fn register_nest_sdm(&self, handle: NestSdmCommandHandle) {
        let mut st = self.state.write().await;
        st.nest_sdm = Some(handle);
    }

    pub async fn register_smarthq(&self, handle: SmartHqCommandHandle) {
        let mut st = self.state.write().await;
        st.smarthq = Some(handle);
    }

    pub async fn register_tuya(&self, id: String, handle: TuyaCommandHandle) {
        let mut st = self.state.write().await;
        st.tuya_targets.insert(id, handle);
    }

    pub async fn dispatch(
        &self,
        driver: &str,
        external_device: &str,
        desired: &TraitValue,
    ) -> anyhow::Result<()> {
        match driver {
            "lifx" => {
                let (bulbs, poll_now) = {
                    let st = self.state.read().await;
                    (st.lifx_bulbs.clone(), st.lifx_poll_now.clone())
                };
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
                Ok(())
            }
            "zigbee2mqtt" => {
                let handle = self.state.read().await.z2m.clone();
                let handle = handle.ok_or_else(|| anyhow::anyhow!("zigbee2mqtt not connected"))?;
                handle.apply_trait(external_device, desired).await
            }
            "lutron_leap" => {
                let leap = self.state.read().await.leap.clone();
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
                leap.send_zone_level(zone_id, level_pct)
            }
            "sonos" => {
                let (target, presets, uuids, all_hosts) = {
                    let st = self.state.read().await;
                    let all_hosts: Vec<(String, String)> = st
                        .sonos_targets
                        .iter()
                        .map(|(id, (host, _))| (id.clone(), host.clone()))
                        .collect();
                    (
                        st.sonos_targets.get(external_device).cloned(),
                        st.media_presets.clone(),
                        st.sonos_uuids.clone(),
                        all_hosts,
                    )
                };
                let (host, poll_now) = target.ok_or_else(|| {
                    anyhow::anyhow!("sonos target '{external_device}' not configured")
                })?;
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
                        let content = content_id
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty());
                        let route =
                            spotify_route(*state, content.map(|c| resolve_media_uri(c, &presets)));
                        let res = async {
                            let radio_uri = match route {
                                SpotifyRoute::Play(uri) => {
                                    let repeat_one = repeat
                                        .as_deref()
                                        .is_some_and(|r| r.trim().eq_ignore_ascii_case("one"));
                                    let stream =
                                        self.spotify.play(uri, repeat_one, external_device).await?;
                                    Some(as_radio_uri(&stream.url).ok_or_else(|| {
                                        anyhow::anyhow!("spotify.stream_base_url must be http://")
                                    })?)
                                }
                                SpotifyRoute::None | SpotifyRoute::Hold => None,
                            };
                            // Sonos plays the live stream as radio, which has no play modes:
                            // Spotify repeat is done by looping Soloist instead.
                            let (content_id, repeat, title) = match route {
                                SpotifyRoute::Play(_) => (radio_uri.as_deref(), None, content),
                                SpotifyRoute::Hold => (None, None, None),
                                SpotifyRoute::None => (content, repeat.as_deref(), None),
                            };
                            sonos_apply_media_player(
                                &host,
                                SonosMediaCommand {
                                    state: Some(*state),
                                    volume: *volume,
                                    content_id,
                                    repeat,
                                    title,
                                    group_members,
                                },
                                &presets,
                                coordinator_uuid.as_deref(),
                                &all_hosts,
                            )
                            .await
                        }
                        .await;
                        let failed_start = res.is_err() && matches!(route, SpotifyRoute::Play(_));
                        if failed_start || ends_spotify_stream(*state, route, content.is_some()) {
                            self.spotify.stop_if_owned_by(external_device).await;
                        }
                        res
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
                res
            }
            "esphome" => {
                // external_device format: "<node_id>:<domain>-<object_id>"
                let (node_id, entity_part) = external_device
                    .split_once(':')
                    .ok_or_else(|| anyhow::anyhow!("invalid esphome device '{external_device}'"))?;
                let (native, http_target) = {
                    let st = self.state.read().await;
                    (
                        st.esphome_native_targets.get(node_id).cloned(),
                        st.esphome_targets.get(node_id).cloned(),
                    )
                };
                if let Some(handle) = native {
                    if let Some(btn_id) = entity_part.strip_prefix("button-") {
                        return handle.press_button(btn_id).await;
                    } else if let Some(climate_id) = entity_part.strip_prefix("climate-") {
                        let TraitValue::Climate {
                            mode,
                            target_temp_c,
                            ..
                        } = desired
                        else {
                            anyhow::bail!("esphome climate entity cannot actuate {desired:?}");
                        };
                        return handle.set_climate(climate_id, mode, *target_temp_c).await;
                    } else if let Some(sw_id) = entity_part.strip_prefix("switch-") {
                        let TraitValue::Switchable { on } = desired else {
                            anyhow::bail!("esphome switch entity cannot actuate {desired:?}");
                        };
                        return handle.set_switch(sw_id, *on).await;
                    } else if let Some(light_id) = entity_part.strip_prefix("light-") {
                        let TraitValue::Switchable { on } = desired else {
                            anyhow::bail!("esphome light entity cannot actuate {desired:?}");
                        };
                        return handle.set_light(light_id, *on).await;
                    }
                    anyhow::bail!("unsupported esphome entity '{entity_part}'");
                }
                let host = http_target
                    .ok_or_else(|| anyhow::anyhow!("esphome node '{node_id}' not configured"))?;
                if let Some(btn_id) = entity_part.strip_prefix("button-") {
                    esphome_press_button(&host, btn_id).await
                } else if let Some(climate_id) = entity_part.strip_prefix("climate-") {
                    let TraitValue::Climate {
                        mode,
                        target_temp_c,
                        ..
                    } = desired
                    else {
                        anyhow::bail!("esphome climate entity cannot actuate {desired:?}");
                    };
                    esphome_set_climate(&host, climate_id, mode, *target_temp_c).await
                } else if let Some(sw_id) = entity_part.strip_prefix("switch-") {
                    let TraitValue::Switchable { on } = desired else {
                        anyhow::bail!("esphome switch entity cannot actuate {desired:?}");
                    };
                    esphome_set_switch(&host, "switch", sw_id, *on).await
                } else if let Some(light_id) = entity_part.strip_prefix("light-") {
                    let TraitValue::Switchable { on } = desired else {
                        anyhow::bail!("esphome light entity cannot actuate {desired:?}");
                    };
                    esphome_set_switch(&host, "light", light_id, *on).await
                } else {
                    anyhow::bail!("unsupported esphome entity '{entity_part}'")
                }
            }
            "webos" => {
                let handle = self
                    .state
                    .read()
                    .await
                    .webos_targets
                    .get(external_device)
                    .cloned()
                    .ok_or_else(|| {
                        anyhow::anyhow!("webos target '{external_device}' not configured")
                    })?;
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
                        Ok(())
                    }
                    TraitValue::Switchable { on } => {
                        if *on {
                            if !handle.is_connected() {
                                handle.wake_on_lan().await?;
                            }
                        } else if handle.is_connected() {
                            handle.send(WebOsCommand::PowerOff)?;
                        }
                        Ok(())
                    }
                    _ => anyhow::bail!("webos driver cannot actuate {desired:?}"),
                }
            }
            "tuya" => {
                let (target_id, dp_override) = parse_tuya_device_selector(external_device);
                let handle = self
                    .state
                    .read()
                    .await
                    .tuya_targets
                    .get(target_id)
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("tuya target '{target_id}' not configured"))?;
                match desired {
                    TraitValue::Switchable { on } => handle.set_switch(dp_override, *on).await,
                    _ => anyhow::bail!("tuya driver cannot actuate {desired:?}"),
                }
            }
            "apple_tv" => {
                let (target_id, default_action) = external_device
                    .split_once(':')
                    .map_or((external_device, None), |(id, act)| (id, Some(act)));
                let handle = self
                    .state
                    .read()
                    .await
                    .apple_tv_targets
                    .get(target_id)
                    .cloned()
                    .ok_or_else(|| {
                        anyhow::anyhow!("apple_tv target '{target_id}' not configured")
                    })?;
                match desired {
                    TraitValue::MediaPlayer {
                        state, content_id, ..
                    } => {
                        if let Some(app_id) = content_id
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            return handle.launch_app(app_id).await;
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
                        Ok(())
                    }
                    TraitValue::Switchable { on } => {
                        if *on {
                            handle.wake().await
                        } else {
                            handle.sleep().await
                        }
                    }
                    TraitValue::TriggerOnly { action } => {
                        let act = action.as_deref().or(default_action).unwrap_or("select");
                        handle.trigger_action(act).await
                    }
                    _ => anyhow::bail!("apple_tv driver cannot actuate {desired:?}"),
                }
            }
            "nest_sdm" => {
                let handle = self
                    .state
                    .read()
                    .await
                    .nest_sdm
                    .clone()
                    .ok_or_else(|| anyhow::anyhow!("nest_sdm not configured"))?;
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
                    .await
            }
            "smarthq" => {
                let handle = self
                    .state
                    .read()
                    .await
                    .smarthq
                    .clone()
                    .ok_or_else(|| anyhow::anyhow!("smarthq not configured"))?;
                match desired {
                    TraitValue::Climate {
                        mode,
                        target_temp_c,
                        ..
                    } => {
                        handle
                            .set_oven_climate(external_device, mode, *target_temp_c)
                            .await
                    }
                    TraitValue::Switchable { on } => {
                        handle.set_oven_light(external_device, *on).await
                    }
                    _ => anyhow::bail!("smarthq driver cannot actuate {desired:?}"),
                }
            }
            other => anyhow::bail!("driver '{other}' does not support actuation"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_spotify_presets_to_the_stream() {
        let mut presets = BTreeMap::new();
        presets.insert(
            "rain_sleep".to_string(),
            "spotify:track:4uLU6hMCjMI75M1A2tKUQC".to_string(),
        );
        presets.insert(
            "radio".to_string(),
            "http://192.0.2.10:8000/stream".to_string(),
        );
        fn route<'a>(
            presets: &'a BTreeMap<String, String>,
            state: MediaPlaybackState,
            content: &'a str,
        ) -> SpotifyRoute<'a> {
            spotify_route(state, Some(resolve_media_uri(content, presets)))
        }
        assert_eq!(
            route(&presets, MediaPlaybackState::Playing, "rain_sleep"),
            SpotifyRoute::Play("spotify:track:4uLU6hMCjMI75M1A2tKUQC")
        );
        assert_eq!(
            route(&presets, MediaPlaybackState::Playing, "spotify:track:abc"),
            SpotifyRoute::Play("spotify:track:abc")
        );
        assert_eq!(
            route(&presets, MediaPlaybackState::Idle, "rain_sleep"),
            SpotifyRoute::Hold
        );
        assert_eq!(
            route(&presets, MediaPlaybackState::Playing, "radio"),
            SpotifyRoute::None
        );
        assert_eq!(
            spotify_route(MediaPlaybackState::Playing, None),
            SpotifyRoute::None
        );
    }

    #[test]
    fn idle_or_other_content_ends_the_spotify_stream() {
        use MediaPlaybackState::{Idle, Off, Paused, Playing};
        let play = SpotifyRoute::Play("spotify:track:abc");
        assert!(!ends_spotify_stream(Playing, play, true));
        assert!(ends_spotify_stream(Idle, SpotifyRoute::Hold, true));
        assert!(ends_spotify_stream(Off, SpotifyRoute::None, false));
        assert!(ends_spotify_stream(Playing, SpotifyRoute::None, true));
        assert!(!ends_spotify_stream(Paused, SpotifyRoute::Hold, true));
        assert!(!ends_spotify_stream(Playing, SpotifyRoute::None, false));
    }
}
