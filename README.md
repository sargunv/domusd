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
- **Pure, embedded Starlark scripting.** Deterministic automations and
  declarative dashboards with kernel-owned durable timers, offline replay
  simulation against real event logs, and `shadow` mode before enforcing changes
  on real hardware.
- **Portable observability.** Built-in SQLite history, structured logs,
  `/metrics`, and an integrated trace/`explain` inspector out of the box—plus
  optional OpenTelemetry (OTLP) export to whatever observability stack you
  already run.
- **Voice, native mobile, and web UI.** Embedded Rust Matter Bridge
  (`rs-matter`) for local LAN voice and phone control via Alexa, Apple
  Home/Siri, and Google Home—paired with a clean React SPA rendering
  Starlark-declared dashboards, OIDC + API-token auth, and an embedded LLM agent
  harness that makes declarative home automation effortless even for
  non-engineers.

## Status

Early architecture and prototyping phase. Read the full design in
[`docs/vision.md`](docs/vision.md).

## License

No license has been selected yet. All rights reserved until a license is added.
