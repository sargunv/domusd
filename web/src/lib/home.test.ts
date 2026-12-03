import { describe, expect, test } from "vite-plus/test";

import type { DashboardPage, EntityView } from "./api";
import { fromPage } from "./home";
import { entity, obs } from "./test-fixtures";

const desk = entity();
const tv = entity({
  id: "media.tv",
  name: "TV",
  declared_traits: ["media_player"],
});
const hall = entity({
  id: "climate.hall",
  name: "Hall",
  declared_traits: ["climate"],
});
const air = entity({
  id: "sensor.air",
  name: "Air",
  declared_traits: ["air_quality"],
  observed: {
    air_quality: obs({ kind: "air_quality", temp_c: 20, co2_ppm: 500 }),
  },
});

const byId = new Map<string, EntityView>(
  [desk, tv, hall, air].map((item) => [item.id, item]),
);

function page(sections: DashboardPage["sections"]): DashboardPage {
  return { id: "home", title: "Home", sections };
}

describe("fromPage", () => {
  test("a plain section of device widgets becomes a card", () => {
    const home = fromPage(
      page([
        {
          title: "Living room",
          widgets: [
            { type: "dimmer", entity_id: "light.desk" },
            { type: "media_card", entity_id: "media.tv" },
            { type: "climate_card", entity_id: "climate.hall" },
          ],
        },
      ]),
      byId,
      {},
    );
    expect(home.strips).toEqual([]);
    expect(home.panels).toHaveLength(1);
    expect(home.panels[0]?.title).toBe("Living room");
    expect(
      home.panels[0]?.rows.map((row) =>
        row.kind === "entity" ? row.entity.id : row.label,
      ),
    ).toEqual(["light.desk", "media.tv", "climate.hall"]);
  });

  test('only layout = "strip" becomes shortcuts', () => {
    const home = fromPage(
      page([
        {
          title: "Quick",
          layout: "strip",
          widgets: [{ type: "toggle", entity_id: "light.desk" }],
        },
        {
          title: "Media",
          widgets: [{ type: "media_card", entity_id: "media.tv" }],
        },
      ]),
      byId,
      {},
    );
    expect(home.strips.map((strip) => strip.title)).toEqual(["Quick"]);
    expect(home.panels.map((panel) => panel.title)).toEqual(["Media"]);
  });

  test("room cards and sections keep page order", () => {
    const home = fromPage(
      page([
        {
          title: "Rooms",
          widgets: [
            {
              type: "room_card",
              room_id: "office",
              entity_ids: ["light.desk"],
            },
          ],
        },
        {
          title: "Climate",
          widgets: [{ type: "climate_card", entity_id: "climate.hall" }],
        },
      ]),
      byId,
      { office: "Office" },
    );
    expect(home.panels.map((panel) => panel.title)).toEqual([
      "Office",
      "Climate",
    ]);
  });

  test("scenes and metrics go to the header, honouring labels and units", () => {
    const home = fromPage(
      page([
        {
          title: "Top",
          widgets: [
            { type: "scene_button", scene: "evening", label: "Evening" },
            {
              type: "metric_card",
              entity_id: "sensor.air",
              metrics: ["temp_c"],
              label: "Indoors",
            },
            {
              type: "metric_card",
              entity_id: "sensor.air",
              metrics: ["co2_ppm", "temp_c"],
              label: "Ignored for several",
            },
          ],
        },
      ]),
      byId,
      {},
      "F",
    );
    expect(home.scenes).toEqual([{ id: "evening", label: "Evening" }]);
    expect(home.panels).toEqual([]);
    expect(home.strips).toEqual([]);
    expect(
      home.chips.map((chip) => [chip.label, chip.value, chip.unit]),
    ).toEqual([
      ["Indoors", "68.0", "°F"],
      ["CO₂", "500", "ppm"],
      ["Temperature", "68.0", "°F"],
    ]);
    expect(new Set(home.chips.map((chip) => chip.key)).size).toBe(3);
  });

  test("unknown widgets and missing devices show as missing rows", () => {
    const home = fromPage(
      page([
        {
          title: "Odd",
          widgets: [
            { type: "toggle", entity_id: "light.gone" },
            { type: "weather", label: "Weather" },
          ],
        },
      ]),
      byId,
      {},
    );
    expect(home.panels[0]?.rows.map((row) => row.kind)).toEqual([
      "missing",
      "missing",
    ]);
  });
});
