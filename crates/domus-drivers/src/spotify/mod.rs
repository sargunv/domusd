//! Spotify playback on LAN speakers through Spotify Soloist, Spotify's official headless client.
//!
//! Mirrors Music Assistant's Soloist backend: each Spotify URI is played by its own
//! `soloist --single-track` run into a private PulseAudio `module-pipe-sink`. The sink's FIFO is
//! reader-clocked (PulseAudio renders exactly as fast as it is read), so domusd reads it paced at
//! realtime, encodes MP3 with `lame`, and fans the bytes out to HTTP listeners as one live stream
//! that Sonos plays as internet radio. Repeat-one respawns Soloist at the track's end while the
//! stream keeps running; gaps between runs are filled with silence so the speaker's buffer does
//! not drain.
//!
//! A Spotify account allows one stream at a time, so there is a single session; a new play
//! replaces it.

mod soloist;

use std::collections::VecDeque;
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context, bail};
use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use rand::Rng;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::unix::pipe;
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{Mutex, Notify, broadcast, mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tracing::{debug, info, warn};

pub use soloist::{
    EXIT_CODE_BUILD_EXPIRED, REFRESH_BEFORE_EXPIRY_DAYS, RefreshMode, SoloistArch,
    SoloistInstaller, build_expires_at, extract_binary, parse_build_timestamp,
    parse_expires_in_days, validate_elf_header,
};

/// Environment variable holding the personal Soloist API key.
pub const SOLOIST_API_KEY_ENV: &str = "DOMUSD_SOLOIST_API_KEY";

/// Required by Soloist even though single-track mode never advertises it.
const DEVICE_NAME: &str = "domusd";
const CACHE_SIZE_MB: u32 = 256;
const SINK_NAME: &str = "domusd_capture";

/// Capture format: s16le, 44.1 kHz, stereo.
const BYTES_PER_FRAME: u64 = 4;
const BYTES_PER_SECOND: u64 = 44_100 * BYTES_PER_FRAME;
const MP3_BITRATE_KBPS: usize = 320;

/// Read this far ahead of realtime so the speaker starts with a little buffer.
const PACE_BURST: Duration = Duration::from_secs(1);
/// After a stall longer than this, restart the pacing clock instead of bursting to catch up.
const PACE_MAX_LAG: Duration = Duration::from_secs(3);
const READ_CHUNK: usize = 16 * 1024;
const MIN_PACED_READ: u64 = 4096;
/// No PCM for this long while paced means nothing plays into the sink: fill with silence.
const GAP_TIMEOUT: Duration = Duration::from_millis(250);
/// At the end of the stream, read what the sink still holds until it idles this long.
const DRAIN_IDLE: Duration = Duration::from_millis(500);
const STARTUP_TIMEOUT: Duration = Duration::from_secs(30);
const PULSE_READY_TIMEOUT: Duration = Duration::from_secs(10);
const CHILD_EXIT_TIMEOUT: Duration = Duration::from_secs(5);
const STOP_TIMEOUT: Duration = Duration::from_secs(10);
/// How long the log readers get to deliver an exited run's last lines.
const LOG_DRAIN_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_RUN_FAILURES: u32 = 3;
const RETRY_DELAY: Duration = Duration::from_secs(2);
const REFRESH_INTERVAL: Duration = Duration::from_secs(24 * 3600);
/// Recent MP3 kept for listeners that connect after the stream started (the speaker connects
/// a moment after playback begins).
const BACKLOG_BYTES: usize = MP3_BITRATE_KBPS * 1000 / 8 * 5;
const BROADCAST_CAPACITY: usize = 1024;

/// Log lines Soloist prints that domusd acts on (as Music Assistant does).
const UNPAIRED_MARKER: &str = "waiting for login";
const NO_CREDENTIALS_MARKER: &str = "requires stored credentials";
const LOGIN_FAILED_MARKER: &str = "login failed";
const DATA_DIR_BUSY_MARKER: &str = "another session is running";
/// A pairing leaves its per-account state in `settings/Users/<username>-user`.
const SESSION_USER_DIR_SUFFIX: &str = "-user";

/// Resolved `[spotify]` settings.
#[derive(Clone, PartialEq, Eq)]
pub struct SpotifySettings {
    /// Paired Soloist session directory (`soloist --pair -D <dir>`).
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    /// Where the managed Soloist binary is installed.
    pub install_dir: PathBuf,
    /// Parent of the per-session private PulseAudio directories.
    pub run_dir: PathBuf,
    /// LAN-reachable `http://host:port` base URL speakers fetch streams from.
    pub stream_base_url: String,
    pub api_key: Option<String>,
}

impl std::fmt::Debug for SpotifySettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SpotifySettings")
            .field("data_dir", &self.data_dir)
            .field("cache_dir", &self.cache_dir)
            .field("install_dir", &self.install_dir)
            .field("run_dir", &self.run_dir)
            .field("stream_base_url", &self.stream_base_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

/// A live Spotify stream speakers can fetch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpotifyStream {
    pub token: String,
    /// `http://` URL of the MP3 stream.
    pub url: String,
}

/// Whether a resolved `content_id` is a Spotify URI (`spotify:track:<id>`, ...).
pub fn is_spotify_uri(uri: &str) -> bool {
    uri.trim_start().starts_with("spotify:")
}

/// URL of the public `/stream/{token}.mp3` route under `base_url`.
pub fn stream_url(base_url: &str, token: &str) -> String {
    format!("{}/stream/{token}.mp3", base_url.trim_end_matches('/'))
}

/// A fresh unguessable stream token (128 random bits, hex).
pub fn new_stream_token() -> String {
    let mut bytes = [0u8; 16];
    rand::rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Replace every occurrence of `secret` in a captured output line.
pub fn redact_secret(line: &str, secret: &str) -> String {
    if secret.is_empty() {
        line.to_string()
    } else {
        line.replace(secret, "<redacted>")
    }
}

fn tokens_match(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// Whether `data_dir` holds a paired Soloist session.
pub async fn has_paired_session(data_dir: &Path) -> bool {
    let Ok(mut entries) = tokio::fs::read_dir(data_dir.join("settings").join("Users")).await else {
        return false;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        if entry
            .file_name()
            .to_string_lossy()
            .ends_with(SESSION_USER_DIR_SUFFIX)
            && entry.file_type().await.is_ok_and(|t| t.is_dir())
        {
            return true;
        }
    }
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SoloistLog {
    /// Single-track mode found no stored session at all.
    NoCredentials,
    /// Advertising for pairing; also printed while a stored session is still restoring.
    Unpaired,
    LoginFailed,
    DataDirBusy,
    ExpiresInDays(u64),
}

fn classify_soloist_line(line: &str) -> Option<SoloistLog> {
    let lower = line.to_ascii_lowercase();
    if lower.contains(NO_CREDENTIALS_MARKER) {
        Some(SoloistLog::NoCredentials)
    } else if lower.contains(UNPAIRED_MARKER) {
        Some(SoloistLog::Unpaired)
    } else if lower.contains(LOGIN_FAILED_MARKER) {
        Some(SoloistLog::LoginFailed)
    } else if lower.contains(DATA_DIR_BUSY_MARKER) {
        Some(SoloistLog::DataDirBusy)
    } else {
        parse_expires_in_days(line).map(SoloistLog::ExpiresInDays)
    }
}

/// One encoded stream fanned out to HTTP listeners, with a short backlog for late joiners.
struct StreamHub {
    state: std::sync::Mutex<HubState>,
}

struct HubState {
    backlog: VecDeque<Bytes>,
    backlog_bytes: usize,
    tx: Option<broadcast::Sender<Bytes>>,
}

impl StreamHub {
    fn new() -> Self {
        let (tx, _) = broadcast::channel(BROADCAST_CAPACITY);
        Self {
            state: std::sync::Mutex::new(HubState {
                backlog: VecDeque::new(),
                backlog_bytes: 0,
                tx: Some(tx),
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HubState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn publish(&self, chunk: Bytes) {
        let mut st = self.lock();
        let Some(tx) = &st.tx else {
            return;
        };
        let _ = tx.send(chunk.clone());
        st.backlog_bytes += chunk.len();
        st.backlog.push_back(chunk);
        while st.backlog_bytes > BACKLOG_BYTES && st.backlog.len() > 1 {
            if let Some(old) = st.backlog.pop_front() {
                st.backlog_bytes -= old.len();
            }
        }
    }

    /// End the stream: listeners finish after the chunks already sent.
    fn close(&self) {
        let mut st = self.lock();
        st.tx = None;
        st.backlog.clear();
        st.backlog_bytes = 0;
    }

    /// The backlog plus a receiver for everything published after it, with no gap or overlap.
    fn subscribe(&self) -> Option<(Vec<Bytes>, broadcast::Receiver<Bytes>)> {
        let st = self.lock();
        let rx = st.tx.as_ref()?.subscribe();
        Some((st.backlog.iter().cloned().collect(), rx))
    }
}

#[derive(Clone)]
struct LiveStream {
    token: String,
    hub: Arc<StreamHub>,
}

type LiveSlot = Arc<std::sync::Mutex<Option<LiveStream>>>;

fn lock_live(live: &LiveSlot) -> std::sync::MutexGuard<'_, Option<LiveStream>> {
    live.lock().unwrap_or_else(|e| e.into_inner())
}

struct SessionHandle {
    token: String,
    uri: String,
    repeat_one: bool,
    owner: String,
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

#[derive(Default)]
struct StreamerState {
    settings: Option<Arc<SpotifySettings>>,
    installer: Option<Arc<SoloistInstaller>>,
    refresh_task: Option<JoinHandle<()>>,
    session: Option<SessionHandle>,
}

/// Owns the single Spotify playback session and its live stream.
#[derive(Clone, Default)]
pub struct SpotifyStreamer {
    state: Arc<Mutex<StreamerState>>,
    live: LiveSlot,
}

impl SpotifyStreamer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Apply `[spotify]` settings (`None` disables Spotify playback). Changed settings stop the
    /// current session; the first configuration installs Soloist and starts a daily refresh.
    pub async fn configure(&self, settings: Option<SpotifySettings>) {
        let mut st = self.state.lock().await;
        if st.settings.as_deref() == settings.as_ref() {
            return;
        }
        self.stop_locked(&mut st).await;
        st.settings = None;
        let Some(settings) = settings else {
            if let Some(task) = st.refresh_task.take() {
                task.abort();
            }
            st.installer = None;
            return;
        };
        sweep_run_dir(&settings.run_dir).await;
        let keep_installer = st
            .installer
            .as_ref()
            .is_some_and(|i| i.binary_path().parent() == Some(settings.install_dir.as_path()));
        if !keep_installer {
            if let Some(task) = st.refresh_task.take() {
                task.abort();
            }
            st.installer = None;
            match SoloistInstaller::new(settings.install_dir.clone()) {
                Ok(installer) => {
                    let installer = Arc::new(installer);
                    st.refresh_task = Some(tokio::spawn(refresh_loop(installer.clone())));
                    st.installer = Some(installer);
                }
                Err(err) => warn!(error = %err, "Spotify playback unavailable"),
            }
        }
        if settings.api_key.is_none() {
            warn!("Spotify playback configured but {SOLOIST_API_KEY_ENV} is not set");
        }
        st.settings = Some(Arc::new(settings));
    }

    /// Start playing `uri` (replacing any other session) and return its live stream once audio
    /// flows. Repeating the request for the session already playing keeps it running.
    pub async fn play(
        &self,
        uri: &str,
        repeat_one: bool,
        owner: &str,
    ) -> anyhow::Result<SpotifyStream> {
        let mut st = self.state.lock().await;
        let settings = st.settings.clone().ok_or_else(|| {
            anyhow::anyhow!(
                "Spotify playback is not configured; add a [spotify] table to domusd.toml"
            )
        })?;
        if let Some(session) = &st.session
            && !session.task.is_finished()
            && session.uri == uri
            && session.repeat_one == repeat_one
            && session.owner == owner
        {
            return Ok(SpotifyStream {
                url: stream_url(&settings.stream_base_url, &session.token),
                token: session.token.clone(),
            });
        }
        self.stop_locked(&mut st).await;

        let api_key = settings
            .api_key
            .clone()
            .ok_or_else(|| anyhow::anyhow!("{SOLOIST_API_KEY_ENV} is not set"))?;
        let installer = st
            .installer
            .clone()
            .ok_or_else(|| anyhow::anyhow!("Spotify Soloist is unavailable on this platform"))?;
        check_data_dir(&settings.data_dir).await?;
        tokio::fs::create_dir_all(&settings.cache_dir)
            .await
            .with_context(|| format!("creating {}", settings.cache_dir.display()))?;
        let binary = installer.ensure(RefreshMode::InstallOnly).await?;

        let token = new_stream_token();
        let hub = Arc::new(StreamHub::new());
        let (stop_tx, stop_rx) = watch::channel(false);
        let (started_tx, started_rx) = oneshot::channel();
        let session = Session {
            settings: settings.clone(),
            installer,
            binary,
            api_key,
            uri: uri.to_string(),
            repeat_one,
            token: token.clone(),
            hub: hub.clone(),
            live: self.live.clone(),
        };
        *lock_live(&self.live) = Some(LiveStream {
            token: token.clone(),
            hub,
        });
        info!(uri, repeat_one, owner, "starting Spotify stream");
        st.session = Some(SessionHandle {
            token: token.clone(),
            uri: uri.to_string(),
            repeat_one,
            owner: owner.to_string(),
            stop: stop_tx,
            task: tokio::spawn(session.run(stop_rx, started_tx)),
        });
        let started = started_rx.await.unwrap_or_else(|_| {
            Err(anyhow::anyhow!(
                "Spotify session ended before playback started"
            ))
        });
        if let Err(err) = started {
            self.stop_locked(&mut st).await;
            return Err(err);
        }
        Ok(SpotifyStream {
            url: stream_url(&settings.stream_base_url, &token),
            token,
        })
    }

    /// The speaker the running session plays on.
    pub async fn owner(&self) -> Option<String> {
        let st = self.state.lock().await;
        st.session
            .as_ref()
            .filter(|s| !s.task.is_finished())
            .map(|s| s.owner.clone())
    }

    /// Stop the session if it plays on `owner`; returns whether one was stopped.
    pub async fn stop_if_owned_by(&self, owner: &str) -> bool {
        let mut st = self.state.lock().await;
        if st
            .session
            .as_ref()
            .is_none_or(|s| s.owner != owner || s.task.is_finished())
        {
            return false;
        }
        self.stop_locked(&mut st).await;
        true
    }

    pub async fn stop(&self) {
        let mut st = self.state.lock().await;
        self.stop_locked(&mut st).await;
    }

    /// Stop playback and background work (daemon shutdown).
    pub async fn shutdown(&self) {
        self.configure(None).await;
    }

    /// Subscribe to the live stream with `token`: recent backlog, then live MP3 until the session
    /// ends. `None` for unknown tokens.
    pub fn subscribe(
        &self,
        token: &str,
    ) -> Option<impl Stream<Item = Result<Bytes, std::io::Error>> + Send + 'static> {
        let hub = {
            let live = lock_live(&self.live);
            let live = live.as_ref().filter(|l| tokens_match(&l.token, token))?;
            live.hub.clone()
        };
        let (backlog, rx) = hub.subscribe()?;
        let live = futures_util::stream::unfold(rx, |mut rx| async move {
            // A listener that fell a whole buffer behind stopped reading; end its response.
            rx.recv().await.ok().map(|chunk| (Ok(chunk), rx))
        });
        Some(futures_util::stream::iter(backlog.into_iter().map(Ok)).chain(live))
    }

    async fn stop_locked(&self, st: &mut StreamerState) {
        let Some(session) = st.session.take() else {
            return;
        };
        let _ = session.stop.send(true);
        let mut task = session.task;
        if tokio::time::timeout(STOP_TIMEOUT, &mut task).await.is_err() {
            warn!("Spotify session did not stop in time; aborting it");
            task.abort();
            let _ = task.await;
        }
        let mut live = lock_live(&self.live);
        if live.as_ref().is_some_and(|l| l.token == session.token) {
            *live = None;
        }
    }
}

async fn refresh_loop(installer: Arc<SoloistInstaller>) {
    let mut ticker = tokio::time::interval(REFRESH_INTERVAL);
    loop {
        ticker.tick().await;
        if let Err(err) = installer.ensure(RefreshMode::IfDue).await {
            warn!(error = %format!("{err:#}"), "Spotify Soloist install check failed");
        }
    }
}

/// Remove private PulseAudio directories left by a previous daemon that did not shut down.
async fn sweep_run_dir(run_dir: &Path) {
    let Ok(mut entries) = tokio::fs::read_dir(run_dir).await else {
        return;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let _ = tokio::fs::remove_dir_all(entry.path()).await;
    }
}

async fn check_data_dir(dir: &Path) -> anyhow::Result<()> {
    let meta = tokio::fs::metadata(dir)
        .await
        .with_context(|| format!("Soloist data dir {} is missing", dir.display()))?;
    if !meta.is_dir() {
        bail!("Soloist data dir {} is not a directory", dir.display());
    }
    let probe = dir.join(format!(".domusd-write-test-{}", new_stream_token()));
    tokio::fs::write(&probe, b"")
        .await
        .with_context(|| format!("Soloist data dir {} is not writable", dir.display()))?;
    let _ = tokio::fs::remove_file(&probe).await;
    Ok(())
}

/// Everything one playback session needs, moved into its task.
struct Session {
    settings: Arc<SpotifySettings>,
    installer: Arc<SoloistInstaller>,
    binary: PathBuf,
    api_key: String,
    uri: String,
    repeat_one: bool,
    token: String,
    hub: Arc<StreamHub>,
    live: LiveSlot,
}

enum SessionEnd {
    /// The track finished (no repeat): the stream ends after the sink drains.
    Finished,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PumpMode {
    Live,
    Drain,
}

type StartedTx = oneshot::Sender<anyhow::Result<()>>;

impl Session {
    async fn run(self, mut stop: watch::Receiver<bool>, started: StartedTx) {
        let dir = self.settings.run_dir.join(&self.token[..12]);
        let mut started = Some(started);
        let result = self.stream(&dir, &mut stop, &mut started).await;
        match (result, started.take()) {
            (Ok(_), Some(tx)) => {
                let _ = tx.send(Err(anyhow::anyhow!(
                    "Spotify session stopped before playback started"
                )));
            }
            (Err(err), Some(tx)) => {
                let _ = tx.send(Err(err));
            }
            (Err(err), None) => {
                warn!(uri = %self.uri, error = %format!("{err:#}"), "Spotify stream failed");
            }
            (Ok(_), None) => info!(uri = %self.uri, "Spotify stream ended"),
        }
        self.hub.close();
        {
            let mut live = lock_live(&self.live);
            if live.as_ref().is_some_and(|l| l.token == self.token) {
                *live = None;
            }
        }
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }

    async fn stream(
        &self,
        dir: &Path,
        stop: &mut watch::Receiver<bool>,
        started: &mut Option<StartedTx>,
    ) -> anyhow::Result<SessionEnd> {
        let pulse = PrivatePulse::start(dir).await?;
        let fifo = pipe::OpenOptions::new()
            .open_receiver(&pulse.fifo)
            .context("opening the PulseAudio capture FIFO")?;
        let mut encoder = Command::new("lame")
            .args(lame_args())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .context("starting the lame MP3 encoder")?;
        let pcm_in = encoder.stdin.take().context("lame stdin")?;
        let mp3_out = encoder.stdout.take().context("lame stdout")?;
        let mut forward = tokio::spawn(forward_mp3(mp3_out, self.hub.clone()));
        let (mode_tx, mode_rx) = watch::channel(PumpMode::Live);
        let first_audio = Arc::new(Notify::new());
        let audio_bytes = Arc::new(AtomicU64::new(0));
        let mut pump = tokio::spawn(pump_pcm(
            fifo,
            pcm_in,
            mode_rx,
            first_audio.clone(),
            audio_bytes.clone(),
        ));

        let outcome = self
            .supervise(&pulse, stop, started, &mut pump, &first_audio, &audio_bytes)
            .await;
        if matches!(outcome, Ok(SessionEnd::Finished)) {
            // Deliver what the sink still holds, then let lame flush its last frames.
            let _ = mode_tx.send(PumpMode::Drain);
            let _ = tokio::time::timeout(CHILD_EXIT_TIMEOUT, &mut pump).await;
            let _ = tokio::time::timeout(CHILD_EXIT_TIMEOUT, encoder.wait()).await;
            let _ = tokio::time::timeout(CHILD_EXIT_TIMEOUT, &mut forward).await;
        }
        pump.abort();
        let _ = encoder.kill().await;
        forward.abort();
        pulse.stop().await;
        outcome
    }

    /// Run Soloist until the track ends (or loops forever with repeat-one) or the session stops.
    async fn supervise(
        &self,
        pulse: &PrivatePulse,
        stop: &mut watch::Receiver<bool>,
        started: &mut Option<StartedTx>,
        pump: &mut JoinHandle<anyhow::Result<()>>,
        first_audio: &Notify,
        audio_bytes: &AtomicU64,
    ) -> anyhow::Result<SessionEnd> {
        let mut playing = false;
        let mut failures = 0u32;
        let mut binary = self.binary.clone();
        loop {
            let mut run = SoloistRun::spawn(&binary, self, pulse)?;
            let audio_at_spawn = audio_bytes.load(Ordering::Relaxed);
            let startup_deadline = Instant::now() + STARTUP_TIMEOUT;
            let mut startup_checked = false;
            let mut run_error: Option<anyhow::Error> = None;
            let status = loop {
                tokio::select! {
                    changed = stop.changed() => {
                        if changed.is_err() || *stop.borrow() {
                            run.kill().await;
                            return Ok(SessionEnd::Stopped);
                        }
                    }
                    status = run.child.wait() => break status.context("waiting for Soloist")?,
                    Some(event) = run.events.recv() => match self.on_log_event(event, playing).await {
                        Err(err) => {
                            run.kill().await;
                            return Err(err);
                        }
                        Ok(Some(err)) => {
                            run.kill().await;
                            run_error = Some(err);
                        }
                        Ok(None) => {}
                    },
                    () = first_audio.notified(), if !playing => {
                        playing = true;
                        if let Some(tx) = started.take() {
                            let _ = tx.send(Ok(()));
                        }
                        info!(uri = %self.uri, "Spotify stream playing");
                    }
                    () = tokio::time::sleep_until(startup_deadline), if !startup_checked => {
                        startup_checked = true;
                        if audio_bytes.load(Ordering::Relaxed) == audio_at_spawn {
                            run.kill().await;
                            if !playing {
                                bail!(
                                    "Soloist did not start playing within {}s",
                                    STARTUP_TIMEOUT.as_secs()
                                );
                            }
                            run_error = Some(anyhow::anyhow!("Soloist produced no audio"));
                        }
                    }
                    joined = &mut *pump => {
                        run.kill().await;
                        return Err(match joined {
                            Ok(Ok(())) => anyhow::anyhow!("audio capture stopped"),
                            Ok(Err(err)) => err.context("audio capture failed"),
                            Err(err) => anyhow::anyhow!("audio capture task failed: {err}"),
                        });
                    }
                }
            };

            // The run's last lines explain most failures; let the log readers deliver them.
            let drained = tokio::time::timeout(LOG_DRAIN_TIMEOUT, async {
                while let Some(event) = run.events.recv().await {
                    match self.on_log_event(event, playing).await {
                        Err(err) => return Err(err),
                        Ok(Some(err)) => {
                            run_error.get_or_insert(err);
                        }
                        Ok(None) => {}
                    }
                }
                Ok(())
            })
            .await;
            if let Ok(Err(err)) = drained {
                return Err(err);
            }

            let produced = audio_bytes.load(Ordering::Relaxed) > audio_at_spawn;
            if produced && !playing {
                playing = true;
                if let Some(tx) = started.take() {
                    let _ = tx.send(Ok(()));
                }
            }
            if status.code() == Some(EXIT_CODE_BUILD_EXPIRED) {
                warn!("Soloist build expired; installing a replacement");
                binary = self
                    .installer
                    .ensure(RefreshMode::Expired)
                    .await
                    .context("replacing the expired Soloist build")?;
                failures += 1;
            } else if run_error.is_none() && status.success() && produced {
                if !self.repeat_one {
                    return Ok(SessionEnd::Finished);
                }
                failures = 0;
                debug!(uri = %self.uri, "repeating Spotify track");
                continue;
            } else {
                let err = run_error.unwrap_or_else(|| {
                    if status.success() {
                        anyhow::anyhow!(
                            "Soloist finished without playing audio (is {} available to this account?)",
                            self.uri
                        )
                    } else {
                        match run.last_line() {
                            Some(line) => anyhow::anyhow!("Soloist exited with {status}: {line}"),
                            None => anyhow::anyhow!("Soloist exited with {status}"),
                        }
                    }
                });
                if !playing || !self.repeat_one {
                    return Err(err);
                }
                warn!(error = %format!("{err:#}"), "Soloist run failed; retrying");
                failures += 1;
            }
            if failures >= MAX_RUN_FAILURES {
                bail!("Soloist failed {failures} times in a row");
            }
            tokio::select! {
                () = tokio::time::sleep(RETRY_DELAY) => {}
                _ = stop.changed() => return Ok(SessionEnd::Stopped),
            }
        }
    }
}

impl Session {
    /// What a Soloist log line means: `Err` ends the session, `Ok(Some)` fails this run.
    async fn on_log_event(
        &self,
        event: SoloistLog,
        playing: bool,
    ) -> anyhow::Result<Option<anyhow::Error>> {
        let not_paired = || {
            anyhow::anyhow!(
                "the Soloist session in {} is not paired; pair it with `soloist --pair`",
                self.settings.data_dir.display()
            )
        };
        match event {
            SoloistLog::NoCredentials => Err(not_paired()),
            // A daemon still restoring a stored session announces itself the same way; only a
            // data dir without one means the pairing is gone.
            SoloistLog::Unpaired if !has_paired_session(&self.settings.data_dir).await => {
                Err(not_paired())
            }
            SoloistLog::Unpaired => Ok(None),
            SoloistLog::LoginFailed if playing => {
                Ok(Some(anyhow::anyhow!("Soloist could not sign in")))
            }
            SoloistLog::LoginFailed => Err(anyhow::anyhow!(
                "Soloist could not sign in; check {SOLOIST_API_KEY_ENV}"
            )),
            SoloistLog::DataDirBusy => Err(anyhow::anyhow!(
                "another Soloist process is using {}",
                self.settings.data_dir.display()
            )),
            SoloistLog::ExpiresInDays(days) => {
                if days <= REFRESH_BEFORE_EXPIRY_DAYS {
                    let installer = self.installer.clone();
                    tokio::spawn(async move {
                        if let Err(err) = installer.ensure(RefreshMode::Due).await {
                            warn!(error = %format!("{err:#}"), "Soloist refresh failed");
                        }
                    });
                }
                Ok(None)
            }
        }
    }
}

/// One `soloist --single-track` process and the markers parsed from its output.
struct SoloistRun {
    child: Child,
    events: mpsc::Receiver<SoloistLog>,
    /// Last (redacted) output line, for error messages.
    last_line: Arc<std::sync::Mutex<Option<String>>>,
}

impl SoloistRun {
    /// SECURITY: the argv carries the API key; never log it, and redact captured output.
    fn spawn(binary: &Path, session: &Session, pulse: &PrivatePulse) -> anyhow::Result<Self> {
        let mut child = Command::new(binary)
            .arg("--single-track")
            .arg(&session.uri)
            .arg("--device-name")
            .arg(DEVICE_NAME)
            .arg("--api-key")
            .arg(&session.api_key)
            .arg("--data-dir")
            .arg(&session.settings.data_dir)
            .arg("--cache-dir")
            .arg(&session.settings.cache_dir)
            .arg("--cache-size")
            .arg(CACHE_SIZE_MB.to_string())
            // Unity volume: the speaker owns the audible volume.
            .arg("--initial-volume")
            .arg("100")
            .env("PULSE_SERVER", pulse.server_address())
            .env("PULSE_SINK", SINK_NAME)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("starting {}", binary.display()))?;
        let (tx, events) = mpsc::channel(32);
        let last_line = Arc::new(std::sync::Mutex::new(None));
        if let Some(stdout) = child.stdout.take() {
            spawn_soloist_log(
                stdout,
                session.api_key.clone(),
                tx.clone(),
                last_line.clone(),
            );
        }
        if let Some(stderr) = child.stderr.take() {
            spawn_soloist_log(stderr, session.api_key.clone(), tx, last_line.clone());
        }
        Ok(Self {
            child,
            events,
            last_line,
        })
    }

    fn last_line(&self) -> Option<String> {
        self.last_line
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    async fn kill(&mut self) {
        let _ = self.child.start_kill();
        let _ = tokio::time::timeout(CHILD_EXIT_TIMEOUT, self.child.wait()).await;
    }
}

fn spawn_soloist_log<R>(
    reader: R,
    api_key: String,
    tx: mpsc::Sender<SoloistLog>,
    last_line: Arc<std::sync::Mutex<Option<String>>>,
) where
    R: AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut reader = BufReader::new(reader);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            let line = redact_secret(String::from_utf8_lossy(&buf).trim_end(), &api_key);
            debug!("soloist: {line}");
            if let Some(event) = classify_soloist_line(&line) {
                let _ = tx.try_send(event);
            }
            if !line.is_empty() {
                *last_line.lock().unwrap_or_else(|e| e.into_inner()) = Some(line);
            }
        }
    });
}

/// A private PulseAudio daemon whose only sink writes s16le PCM into a FIFO.
struct PrivatePulse {
    child: Child,
    socket: PathBuf,
    fifo: PathBuf,
}

impl PrivatePulse {
    async fn start(dir: &Path) -> anyhow::Result<Self> {
        // The daemon accepts anonymous connections, so its directory is owner-only.
        tokio::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .await
            .with_context(|| format!("creating {}", dir.display()))?;
        let socket = dir.join("native");
        let fifo = dir.join("capture.pcm");
        let args = pulse_args(&socket, &fifo)?;
        // HOME and the runtime/state paths point at the private dir: PulseAudio writes there and
        // refuses to start when they are unwritable, as for a container user without a home.
        let mut child = Command::new("pulseaudio")
            .args(args)
            .env("HOME", dir)
            .env("XDG_RUNTIME_DIR", dir)
            .env("PULSE_RUNTIME_PATH", dir)
            .env("PULSE_STATE_PATH", dir)
            .env_remove("PULSE_SERVER")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .context("starting pulseaudio")?;
        if let Some(stderr) = child.stderr.take() {
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    debug!("pulseaudio: {line}");
                }
            });
        }
        let deadline = Instant::now() + PULSE_READY_TIMEOUT;
        loop {
            if is_file_type(&socket, FileTypeExt::is_socket).await
                && is_file_type(&fifo, FileTypeExt::is_fifo).await
            {
                break;
            }
            if let Some(status) = child.try_wait()? {
                bail!("pulseaudio exited during startup ({status})");
            }
            if Instant::now() >= deadline {
                let _ = child.kill().await;
                bail!("timed out waiting for pulseaudio to start");
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Ok(Self {
            child,
            socket,
            fifo,
        })
    }

    fn server_address(&self) -> String {
        format!("unix:{}", self.socket.display())
    }

    async fn stop(mut self) {
        let _ = self.child.kill().await;
    }
}

async fn is_file_type(path: &Path, check: impl Fn(&std::fs::FileType) -> bool) -> bool {
    tokio::fs::symlink_metadata(path)
        .await
        .is_ok_and(|m| check(&m.file_type()))
}

fn pulse_args(socket: &Path, fifo: &Path) -> anyhow::Result<Vec<String>> {
    let (socket, fifo) = (path_arg(socket)?, path_arg(fifo)?);
    Ok(vec![
        "--daemonize=no".into(),
        "-n".into(),
        "--exit-idle-time=-1".into(),
        "--use-pid-file=no".into(),
        "--disable-shm=yes".into(),
        "--realtime=no".into(),
        "--high-priority=no".into(),
        "--log-target=stderr".into(),
        "-L".into(),
        format!("module-native-protocol-unix auth-anonymous=1 socket={socket}"),
        "-L".into(),
        format!(
            "module-pipe-sink file={fifo} sink_name={SINK_NAME} format=s16le rate=44100 channels=2"
        ),
    ])
}

/// PulseAudio module arguments are space-delimited with no escaping.
fn path_arg(path: &Path) -> anyhow::Result<&str> {
    let s = path
        .to_str()
        .with_context(|| format!("non-UTF-8 path {}", path.display()))?;
    if s.chars().any(char::is_whitespace) {
        bail!("PulseAudio cannot use a path containing whitespace: {s}");
    }
    Ok(s)
}

/// `lame` reading raw s16le stereo PCM on stdin and writing CBR MP3 to stdout, without the
/// LAME/Xing header frame (it describes a finite file) and flushing each frame for live use.
fn lame_args() -> Vec<String> {
    [
        "--quiet",
        "-r",
        "-s",
        "44.1",
        "--bitwidth",
        "16",
        "--signed",
        "--little-endian",
        "-m",
        "j",
        "--cbr",
        "-b",
        &MP3_BITRATE_KBPS.to_string(),
        "-t",
        "--flush",
        "-",
        "-",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

async fn forward_mp3(mut mp3: ChildStdout, hub: Arc<StreamHub>) {
    let mut buf = vec![0u8; 8192];
    loop {
        match mp3.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => hub.publish(Bytes::copy_from_slice(&buf[..n])),
        }
    }
}

/// Realtime pacing for the reader-clocked capture FIFO.
#[derive(Debug, Clone, Copy)]
struct Pacer {
    anchor: Instant,
    sent: u64,
}

impl Pacer {
    fn new(anchor: Instant) -> Self {
        Self { anchor, sent: 0 }
    }

    /// Bytes that may be sent by `now`: realtime since the anchor plus the initial burst.
    fn due(&self, now: Instant) -> u64 {
        let elapsed = now.saturating_duration_since(self.anchor) + PACE_BURST;
        (elapsed.as_micros() * u128::from(BYTES_PER_SECOND) / 1_000_000) as u64
    }

    fn allowance(&self, now: Instant) -> u64 {
        self.due(now).saturating_sub(self.sent)
    }

    /// How long until `bytes` may be sent.
    fn wait_for(&self, bytes: u64, now: Instant) -> Duration {
        let deficit = bytes.saturating_sub(self.allowance(now));
        Duration::from_micros(deficit * 1_000_000 / BYTES_PER_SECOND)
    }

    /// Silence to send for a gap with no PCM: the whole allowance, in whole frames, but only
    /// at a frame boundary so the stream never misaligns.
    fn silence_needed(&self, now: Instant) -> u64 {
        if !self.sent.is_multiple_of(BYTES_PER_FRAME) {
            return 0;
        }
        let allowance = self.allowance(now);
        allowance - allowance % BYTES_PER_FRAME
    }

    /// Restart the clock after a stall instead of bursting to catch up.
    fn resync_if_lagging(&mut self, now: Instant) {
        let max_lag = (PACE_BURST + PACE_MAX_LAG).as_secs() * BYTES_PER_SECOND;
        if self.allowance(now) > max_lag {
            *self = Self::new(now);
        }
    }

    fn record(&mut self, bytes: u64) {
        self.sent += bytes;
    }
}

/// Copy PCM from the capture FIFO to the encoder at realtime, filling gaps with silence.
async fn pump_pcm(
    mut fifo: pipe::Receiver,
    mut pcm: ChildStdin,
    mut mode: watch::Receiver<PumpMode>,
    first_audio: Arc<Notify>,
    audio_bytes: Arc<AtomicU64>,
) -> anyhow::Result<()> {
    let mut buf = vec![0u8; READ_CHUNK];
    let silence = vec![0u8; READ_CHUNK];
    let mut pacer: Option<Pacer> = None;
    loop {
        if *mode.borrow() == PumpMode::Drain {
            match tokio::time::timeout(DRAIN_IDLE, fifo.read(&mut buf)).await {
                Ok(Ok(n)) if n > 0 => {
                    pcm.write_all(&buf[..n]).await?;
                    continue;
                }
                _ => break,
            }
        }
        let Some(p) = pacer.as_mut() else {
            // The clock starts with the first audio, so nothing is sent before Soloist plays.
            tokio::select! {
                read = fifo.read(&mut buf) => {
                    let n = read.context("reading the capture FIFO")?;
                    if n == 0 {
                        bail!("the capture sink closed");
                    }
                    pcm.write_all(&buf[..n]).await?;
                    audio_bytes.fetch_add(n as u64, Ordering::Relaxed);
                    let mut p = Pacer::new(Instant::now());
                    p.record(n as u64);
                    pacer = Some(p);
                    first_audio.notify_one();
                }
                changed = mode.changed() => if changed.is_err() { break },
            }
            continue;
        };
        let now = Instant::now();
        p.resync_if_lagging(now);
        let allowance = p.allowance(now);
        if allowance < MIN_PACED_READ {
            tokio::select! {
                () = tokio::time::sleep(p.wait_for(MIN_PACED_READ, now)) => {}
                changed = mode.changed() => if changed.is_err() { break },
            }
            continue;
        }
        let want = allowance.min(READ_CHUNK as u64) as usize;
        match tokio::time::timeout(GAP_TIMEOUT, fifo.read(&mut buf[..want])).await {
            Ok(read) => {
                let n = read.context("reading the capture FIFO")?;
                if n == 0 {
                    bail!("the capture sink closed");
                }
                pcm.write_all(&buf[..n]).await?;
                audio_bytes.fetch_add(n as u64, Ordering::Relaxed);
                p.record(n as u64);
            }
            Err(_) => {
                // Nothing plays into the sink (Soloist is between runs): keep the live stream
                // at realtime with silence so the speaker's buffer does not drain.
                let mut gap = p.silence_needed(Instant::now());
                p.record(gap);
                while gap > 0 {
                    let n = gap.min(READ_CHUNK as u64) as usize;
                    pcm.write_all(&silence[..n]).await?;
                    gap -= n as u64;
                }
            }
        }
    }
    pcm.shutdown().await.ok();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_stream_urls_and_tokens() {
        let token = new_stream_token();
        assert_eq!(token.len(), 32);
        assert!(token.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(token, new_stream_token());
        assert_eq!(
            stream_url("http://192.0.2.10:8080/", "abc"),
            "http://192.0.2.10:8080/stream/abc.mp3"
        );
        assert_eq!(
            stream_url("http://192.0.2.10:8080/domusd", "abc"),
            "http://192.0.2.10:8080/domusd/stream/abc.mp3"
        );
        assert!(tokens_match(&token, &token.clone()));
        assert!(!tokens_match(&token, &new_stream_token()));
        assert!(!tokens_match(&token, &token[..31]));
    }

    #[test]
    fn recognizes_spotify_uris() {
        assert!(is_spotify_uri("spotify:track:4uLU6hMCjMI75M1A2tKUQC"));
        assert!(!is_spotify_uri("http://192.0.2.10/rain.mp3"));
        assert!(!is_spotify_uri("x-rincon:RINCON_AAA"));
    }

    #[test]
    fn redacts_api_key_from_output() {
        let key = "example-key-0123";
        assert_eq!(
            redact_secret(&format!("args: --api-key {key} -n domusd ({key})"), key),
            "args: --api-key <redacted> -n domusd (<redacted>)"
        );
        assert_eq!(redact_secret("no secret here", ""), "no secret here");
        let settings = SpotifySettings {
            data_dir: "/data".into(),
            cache_dir: "/cache".into(),
            install_dir: "/bin".into(),
            run_dir: "/run".into(),
            stream_base_url: "http://192.0.2.10:8080".into(),
            api_key: Some(key.into()),
        };
        assert!(!format!("{settings:?}").contains(key));
    }

    #[test]
    fn classifies_soloist_log_lines() {
        assert_eq!(
            classify_soloist_line(
                r#"waiting for login - connect to "domusd" from your Spotify app"#
            ),
            Some(SoloistLog::Unpaired)
        );
        assert_eq!(
            classify_soloist_line(
                "2026-12-07 06:25:28.338: --single-track requires stored credentials — run with --pair first"
            ),
            Some(SoloistLog::NoCredentials)
        );
        assert_eq!(
            classify_soloist_line("login failed: make sure --api-key is valid"),
            Some(SoloistLog::LoginFailed)
        );
        assert_eq!(
            classify_soloist_line("another session is running"),
            Some(SoloistLog::DataDirBusy)
        );
        assert_eq!(
            classify_soloist_line("client expires in 89 days"),
            Some(SoloistLog::ExpiresInDays(89))
        );
        assert_eq!(
            classify_soloist_line("playing spotify:track:abc [0:00 / 8:19]"),
            None
        );
    }

    #[test]
    fn paces_at_realtime_with_a_burst() {
        let start = Instant::now();
        let mut pacer = Pacer::new(start);
        // One second of burst is available immediately.
        assert_eq!(pacer.allowance(start), BYTES_PER_SECOND);
        pacer.record(BYTES_PER_SECOND);
        assert_eq!(pacer.allowance(start), 0);
        assert_eq!(
            pacer.wait_for(BYTES_PER_SECOND / 10, start),
            Duration::from_millis(100)
        );
        let later = start + Duration::from_millis(500);
        assert_eq!(pacer.allowance(later), BYTES_PER_SECOND / 2);
        assert_eq!(pacer.silence_needed(later), BYTES_PER_SECOND / 2);

        // Mid-frame: wait for the rest of the frame instead of inserting silence.
        pacer.record(3);
        assert_eq!(pacer.silence_needed(later), 0);

        // A long stall restarts the clock rather than bursting to catch up.
        let mut stalled = Pacer::new(start);
        stalled.resync_if_lagging(start + Duration::from_secs(30));
        assert_eq!(
            stalled.allowance(start + Duration::from_secs(30)),
            BYTES_PER_SECOND
        );
    }

    #[test]
    fn hub_replays_backlog_then_live_chunks() {
        let hub = StreamHub::new();
        hub.publish(Bytes::from_static(b"one"));
        let (backlog, mut rx) = hub.subscribe().unwrap();
        assert_eq!(backlog, vec![Bytes::from_static(b"one")]);
        hub.publish(Bytes::from_static(b"two"));
        assert_eq!(rx.try_recv().unwrap(), Bytes::from_static(b"two"));

        // The backlog keeps only the most recent seconds.
        for _ in 0..(BACKLOG_BYTES / 1000 + 10) {
            hub.publish(Bytes::from(vec![0u8; 1000]));
        }
        let (backlog, _) = hub.subscribe().unwrap();
        assert!(backlog.iter().map(Bytes::len).sum::<usize>() <= BACKLOG_BYTES);

        hub.close();
        assert!(hub.subscribe().is_none());
    }

    #[test]
    fn pulse_module_args_reject_whitespace_paths() {
        let args = pulse_args(
            Path::new("/state/run/a/native"),
            Path::new("/state/run/a/c.pcm"),
        )
        .unwrap();
        assert!(args.contains(
            &"module-native-protocol-unix auth-anonymous=1 socket=/state/run/a/native".to_string()
        ));
        assert!(pulse_args(Path::new("/my state/native"), Path::new("/x")).is_err());
    }

    #[tokio::test]
    async fn detects_paired_session_dir() {
        let dir = std::env::temp_dir().join(format!("domusd-spotify-test-{}", new_stream_token()));
        tokio::fs::create_dir_all(dir.join("settings/Users"))
            .await
            .unwrap();
        assert!(!has_paired_session(&dir).await);
        tokio::fs::create_dir(dir.join("settings/Users/example-user"))
            .await
            .unwrap();
        assert!(has_paired_session(&dir).await);
        tokio::fs::remove_dir_all(&dir).await.unwrap();
    }

    #[tokio::test]
    async fn unconfigured_play_reports_missing_config() {
        let streamer = SpotifyStreamer::new();
        let err = streamer
            .play("spotify:track:abc", false, "bedroom")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("[spotify]"), "{err}");
        assert!(streamer.subscribe("deadbeef").is_none());
    }
}
