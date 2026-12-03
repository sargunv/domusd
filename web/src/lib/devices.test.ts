import { describe, expect, test } from "vite-plus/test";

import {
  brightness,
  isLit,
  pendingTarget,
  powerState,
  readout,
} from "./devices";
import { entity, lease, obs, TIMES } from "./test-fixtures";

describe("reported state comes first", () => {
  test("a reported-off light with a newer on command stays off", () => {
    const desk = entity({
      observed: {
        switchable: obs({ kind: "switchable", on: false }),
        dimmable: obs({ kind: "dimmable", brightness_pct: 0 }),
      },
      active_leases: [lease("switchable", { kind: "switchable", on: true })],
    });
    expect(isLit(desk)).toBe(false);
    expect(powerState(desk)).toEqual({
      reported: false,
      on: false,
      pending: true,
    });
    expect(readout(desk)).toBe("Off");
    expect(pendingTarget(desk)).toBe("On");
  });

  test("a pending on with a brightness heads to that level", () => {
    const desk = entity({
      observed: { switchable: obs({ kind: "switchable", on: false }) },
      active_leases: [
        lease("switchable", { kind: "switchable", on: true }),
        lease("dimmable", { kind: "dimmable", brightness_pct: 40 }),
      ],
    });
    expect(readout(desk)).toBe("Off");
    expect(pendingTarget(desk)).toBe("40%");
  });

  test("brightness reads from the device while a new level is on its way", () => {
    const desk = entity({
      observed: {
        switchable: obs({ kind: "switchable", on: true }),
        dimmable: obs({ kind: "dimmable", brightness_pct: 80 }),
      },
      active_leases: [
        lease("dimmable", { kind: "dimmable", brightness_pct: 40 }),
      ],
    });
    expect(brightness(desk)).toBe(80);
    expect(readout(desk)).toBe("80%");
    expect(pendingTarget(desk)).toBe("40%");
  });

  test("nothing is pending once the device matches", () => {
    const desk = entity({
      observed: { switchable: obs({ kind: "switchable", on: true }) },
      active_leases: [lease("switchable", { kind: "switchable", on: true })],
    });
    expect(isLit(desk)).toBe(true);
    expect(powerState(desk).pending).toBeNull();
    expect(pendingTarget(desk)).toBeNull();
  });

  test("a device that changed after the command keeps its own word", () => {
    const desk = entity({
      observed: {
        switchable: obs({ kind: "switchable", on: false }, TIMES.later),
      },
      active_leases: [
        lease(
          "switchable",
          { kind: "switchable", on: true },
          { acquired_at: TIMES.earlier },
        ),
      ],
    });
    expect(pendingTarget(desk)).toBeNull();
    expect(readout(desk)).toBe("Off");
  });

  test("read-only devices never show a command on its way", () => {
    const desk = entity({
      read_only: true,
      observed: { switchable: obs({ kind: "switchable", on: false }) },
      active_leases: [lease("switchable", { kind: "switchable", on: true })],
    });
    expect(isLit(desk)).toBe(false);
    expect(powerState(desk).pending).toBeNull();
    expect(pendingTarget(desk)).toBeNull();
  });

  test("a light with no report says nothing, even when commanded", () => {
    const desk = entity({
      active_leases: [lease("switchable", { kind: "switchable", on: true })],
    });
    expect(readout(desk)).toBeNull();
    expect(isLit(desk)).toBe(false);
    expect(pendingTarget(desk)).toBe("On");
  });
});

describe("temperatures follow the household unit", () => {
  const air = entity({
    id: "sensor.air",
    name: "Air monitor",
    declared_traits: ["air_quality"],
    observed: {
      air_quality: obs({ kind: "air_quality", co2_ppm: 612, temp_c: 21.5 }),
    },
  });
  const thermostat = entity({
    id: "climate.hall",
    name: "Hall thermostat",
    declared_traits: ["climate"],
    observed: {
      climate: obs({
        kind: "climate",
        mode: "heat",
        current_temp_c: 20,
        target_temp_c: 22,
      }),
    },
  });
  const probe = entity({
    id: "sensor.probe",
    name: "Probe",
    declared_traits: ["sensor"],
    observed: { sensor: obs({ kind: "sensor", value: 100, unit: "°C" }) },
  });

  test("Celsius by default", () => {
    expect(readout(air)).toBe("612 ppm, 21.5 °C");
    expect(readout(thermostat)).toBe("20.0 °C, set 22.0 °C");
    expect(readout(probe)).toBe("100.0 °C");
  });

  test("Fahrenheit when the household asks for it", () => {
    expect(readout(air, "F")).toBe("612 ppm, 70.7 °F");
    expect(readout(thermostat, "F")).toBe("68.0 °F, set 71.6 °F");
    expect(readout(probe, "F")).toBe("212.0 °F");
  });
});
