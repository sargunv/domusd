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

When a home automation kernel is small, strongly typed, Git-backed, and
observable:

- **Engineers** get reproducible desired state, fast local binaries, unit-tested
  automations, offline replay simulation, and standard OpenTelemetry signals.
- **Everyone else in the household** gets sub-100ms physical switches, native
  iOS/Android control via Matter/HomeKit bridging, and an **embedded agent
  harness** that can triage issues, explain behavior, and safely author new
  automations (and eventually declarative dashboards) as verified, reversible
  diffs—without ever degenerating into opaque ClickOps state.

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

---

## 3. Core Design Principles

1. **Strict three-way separation of state.**
   - **Intent (Git, read-only at runtime):** rooms, logical entities, composite
     hardware bindings, policies, sandboxed automation scripts, and declarative
     views.
   - **Runtime state (local NVMe SQLite WAL):** observed entity states, active
     leases, durable timers, event history, and driver pairing databases.
   - **Secrets (outside Git, restricted permissions):** API keys, OAuth tokens,
     TLS client certs, broker credentials.
   - **Commissioning ≠ configuration:** Pairing a Zigbee button or completing an
     OAuth flow is a one-shot CLI/agent-assisted action that writes credentials
     to secret storage and emits the immutable hardware address to adopt into
     Git. The runtime never silently rewrites desired-state files.
2. **Explicit adoption, never implicit sprawl.** Drivers push newly seen
   hardware into an _unadopted discovery inbox_. Nothing enters the live entity
   graph until explicitly bound in config.
3. **Microkernel + out-of-process userspace drivers.** `domusd` does not
   reimplement Zigbee, Thread/Matter, Z-Wave, or multi-room audio
   synchronization. It delegates protocol mechanics to specialized
   out-of-process drivers and bridges over a typed contract, isolating flaky
   cloud integrations from latency-critical local lighting and buttons.
4. **Typed capabilities and composite logical entities.** Entities expose
   strongly typed traits (`Switchable`, `Dimmable`, `ColorTemp`,
   `ContactSensor`, `Button`, `AirQuality`, `MediaPlayer`, `Climate`,
   `EnergyMeter`) rather than untyped string states. A single logical entity may
   bind traits across multiple physical drivers.
5. **Level-triggered reconciliation with priority leases.** Prefer continuous
   desired-state convergence over fragile edge triggers, mediated by an explicit
   lease hierarchy (`safety > manual > agent > automation`) with full provenance
   (`domusctl explain`).
6. **Pure embedded scripting + kernel-owned durability.** Automation scripts are
   sandboxed, deterministic, and side-effect-free. Timers, retries, and TTL
   leases live in the kernel's durable store so reboots never lose in-flight
   behavior.
7. **Standard observability, zero custom TSDB.** Emit OpenTelemetry metrics,
   structured logs, and causal distributed traces to existing homelab
   observability infrastructure (Prometheus, Loki, Tempo, Grafana).
8. **Physical controls are sacred.** Button-to-light and remote-to-speaker paths
   stay 100% local with sub-100ms latency, independent of internet access or LLM
   availability.

---

## 4. System Architecture

```text
  Git Config (Topology, Policies, Scripts)      Secrets Store (0600, out-of-Git)
                     │                                         │
                     ▼                                         ▼
┌────────────────────────────────────────────────────────────────────────────────┐
│                                domusd (Kernel)                                 │
│  ┌──────────────────────┐   ┌───────────────────────┐   ┌───────────────────┐  │
│  │ Typed Entity Graph   │◄─►│ Lease & Priority Arb. │◄─►│ Sandboxed Script  │  │
│  │ • Spec vs Observed   │   │ • safety/manual/      │   │ Engine (Pure,     │  │
│  │ • Composite Traits   │   │   agent/automation    │   │ Virtual Clock,    │  │
│  │ • Adoption Inbox     │   │ • Durable TTL/Timers  │   │ Shadow Mode)      │  │
│  └──────────┬───────────┘   └──────────┬────────────┘   └─────────┬─────────┘  │
│             │                          │                          │            │
│  ┌──────────┴───────────┐   ┌──────────┴────────────┐   ┌─────────┴─────────┐  │
│  │ SQLite WAL Store     │   │ Policy Guardrails     │   │ Built-in Agent    │  │
│  │ • Event Log (Replay) │   │ • Bounds & Rate Limits│   │ Harness (Scoped)  │  │
│  │ • Snapshots & Timers │   │ • Capability Authz    │   │ • Triage & Explain│  │
│  │ • Driver Health      │   └──────────┬────────────┘   │ • Author & Sim    │  │
│  └──────────────────────┘              │                └───────────────────┘  │
└────────────────────────────────────────┼───────────────────────────────────────┘
              │                          │
   ┌──────────┴───────────┐   ┌──────────┴──────────────────────────────────┐
   │  Userspace Drivers   │   │            Surfaces & Telemetry             │
   │  (Typed Bus / MQTT)  │   │                                             │
   ├──────────────────────┤   ├─────────────────────────────────────────────┤
   │ Local / Radio:       │   │ • OTLP Export → Prometheus / Loki / Tempo   │
   │ • Zigbee2MQTT        │   │ • Declarative Grafana Dashboards            │
   │ • Matter / Thread    │   │ • domusctl CLI (get/set/explain/simulate)   │
   │ • Lutron Caseta LEAP │   │ • Matter / HomeKit Bridge (iOS/Android UI)  │
   │ • LIFX / Awair / IR  │   │ • Scoped MCP & HTTP/gRPC API                │
   │ • Music Assistant    │   │ • Alerts & ChatOps (ntfy / Matrix)          │
   │ • webOS / Apple TV   │   │ • Future: Declarative Web Dashboards        │
   │                      │   └─────────────────────────────────────────────┘
   │ Cloud Sidecars:      │
   │ • Thermostats, HVAC  │
   │ • Utilities, Ovens   │
   │ • Temporary HA Bridge│
   └──────────────────────┘
```

---

### 4.1 Core Kernel Primitives (`domusd`)

#### Typed Entity Graph & Composite Entities

Every entity has a stable, human-readable logical ID (`living_room.tv`,
`kitchen.under_cabinet`, `bedroom.button_left`) and separates:

- **Spec:** room, tags, group memberships, trait bindings, safety constraints
  (loaded from Git; validated fail-closed on startup/reload).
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

Every actuation—whether from a wall switch, a script, a CLI command, or an AI
agent—acquires or updates a **lease**:

| Priority | Class        | Typical Owner                                | Example                                              |
| -------: | ------------ | -------------------------------------------- | ---------------------------------------------------- |
|   `1000` | `safety`     | Hard kernel policies / leak & freeze rules   | Shut off heater if window open or sensor fault       |
|    `100` | `manual`     | Physical wall switch, Pico remote, phone tap | User dimmed bedroom lamp (2h TTL or until off)       |
|     `50` | `agent`      | Explicit user request via CLI, chat, or MCP  | _"Keep the towel warmer on for 45 minutes"_          |
|     `20` | `automation` | Reconcilers and scheduled scripts            | Solar-noon grow light schedule, circadian color temp |

When multiple leases target the same trait, the highest-priority active lease
wins; when it expires or is released, the entity immediately converges back to
the next highest lease.

Running `domusctl explain bedroom.lamp` prints the full arbitration stack:
observed value, winning lease, suppressed leases, and the OpenTelemetry trace ID
of the last transition.

#### Policy Guardrails

Enforced inside the kernel _below_ all scripts and agents:

- Hard numeric clamps (e.g., thermostat min/max setpoints, max speaker volume
  for night automations).
- Maximum continuous run durations (e.g., towel warmer or irrigation pump cannot
  stay on indefinitely).
- Rate limiting and flapping detection (preventing runaway command loops).
- Capability authorization (e.g., an AI agent cannot unlock doors or disable
  safety alerts without explicit confirmation).

#### Driver Health & Auth Lifecycle

Every driver maintains a structured health record (`healthy`, `degraded`,
`auth_expired`, `unreachable`) and heartbeat timestamps for battery devices.
When a cloud OAuth token expires or a Zigbee contact sensor stops checking in,
the kernel emits a typed health event, triggers an alert (e.g., `ntfy`), and
exposes a structured issue for triage—never letting integrations rot invisibly.

---

### 4.2 Userspace Drivers & Protocol Boundary

The kernel communicates with drivers over a versioned, **TypeSpec-defined**
contract transported over a local message bus (Mosquitto MQTT for broad
ecosystem compatibility, with optional local Unix-socket/gRPC transport for
tightly coupled sidecars).

Drivers fall into two isolation tiers:

1. **Local & Radio Bridges (latency-critical, zero cloud dependency):**
   - **Reuse existing best-in-class daemons:** Zigbee2MQTT (Zigbee coordinator),
     Matter Server (Matter/Thread), Z-Wave JS UI, ESPHome (local native API for
     DIY/IR/sensors), Music Assistant (Sonos/AirPlay multi-room audio).
   - **Small dedicated local drivers:** Lutron Caseta (local LEAP TLS bridge),
     LIFX (local LAN UDP), Awair (local HTTP), LG webOS (local WS + WoL), Apple
     TV (local companion/AirPlay).
2. **Cloud & Polling Sidecars (isolated, crash-safe):**
   - Thermostats, smart appliances, utility usage pollers, weather feeds.
   - Each runs in its own lightweight process/container with explicit poll
     intervals, circuit breakers, and `auth_expired` status reporting.

**Deployment note on host boundaries:** Core kernel services and the MQTT broker
run cleanly in rootless containers (e.g., Podman Quadlets under user systemd).
Radio dongles (USB Zigbee/Thread sticks) and mDNS/IPv6 multicast protocols
(Matter, HomeKit HAP, LIFX broadcast) require careful boundary handling—either
explicit USB passthrough with host networking or lightweight host-native user
systemd units—rather than fighting rootless container NAT.

---

### 4.3 Embedded Sandboxed Scripting Engine

Automations should be **real code**—readable, diffable, testable, and easy for
both humans and LLMs to write—without requiring kernel recompilation or allowing
arbitrary side effects.

#### The Pure-Handler Contract

Every automation module runs inside a sandboxed interpreter with:

- **Zero ambient I/O:** no filesystem, network, subprocess, or wall-clock
  access.
- **Bounded execution:** strict instruction/fuel and memory limits per
  evaluation.
- **Explicit inputs and outputs:** scripts evaluate either as **level-triggered
  reconcilers** or **event handlers**:

```python
# Example: level-triggered solar-noon grow light reconciler (Starlark)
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
# Example: bedside button with kernel-owned 2-hour sleep-audio lease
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

Notice what disappears immediately:

- No fragile Jinja string templates.
- No `sleep(2h)` inside scripts—the 2-hour auto-stop is a **kernel-owned durable
  lease** that survives reboots.
- No opaque device UUIDs—swapping a physical button only updates one hardware
  binding line in config.

#### Runtime Choice: Starlark (Primary) vs. Alternatives

| Runtime                        | Pros                                                                                                                                                                    | Cons                                                                                                   | Role in `domusd`                                                                       |
| ------------------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------------- |
| **Starlark** (`starlark-rust`) | Hermetic & deterministic by construction; Pythonic syntax humans and LLMs write fluently; gradual type checking; trivial virtual clock injection; native Rust embedding | Synchronous only (a feature for pure handlers, not for network plugins); smaller stdlib than JS/Python | **Primary choice** for embedded automations and config helpers                         |
| **TypeScript / QuickJS**       | Familiar to web devs; huge LLM fluency                                                                                                                                  | Requires stripping/auditing non-deterministic globals (`Date`, `Math.random`); transpilation step      | Strong alternative if TS ergonomics outweigh Starlark's built-in determinism           |
| **WASM Component Model**       | Polyglot, memory-safe binary sandbox                                                                                                                                    | Higher authoring/build friction for quick household rules                                              | Reserved for untrusted/third-party **drivers** or heavy extensions, not everyday rules |

#### Verification Pipeline: Test → Simulate → Shadow → Enforce

1. **Static validation:** Schema check + script type/lint check + verifying
   every referenced entity ID and trait actually exists in the declared
   topology.
2. **Unit & property tests:** Run scripts against synthetic world snapshots and
   assert invariants (_"grow lights are never on at midnight across all 365 days
   of the year"_).
3. **Deterministic replay (`domusctl simulate`):** Feed the last 24h or 7d of
   recorded SQLite events through the new script set with a virtual clock and
   diff the exact commands that _would_ have been emitted against what actually
   ran.
4. **Shadow mode (`mode = "shadow"`):** Deploy live alongside real traffic; the
   kernel evaluates the script and logs its intended commands and traces to
   Loki/Tempo without actuating hardware. Flip to `enforce` once verified.

---

### 4.4 Built-in Agent Harness (Declarative Infra for Everyone)

Declarative Git-backed systems usually fail non-engineers because editing
TOML/Starlark and reading telemetry traces has a steep cliff. Conversely,
bolting an LLM onto Home Assistant is risky because HA's mutable ClickOps state
is opaque, untyped, and hard to verify or roll back.

`domusd` bridges both worlds by embedding a **provider-agnostic agent harness**
(configurable against any OpenAI-compatible, Anthropic, or local gateway
endpoint such as LiteLLM) directly against the kernel's typed API, trace store,
and Git workspace.

#### What the Built-in Agent Does

1. **System Maintenance & Triage:**
   - Watches driver health (`auth_expired`, `stale`, high error rates) and
     anomaly alerts.
   - Correlates Loki logs, Tempo traces, and SQLite event history to diagnose
     failures (_"The thermostat driver's OAuth token expired 3 hours ago; run
     `domusctl auth nest` or tap this reauth link"_ or _"The balcony door sensor
     hasn't reported in 48h—likely low battery"_).
   - Flags unadopted discovery inbox items and suggests clean adoption snippets
     rather than auto-creating ghost devices.
2. **Plain-Language Automation Authoring:**
   - A household member asks: _"Turn off the bathroom towel warmer automatically
     after 45 minutes whenever someone turns it on."_
   - The agent inspects the typed entity schema (`bathroom.towel_warmer`),
     writes a small Starlark module + unit test, runs
     `domusctl simulate --window 7d` against real history, and presents a
     plain-English summary + diff + simulated effect for one-click approval (or
     deploys in `shadow` mode first).
3. **Explainability on Demand:**
   - Answers _"Why didn't the grow lights turn on today?"_ or _"Why did the
     bedroom lights turn off?"_ using `explain` lease records and causal trace
     IDs—never hallucinating state.
4. **Future: Agent-Authored Declarative Dashboards:**
   - Instead of hand-clicking Lovelace cards into opaque JSON, dashboards are
     declarative specs committed alongside config (referencing typed entities
     and groups like `Quick Switches` or `Media Center`).
   - Users can ask the agent to create or adjust a room panel (_"Add an
     air-quality card with CO2 and PM2.5 to the living room view"_), preview it,
     and commit the declarative spec cleanly.

#### Agent Safety & Trust Boundaries

- **No raw secret access:** The agent never reads secret files or OAuth
  credentials; it only sees redaction-safe health metadata and invokes
  structured auth flows.
- **Policy-bounded actuation:** Any direct device command from the agent runs at
  `agent` lease priority (`50`), cannot override `safety` (`1000`) or active
  `manual` (`100`) leases without explicit user intent, and passes through the
  same kernel guardrails as scripts.
- **Git-backed reversibility:** Every config, script, or dashboard change
  authored by the agent is a clean, validated, reviewable commit (or PR/proposal
  branch) with one-command rollback.
- **Zero hard dependency:** If the LLM API is down, offline, or unconfigured,
  `domusd` runs 100% normally. The agent is an optional control plane, never in
  the critical path of turning on a light.

---

### 4.5 Observability, Interfaces & Household UX

#### Native OpenTelemetry

Rather than building a custom SQLite recorder and history viewer, `domusd` emits
standard OTLP signals directly to a local collector (such as Grafana Alloy):

- **Metrics (Prometheus):** Entity gauges (temperature, humidity, CO2, PM2.5,
  power, brightness, battery), driver health/latency, script evaluation time,
  lease counts, guardrail rejections.
- **Logs (Loki):** Structured state changes, lease grants/preemptions,
  shadow-mode intents, policy denials, agent actions.
- **Traces (Tempo):** End-to-end causal spans linking
  `driver.rx -> entity.update -> script.eval -> lease.arbitrate -> driver.tx -> hardware.ack`.

Historical charts and system-health views live in declarative,
version-controlled Grafana dashboards.

#### Control Surfaces

1. **`domusctl` CLI:** `get`, `set`, `watch`, `explain`, `discover`, `simulate`,
   `diff`, `auth`, `agent`.
2. **Native Phone & Voice UX (Matter / HomeKit Bridge):** Expose selected
   logical entities as a standard Matter Bridge (or HomeKit HAP bridge) so iOS
   Home, Google Home, Android Quick Settings, and Siri work natively across
   multi-platform households with zero custom mobile app maintenance.
3. **Notifications & ChatOps:** Native adapters for `ntfy` (actionable push
   notifications) and Matrix/webhooks for alerts and conversational agent
   interaction.
4. **Minimal Declarative Web UI (Later Phase):** A lightweight,
   read/control/chat companion served behind existing ingress/auth (e.g.,
   Caddy + Authelia) for household quick switches, media control, agent
   proposals, and trace links—never a ClickOps config editor.

---

## 5. Migration Strategy (Strangler Fig)

Ripping out an existing Home Assistant setup in one weekend breaks household
trust. `domusd` is designed for incremental, zero-drama adoption:

1. **Stage 0 — Shadow Observer via `ha-bridge`:** Run a temporary userspace
   driver that connects read-only to Home Assistant's WebSocket API. Immediately
   populate `domusd`'s typed entity graph, SQLite event log, and OTLP telemetry
   in shadow mode while Home Assistant continues running the house.
2. **Stage 1 — Local LAN & Lighting Cutover:** Add native local drivers for
   high-value LAN devices (e.g., Lutron Caseta, LIFX, Awair, ESPHome, LG webOS)
   and verify parity with `domusctl simulate` and `shadow` mode.
3. **Stage 2 — Media & Radio Cutover:** Run Music Assistant and Zigbee2MQTT /
   Matter Server as standalone services feeding `domusd` directly; migrate
   physical buttons, contact sensors, and remote automations to Starlark +
   durable leases.
4. **Stage 3 — Cloud Pollers & Retirement:** Move remaining cloud integrations
   (thermostats, utilities, appliances) to isolated sidecar pollers with health
   monitoring, enable the Matter/HomeKit bridge for household phones, and
   decommission the legacy Home Assistant host.

---

## 6. Technical Stack & Roadmap

### Target Stack

- **Kernel & CLI (`domusd`, `domusctl`):** Rust—algebraic data types for traits
  and states, single static binary, low memory footprint, `tokio` async runtime,
  embedded SQLite (`WAL` mode), native `tracing` + OpenTelemetry export.
- **Contracts:** TypeSpec emitting JSON Schema and OpenAPI for the Kernel ↔
  Driver bus and external control APIs.
- **Local Bus:** Mosquitto (MQTT) for broad protocol-bridge compatibility.
- **Scripting:** `starlark-rust` (pending prototype validation against
  ergonomics benchmarks).
- **Packaging:** OCI containers with OCI healthchecks (rootless Podman Quadlets
  / Docker) plus host-native static binaries where hardware/multicast access is
  cleaner.

### Phased Milestones

- **Milestone 0 — Specification & Contracts:** Define the core trait catalog,
  declarative config schema, TypeSpec driver/API contracts, and Starlark handler
  API.
- **Milestone 1 — Kernel Skeleton & Telemetry:** Entity graph, fail-closed
  config loader, SQLite WAL event store, MQTT driver bus, OTLP export,
  `domusctl get/watch/set`.
- **Milestone 2 — `ha-bridge` & First Native Drivers:** Read-only `ha-bridge`
  for live shadow observation, followed by the first native local drivers (e.g.,
  LIFX, Lutron Caseta, Zigbee2MQTT).
- **Milestone 3 — Reconciliation, Leases & Scripting:** Priority/TTL lease
  arbitrator, `domusctl explain`, policy guardrails, embedded Starlark runtime,
  `domusctl simulate`, and `shadow` mode.
- **Milestone 4 — Embedded Agent Harness:** Provider-agnostic LLM runner with
  read-only triage/explain tools, then simulation-gated config/script authoring
  and proposal workflow.
- **Milestone 5 — Household UX:** Matter/HomeKit bridge for native iOS/Android
  control, `ntfy`/Matrix adapters, and declarative quick-control web views.

---

## 7. Open Design Questions

1. **Starlark vs. TypeScript (QuickJS) for embedded scripting:** Starlark
   guarantees determinism and hermeticity out of the box; TypeScript is more
   familiar to web developers and pairs naturally if declarative dashboards ever
   embed view expressions. Prototype both on 5 real household automations before
   locking in.
2. **Non-engineer change approval UX:** For agent-authored automations, what is
   the cleanest flow between "direct commit on a single-user homelab" vs.
   "proposal branch + simulated diff preview approved from a phone"?
3. **Matter Bridge implementation:** Embed a Rust Matter stack (`rs-matter`)
   directly or run a thin isolated `matter.js` bridge sidecar over the typed
   kernel API?
4. **Declarative Dashboard DSL:** Keep dashboards as a tiny typed grid/card
   schema (YAML/TOML/Starlark) rendered by a thin SPA, or lean primarily on
   Matter/HomeKit + Grafana until concrete gaps appear?
