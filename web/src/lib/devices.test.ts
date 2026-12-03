import { describe, expect, test } from "vite-plus/test";

import {
  automationConflict,
  brightness,
  hasAutomationIntent,
  isLit,
  pendingTarget,
  powerState,
  powerToggleState,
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

describe("automation intent", () => {
  test("no automation targets a device with empty wants", () => {
    const desk = entity({
      observed: { switchable: obs({ kind: "switchable", on: true }) },
      active_leases: [lease("switchable", { kind: "switchable", on: true })],
    });
    expect(hasAutomationIntent(desk)).toBe(false);
    expect(automationConflict(desk)).toBeNull();
  });

  test("a missing wants map counts as no intent", () => {
    const desk = entity();
    Reflect.deleteProperty(desk, "automation_wants");
    expect(hasAutomationIntent(desk)).toBe(false);
    expect(automationConflict(desk)).toBeNull();
  });

  test("any targeted trait is intent", () => {
    const desk = entity({
      automation_wants: { switchable: { kind: "switchable", on: false } },
    });
    expect(hasAutomationIntent(desk)).toBe(true);
  });

  test("a light that's on while automation wants it off", () => {
    const desk = entity({
      observed: { switchable: obs({ kind: "switchable", on: true }) },
      automation_wants: { switchable: { kind: "switchable", on: false } },
    });
    expect(automationConflict(desk)).toBe("Auto wants Off");
  });

  test("a light that's off while automation wants it on", () => {
    const desk = entity({
      observed: { switchable: obs({ kind: "switchable", on: false }) },
      automation_wants: { switchable: { kind: "switchable", on: true } },
    });
    expect(automationConflict(desk)).toBe("Auto wants On");
  });

  test("wanting it on at a level names the level", () => {
    const desk = entity({
      observed: { switchable: obs({ kind: "switchable", on: false }) },
      automation_wants: {
        switchable: { kind: "switchable", on: true },
        dimmable: { kind: "dimmable", brightness_pct: 40 },
      },
    });
    expect(automationConflict(desk)).toBe("Auto wants 40%");
  });

  test("a brightness disagreement while on", () => {
    const desk = entity({
      observed: {
        switchable: obs({ kind: "switchable", on: true }),
        dimmable: obs({ kind: "dimmable", brightness_pct: 80 }),
      },
      automation_wants: { dimmable: { kind: "dimmable", brightness_pct: 40 } },
    });
    expect(automationConflict(desk)).toBe("Auto wants 40%");
  });

  test("a pending command counts as where the device is going", () => {
    // Reported off, someone just asked for on, automation wants off.
    const desk = entity({
      observed: { switchable: obs({ kind: "switchable", on: false }) },
      active_leases: [lease("switchable", { kind: "switchable", on: true })],
      automation_wants: { switchable: { kind: "switchable", on: false } },
    });
    expect(automationConflict(desk)).toBe("Auto wants Off");
  });

  test("no conflict once the device matches", () => {
    const desk = entity({
      observed: {
        switchable: obs({ kind: "switchable", on: true }),
        dimmable: obs({ kind: "dimmable", brightness_pct: 40 }),
      },
      automation_wants: {
        switchable: { kind: "switchable", on: true },
        dimmable: { kind: "dimmable", brightness_pct: 40.4 },
      },
    });
    expect(automationConflict(desk)).toBeNull();
  });

  test("a device that hasn't reported can't disagree", () => {
    const desk = entity({
      automation_wants: { switchable: { kind: "switchable", on: true } },
    });
    expect(automationConflict(desk)).toBeNull();
  });

  test("shadow automations still show what they'd want", () => {
    const desk = entity({
      read_only: true,
      observed: { switchable: obs({ kind: "switchable", on: true }) },
      automation_wants: { switchable: { kind: "switchable", on: false } },
    });
    expect(automationConflict(desk)).toBe("Auto wants Off");
  });

  test("thermostat targets read in the household unit", () => {
    const hall = entity({
      id: "climate.hall",
      declared_traits: ["climate"],
      observed: {
        climate: obs({ kind: "climate", mode: "heat", target_temp_c: 22 }),
      },
      automation_wants: {
        climate: { kind: "climate", mode: "heat", target_temp_c: 19 },
      },
    });
    expect(automationConflict(hall)).toBe("Auto wants 19.0 °C");
    expect(automationConflict(hall, "F")).toBe("Auto wants 66.2 °F");
  });
});

describe("the power switch is never disabled while reconciling", () => {
  const off = () =>
    entity({
      observed: { switchable: obs({ kind: "switchable", on: false }) },
    });

  test("a settled device shows what it reports", () => {
    expect(powerToggleState(off())).toEqual({
      checked: false,
      disabled: false,
      reconciling: false,
    });
  });

  test("a tap in flight moves the switch at once and stays tappable", () => {
    expect(powerToggleState(off(), true)).toEqual({
      checked: true,
      disabled: false,
      reconciling: true,
    });
  });

  test("tapping straight back shows the undo, still live", () => {
    // Reported off, a command for on is pending, and the person taps off.
    const desk = entity({
      observed: { switchable: obs({ kind: "switchable", on: false }) },
      active_leases: [lease("switchable", { kind: "switchable", on: true })],
    });
    expect(powerToggleState(desk).checked).toBe(true);
    expect(powerToggleState(desk).disabled).toBe(false);
    expect(powerToggleState(desk, false)).toEqual({
      checked: false,
      disabled: false,
      reconciling: true,
    });
  });

  test("a command the device hasn't confirmed keeps it reconciling", () => {
    const desk = entity({
      observed: { switchable: obs({ kind: "switchable", on: false }) },
      active_leases: [lease("switchable", { kind: "switchable", on: true })],
    });
    expect(powerToggleState(desk)).toEqual({
      checked: true,
      disabled: false,
      reconciling: true,
    });
  });

  test("only read-only devices refuse taps", () => {
    const desk = entity({
      read_only: true,
      observed: { switchable: obs({ kind: "switchable", on: true }) },
      active_leases: [lease("switchable", { kind: "switchable", on: false })],
    });
    expect(powerToggleState(desk, false)).toEqual({
      checked: true,
      disabled: true,
      reconciling: false,
    });
  });
});
