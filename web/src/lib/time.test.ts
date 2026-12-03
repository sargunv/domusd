import { describe, expect, it } from "vite-plus/test";

import { formatRelative } from "./time";

describe("formatRelative", () => {
  const now = Date.parse("2026-12-03T12:00:00Z");

  it("clamps slight future skew to 'just now' for past timestamps by default", () => {
    expect(formatRelative("2026-12-03T12:00:10Z", now)).toBe("just now");
    expect(formatRelative("2026-12-03T12:02:00Z", now)).toBe("just now");
    expect(formatRelative("2026-12-03T11:59:50Z", now)).toBe("just now");
  });

  it("formats future timestamps when allowFuture is set", () => {
    expect(
      formatRelative("2026-12-03T12:00:10Z", now, { allowFuture: true }),
    ).toBe("in a moment");
    expect(
      formatRelative("2026-12-03T12:15:00Z", now, { allowFuture: true }),
    ).toMatch(/15/);
  });
});
