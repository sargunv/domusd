# Spotify on Sonos (`[spotify]`)

`domusd` plays a Spotify track on a Sonos speaker when a `media_player`
`content_id` (directly or through `[media_presets]`) is a Spotify URI such as
`spotify:track:<id>`. It uses
[Spotify Soloist](https://developer.spotify.com/documentation/soloist),
Spotify's official headless client, the way Music Assistant's Soloist backend
does:

1. `soloist --single-track <uri>` plays into a private PulseAudio daemon whose
   only sink (`module-pipe-sink`) writes PCM into a FIFO.
2. `domusd` reads the FIFO at realtime pace (the pipe sink renders exactly as
   fast as it is read), encodes MP3 with `lame`, and serves it as a live stream
   at `/stream/<token>.mp3`, with a fresh unguessable token per session.
3. The speaker loads that stream as internet radio (`x-rincon-mp3radio://…`,
   SoCo's `play_uri(force_radio=True)`).

`repeat = "one"` loops the track by starting Soloist again when it finishes; the
stream keeps running and the gap is filled with silence. Without repeat the
stream ends with the track. `state = "idle"` or `"off"`, or loading other
content on the speaker, stops the speaker and the session. A Spotify account
allows one stream at a time, so a new Spotify play replaces the previous one.
Single-track mode requires Spotify Premium.

## Requirements

- Linux on x86_64 or aarch64 with glibc 2.38 or newer, plus `pulseaudio`,
  `libatomic1`, and `lame` on `PATH` (the container image includes them).
- A Soloist API key and a paired session directory. Pair once with the official
  binary (domusd has no pairing UI):

  ```sh
  soloist --pair --device-name domusd --api-key "$DOMUSD_SOLOIST_API_KEY" \
    --data-dir /var/lib/domusd/soloist
  ```

## Configure

```toml
[media_presets]
rain_sleep = "spotify:track:4uLU6hMCjMI75M1A2tKUQC"

[spotify]
# Paired Soloist session; must be writable by domusd.
soloist_data_dir = "/var/lib/domusd/soloist"
# How speakers reach domusd on the LAN (plain http://host:port); usually the
# DOMUSD_STREAM_ADDR listener below.
stream_base_url = "http://192.0.2.10:8090"
# Optional; defaults to <state dir>/spotify/cache.
# soloist_cache_dir = "/var/cache/domusd/soloist"
```

Set the API key only in the environment: `DOMUSD_SOLOIST_API_KEY`. It is passed
to Soloist on its command line and redacted from captured output.

The state dir is the database's directory (`/var/lib/domusd` in the container).
`domusd` downloads Soloist from Spotify's CDN into `<state dir>/spotify/bin`,
checks the archive and the ELF architecture, and installs it atomically. Builds
expire 90 days after their build date: a daily check replaces a build within 14
days of expiry, a failed refresh keeps the current build, and an expired build
(exit code 10) is replaced before Soloist is started again. Per-session
PulseAudio directories live in `<state dir>/spotify/run`.

The `/stream/<token>.mp3` route is public like `/media/<name>` because speakers
cannot authenticate; unknown tokens return 404.

Speakers must be able to open a TCP connection to `stream_base_url`. Rather than
exposing the whole API port to the LAN, set `DOMUSD_STREAM_ADDR` (for example
`0.0.0.0:8090`) to start a second listener that serves only `/media` and
`/stream`, allow that port through the host firewall, and point
`stream_base_url` at it.
