import type { EntityView, Lease, ObservedTrait, TraitKind } from "./api";

const EARLIER = "2026-12-01T10:00:00Z";
const LATER = "2026-12-01T10:05:00Z";

export const TIMES = { earlier: EARLIER, later: LATER } as const;

export function obs(
  value: Record<string, unknown>,
  changed = EARLIER,
): ObservedTrait {
  return {
    value,
    quality: "ok",
    last_reported: changed,
    last_changed: changed,
    source_driver: "test",
  };
}

export function lease(
  traitKind: TraitKind,
  desired: Record<string, unknown>,
  overrides: Partial<Lease> = {},
): Lease {
  return {
    id: `${traitKind}-lease`,
    entity_id: "light.desk",
    trait_kind: traitKind,
    owner: "web",
    priority: "manual",
    desired,
    reason: "test",
    acquired_at: LATER,
    expires_at: null,
    ...overrides,
  };
}

export function entity(overrides: Partial<EntityView> = {}): EntityView {
  return {
    id: "light.desk",
    name: "Desk lamp",
    room: "office",
    tags: [],
    declared_traits: ["switchable", "dimmable"],
    observed: {},
    active_leases: [],
    matter_expose: false,
    read_only: false,
    automation_wants: {},
    ...overrides,
  };
}
