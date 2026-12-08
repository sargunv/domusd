# domusd

A declarative, agent-friendly microkernel for local-first home automation.

## Project map

- `README.md` — Project overview and quick start.
- `docs/vision.md` — Core vision, architecture, scripting model, agent harness
  design, and migration strategy.
- `crates/domus-core/` — Typed capability traits, declarative TOML config
  loader, composite entity graph, lease arbitrator (`explain`), and policy
  guardrails.
- `crates/domus-store/` — Embedded SQLite WAL persistence (`sqlx` migrations)
  for events, durable leases, input overrides, automation state, causal trace
  spans, metric samples, driver health, and discovery inbox.
- `crates/domus-starlark/` — Embedded sandboxed Starlark engine
  (`starlark-rust`) for pure automations, astronomical solar clock
  (`solar-positioning`), Starlark dashboards, and deterministic offline replay
  simulator.
- `crates/domus-drivers/` — Native local device drivers (Awair Element local
  HTTP, LIFX LAN UDP, Zigbee2MQTT MQTT, ESPHome native Noise API / HTTP SSE, LG
  webOS SSAP, Lutron Caseta LEAP mTLS, Sonos UPnP/SOAP, Tuya LAN, Apple TV
  Companion/AirPlay, Nest SDM, SmartHQ) and unified `DriverDispatcher`.
- `crates/domus-matter/` — Embedded Rust Matter bridge (`rs-matter`) exposing
  `matter_expose = true` entities with CSA QR & manual pairing codes.
- `crates/domus-agent/` — Embedded `rig-core` + `rig-agent` home steward with
  chronological reasoning/tool/text streaming parts and in-process typed tools.
- `crates/domusd/` — Main daemon binary (`axum` HTTP/WS/SSE API, `/metrics`,
  multi-user RBAC with native OIDC + trusted proxy + Bearer auth, detached
  streaming agent runs, embedded Git config history & rollback, static SPA
  serving).
- `crates/domusctl/` — CLI binary (`check`, `simulate`, `health`, `get`, `set`,
  `explain`, `discover`, `drivers`, `traces`, `reload`).
- `api/` — TypeSpec API contract emitting `api/gen/openapi.yaml` (OpenAPI
  3.1.0).
- `web/` — Vite + TypeScript + React 19 + Tailwind v4 + TanStack Router/Query +
  Radix UI SPA rendering Starlark dashboards, live entity controls,
  explain/trace views, and system diagnostics.
- `examples/demo-home/` — Complete sample declarative home configuration
  (topology, Starlark automations, Starlark dashboard).
- `mise.toml`, `hk.pkl`, `dprint.jsonc` — Pinned polyglot toolchain, lint hooks,
  and formatting configuration.

## Dev tool commands

- `mise install` — Install pinned Rust, Node, pnpm, hk, dprint, and git hooks.
- `mise run check` — Run all `hk` checks (`dprint`, `cargo-clippy`,
  `tsp-format`, `vp-check`, `jactionlint`).
- `mise run fix` — Auto-fix formatting and lint issues.
- `mise run test` — Run `cargo test --workspace`.
- `mise run api-gen` — Compile `api/` TypeSpec to OpenAPI and regenerate
  `web/src/gen/api.d.ts`.

## API evolution & v0 epoch

**During the `v0` epoch, it is explicitly okay to make breaking API changes
whenever they make the design cleaner.** Do **not** pile on
backwards-compatibility shims, deprecated aliases, dual-field parsers, or legacy
fallbacks when adding features right now. Update the server, `api/main.tsp`, and
the web together instead.

The `/api/v1` route prefix, `HealthResponse` handshake (`api_version`,
`min_client_version`), and optional `X-Domusd-Client` request header are
lightweight scaffolding put in place now to prepare for native mobile clients
and a future `v1.0` (when self-hosted servers and store-distributed clients will
skew in both directions and `/api/v1` will switch to additive-only evolution
with automated OpenAPI breaking-change checks).

`api/gen/openapi.yaml` targets OpenAPI 3.1.0 so `openapi-typescript`,
`openapi-generator`, and `swift-openapi-generator` can all read one file. SSE
payload types are still emitted as named `components.schemas` (e.g.
`AgentStreamEvent`), even though 3.1 drops the stream's `itemSchema`.

## Project invariants

- `unsafe_code = "forbid"` across the Rust workspace; ban `any` in TypeScript.
- Keep `domusd` portable: zero external observability, Git server, or LLM
  services may be required for core operation.
- Never stage arbitrary or secret files when initializing/committing in embedded
  Git config mode—stage only whitelisted declarative paths.
- Reject non-finite numeric values (`NaN`, `±Inf`, `f32` overflow) and
  non-positive/overflowing lease TTLs before mutating state or persisting to
  SQLite.
- Never commit personal home details (names, emails, LAN IPs, account IDs,
  serials, tokens) to this public repository.
