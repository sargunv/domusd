import { getBuffer as getBuildifierBuffer } from "@dprint/buildifier";
import { createFromBuffer } from "@dprint/formatter";
import { getPath as getTomlPath } from "@dprint/toml";
import { describe, expect, it } from "vite-plus/test";

import {
  FORMAT_LINE_WIDTH,
  formattableKind,
  indentWidthForPath,
} from "./format";

function createPlugin(buffer: BufferSource, indentWidth: number) {
  const formatter = createFromBuffer(buffer);
  formatter.setConfig(
    { lineWidth: FORMAT_LINE_WIDTH, indentWidth, newLineKind: "lf" },
    {},
  );
  return formatter;
}

describe("dprint config formatting", () => {
  it("classifies TOML and Starlark paths with matching indent widths", () => {
    expect(FORMAT_LINE_WIDTH).toBe(80);
    expect(formattableKind("domusd.toml")).toBe("toml");
    expect(indentWidthForPath("domusd.toml")).toBe(2);
    expect(formattableKind("topology/home.toml")).toBe("toml");
    expect(formattableKind("automations/grow.star")).toBe("starlark");
    expect(indentWidthForPath("automations/grow.star")).toBe(4);
    expect(formattableKind("dashboards/home.star")).toBe("starlark");
    expect(formattableKind("README.md")).toBeNull();
    expect(indentWidthForPath("README.md")).toBe(2);
  });

  it("exposes the bundled TOML wasm plugin path", () => {
    expect(getTomlPath()).toMatch(/plugin\.wasm$/);
  });

  it("formats Starlark with buildifier at 4-space indent", () => {
    const star = createPlugin(getBuildifierBuffer(), 4);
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
