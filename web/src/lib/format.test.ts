import { getPath as getTomlPath } from "@dprint/toml";
import { format as formatRuff } from "@wasm-fmt/ruff_fmt";
import { describe, expect, it } from "vite-plus/test";

import {
  FORMAT_LINE_WIDTH,
  formattableKind,
  indentWidthForPath,
  STARLARK_RUFF_CONFIG,
} from "./format";

describe("config formatting", () => {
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

  it("formats and wraps Starlark to 80 columns at 4-space indent with Ruff", () => {
    const raw =
      'def reconcile(world, clock):\n  return [intent("living_room.grow_light_shelf_2", power = True, reason = "solar noon window")]\n';
    const out = formatRuff(raw, "config.py", STARLARK_RUFF_CONFIG);
    expect(out).toBe(
      [
        "def reconcile(world, clock):",
        "    return [",
        "        intent(",
        '            "living_room.grow_light_shelf_2",',
        "            power=True,",
        '            reason="solar noon window",',
        "        )",
        "    ]",
        "",
      ].join("\n"),
    );
    for (const line of out.split("\n")) {
      expect(line.length).toBeLessThanOrEqual(FORMAT_LINE_WIDTH);
    }
  });
});
