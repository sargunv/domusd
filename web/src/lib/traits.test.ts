import { describe, expect, test } from "vite-plus/test";

import {
  formatTemperature,
  metricInfo,
  metricValue,
  summarizeValue,
  toTemperatureUnit,
} from "./traits";

describe("temperature conversion", () => {
  test("converts Celsius to Fahrenheit", () => {
    expect(toTemperatureUnit(0, "F")).toBe(32);
    expect(toTemperatureUnit(100, "F")).toBe(212);
    expect(toTemperatureUnit(-40, "F")).toBe(-40);
    expect(toTemperatureUnit(21.5, "C")).toBe(21.5);
  });

  test("formats with the right symbol", () => {
    expect(formatTemperature(21.5, "C")).toBe("21.5 °C");
    expect(formatTemperature(21.5, "F")).toBe("70.7 °F");
  });

  test("only temperature metrics change unit", () => {
    expect(metricInfo("temp_c", "F").unit).toBe("°F");
    expect(metricValue("temp_c", 25, "F")).toBe(77);
    expect(metricInfo("humidity_pct", "F").unit).toBe("%");
    expect(metricValue("humidity_pct", 40, "F")).toBe(40);
  });

  test("climate summaries use the unit", () => {
    expect(
      summarizeValue(
        {
          kind: "climate",
          mode: "cool",
          current_temp_c: 25,
          target_temp_c: 22,
        },
        "F",
      ),
    ).toBe("Cool, 77.0 °F, target 71.6 °F");
  });

  test("non-temperature sensors keep their own unit", () => {
    expect(
      summarizeValue({ kind: "sensor", value: 3.2, unit: "kW" }, "F"),
    ).toBe("3.2 kW");
  });
});
