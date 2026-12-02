# domusd

**A declarative, agent-friendly microkernel for local-first home automation.**

`domusd` is an exploration of what home automation looks like if you build it
like modern infrastructure instead of a ClickOps monolith:

- **Declarative intent, never `.storage/` soup.** Topology, composite devices,
  policies, and automations live in Git. Runtime state and secrets stay strictly
  separated.
- **Microkernel + userspace drivers.** Keep the core small, typed, and fast.
  Reuse proven protocol stacks (Zigbee2MQTT, Matter, ESPHome, Music Assistant)
  and isolate flaky cloud pollers out-of-process.
- **Level-triggered reconciliation & priority leases.** Automations express
  desired state with priority and TTL (`safety > manual > agent > automation`)
  so your house stops fighting physical wall switches—and `domusctl explain`
  tells you _why_ anything is in its current state.
- **Pure, embedded sandboxed scripting.** Deterministic scripts with durable
  kernel-owned timers, offline replay simulation against real event logs, and
  `shadow` mode before enforcing changes on real hardware.
- **Native OpenTelemetry.** Export metrics, logs, and causal distributed traces
  (`sensor -> rule -> lease -> actuator ack`) to your existing observability
  stack instead of reinventing a database and logbook.
- **Built-in agent harness.** Because the entire system is typed, diffable,
  simulatable, and reversible, an embedded LLM agent can safely triage broken
  integrations, answer _"why did that happen?"_, and author verified automations
  (and eventually declarative dashboards)—making declarative infrastructure
  approachable for non-engineers too.

## Status

Early vision and architecture phase. Read the full design in
[`docs/vision.md`](docs/vision.md).

## License

No license has been selected yet. All rights reserved until a license is added.
