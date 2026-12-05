import { describe, expect, test } from "vite-plus/test";

import { automationTitle, sourceSummary } from "./automations";

const SOURCE = `# Keeps the porch light on after dark.
# Turns it off at sunrise.
def run(ctx):
    on = ctx["clock"]["now"] > ctx["clock"]["sunset"]
    return [intent("outside.porch_light", power = on, reason = "dark")]

automation(run = run, writes = ["outside.porch_light"], clock = True)
`;

describe("automation summaries", () => {
  test("reads the leading comment as a description", () => {
    expect(sourceSummary(SOURCE)).toBe(
      "Keeps the porch light on after dark. Turns it off at sunrise.",
    );
    expect(sourceSummary("def run(ctx):\n    return []")).toBeNull();
  });

  test("titles read as words", () => {
    expect(automationTitle("grow_lights")).toBe("Grow lights");
  });
});
