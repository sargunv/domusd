# domusd

**A declarative, agent-friendly microkernel for local-first home automation.**

`domusd` is built like modern infrastructure rather than a ClickOps monolith,
while staying self-contained enough to run as a single binary in any homelab:

- **Declarative config, flexible version control.** Topology, composite devices,
  policies, automations, and dashboards live as plain TOML and Starlark files.
  Run it over an embedded local Git repo (turnkey rollback), a synced
  GitHub/Forgejo remote (GitOps), or an externally mounted read-only directory.
- **Microkernel + userspace drivers.** Keep the core small, typed, and fast.
  Reuse proven protocol stacks (Zigbee2MQTT, Matter, ESPHome, Music Assistant)
  and isolate flaky cloud pollers out-of-process.
- **Level-triggered reconciliation & priority leases.** Automations express
  desired state with priority and TTL (`safety > manual > agent > automation`)
  so your house stops fighting physical switches—and `domusctl explain` tells
  you _why_ anything is in its current state.
- **Pure, embedded Starlark scripting.** Capability-declared automations
  (`reads`, `writes`, `on`, `clock`) and declarative dashboards with
  kernel-owned exact timers, persisted virtual entities (`driver = "virtual"`),
  live enable/disable toggles, and offline replay simulation against real event
  logs.
- **Portable observability.** Built-in SQLite history, structured logs,
  `/metrics`, and an integrated trace/`explain` inspector out of the box—plus
  optional OpenTelemetry (OTLP) export to whatever observability stack you
  already run.
- **Voice, native mobile, and web UI.** Embedded Rust Matter Bridge
  (`rs-matter`, planned) for local LAN voice and phone control via Alexa, Apple
  Home/Siri, and Google Home—paired with a clean React SPA rendering
  Starlark-declared dashboards, OIDC + API-token auth, and an embedded LLM agent
  harness that makes declarative home automation effortless even for
  non-engineers.

## Quick Start

Requires [mise](https://mise.jdx.dev):

```sh
mise install
mise run api-gen
pnpm --filter @domusd/web run build

# Validate the example declarative home (TOML + Starlark + dashboard refs)
cargo run --bin domusctl -- check examples/demo-home

# Simulate 24 hours of solar-noon reconciliation offline
cargo run --bin domusctl -- simulate examples/demo-home --hours 24

# Boot domusd with the bundled web UI
cargo run --bin domusd -- \
  --config examples/demo-home \
  --db /tmp/domusd-demo.db \
  --web-dir web/dist \
  --addr 127.0.0.1:8080
```

Open `http://127.0.0.1:8080` or query via `domusctl health`, `domusctl get`,
`domusctl explain bedroom.lamp`, and `domusctl drivers`.

## Architecture

Read the full vision and architecture in [`docs/vision.md`](docs/vision.md).
[`docs/spotify.md`](docs/spotify.md) covers Spotify playback on Sonos through
Spotify Soloist.

## License

No license has been selected yet. All rights reserved until a license is added.
