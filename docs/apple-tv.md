# Native Apple TV Driver (`apple_tv`)

`domusd` ships a standalone, pure-Rust Apple TV client crate (`crates/atv`) with
zero dependencies on `domus-*` crates. It supports modern tvOS (tvOS 15–26+)
over two complementary local LAN protocols:

1. **Companion Link (`_companion-link._tcp`)** — HAP Pair-Setup/Pair-Verify +
   encrypted OPACK framing over the ephemeral port announced via mDNS:
   - Power / attention state (`FetchAttentionState` + `TVSystemStatus` events)
   - Wake and sleep
   - Remote HID buttons (`up`, `down`, `left`, `right`, `select`, `menu`,
     `home`, `play_pause`, `volume_up`, `volume_down`, etc.) and touch gestures
   - Installed app listing and app launching (`launch:<bundle_id>` or
     `media_player.content_id`)
2. **AirPlay 2 + Tunneled MRP (`_airplay._tcp`, TCP port `7000`)** — HAP
   Pair-Verify + encrypted RTSP control channel (`/feedback` 2s keepalive) +
   EventChannel + DataStreamChannel MRP Protobuf tunnel:
   - Live Now Playing state (`playing`, `paused`, `idle`), title, artist, album,
     and active app bundle ID
   - Playback transport commands (`play`, `pause`, `stop`, `next_track`,
     `previous_track`, seek)

## 1. Discover & Pair

Discover Apple TVs on your LAN via mDNS:

```bash
domusctl atv-discover
```

Pair both Companion Link and AirPlay 2 interactively (enter the 4-digit PINs
shown on your TV):

```bash
domusctl atv-pair 192.0.2.10 --protocol both
```

Credentials are formatted as `ltpk:ltsk:atv_id:client_id` (lowercase hex), which
is wire-compatible with `pyatv` and Home Assistant's `apple_tv` storage if you
are migrating existing pairings.

## 2. Configure `domusd.toml`

Store the two credential strings in environment variables (or mounted secret
files) and add a `[[bridges.apple_tv]]` entry:

```toml
[[bridges.apple_tv]]
id = "living_room"
host = "192.0.2.10"
# companion_port is optional; omitted resolves the ephemeral mDNS port automatically
airplay_port = 7000
companion_credentials_env = "DOMUSD_ATV_LIVING_ROOM_COMPANION_CREDS"
airplay_credentials_env = "DOMUSD_ATV_LIVING_ROOM_AIRPLAY_CREDS"
client_name = "domusd"
read_only = false
```

## 3. Bind Entities in `topology/*.toml`

```toml
[entities."living_room.apple_tv"]
name = "Apple TV"
room = "living_room"
traits = ["media_player", "trigger_only"]

[entities."living_room.apple_tv".bindings.media_player]
driver = "apple_tv"
device = "living_room"

[entities."living_room.apple_tv".bindings.trigger_only]
driver = "apple_tv"
device = "living_room"
```

Supported `trigger_only` actions include `up`, `down`, `left`, `right`,
`select`, `menu`, `home`, `play_pause`, `play`, `pause`, `stop`, `next_track`,
`previous_track`, `volume_up`, `volume_down`, `wake`, `sleep`, and
`launch:<bundle_id>` (for example `launch:com.apple.TVWatchList`).
