import { describe, expect, test } from "vite-plus/test";

import { switchConfigTab, validateConfigSearch } from "./config-search";

describe("validateConfigSearch", () => {
  test("defaults to Files", () => {
    expect(validateConfigSearch({})).toEqual({
      tab: undefined,
      file: undefined,
      commit: undefined,
    });
  });

  test("opens History for a commit without a tab", () => {
    expect(validateConfigSearch({ commit: "abc123" }).tab).toBe("history");
  });

  test("respects an explicit Files tab even with a commit", () => {
    expect(validateConfigSearch({ tab: "files", commit: "abc123" }).tab).toBe(
      "files",
    );
  });

  test("ignores unknown tabs", () => {
    expect(validateConfigSearch({ tab: "nope" }).tab).toBeUndefined();
  });
});

describe("switchConfigTab", () => {
  test("clicking Files after picking a commit lands on Files", () => {
    const onHistory = validateConfigSearch({
      tab: "history",
      commit: "abc123",
      file: "domusd.toml",
    });
    const next = switchConfigTab(onHistory, "files");
    expect(next).toEqual({
      tab: undefined,
      commit: undefined,
      file: "domusd.toml",
    });
    // What the router reads back from the URL once it's written.
    const reread = validateConfigSearch({ ...next });
    expect(reread.tab ?? "files").toBe("files");
  });

  test("switching to History keeps the file", () => {
    expect(switchConfigTab({ file: "domusd.toml" }, "history")).toEqual({
      file: "domusd.toml",
      tab: "history",
    });
  });
});
