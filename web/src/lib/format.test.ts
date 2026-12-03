import { getBuffer as getBuildifierBuffer } from "@dprint/buildifier";
import { createFromBuffer } from "@dprint/formatter";
import { getPath as getTomlPath } from "@dprint/toml";
import { describe, expect, it } from "vite-plus/test";

import { formattableKind } from "./format";

function createPlugin(buffer: BufferSource) {
  const formatter = createFromBuffer(buffer);
  formatter.setConfig({ lineWidth: 80, indentWidth: 2, newLineKind: "lf" }, {});
  return formatter;
}

describe("dprint config formatting", () => {
  it("classifies TOML and Starlark paths", () => {
    expect(formattableKind("domusd.toml")).toBe("toml");
    expect(formattableKind("topology/home.toml")).toBe("toml");
    expect(formattableKind("automations/grow.star")).toBe("starlark");
    expect(formattableKind("dashboards/home.star")).toBe("starlark");
    expect(formattableKind("README.md")).toBeNull();
  });

  it("exposes the bundled TOML wasm plugin path", () => {
    expect(getTomlPath()).toMatch(/plugin\.wasm$/);
  });

  it("formats Starlark with buildifier", () => {
    const star = createPlugin(getBuildifierBuffer());
    const raw =
      'def reconcile(world,clock):\n  return [intent("a.b",power=True)]\n';
    const out = star.formatText({
      filePath: "automations/test.star",
      fileText: raw,
    });
    expect(out).toBe(
      'def reconcile(world, clock):\n    return [intent("a.b", power = True)]\n',
    );
  });
});
