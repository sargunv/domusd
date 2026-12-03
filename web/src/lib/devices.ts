import type { EntityView, LeasePriority, ValueQuality } from "./api";
import {
  bool,
  findMetric,
  formatNumber,
  metricInfo,
  num,
  observed,
  priorityRank,
  str,
  summarizeValue,
  winningLease,
} from "./traits";

/** "living_room" as "Living room", for rooms the topology doesn't name. */
export function humanize(id: string): string {
  const words = id.replaceAll(/[_.-]+/g, " ").trim();
  return words.charAt(0).toUpperCase() + words.slice(1);
}

/** What sort of thing an entity is, for picking its row and icon. */
export type DeviceKind =
  | "light"
  | "switch"
  | "media"
  | "climate"
  | "air"
  | "contact"
  | "presence"
  | "energy"
  | "sensor"
  | "button"
  | "other";

const LIGHT_WORDS =
  /\b(light|lights|lamp|lamps|bulb|sconce|lighting|chandelier|grow)\b/i;

export function deviceKind(entity: EntityView): DeviceKind {
  const traits = entity.declared_traits;
  if (
    traits.includes("dimmable") ||
    traits.includes("color_temp") ||
    traits.includes("color_rgb")
  ) {
    return "light";
  }
  if (traits.includes("switchable")) {
    const words = `${entity.name} ${entity.id} ${entity.tags.join(" ")}`;
    return LIGHT_WORDS.test(words.replaceAll(/[._-]/g, " "))
      ? "light"
      : "switch";
  }
  if (traits.includes("media_player")) {
    return "media";
  }
  if (traits.includes("climate")) {
    return "climate";
  }
  if (traits.includes("air_quality")) {
    return "air";
  }
  if (traits.includes("contact_sensor")) {
    return "contact";
  }
  if (traits.includes("binary_sensor")) {
    return "presence";
  }
  if (traits.includes("energy_meter")) {
    return "energy";
  }
  if (traits.includes("sensor")) {
    return "sensor";
  }
  if (traits.includes("button") || traits.includes("trigger_only")) {
    return "button";
  }
  return "other";
}

/** The worst signal quality across an entity's traits. */
export function entityQuality(entity: EntityView): ValueQuality | "none" {
  const qualities = Object.values(entity.observed).map((obs) => obs.quality);
  if (qualities.length === 0) {
    return "none";
  }
  if (qualities.includes("unavailable")) {
    return "unavailable";
  }
  if (qualities.includes("stale")) {
    return "stale";
  }
  return "ok";
}

/**
 * A light or switch's power, as every view should show it: the winning lease
 * when there is one (what was commanded), otherwise what the device reports.
 * `converging` is true while the device hasn't confirmed the command yet.
 */
export function powerState(entity: EntityView | undefined): {
  reported: boolean | null;
  commanded: boolean | null;
  target: boolean;
  converging: boolean;
} {
  const reported = bool(observed(entity, "switchable")?.value, "on");
  const commanded = bool(winningLease(entity, "switchable")?.desired, "on");
  return {
    reported,
    commanded,
    target: commanded ?? reported ?? false,
    converging: commanded !== null && commanded !== reported,
  };
}

/** Whether a light or switch is on, or has been told to turn on. */
export function isLit(entity: EntityView): boolean {
  const kind = deviceKind(entity);
  if (kind !== "light" && kind !== "switch") {
    return false;
  }
  return powerState(entity).target;
}

/**
 * A dimmer's brightness, from the winning lease when there is one, otherwise
 * from the device. The same rule as {@link powerState}, so a slider, its
 * readout and the room's count never disagree.
 */
export function brightness(entity: EntityView): number | null {
  return (
    num(winningLease(entity, "dimmable")?.desired, "brightness_pct") ??
    num(observed(entity, "dimmable")?.value, "brightness_pct")
  );
}

export function topPriority(entity: EntityView): LeasePriority | undefined {
  let top: LeasePriority | undefined;
  for (const lease of entity.active_leases) {
    if (top === undefined || priorityRank(lease.priority) > priorityRank(top)) {
      top = lease.priority;
    }
  }
  return top;
}

function reading(entity: EntityView, metric: string): string | null {
  const found = findMetric(entity, metric);
  if (found === null) {
    return null;
  }
  const info = metricInfo(metric);
  return `${formatNumber(found.value, info.digits)} ${info.unit}`.trim();
}

/**
 * A short readout for a row: "64%", "612 ppm, 21.4 °C", "Playing", or null
 * when there's nothing to say yet. Readings are joined with commas, never
 * with dots. Lights and switches follow {@link powerState} and
 * {@link brightness}, so the readout always matches the switch and slider.
 */
export function readout(entity: EntityView): string | null {
  if (entityQuality(entity) === "unavailable") {
    return "Unavailable";
  }
  const kind = deviceKind(entity);
  switch (kind) {
    case "light":
    case "switch": {
      const power = powerState(entity);
      if (power.commanded === null && power.reported === null) {
        return null;
      }
      if (!power.target) {
        return "Off";
      }
      const pct = brightness(entity);
      return pct === null ? "On" : `${Math.round(pct)}%`;
    }
    case "air": {
      const parts = ["co2_ppm", "temp_c", "pm25_ugm3", "humidity_pct"]
        .map((metric) => reading(entity, metric))
        .filter((value): value is string => value !== null)
        .slice(0, 2);
      return parts.length > 0 ? parts.join(", ") : null;
    }
    case "climate": {
      const value = observed(entity, "climate")?.value;
      if (value === undefined) {
        return null;
      }
      const current = num(value, "current_temp_c");
      const target = num(value, "target_temp_c");
      if (current === null) {
        return summarizeValue(value);
      }
      return target === null
        ? `${formatNumber(current, 1)} °C`
        : `${formatNumber(current, 1)} °C, set ${formatNumber(target, 1)} °C`;
    }
    case "media": {
      const value = observed(entity, "media_player")?.value;
      if (value === undefined) {
        return null;
      }
      const state = str(value, "state") ?? "unknown";
      const title = str(value, "title");
      const label = state.charAt(0).toUpperCase() + state.slice(1);
      return title && state === "playing" ? title : label;
    }
    default: {
      const first = Object.values(entity.observed)[0];
      return first === undefined ? null : summarizeValue(first.value);
    }
  }
}
