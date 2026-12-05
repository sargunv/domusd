import { describe, expect, test } from "vite-plus/test";

import {
  automationOwners,
  describeTransition,
  formatScheduleSummary,
} from "./schedule";
import { entity, lease } from "./test-fixtures";

describe("schedule formatting", () => {
  const now = new Date("2026-06-21T15:00:00Z");

  test("formats a paired on/off window on the same day cleanly", () => {
    const text = formatScheduleSummary(
      [
        {
          at: "2026-06-21T17:30:00Z",
          changes: [
            {
              entity_id: "living_room.grow_light_shelf_2",
              desired: { kind: "switchable", on: true },
              reason: "solar noon window",
            },
          ],
        },
        {
          at: "2026-06-21T22:30:00Z",
          changes: [
            {
              entity_id: "living_room.grow_light_shelf_2",
              desired: { kind: "switchable", on: false },
              reason: "solar noon window",
            },
          ],
        },
      ],
      "F",
      now,
    );
    expect(text).not.toBeNull();
    expect(text).toContain("–");
  });

  test("formats an active on window as 'On until ...'", () => {
    const text = formatScheduleSummary(
      [
        {
          at: "2026-06-21T22:30:00Z",
          changes: [
            {
              entity_id: "living_room.grow_light_shelf_2",
              desired: { kind: "switchable", on: false },
              reason: "solar noon window",
            },
          ],
        },
      ],
      "F",
      now,
    );
    expect(text).toMatch(/^On until /);
  });

  test("extracts automation owners from leases and next_scheduled", () => {
    const light = entity({
      active_leases: [
        lease(
          "switchable",
          { kind: "switchable", on: false },
          { owner: "auto:grow_lights", priority: "automation" },
        ),
      ],
      next_scheduled: {
        automation: "grow_lights",
        at: "2026-06-21T17:30:00Z",
        desired: { kind: "switchable", on: true },
        reason: "solar noon window",
      },
    });
    expect(automationOwners(light)).toEqual(["grow_lights"]);
  });

  test("describes multi-entity uniform transitions concisely", () => {
    const e1 = entity({ id: "a", name: "Shelf 2" });
    const e2 = entity({ id: "b", name: "Shelf 3" });
    const byId = new Map([
      ["a", e1],
      ["b", e2],
    ]);
    const text = describeTransition(
      {
        at: "2026-06-21T17:30:00Z",
        changes: [
          {
            entity_id: "a",
            desired: { kind: "switchable", on: true },
            reason: "window",
          },
          {
            entity_id: "b",
            desired: { kind: "switchable", on: true },
            reason: "window",
          },
        ],
      },
      byId,
    );
    expect(text).toBe("On · Shelf 2, Shelf 3");
  });
});
