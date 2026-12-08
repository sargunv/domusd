# domusd Vision & Architecture

## 1. Thesis

Home automation today is stuck between two bad extremes:

1. **ClickOps monoliths** (most notably Home Assistant), which bundle an OS
   supervisor, thousands of in-process integrations, a custom recorder database,
   a Jinja-in-YAML automation engine, and a mutable `.storage/` JSON registry
   into one sprawling runtime. Over time, configuration drifts away from source
   control, integrations silently rot in a "Repairs" tab, ghost devices
   accumulate, and you cannot diff, test, or recreate your smart home from
   scratch.
2. **Bespoke developer-only daemons**, which strip away the UI and put
   everything in compiled code or Nix—great for the engineer who wrote them,
   unusable for everyone else in the household.

`domusd` starts from a different premise: **declarative, typed, simulatable
infrastructure is not the enemy of novice usability—it is the prerequisite for a
trustworthy built-in AI steward.**

When a home automation kernel is small, strongly typed, version-controlled, and
observable—yet still self-contained enough to run out of the box with zero
external observability or Git infrastructure required:

- **Engineers** get reproducible desired state, fast local static binaries,
  unit-tested Starlark automations, offline replay simulation, and optional
  OpenTelemetry export.
- **Everyone else in the household** gets sub-100ms physical switches, local
  voice control (Alexa, Siri, Google Home) via an embedded Matter Bridge, a
  clean declarative web UI, and an **embedded agent harness** that triages
  issues, explains behavior, and authors verified automations and dashboards as
  clean, reversible diffs—without ever degenerating into opaque ClickOps state.

---

## 2. Failure Modes We Are Designing Against

These are recurring structural problems observed in real, lived-in smart homes:

1. **Config and runtime state conflation.** Mixing operator intent (room names,
   logical device identities, automation rules) with runtime state (OAuth
   refresh tokens, discovery caches, entity UUIDs) inside mutable JSON stores
   causes registry drift (duplicate rooms, stray trailing spaces, orphaned
   devices) and kills reproducibility.
2. **Everything-in-one-process coupling.** Running radio stacks, LAN protocols,
   cloud OAuth pollers, time-series recording, web UI, and automation loops in
   one interpreter means one misbehaving integration degrades the whole home.
3. **Edge-triggered fragility & opaque device IDs.** Automations that react only
   to transitions (`when X changes, wait 2h, turn off`) break across restarts,
   dropped packets, and parameter changes. Binding automations to opaque
   registry UUIDs (`device_id: "709b84b3..."`) makes rules unreadable and
   brittle when a battery button is replaced.
4. **Automations fighting humans.** Without an explicit arbitration model,
   motion rules overwrite manual wall dimmers, schedules fight voice commands,
   and nobody knows _why_ a light changed state.
5. **Untyped string templates and "test in production."** Writing astronomical
   math or media-state matching as raw string templates inside YAML gives zero
   static checks, zero offline replay, and zero dry-run confidence.
6. **Rigid 1:1 device modeling.** Real homes constantly need composite
   devices—for example, a smart TV whose media controls and power-off speak a
   local WebSocket protocol, while reliable power-on requires an ESPHome
   infrared emitter. Platforms without composite entities force awkward glue
   automations.
7. **Auto-discovery clutter & silent auth rot.** Blindly materializing every
   discovered MQTT topic or LAN media target floods the system with ghost
   devices, while expired cloud OAuth integrations (thermostats, utility meters)
   fail silently until a human notices weeks later.
8. **Cloud tax for local voice control.** Relying on paid cloud relays just to
   tell a voice assistant on the same Wi-Fi network to turn off a lamp
   introduces latency, outages, and recurring fees when Matter already solves
   local LAN voice bridging.

---

## 3. Core Design Principles

1. **Strict three-way separation of state.**
   - **Intent (declarative config directory):** rooms, logical entities,
     composite hardware bindings, policies, Starlark automations, and Starlark
     dashboards.
   - **Runtime state (local SQLite WAL):** observed entity states, active
     leases, durable timers, recent event/trace/metric history, and driver
     pairing databases.
   - **Secrets (outside config, restricted permissions):** API keys, OAuth
     tokens, TLS client certs, broker credentials.
   - **Commissioning ≠ configuration:** Pairing a Zigbee button or completing an
     OAuth flow is a one-shot CLI/agent-assisted action that writes credentials
     to secret storage and emits the immutable hardware address to adopt into
     config.
2. **Portable by default, composable with existing homelab infra.** A single
   `domusd` deployment works out of the box with embedded SQLite, built-in
   trace/event inspection, built-in web UI, and optional local Git versioning.
   External OTLP collectors, Prometheus/Grafana, remote Git hosts, OIDC
   providers, and notification relays are clean opt-in integrations—never hard
   prerequisites.
3. **Explicit adoption, never implicit sprawl.** Drivers push newly seen
   hardware into an _unadopted discovery inbox_. Nothing enters the live entity
   graph until explicitly bound in config.
4. **Microkernel + out-of-process userspace drivers.** `domusd` does not
   reimplement Zigbee, Z-Wave, or multi-room audio synchronization. It delegates
   protocol mechanics to specialized out-of-process drivers and bridges over a
   typed contract, isolating flaky cloud integrations from latency-critical
   local lighting and buttons.
5. **Typed capabilities and composite logical entities.** Entities expose
   strongly typed traits (`Switchable`, `Dimmable`, `ColorTemp`,
   `ContactSensor`, `Button`, `AirQuality`, `MediaPlayer`, `Climate`,
   `EnergyMeter`) rather than untyped string states. A single logical entity may
   bind traits across multiple physical drivers.
6. **Level-triggered reconciliation with priority leases.** Prefer continuous
   desired-state convergence over fragile edge triggers, mediated by an explicit
   lease hierarchy (`safety > manual > agent > automation`) with full provenance
   (`domusctl explain`).
7. **Pure embedded Starlark + kernel-owned durability.** Automations and
   dashboards are sandboxed, deterministic Starlark modules. Timers, retries,
   and TTL leases live in the kernel's durable store so reboots never lose
   in-flight behavior.
8. **Physical and local voice controls are sacred.** Button-to-light,
   remote-to-speaker, and Matter voice paths stay 100% local with sub-100ms
   latency, independent of internet access or LLM availability.
9. **Leverage existing ecosystems.** Prefer mature Rust and TypeScript
   crates/packages and battle-tested protocol daemons over reinventing
   protocols, auth, UI primitives, or serializers from scratch.

---

## 4. System Architecture

```text
  Declarative Config Dir (TOML + *.star)         Secrets Store (0600, out-of-config)
  [Local Dir | Embedded Git | Remote GitOps]                   │
                     │                                         │
                     ▼                                         ▼
┌────────────────────────────────────────────────────────────────────────────────┐
│                                domusd (Kernel)                                 │
│  ┌──────────────────────┐   ┌───────────────────────┐   ┌───────────────────┐  │
│  │ Typed Entity Graph   │◄─►│ Lease & Priority Arb. │◄─►│ Embedded Starlark │  │
│  │ • Spec vs Observed   │   │ • safety/manual/      │   │ • Automations     │  │
│  │ • Composite Traits   │   │   agent/automation    │   │ • Dashboards      │  │
│  │ • Adoption Inbox     │   │ • Durable TTL/Timers  │   │ • Virtual Clock   │  │
│  └──────────┬───────────┘   └──────────┬────────────┘   │ • Shadow Mode     │  │
│             │                          │                └───────────────────┘  │
│  ┌──────────┴───────────┐   ┌──────────┴────────────┐   ┌───────────────────┐  │
│  │ Embedded SQLite WAL  │   │ Policy Guardrails &   │   │ Built-in Agent    │  │
│  │ • Event Log (Replay) │   │ Auth (OIDC + Tokens)  │   │ Harness (Optional)│  │
│  │ • Causal Traces      │   └──────────┬────────────┘   │ • Triage & Explain│  │
│  │ • Metric Ring Buffer │              │                │ • Author & Sim    │  │
│  └──────────────────────┘              │                └───────────────────┘  │
│                                        │                                       │
│  ┌─────────────────────────────────────┴────────────────────────────────────┐  │
│  │ Embedded Matter Bridge (rs-matter) — Local Alexa / Apple Home / Google   │  │
│  └──────────────────────────────────────────────────────────────────────────┘  │
└────────────────────────────────────────┼───────────────────────────────────────┘
              │                          │
   ┌──────────┴───────────┐   ┌──────────┴──────────────────────────────────┐
   │  Userspace Drivers   │   │            Surfaces & Telemetry             │
   │  (Typed Bus / MQTT)  │   │                                             │
   ├──────────────────────┤   ├─────────────────────────────────────────────┤
   │ Local / Radio:       │   │ Built-in (zero external infra):             │
   │ • Zigbee2MQTT        │   │ • Vite + React SPA (Starlark dashboards,    │
   │ • Matter / Thread    │   │   entity inspector, trace viewer, agent UI) │
   │ • Lutron Caseta LEAP │   │ • domusctl CLI (get/set/explain/simulate)   │
   │ • LIFX / Awair / IR  │   │ • Streamable-HTTP /mcp (OAuth + API tokens) │
   │ • Music Assistant    │   │ • /metrics + structured stdout logs         │
   │ • webOS / Apple TV   │   │                                             │
   │                      │   │ Optional external sinks:                    │
   │ Cloud Sidecars:      │   │ • OTLP export (any OTel collector/backend)  │
   │ • Thermostats, HVAC  │   │ • Notifications (ntfy, webhooks, Matrix)    │
   │ • Utilities, Ovens   │   │ • External Git remote (GitHub/Forgejo/etc.) │
   │ • Temporary HA Bridge│   └─────────────────────────────────────────────┘
   └──────────────────────┘
```

---

### 4.1 Declarative Config & Version Control Modes

At the kernel boundary, `domusd` simply loads a **declarative config directory**
(`domusd.toml`, `topology/*.toml`, `automations/*.star`, `dashboards/*.star`)
and validates it fail-closed before applying changes. How that directory is
versioned and synced is configurable across three modes:

1. **Embedded local Git repo (default for turnkey & agent-assisted
   deployments):** `domusd` initializes and manages a real Git repository inside
   its config directory. Every change—whether edited on disk, applied via
   `domusctl`, or authored by the built-in agent—is an atomic commit with a diff
   and one-command rollback (`domusctl rollback`), with zero external Git server
   required.
2. **Synced remote Git repo (optional GitOps):** Point `domusd` at an external
   repository URL (GitHub, Forgejo, Gitea, etc.) with a deploy key or token.
   External pushes sync in and trigger validated reloads; agent-authored commits
   push back automatically (directly to the target branch or onto a feature
   branch, depending on configured autonomy).
3. **External read-only directory (strict external GitOps):** Mount a config
   directory managed by Flux, Argo, Ansible, Nix, or manual `git pull`. `domusd`
   treats it as read-only and hot-reloads validated changes; the embedded agent
   operates in read-only/advisory mode or writes patches externally.

Using standard Git under the hood rather than a bespoke versioned database table
gives full compatibility with standard editors, CI pipelines, backup tools, and
external coding agents with zero lock-in.

---

### 4.2 Core Kernel Primitives (`domusd`)

#### Typed Entity Graph & Composite Entities

Every entity has a stable, human-readable logical ID (`living_room.tv`,
`kitchen.under_cabinet`, `bedroom.button_left`) and separates:

- **Spec:** room, tags, group memberships, trait bindings, safety constraints
  (loaded from declarative config; validated fail-closed on startup/reload).
- **Observed:** typed trait values reported by drivers, with `last_reported`,
  `last_changed`, `quality` (`ok`, `stale`, `unavailable`), and `source_driver`.
- **Desired & Active Lease:** winning desired state, lease owner, priority,
  reason, and expiration.

Traits compose cleanly across heterogeneous hardware:

```toml
[entities."living_room.tv"]
room = "living_room"
traits.media_player = { driver = "webos", device = "lg_oled_living_room" }
traits.power_on = { driver = "esphome", endpoint = "ir_blaster_1/lg_tv_power_on" }
```

Logical groups (such as `lights.evening_lamps` spanning Lutron Caseta dimmers
and LIFX color bulbs) expose the intersection of their members' traits and
normalize commands cleanly across protocols.

#### Lease & Priority Arbitrator

Every actuation—whether from a wall switch, a voice command, a Starlark script,
a CLI command, or an AI agent—acquires or updates a **lease**:

| Priority | Class        | Typical Owner                                | Example                                              |
| -------: | ------------ | -------------------------------------------- | ---------------------------------------------------- |
|   `1000` | `safety`     | Hard kernel policies / leak & freeze rules   | Shut off heater if window open or sensor fault       |
|    `100` | `manual`     | Physical wall switch, Pico remote, voice, UI | User dimmed bedroom lamp (2h TTL or until off)       |
|     `50` | `agent`      | Explicit user request via agent/CLI/MCP      | _"Keep the towel warmer on for 45 minutes"_          |
|     `20` | `automation` | Reconcilers and scheduled Starlark scripts   | Solar-noon grow light schedule, circadian color temp |

When multiple leases target the same trait, the highest-priority active lease
wins; when it expires or is released, the entity immediately converges back to
the next highest lease.

Running `domusctl explain bedroom.lamp` (or opening the entity in the web UI)
prints the full arbitration stack: observed value, winning lease, suppressed
leases, and the causal trace ID of the last transition.

#### Policy Guardrails

Enforced inside the kernel _below_ all scripts and agents:

- Hard numeric clamps (e.g., thermostat min/max setpoints, max speaker volume
  for night automations).
- Maximum continuous run durations (e.g., towel warmer or pump cannot stay on
  indefinitely).
- Rate limiting and flapping detection (preventing runaway command loops).
- Optional capability restrictions for sensitive actuators (e.g., locks or
  garage doors).

#### Driver Health & Auth Lifecycle

Every driver maintains a structured health record (`healthy`, `degraded`,
`auth_expired`, `unreachable`) and heartbeat timestamps for battery devices.
When a cloud OAuth token expires or a Zigbee contact sensor stops checking in,
the kernel emits a typed health event, dispatches any configured notification,
and surfaces a structured issue for triage—never letting integrations rot
invisibly.

---

### 4.3 Userspace Drivers & Protocol Boundary

The kernel communicates with drivers over a versioned, **TypeSpec-defined**
contract transported over a local message bus (MQTT for broad ecosystem
compatibility, with optional local Unix-socket/HTTP transport for tightly
coupled sidecars).

Drivers fall into two isolation tiers:

1. **Local & Radio Bridges (latency-critical, zero cloud dependency):**
   - **Reuse existing best-in-class daemons:** Zigbee2MQTT (Zigbee coordinator),
     Matter Server (Matter/Thread controller when commissioning Matter devices),
     Z-Wave JS UI, ESPHome (local native API for DIY/IR/sensors), Music
     Assistant (Sonos/AirPlay multi-room audio).
   - **Small dedicated local drivers (built on existing protocol crates):**
     Lutron Caseta (local LEAP TLS), LIFX (local LAN UDP), Awair (local HTTP),
     LG webOS (local WS + WoL), Apple TV (local companion/AirPlay).
2. **Cloud & Polling Sidecars (isolated, crash-safe):**
   - Thermostats, smart appliances, utility usage pollers, weather feeds.
   - Each runs isolated with explicit poll intervals, backoff, and
     `auth_expired` status reporting.

**Deployment note on host boundaries:** Core kernel services and the MQTT broker
run cleanly in rootless containers (Podman Quadlets / Docker). Radio dongles
(USB Zigbee/Thread sticks) and mDNS/IPv6 multicast protocols (embedded Matter
Bridge, LIFX broadcast) require host-network visibility or explicit USB
passthrough—often cleanest via host networking or lightweight host-native user
systemd units.

---

### 4.4 Embedded Starlark Scripting (Automations & Dashboards)

`domusd` embeds **Starlark** (`starlark-rust`) as a single, deterministic,
sandboxed scripting runtime for both **automations** and **declarative
dashboards**.

#### Why Starlark

- **Hermetic & deterministic by construction:** No ambient filesystem, network,
  subprocess, or wall-clock I/O; strict fuel and memory caps per evaluation.
- **Pythonic syntax:** Readable by engineers, trivial to diff in Git, and fluent
  for LLMs to write and refactor accurately.
- **Pure-handler model with kernel-owned durability:** Scripts never call
  `sleep(2h)`. Instead, they take `(world_snapshot, event_or_tick)` and return
  declarative **intents, leases, and durable timers** persisted in SQLite.
  Reboots never drop an in-flight 2-hour sleep timer, and deterministic replay
  is exact.

#### Automation Examples

```python
# Level-triggered solar-noon grow light reconciler
def reconcile(world, clock):
    hours = world.param("grow_light_daily_hours", default=5.0)
    noon = clock.solar_noon_today()
    half = duration(hours = hours / 2.0)
    should_be_on = (noon - half) <= clock.now() <= (noon + half)

    return [
        intent("living_room.grow_light_shelf_2", power=should_be_on),
        intent("living_room.grow_light_shelf_3", power=should_be_on),
    ]
```

```python
# Bedside remote button with kernel-owned 2-hour sleep-audio lease
def on_event(event, world, clock):
    if event.matches("bedroom.sound_remote", button="dot_1", press="short"):
        if world.has_lease("bedroom.speaker", owner="sleep_rain"):
            return [release_lease("bedroom.speaker", owner="sleep_rain")]
        return [
            acquire_lease(
                "bedroom.speaker",
                owner="sleep_rain",
                priority="manual",
                ttl=duration(hours=2),
                desired={"ungroup": True, "volume": 0.07, "media": "rain_sleep", "repeat": "one"},
            )
        ]
    return []
```

#### Declarative Dashboards in Starlark

Rather than clicking cards into opaque JSON blobs, dashboards are Starlark
modules that return typed view layouts referencing real entities and groups:

```python
# dashboards/home.star
def dashboard(world):
    return page(
        title="Home",
        sections=[
            section("Quick Switches", [
                scene_button("Daytime", scene="daytime_lights"),
                scene_button("Soft", scene="soft_lights"),
                scene_button("Evening", scene="evening_lights"),
                toggle("bathroom.towel_warmer"),
            ]),
            section("Rooms", [
                room_card(r) for r in world.rooms()
            ]),
            section("Air Quality", [
                metric_card("living_room.air_quality", metrics=["co2", "pm25", "temp", "humidity"]),
            ]),
        ],
    )
```

`domusd` evaluates dashboard modules into a typed JSON schema served over the
API and rendered live by the React SPA—with static validation catching broken
entity references before deployment.

#### Verification Pipeline: Check → Simulate → Shadow → Enforce

1. **Static validation:** Config schema check, Starlark syntax/type check, and
   entity/trait reference checking.
2. **Unit & property tests:** Execute scripts against synthetic world snapshots
   and assert invariants.
3. **Deterministic replay (`domusctl simulate`):** Replay recorded SQLite events
   against a virtual clock and diff emitted intents before applying.
4. **Shadow mode (`mode = "shadow"`):** Evaluate live without actuating
   hardware; inspect recorded intents before switching to `enforce`.

---

### 4.5 Built-in Agent Harness

Declarative config usually fails non-engineers because editing TOML/Starlark and
reading logs has a steep learning curve. `domusd` embeds an optional,
provider-agnostic **agent harness** (supporting any OpenAI-compatible,
Anthropic, or local LLM gateway) directly against the kernel's typed API, trace
store, and config repo.

#### Capabilities

1. **Triage & Maintenance:** Monitors driver health (`auth_expired`, stale
   battery devices, flapping entities), inspects built-in traces and logs,
   explains root causes, and flags unadopted discovery inbox devices with
   ready-to-adopt config snippets.
2. **Explainability:** Answers _"why did the bedroom light change?"_ or _"why
   didn't the grow lights turn on?"_ directly from lease provenance and causal
   trace records.
3. **Automation & Dashboard Authoring:** Converts natural-language requests
   (_"Turn off the towel warmer after 45 minutes"_, _"Add an air quality card to
   the main dashboard"_) into clean Starlark modules, validates and simulates
   them against recent history, and deploys cleanly.

#### Simple, Optional Autonomy (No Bureaucracy)

Change control stays intentionally lightweight and configurable:

- **`direct` (default for solo/trusted deployments):** The agent validates,
  simulates, commits directly to the config repo, and hot-reloads `domusd`.
  Every edit is a single atomic Git commit that can be undone instantly via
  `domusctl rollback` or `git revert`.
- **`propose` (optional):** Stages validated changes on a branch or pending diff
  for one-tap confirmation in the web UI or CLI.

Hard kernel safety boundaries still apply in both modes: the agent has no direct
read access to raw secrets, actuations respect kernel policy guardrails and
lease priorities, and `domusd` runs 100% normally if no LLM is configured or the
provider is offline.

---

### 4.6 Voice, Web UI, Auth & Observability

#### Embedded Matter Bridge (`rs-matter`) for Local Voice & Mobile

Voice assistants (especially Alexa), iOS Home, and Google Home all speak
**Matter locally over LAN**. Embedding a pure-Rust Matter Aggregator/Bridge
(`rs-matter`) directly inside `domusd` exposes selected logical entities—lights,
dimmers, switches, plugs, scenes, climate, contact sensors—directly to:

- **Amazon Alexa** (local Echo Matter controller—no Nabu Casa cloud skill
  needed),
- **Apple Home / Siri**, and
- **Google Home / Android Quick Settings**.

This provides instant local voice control and native phone widgets across mixed
iOS/Android households with minimal footprint (~10–15 MiB) and zero cloud
dependency. If specific niche Matter clusters lag upstream in `rs-matter`, we
prefer contributing upstream or isolating only the missing cluster rather than
abandoning the embedded bridge.

#### Web UI (Vite + TypeScript + React)

A fast, focused, self-hosted SPA bundled with `domusd` (or served statically):

- **Stack:** Vite (`vite-plus`), TypeScript (strict), React 19, Tailwind CSS v4,
  TanStack Router, TanStack Query, `openapi-typescript` (generated from TypeSpec
  contracts), and a modern unstyled accessible component library (e.g., Ark UI /
  Radix UI) with intentional, bespoke styling rather than generic admin
  templates.
- **Views:**
  1. **Dashboards:** Live-rendered Starlark dashboard pages (quick switches,
     room controls, media controls, sensor sparklines) backed by WebSocket/SSE
     live state updates.
  2. **Entities & Explain:** Typed entity browser, active lease stack, one-click
     `explain` provenance, and causal trace waterfall.
  3. **Discovery & Health:** Unadopted device inbox and driver health / auth
     status.
  4. **Agent & Config:** Conversational agent panel, recent config commits, diff
     viewer, and one-click rollback.

#### Authentication & External API

Following a proven self-hosted OIDC pattern (modeled on `horologia`):

- **Standard OIDC** (`DOMUSD_OIDC_ISSUER`, client ID/secret, optional
  auto-redirect & auto-register) — works cleanly out of the box with Authelia,
  Authentik, Keycloak, Pocket ID, etc., alongside trusted reverse-proxy
  forward-auth (`DOMUSD_TRUSTED_PROXY_IPS`).
- **Optional local password auth** for standalone homelabs without an IdP
  (automatically disableable when OIDC auto-redirect is active), plus an
  explicit local-only mode for isolated LAN dev.
- **Scoped API tokens:** External tools and scripts talk directly to the typed
  OpenAPI HTTP/WebSocket API (`/api/v1/*`) using Bearer tokens. A separate MCP
  server endpoint is intentionally low-priority because the OpenAPI contract and
  the built-in agent harness's native tool schemas already cover those needs
  without duplicating surfaces.
- **Native mobile sign-in:** apps open `/api/v1/auth/oidc/login` with
  `redirect_uri=domusd://auth/callback` and a PKCE S256 challenge, receive a
  one-time code on that redirect, and trade it (with the verifier) at
  `POST /api/v1/auth/oidc/mobile/exchange` for a long-lived API key that acts as
  the signed-in user. Servers without OIDC fall back to pasting an API key.

#### Portable Observability

`domusd` never requires an external observability stack to be useful, while
integrating cleanly when one exists:

- **Built-in (zero external dependencies):**
  - Embedded SQLite WAL retains configurable rolling windows of normalized state
    events, causal trace spans
    (`driver.rx -> entity.update -> script.eval -> lease.arbitrate -> driver.tx -> hardware.ack`),
    and sampled numeric metrics for sparklines and `domusctl simulate`.
  - Structured JSON or human-readable logs to stdout/stderr.
  - Prometheus-compatible `/metrics` endpoint.
- **Optional external export:**
  - Standard **OpenTelemetry (OTLP)** push (`OTEL_EXPORTER_OTLP_ENDPOINT`) for
    traces, metrics, and logs to any compatible collector/backend (Grafana
    stack, VictoriaMetrics, Honeycomb, Datadog, etc.).
  - Pluggable alert sinks (`ntfy`, generic webhooks, Matrix).

---

## 5. Migration Strategy (Strangler Fig)

Ripping out an existing Home Assistant setup in one weekend breaks household
trust. `domusd` supports incremental, zero-drama adoption:

1. **Stage 0 — Shadow Observer via `ha-bridge`:** Connect a temporary userspace
   driver (read-only by default) to Home Assistant's WebSocket API. Populate
   `domusd`'s typed entity graph, SQLite event history, Starlark dashboards, and
   shadow-mode automations against live home activity while Home Assistant stays
   in charge.
2. **Stage 1 — Local LAN & Lighting Cutover:** Add native local drivers for
   high-value LAN devices (Lutron Caseta, LIFX, Awair, ESPHome, LG webOS) and
   verify parity using `domusctl simulate` and `shadow` mode.
3. **Stage 2 — Voice, Media & Radio Cutover:** Enable the embedded `rs-matter`
   bridge for local Alexa/HomeKit control, wire up standalone Music Assistant
   and Zigbee2MQTT, and move physical button/remote automations onto Starlark +
   durable leases.
4. **Stage 3 — Cloud Pollers & Retirement:** Move remaining cloud integrations
   (thermostats, utilities, appliances) to isolated sidecar pollers with auth
   health monitoring, then decommission the legacy Home Assistant host.

---

## 6. Technical Stack & Ecosystem Reuse

Rather than reimplementing infrastructure from scratch, `domusd` leans heavily
on mature Rust and TypeScript ecosystems:

- **Rust workspace (`domusd`, `domusctl`, core crates):**
  - HTTP/WS/SSE server: `axum` + `tower`
  - Storage & migrations: `sqlx` (SQLite WAL)
  - Embedded scripting: `starlark` (`starlark-rust`)
  - Embedded Matter Bridge: `rs-matter`
  - Local bus: `rumqttc` (MQTT)
  - Auth: `openidconnect` + `argon2`
  - MCP server: `rmcp`
  - Observability: `tracing` + `tracing-subscriber` + optional
    `opentelemetry-otlp` + `metrics-exporter-prometheus`
  - CLI: `clap`
  - Config versioning: `git2` / `gix` (or managed `git` subprocess for full
    hook/SSH parity)
  - LAN protocols: existing crates (`mdns-sd`, `tokio-tungstenite`, `rustls`,
    `lifx-core`, etc.) plus standalone protocol bridges (`zigbee2mqtt`,
    `music-assistant`, `esphome`).
- **API contract:** TypeSpec (`api/`) emitting OpenAPI 3 + JSON Schema for typed
  client generation and driver schemas.
- **Web UI (`web/`):** Vite (`vite-plus`), React 19, TypeScript, Tailwind CSS
  v4, TanStack Router, TanStack Query, `openapi-typescript`, Ark UI / Radix UI,
  Lucide icons.

### Phased Roadmap

- **Milestone 0 — Workspace & Contracts:** Rust workspace, TypeSpec API/driver
  contracts, Vite + React SPA scaffold, CI/lint toolchain (`mise`, `hk`,
  `dprint`).
- **Milestone 1 — Kernel Core & `ha-bridge` Shadow Mode:** Declarative TOML
  config loader, typed entity & composite trait graph, SQLite WAL store (events,
  traces, leases), lease arbitrator (`domusctl explain`), read-only `ha-bridge`
  driver observing a live home, built-in `/metrics` + optional OTLP.
- **Milestone 2 — Embedded Starlark & Simulation:** `starlark-rust` runtime for
  pure automations + durable kernel timers/leases, `domusctl simulate` replay
  engine, `shadow` mode, and Starlark dashboard evaluation.
- **Milestone 3 — Web UI & Auth:** OIDC + local/token auth, Streamable-HTTP
  `/mcp`, React SPA rendering Starlark dashboards, live entity control,
  `explain`/trace waterfalls, and discovery inbox.
- **Milestone 4 — Embedded Agent Harness & Config Git Modes:** Embedded
  local/remote Git config manager, provider-agnostic LLM agent harness (`direct`
  and `propose` autonomy), automated triage, and simulation-backed authoring.
- **Milestone 5 — Native Drivers & Embedded Matter Bridge:** Native local
  drivers (LIFX, Lutron Caseta LEAP, Awair, ESPHome, webOS, Zigbee2MQTT, Music
  Assistant), embedded `rs-matter` bridge for local Alexa/Apple/Google voice
  control, and full cutover off legacy Home Assistant.
