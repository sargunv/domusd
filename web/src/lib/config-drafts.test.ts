import { afterEach, describe, expect, test } from "vite-plus/test";

import {
  clearConfigJump,
  entityTableLine,
  getConfigDrafts,
  getConfigJump,
  requestConfigJump,
  resetConfigDrafts,
  setConfigDraft,
} from "./config-drafts";

afterEach(() => resetConfigDrafts());

describe("config drafts store", () => {
  test("keeps and drops drafts by path", () => {
    setConfigDraft("topology/home.toml", "draft");
    setConfigDraft("domusd.toml", "other");
    expect(getConfigDrafts()).toEqual({
      "topology/home.toml": "draft",
      "domusd.toml": "other",
    });
    setConfigDraft("domusd.toml", undefined);
    expect(getConfigDrafts()).toEqual({ "topology/home.toml": "draft" });
  });

  test("leaves the snapshot alone when nothing changes", () => {
    setConfigDraft("a.toml", "x");
    const before = getConfigDrafts();
    setConfigDraft("a.toml", "x");
    setConfigDraft("missing.toml", undefined);
    expect(getConfigDrafts()).toBe(before);
  });

  test("only clears the jump it was asked about", () => {
    const first = requestConfigJump("topology/home.toml", 4);
    const second = requestConfigJump("topology/home.toml", 9, 2);
    expect(second.seq).toBeGreaterThan(first.seq);
    clearConfigJump("topology/home.toml", first.seq);
    expect(getConfigJump("topology/home.toml")).toEqual(second);
    clearConfigJump("topology/home.toml", second.seq);
    expect(getConfigJump("topology/home.toml")).toBeUndefined();
  });
});

describe("entityTableLine", () => {
  const toml = [
    "# Living room",
    '[entities."living.lamp"]',
    'name = "Lamp"',
    "",
    '[entities."living.lamp".traits.switchable]',
    'driver = "lifx"',
    "",
    "  [ entities . 'porch.light' ]  # added",
    "[entities.kitchen]",
  ].join("\n");

  test("finds a quoted entity table, not its trait tables", () => {
    expect(entityTableLine(toml, "living.lamp")).toBe(1);
  });

  test("accepts single quotes, spacing and trailing comments", () => {
    expect(entityTableLine(toml, "porch.light")).toBe(7);
  });

  test("accepts bare keys", () => {
    expect(entityTableLine(toml, "kitchen")).toBe(8);
  });

  test("returns null when the entity isn't there", () => {
    expect(entityTableLine(toml, "garage.door")).toBeNull();
  });
});
