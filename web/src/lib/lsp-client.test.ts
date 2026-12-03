import { describe, expect, test } from "vite-plus/test";

import {
  configPathFromUri,
  configUri,
  firstLocation,
  lspLanguageId,
} from "./lsp-client";

describe("config URIs", () => {
  test("round-trip config-relative paths", () => {
    expect(configUri("topology/home.toml")).toBe("file:///topology/home.toml");
    expect(configPathFromUri("file:///topology/home.toml")).toBe(
      "topology/home.toml",
    );
    expect(configPathFromUri(configUri("automations/my rule.star"))).toBe(
      "automations/my rule.star",
    );
  });

  test("reject other schemes", () => {
    expect(configPathFromUri("https://example.com/x.toml")).toBeNull();
    expect(configPathFromUri("file:///")).toBeNull();
  });

  test("pick a language for Starlark and TOML only", () => {
    expect(lspLanguageId("automations/porch.star")).toBe("starlark");
    expect(lspLanguageId("domusd.toml")).toBe("toml");
    expect(lspLanguageId("README.md")).toBeNull();
  });
});

describe("firstLocation", () => {
  const start = { line: 3, character: 7 };
  const range = { start, end: start };

  test("reads a Location", () => {
    expect(firstLocation({ uri: "file:///a.toml", range })).toEqual({
      uri: "file:///a.toml",
      range: { start },
    });
  });

  test("reads the first of a Location[]", () => {
    expect(
      firstLocation([
        { uri: "file:///b.toml", range },
        { uri: "file:///c.toml", range },
      ])?.uri,
    ).toBe("file:///b.toml");
  });

  test("reads a LocationLink", () => {
    expect(
      firstLocation([
        {
          targetUri: "file:///topology/home.toml",
          targetRange: range,
          targetSelectionRange: {
            start: { line: 9, character: 0 },
            end: start,
          },
        },
      ]),
    ).toEqual({
      uri: "file:///topology/home.toml",
      range: { start: { line: 9, character: 0 } },
    });
  });

  test("returns null for nothing or junk", () => {
    expect(firstLocation(null)).toBeNull();
    expect(firstLocation([])).toBeNull();
    expect(firstLocation({ uri: "file:///a.toml" })).toBeNull();
  });
});
