import { describe, expect, test } from "vite-plus/test";

import {
  automationTitle,
  entitiesInSource,
  sourceSummary,
} from "./automations";

const SOURCE = `# Keeps the porch light on after dark.
# Turns it off at sunrise.
def reconcile(world, clock):
    on = clock["now"] > clock["sunset"]
    return [
        intent("outside.porch_light", power = on, reason = "dark"),
        intent('outside.porch_light', power = on),
        intent("garage.unknown", power = on),
        intent("hall.lamp", power = on),
    ]
`;

describe("automation summaries", () => {
  test("finds known entity ids in order, once each", () => {
    const known = new Set(["hall.lamp", "outside.porch_light"]);
    expect(entitiesInSource(SOURCE, known)).toEqual([
      "outside.porch_light",
      "hall.lamp",
    ]);
  });

  test("reads the leading comment as a description", () => {
    expect(sourceSummary(SOURCE)).toBe(
      "Keeps the porch light on after dark. Turns it off at sunrise.",
    );
    expect(
      sourceSummary("def reconcile(world, clock):\n    return []"),
    ).toBeNull();
  });

  test("titles read as words", () => {
    expect(automationTitle("grow_lights")).toBe("Grow lights");
  });
});
