import { describe, expect, test } from "vite-plus/test";

import type { DiscoveredDevice } from "./api";
import { adoptPrompt } from "./discovery";

const device: DiscoveredDevice = {
  driver: "zigbee2mqtt",
  external_id: "0x00158d0001abcdef",
  name: "Hallway motion",
  manufacturer: "Acme",
  model: "MS-1",
  suggested_traits: ["binary_sensor"],
  first_seen: "2026-12-01T10:00:00Z",
  last_seen: "2026-12-01T10:05:00Z",
};

describe("adoptPrompt", () => {
  test("names the device, driver, id, maker and traits", () => {
    const prompt = adoptPrompt(device, "Hallway");
    expect(prompt).toContain('"Hallway motion"');
    expect(prompt).toContain("Driver: zigbee2mqtt");
    expect(prompt).toContain("External ID: 0x00158d0001abcdef");
    expect(prompt).toContain("Manufacturer/model: Acme MS-1");
    expect(prompt).toContain("Room: Hallway");
  });

  test("says when the maker and traits are unknown", () => {
    const prompt = adoptPrompt({
      ...device,
      manufacturer: null,
      model: null,
      suggested_traits: [],
    });
    expect(prompt).toContain("Manufacturer/model: unknown");
    expect(prompt).toContain("Suggested traits: none");
    expect(prompt).not.toContain("Room:");
  });
});
