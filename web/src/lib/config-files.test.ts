import { describe, expect, test } from "vite-plus/test";

import type { ConfigFileSummary } from "./api";
import { defaultConfigFile, groupConfigFiles } from "./config-files";

const file = (
  path: string,
  kind: ConfigFileSummary["kind"] = "other",
): ConfigFileSummary => ({ path, kind, bytes: 100 });

describe("config file tree", () => {
  const files = [
    file("dashboards/home.star", "dashboard"),
    file("automations/porch.star", "automation"),
    file("topology/home.toml", "topology"),
    file("extra.toml"),
    file("domusd.toml", "config"),
    file("automations/grow.star", "automation"),
    file("scenes/evening.toml"),
  ];

  test("root first with domusd.toml leading, then known folders", () => {
    expect(
      groupConfigFiles(files).map((group) => [
        group.title,
        group.files.map((item) => item.path),
      ]),
    ).toEqual([
      [null, ["domusd.toml", "extra.toml"]],
      ["topology/", ["topology/home.toml"]],
      ["automations/", ["automations/grow.star", "automations/porch.star"]],
      ["dashboards/", ["dashboards/home.star"]],
      ["scenes/", ["scenes/evening.toml"]],
    ]);
  });

  test("opens domusd.toml by default", () => {
    expect(defaultConfigFile(files)).toBe("domusd.toml");
    expect(defaultConfigFile([file("topology/home.toml")])).toBe(
      "topology/home.toml",
    );
    expect(defaultConfigFile([])).toBeUndefined();
  });
});
