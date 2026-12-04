//! Pure-Rust, portable Apple TV client crate supporting modern tvOS (tvOS 15–26+):
//!
//! - [`discovery`]: zero-dependency mDNS discovery for `_companion-link._tcp` and `_airplay._tcp`
//! - [`hap`]: HomeKit Accessory Protocol SRP-6a Pair-Setup, X25519/Ed25519 Pair-Verify,
//!   TLV8 codec, `pyatv`-compatible credentials, and ChaCha20-Poly1305 session encryption
//! - [`opack`]: Apple OPACK binary object encoder/decoder with back-reference tables
//! - [`companion`]: Companion Link (`_companion-link._tcp`) remote HID buttons, touch/swipe,
//!   power state (`FetchAttentionState` / `TVSystemStatus`), wake/sleep, and app launching
//! - [`mrp`]: zero-protoc Media Remote Protocol (MRP) Protobuf codec and `NowPlaying` tracker
//! - [`airplay`]: AirPlay 2 (`_airplay._tcp`) RTSP session, EventChannel, DataStreamChannel
//!   MRP tunnel, 2-second `/feedback` keepalive, live `NowPlaying`, and playback commands
//!
//! This crate intentionally has zero dependencies on any `domus-*` crate so it can be
//! embedded standalone in CLI tools, servers, or mobile remote apps (e.g. Android via UniFFI).

pub mod airplay;
pub mod companion;
pub mod discovery;
pub mod hap;
pub mod mrp;
pub mod opack;

pub use airplay::{AirPlayMrpClient, AirPlayPairing};
pub use companion::{
    AppInfo, CompanionClient, CompanionEvent, CompanionPairing, MediaControlCommand, PowerState,
    RemoteButton, TouchAction,
};
pub use discovery::{DiscoveredAtv, discover, resolve_companion_port};
pub use hap::HapCredentials;
pub use mrp::{MrpCommand, NowPlaying, PlaybackState};
