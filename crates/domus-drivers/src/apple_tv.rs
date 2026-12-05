//! Native local-first Apple TV driver for `domusd` powered by the standalone
//! `atv` crate (Companion Link / OPACK + AirPlay 2 / tunneled MRP).
//!
//! Combines both protocols under a single resilient supervisor:
//! - **Companion Link** (`_companion-link._tcp`, ephemeral port resolved via mDNS):
//!   power state (`FetchAttentionState` + `TVSystemStatus`), wake/sleep, remote HID
//!   buttons, and app launching.
//! - **AirPlay 2 + Tunneled MRP** (`_airplay._tcp`, port 7000): live Now Playing
//!   playback state (`playing` / `paused` / `idle`), title, app bundle ID, and
//!   transport controls (`Play`, `Pause`, `Stop`, `NextTrack`, `PreviousTrack`).

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, bail};
use atv::{
    AirPlayMrpClient, CompanionClient, CompanionEvent, HapCredentials, MediaControlCommand,
    MrpCommand, NowPlaying, PlaybackState, PowerState, RemoteButton, resolve_companion_port,
};
use chrono::Utc;
use domus_core::{
    DiscoveredDevice, DriverHealth, DriverStatus, MediaPlaybackState, TraitKind, TraitValue,
    ValueQuality,
};
use tokio::sync::{Mutex, RwLock, mpsc};
use tracing::{debug, info, warn};

use crate::DriverEvent;

/// Configuration for one native Apple TV device.
#[derive(Debug, Clone)]
pub struct AppleTvDeviceTarget {
    pub id: String,
    pub host: String,
    pub companion_port: Option<u16>,
    pub airplay_port: u16,
    pub companion_credentials: Option<HapCredentials>,
    pub airplay_credentials: Option<HapCredentials>,
    pub client_name: String,
    pub poll_interval_secs: u64,
}

#[derive(Debug, Default, Clone)]
struct SharedAtvState {
    power: PowerState,
    now_playing: NowPlaying,
    companion_connected: bool,
    airplay_connected: bool,
    companion_error: Option<String>,
    airplay_error: Option<String>,
}

/// Synthesize a `TraitValue::MediaPlayer` observation from Companion power
/// state + AirPlay 2/MRP `NowPlaying` metadata.
pub fn synthesize_media_player(power: PowerState, now_playing: &NowPlaying) -> TraitValue {
    if power == PowerState::Asleep {
        return TraitValue::MediaPlayer {
            state: MediaPlaybackState::Off,
            volume: None,
            title: None,
            content_id: None,
            repeat: None,
            group_members: Vec::new(),
        };
    }

    let state = match now_playing.state {
        PlaybackState::Playing | PlaybackState::Seeking => MediaPlaybackState::Playing,
        PlaybackState::Paused => MediaPlaybackState::Paused,
        PlaybackState::Idle | PlaybackState::Stopped => match power {
            PowerState::Asleep => MediaPlaybackState::Off,
            PowerState::Awake | PowerState::Screensaver | PowerState::Idle => {
                MediaPlaybackState::Idle
            }
            PowerState::Unknown => MediaPlaybackState::Idle,
        },
    };

    let title = now_playing
        .title
        .clone()
        .or_else(|| now_playing.app_name.clone());
    let content_id = now_playing.app_id.clone();

    TraitValue::MediaPlayer {
        state,
        volume: None,
        title,
        content_id,
        repeat: None,
        group_members: Vec::new(),
    }
}

/// Cloneable handle for sending live commands to an Apple TV target.
#[derive(Clone)]
pub struct AppleTvCommandHandle {
    companion: Arc<RwLock<Option<Arc<CompanionClient>>>>,
    airplay: Arc<RwLock<Option<Arc<AirPlayMrpClient>>>>,
    shared: Arc<Mutex<SharedAtvState>>,
}

impl AppleTvCommandHandle {
    /// Wake the Apple TV (Companion preferred, MRP fallback).
    pub async fn wake(&self) -> Result<()> {
        if let Some(comp) = self.companion.read().await.clone() {
            comp.wake().await?;
            return Ok(());
        }
        if let Some(ap) = self.airplay.read().await.clone() {
            ap.wake().await?;
            return Ok(());
        }
        bail!("Apple TV is not connected (neither Companion nor AirPlay)")
    }

    /// Put the Apple TV to sleep via Companion Link.
    pub async fn sleep(&self) -> Result<()> {
        if let Some(comp) = self.companion.read().await.clone() {
            comp.sleep().await?;
            return Ok(());
        }
        bail!("Apple TV Companion Link is not connected (required for sleep)")
    }

    /// Launch an installed app by bundle ID (e.g. `com.apple.TVWatchList`),
    /// waking the Apple TV first if it is asleep.
    pub async fn launch_app(&self, bundle_id: &str) -> Result<()> {
        let Some(comp) = self.companion.read().await.clone() else {
            bail!("Apple TV Companion Link is not connected (required to launch apps)");
        };
        let is_asleep = self.shared.lock().await.power == PowerState::Asleep;
        if is_asleep {
            let _ = comp.wake().await;
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
        comp.launch_app(bundle_id).await
    }

    /// Send an MRP playback command, falling back to Companion media control
    /// or HID PlayPause when AirPlay/MRP is not connected.
    pub async fn send_playback(&self, cmd: MrpCommand) -> Result<()> {
        if let Some(ap) = self.airplay.read().await.clone()
            && ap.is_alive()
        {
            ap.send_command(cmd).await?;
            return Ok(());
        }
        if let Some(comp) = self.companion.read().await.clone() {
            match cmd {
                MrpCommand::Play => comp.media_control(MediaControlCommand::Play).await?,
                MrpCommand::Pause | MrpCommand::Stop => {
                    comp.media_control(MediaControlCommand::Pause).await?
                }
                MrpCommand::TogglePlayPause => comp.press_button(RemoteButton::PlayPause).await?,
                MrpCommand::NextTrack => comp.media_control(MediaControlCommand::NextTrack).await?,
                MrpCommand::PreviousTrack => {
                    comp.media_control(MediaControlCommand::PreviousTrack)
                        .await?
                }
                _ => bail!("MRP command {cmd:?} requires an active AirPlay 2/MRP session"),
            }
            return Ok(());
        }
        bail!("Apple TV is not connected")
    }

    /// Send a named remote button or transport action (`up`, `down`, `left`,
    /// `right`, `select`, `menu`, `home`, `play_pause`, `volume_up`, `volume_down`,
    /// `wake`, `sleep`, `next_track`, `previous_track`, `play`, `pause`, `stop`,
    /// or `launch:<bundle_id>`).
    pub async fn trigger_action(&self, action: &str) -> Result<()> {
        let trimmed = action.trim();
        if let Some(bundle_id) = trimmed.strip_prefix("launch:") {
            return self.launch_app(bundle_id.trim()).await;
        }
        match trimmed.to_ascii_lowercase().as_str() {
            "play" => self.send_playback(MrpCommand::Play).await,
            "pause" => self.send_playback(MrpCommand::Pause).await,
            "stop" => self.send_playback(MrpCommand::Stop).await,
            "next" | "next_track" => self.send_playback(MrpCommand::NextTrack).await,
            "previous" | "prev" | "previous_track" => {
                self.send_playback(MrpCommand::PreviousTrack).await
            }
            "wake" | "power_on" | "on" => self.wake().await,
            "sleep" | "power_off" | "off" => self.sleep().await,
            other => {
                let Some(btn) = RemoteButton::parse(other) else {
                    bail!("unknown Apple TV remote action `{trimmed}`");
                };
                let Some(comp) = self.companion.read().await.clone() else {
                    bail!("Apple TV Companion Link is not connected (required for remote buttons)");
                };
                comp.press_button(btn).await
            }
        }
    }
}

async fn emit_snapshot(
    target: &AppleTvDeviceTarget,
    shared: &Arc<Mutex<SharedAtvState>>,
    tx: &mpsc::Sender<DriverEvent>,
) {
    let st = shared.lock().await.clone();
    let driver_name = format!("apple_tv:{}", target.id);
    let any_connected = st.companion_connected || st.airplay_connected;

    let mut parts = Vec::new();
    if target.companion_credentials.is_some() {
        if st.companion_connected {
            parts.push(format!("companion:{:?}", st.power).to_ascii_lowercase());
        } else {
            let reason = st.companion_error.as_deref().unwrap_or("reconnecting");
            parts.push(format!("companion offline ({reason})"));
        }
    }
    if target.airplay_credentials.is_some() {
        if st.airplay_connected {
            parts.push(format!("airplay/mrp:{:?}", st.now_playing.state).to_ascii_lowercase());
        } else {
            let reason = st.airplay_error.as_deref().unwrap_or("reconnecting");
            parts.push(format!("airplay offline ({reason})"));
        }
    }

    let _ = tx
        .send(DriverEvent::Health(DriverHealth {
            driver: driver_name,
            status: if any_connected {
                DriverStatus::Healthy
            } else {
                DriverStatus::Degraded
            },
            message: Some(parts.join(", ")),
            last_seen: Utc::now(),
        }))
        .await;

    if any_connected {
        let now = Utc::now();
        let _ = tx
            .send(DriverEvent::Discovery(DiscoveredDevice {
                driver: "apple_tv".to_string(),
                external_id: target.id.clone(),
                name: format!("Apple TV {}", target.id),
                manufacturer: Some("Apple".to_string()),
                model: Some(format!("tvOS {}", target.host)),
                suggested_traits: vec![TraitKind::MediaPlayer, TraitKind::TriggerOnly],
                first_seen: now,
                last_seen: now,
            }))
            .await;

        let val = synthesize_media_player(st.power, &st.now_playing);
        let _ = tx
            .send(DriverEvent::Observation {
                driver: "apple_tv".to_string(),
                external_device: target.id.clone(),
                values: vec![val],
                quality: ValueQuality::Ok,
            })
            .await;
    }
}

struct AbortOnDrop(Vec<tokio::task::JoinHandle<()>>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        for h in &self.0 {
            h.abort();
        }
    }
}

/// Spawn the native Apple TV supervisor (Companion Link + AirPlay 2 / tunneled MRP).
pub fn spawn_apple_tv_driver(
    target: AppleTvDeviceTarget,
    tx: mpsc::Sender<DriverEvent>,
) -> (tokio::task::JoinHandle<()>, AppleTvCommandHandle) {
    let companion_slot: Arc<RwLock<Option<Arc<CompanionClient>>>> = Arc::new(RwLock::new(None));
    let airplay_slot: Arc<RwLock<Option<Arc<AirPlayMrpClient>>>> = Arc::new(RwLock::new(None));
    let shared = Arc::new(Mutex::new(SharedAtvState::default()));

    let handle = AppleTvCommandHandle {
        companion: companion_slot.clone(),
        airplay: airplay_slot.clone(),
        shared: shared.clone(),
    };

    let task = tokio::spawn(async move {
        let mut sub_tasks = AbortOnDrop(Vec::new());

        // 1. Companion Link connection loop (ephemeral mDNS port resolution + OPACK session).
        if let Some(comp_creds) = target.companion_credentials.clone() {
            let target_c = target.clone();
            let slot_c = companion_slot.clone();
            let shared_c = shared.clone();
            let tx_c = tx.clone();
            sub_tasks.0.push(tokio::spawn(async move {
                let mut backoff = Duration::from_secs(2);
                let poll_interval = Duration::from_secs(target_c.poll_interval_secs.max(10));
                loop {
                    let port = match target_c.companion_port {
                        Some(p) => Ok(p),
                        None => match target_c.host.parse::<std::net::IpAddr>() {
                            Ok(ip) => match resolve_companion_port(ip, Duration::from_secs(3)).await
                            {
                                Ok(Some(p)) => Ok(p),
                                Ok(None) => Err(anyhow::anyhow!(
                                    "mDNS did not return _companion-link._tcp port for {}",
                                    target_c.host
                                )),
                                Err(e) => Err(e),
                            },
                            Err(e) => Err(anyhow::anyhow!(
                                "cannot resolve mDNS companion_port for non-IP host '{}': {e}",
                                target_c.host
                            )),
                        },
                    };

                    let port = match port {
                        Ok(p) => p,
                        Err(err) => {
                            {
                                let mut st = shared_c.lock().await;
                                st.companion_connected = false;
                                st.companion_error = Some(err.to_string());
                            }
                            emit_snapshot(&target_c, &shared_c, &tx_c).await;
                            warn!(
                                target = %target_c.id,
                                host = %target_c.host,
                                error = %err,
                                "Apple TV Companion port lookup failed"
                            );
                            tokio::time::sleep(backoff).await;
                            backoff = (backoff * 2).min(Duration::from_secs(30));
                            continue;
                        }
                    };

                    match CompanionClient::connect(
                        &target_c.host,
                        port,
                        &comp_creds,
                        &target_c.client_name,
                    )
                    .await
                    {
                        Ok(client) => {
                            let client = Arc::new(client);
                            backoff = Duration::from_secs(2);
                            let mut events = client.subscribe();
                            let initial_power = client
                                .power_state()
                                .await
                                .unwrap_or(PowerState::Unknown);
                            *slot_c.write().await = Some(client.clone());
                            {
                                let mut st = shared_c.lock().await;
                                st.companion_connected = true;
                                st.companion_error = None;
                                st.power = initial_power;
                            }
                            info!(
                                target = %target_c.id,
                                host = %target_c.host,
                                port,
                                power = ?initial_power,
                                "Apple TV Companion Link connected"
                            );
                            emit_snapshot(&target_c, &shared_c, &tx_c).await;

                            let mut ticker = tokio::time::interval(poll_interval);
                            ticker.set_missed_tick_behavior(
                                tokio::time::MissedTickBehavior::Skip,
                            );
                            ticker.tick().await;

                            loop {
                                tokio::select! {
                                    ev = events.recv() => {
                                        match ev {
                                            Ok(CompanionEvent::PowerState(p)) => {
                                                let changed = {
                                                    let mut st = shared_c.lock().await;
                                                    let c = st.power != p;
                                                    st.power = p;
                                                    c
                                                };
                                                if changed {
                                                    emit_snapshot(&target_c, &shared_c, &tx_c).await;
                                                }
                                            }
                                            Ok(
                                                CompanionEvent::Event { .. }
                                                | CompanionEvent::MediaControlFlags(_)
                                                | CompanionEvent::TextInputStarted(_)
                                                | CompanionEvent::TextInputUpdated(_)
                                                | CompanionEvent::TextInputStopped
                                                | CompanionEvent::SiriEndpoint
                                                | CompanionEvent::NowPlayingUpdated(_)
                                                | CompanionEvent::SupportedActions(_)
                                                | CompanionEvent::SiriRemoteInfoUpdated(_),
                                            ) => {}
                                            Ok(CompanionEvent::Disconnected(reason)) => {
                                                warn!(
                                                    target = %target_c.id,
                                                    reason,
                                                    "Apple TV Companion Link disconnected"
                                                );
                                                break;
                                            }
                                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                                            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                                        }
                                    }
                                    _ = ticker.tick() => {
                                        match client.power_state().await {
                                            Ok(p) => {
                                                let changed = {
                                                    let mut st = shared_c.lock().await;
                                                    let c = st.power != p;
                                                    st.power = p;
                                                    c
                                                };
                                                if changed {
                                                    emit_snapshot(&target_c, &shared_c, &tx_c).await;
                                                }
                                            }
                                            Err(err) => {
                                                debug!(
                                                    target = %target_c.id,
                                                    error = %err,
                                                    "Apple TV Companion power poll failed; reconnecting"
                                                );
                                                break;
                                            }
                                        }
                                    }
                                }
                            }

                            *slot_c.write().await = None;
                            {
                                let mut st = shared_c.lock().await;
                                st.companion_connected = false;
                                st.companion_error = Some("disconnected".to_string());
                            }
                            emit_snapshot(&target_c, &shared_c, &tx_c).await;
                        }
                        Err(err) => {
                            *slot_c.write().await = None;
                            {
                                let mut st = shared_c.lock().await;
                                st.companion_connected = false;
                                st.companion_error = Some(err.to_string());
                            }
                            emit_snapshot(&target_c, &shared_c, &tx_c).await;
                            warn!(
                                target = %target_c.id,
                                host = %target_c.host,
                                port,
                                error = %err,
                                "Apple TV Companion Link connect failed"
                            );
                        }
                    }

                    tokio::time::sleep(backoff).await;
                    backoff = (backoff * 2).min(Duration::from_secs(30));
                }
            }));
        }

        // 2. AirPlay 2 + Tunneled MRP connection loop (live Now Playing + transport controls).
        if let Some(ap_creds) = target.airplay_credentials.clone() {
            let target_a = target.clone();
            let slot_a = airplay_slot.clone();
            let shared_a = shared.clone();
            let tx_a = tx.clone();
            sub_tasks.0.push(tokio::spawn(async move {
                let mut backoff = Duration::from_secs(2);
                loop {
                    match AirPlayMrpClient::connect(
                        &target_a.host,
                        target_a.airplay_port,
                        &ap_creds,
                        &target_a.client_name,
                    )
                    .await
                    {
                        Ok(client) => {
                            let client = Arc::new(client);
                            backoff = Duration::from_secs(2);
                            let mut np_rx = client.now_playing_watch();
                            *slot_a.write().await = Some(client.clone());
                            {
                                let mut st = shared_a.lock().await;
                                st.airplay_connected = true;
                                st.airplay_error = None;
                                st.now_playing = np_rx.borrow().clone();
                            }
                            info!(
                                target = %target_a.id,
                                host = %target_a.host,
                                port = target_a.airplay_port,
                                "Apple TV AirPlay 2 + tunneled MRP connected"
                            );
                            emit_snapshot(&target_a, &shared_a, &tx_a).await;

                            let mut liveness = tokio::time::interval(Duration::from_secs(5));
                            liveness
                                .set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                            loop {
                                tokio::select! {
                                    changed = np_rx.changed() => {
                                        if changed.is_err() {
                                            break;
                                        }
                                        let np = np_rx.borrow().clone();
                                        {
                                            let mut st = shared_a.lock().await;
                                            st.now_playing = np;
                                        }
                                        emit_snapshot(&target_a, &shared_a, &tx_a).await;
                                    }
                                    _ = liveness.tick() => {
                                        if !client.is_alive() {
                                            warn!(
                                                target = %target_a.id,
                                                "Apple TV AirPlay 2/MRP session ended; reconnecting"
                                            );
                                            break;
                                        }
                                    }
                                }
                            }

                            *slot_a.write().await = None;
                            {
                                let mut st = shared_a.lock().await;
                                st.airplay_connected = false;
                                st.airplay_error = Some("disconnected".to_string());
                            }
                            emit_snapshot(&target_a, &shared_a, &tx_a).await;
                        }
                        Err(err) => {
                            *slot_a.write().await = None;
                            {
                                let mut st = shared_a.lock().await;
                                st.airplay_connected = false;
                                st.airplay_error = Some(err.to_string());
                            }
                            emit_snapshot(&target_a, &shared_a, &tx_a).await;
                            warn!(
                                target = %target_a.id,
                                host = %target_a.host,
                                port = target_a.airplay_port,
                                error = %err,
                                "Apple TV AirPlay 2/MRP connect failed"
                            );
                        }
                    }

                    tokio::time::sleep(backoff).await;
                    backoff = (backoff * 2).min(Duration::from_secs(30));
                }
            }));
        }

        for t in &mut sub_tasks.0 {
            let _ = t.await;
        }
    });

    (task, handle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthesizes_off_when_companion_reports_asleep() {
        let np = NowPlaying {
            state: PlaybackState::Paused,
            title: Some("Stale Title".into()),
            app_id: Some("com.apple.TVWatchList".into()),
            ..Default::default()
        };
        let val = synthesize_media_player(PowerState::Asleep, &np);
        assert_eq!(
            val,
            TraitValue::MediaPlayer {
                state: MediaPlaybackState::Off,
                volume: None,
                title: None,
                content_id: None,
                repeat: None,
                group_members: Vec::new(),
            }
        );
    }

    #[test]
    fn synthesizes_playing_with_title_and_bundle_id() {
        let np = NowPlaying {
            state: PlaybackState::Playing,
            title: Some("Severance".into()),
            app_id: Some("com.apple.TVWatchList".into()),
            app_name: Some("Apple TV".into()),
            ..Default::default()
        };
        let val = synthesize_media_player(PowerState::Awake, &np);
        assert_eq!(
            val,
            TraitValue::MediaPlayer {
                state: MediaPlaybackState::Playing,
                volume: None,
                title: Some("Severance".into()),
                content_id: Some("com.apple.TVWatchList".into()),
                repeat: None,
                group_members: Vec::new(),
            }
        );
    }
}
