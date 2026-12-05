import type {
  EntityView,
  TemperatureUnit,
  TraitKind,
  ValueQuality,
} from "./api";
import {
  bool,
  findMetric,
  formatNumber,
  formatTemperature,
  metricInfo,
  metricValue,
  num,
  observed,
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
  | "control"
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
  if (traits.includes("number") || traits.includes("select")) {
    return "control";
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

/** Traits a person can change from the console. */
const CONTROLLABLE: readonly TraitKind[] = [
  "switchable",
  "dimmable",
  "color_temp",
  "color_rgb",
  "media_player",
  "climate",
  "number",
  "select",
];

/** Formats a numeric control value with its optional unit suffix. */
export function formatControlNumber(
  value: number,
  unit?: string | null,
): string {
  const text = Number.isInteger(value)
    ? String(value)
    : Number(value.toFixed(2)).toString();
  return unit ? `${text} ${unit}` : text;
}

/** Whether an entity has anything the console can change. */
export function isControllable(entity: EntityView): boolean {
  return entity.declared_traits.some((kind) => CONTROLLABLE.includes(kind));
}

/**
 * The override in effect for a trait, but only while it is still on its way
 * to the device: newer than the device's last change, and asking for
 * something the device doesn't report yet.
 */
export function inFlight(entity: EntityView | undefined, kind: TraitKind) {
  if (entity === undefined) {
    return undefined;
  }
  const lease = winningLease(entity, kind);
  if (lease === undefined) {
    return undefined;
  }
  const seen = observed(entity, kind);
  if (
    seen !== undefined &&
    Date.parse(seen.last_changed) > Date.parse(lease.acquired_at)
  ) {
    // The device changed after the command and still disagrees; it isn't
    // on its way any more, so the device's word stands.
    return undefined;
  }
  return lease;
}

/**
 * A light or switch's power. `on` is what the device reports, never what was
 * asked for. `pending` is a newer command the device hasn't confirmed yet,
 * or null when there's nothing in flight.
 */
export function powerState(entity: EntityView | undefined): {
  reported: boolean | null;
  on: boolean;
  pending: boolean | null;
} {
  const reported = bool(observed(entity, "switchable")?.value, "on");
  const commanded = bool(inFlight(entity, "switchable")?.desired, "on");
  return {
    reported,
    on: reported === true,
    pending: commanded !== null && commanded !== reported ? commanded : null,
  };
}

/** Whether a light or switch reports that it is on. */
export function isLit(entity: EntityView): boolean {
  const kind = deviceKind(entity);
  if (kind !== "light" && kind !== "switch") {
    return false;
  }
  return powerState(entity).on;
}

/** A dimmer's brightness as the device reports it. */
export function brightness(entity: EntityView): number | null {
  return num(observed(entity, "dimmable")?.value, "brightness_pct");
}

/** A dimmer's commanded brightness while the device hasn't confirmed it. */
export function pendingBrightness(entity: EntityView): number | null {
  const commanded = num(
    inFlight(entity, "dimmable")?.desired,
    "brightness_pct",
  );
  if (commanded === null) {
    return null;
  }
  const reported = brightness(entity);
  return reported !== null && Math.round(reported) === Math.round(commanded)
    ? null
    : commanded;
}

/**
 * Where a light or switch is heading while a command is on its way: "On",
 * "Off" or "40%". Null when the device already matches, when nothing was
 * asked of it, or when it is read-only.
 */
export function pendingTarget(entity: EntityView): string | null {
  const kind = deviceKind(entity);
  if (kind !== "light" && kind !== "switch") {
    return null;
  }
  const power = powerState(entity);
  const level = pendingBrightness(entity);
  if (power.pending === false) {
    return "Off";
  }
  if (power.pending === true) {
    return level === null ? "On" : `${Math.round(level)}%`;
  }
  return power.on && level !== null ? `${Math.round(level)}%` : null;
}

function reading(
  entity: EntityView,
  metric: string,
  unit: TemperatureUnit,
): string | null {
  const found = findMetric(entity, metric);
  if (found === null) {
    return null;
  }
  const info = metricInfo(metric, unit);
  return `${formatNumber(metricValue(metric, found.value, unit), info.digits)} ${info.unit}`.trim();
}

/**
 * A short readout for a row: "64%", "612 ppm, 21.4 °C", "Playing", or null
 * when there's nothing to say yet. Readings are joined with commas, never
 * with dots. Lights and switches say what the device reports, as
 * {@link powerState} and {@link brightness} do; a command still on its way
 * shows separately through {@link pendingTarget}. Temperatures show in
 * `unit`.
 */
export function readout(
  entity: EntityView,
  unit: TemperatureUnit = "C",
): string | null {
  if (entityQuality(entity) === "unavailable") {
    return "Unavailable";
  }
  const kind = deviceKind(entity);
  switch (kind) {
    case "light":
    case "switch": {
      const power = powerState(entity);
      if (power.reported === null) {
        return null;
      }
      if (!power.on) {
        return "Off";
      }
      const pct = brightness(entity);
      return pct === null ? "On" : `${Math.round(pct)}%`;
    }
    case "air": {
      const parts = ["co2_ppm", "temp_c", "pm25_ugm3", "humidity_pct"]
        .map((metric) => reading(entity, metric, unit))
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
        return summarizeValue(value, unit);
      }
      return target === null
        ? formatTemperature(current, unit)
        : `${formatTemperature(current, unit)}, set ${formatTemperature(target, unit)}`;
    }
    case "control": {
      const numberVal = num(observed(entity, "number")?.value, "value");
      if (numberVal !== null) {
        return formatControlNumber(numberVal, entity.trait_meta?.number?.unit);
      }
      const selectVal = str(observed(entity, "select")?.value, "value");
      if (selectVal !== null) {
        return selectVal;
      }
      return null;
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
      return first === undefined ? null : summarizeValue(first.value, unit);
    }
  }
}

/* ---------------------------------------------------------------------------
 * Automation intent
 * ------------------------------------------------------------------------- */

type Fields = Record<string, unknown>;

function isFields(value: unknown): value is Fields {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** What an automation asks of one of an entity's traits. */
export function automationWant(
  entity: EntityView,
  kind: TraitKind,
): Fields | undefined {
  const value = entity.automation_wants?.[kind];
  return isFields(value) ? value : undefined;
}

/**
 * Whether any automation targets this entity right now. Without one, "auto"
 * means nothing for the device, and views never mention overrides, following
 * automations or resuming auto.
 */
export function hasAutomationIntent(entity: EntityView): boolean {
  return Object.keys(entity.automation_wants ?? {}).length > 0;
}

/** A light or switch's power as it will be once in-flight commands land. */
function effectiveOn(entity: EntityView): boolean | null {
  const power = powerState(entity);
  return power.pending ?? power.reported;
}

function effectiveLevel(entity: EntityView): number | null {
  return pendingBrightness(entity) ?? brightness(entity);
}

function differs(a: number, b: number, tolerance: number): boolean {
  return Math.abs(a - b) > tolerance;
}

function capitalize(text: string): string {
  return text.charAt(0).toUpperCase() + text.slice(1);
}

/**
 * What the automations targeting an entity want, when the device (counting
 * commands still on their way) disagrees: "Auto wants Off", "Auto wants On",
 * "Auto wants 40%", "Auto wants 2700 K". Null when no automation targets it,
 * when it already matches, or when the device hasn't said where it is.
 */
export function automationConflict(
  entity: EntityView,
  unit: TemperatureUnit = "C",
): string | null {
  if (!hasAutomationIntent(entity)) {
    return null;
  }
  const wantOn = bool(automationWant(entity, "switchable"), "on");
  const wantLevel = num(automationWant(entity, "dimmable"), "brightness_pct");
  const on = effectiveOn(entity);

  if (wantOn !== null && on !== null && wantOn !== on) {
    if (!wantOn) {
      return "Auto wants Off";
    }
    return wantLevel !== null && wantLevel > 0
      ? `Auto wants ${Math.round(wantLevel)}%`
      : "Auto wants On";
  }

  if (wantLevel !== null && wantOn !== false) {
    const level = effectiveLevel(entity);
    if (wantLevel <= 0) {
      if (on === true || (on === null && level !== null && level > 0)) {
        return "Auto wants Off";
      }
    } else if (on === false && wantOn === null) {
      return `Auto wants ${Math.round(wantLevel)}%`;
    } else if (on !== false && level !== null && differs(level, wantLevel, 1)) {
      return `Auto wants ${Math.round(wantLevel)}%`;
    }
  }

  const wantKelvin = num(automationWant(entity, "color_temp"), "kelvin");
  if (wantKelvin !== null && on !== false) {
    const kelvin = num(observed(entity, "color_temp")?.value, "kelvin");
    if (kelvin !== null && differs(kelvin, wantKelvin, 50)) {
      return `Auto wants ${Math.round(wantKelvin)} K`;
    }
  }

  const media = automationWant(entity, "media_player");
  const wantState = str(media, "state");
  if (wantState !== null) {
    const state = str(observed(entity, "media_player")?.value, "state");
    if (state !== null && state !== wantState) {
      return `Auto wants ${capitalize(wantState)}`;
    }
  }

  const climate = automationWant(entity, "climate");
  const wantTarget = num(climate, "target_temp_c");
  if (wantTarget !== null) {
    const target = num(observed(entity, "climate")?.value, "target_temp_c");
    if (target !== null && differs(target, wantTarget, 0.25)) {
      return `Auto wants ${formatTemperature(wantTarget, unit)}`;
    }
  }
  return null;
}

/**
 * The switch a person sees and taps. It shows where the device is heading
 * (a tap in flight, then a command the device hasn't confirmed, then what
 * it reports), so a mistaken tap can be undone straight away. It is never
 * disabled while reconciling.
 */
export function powerToggleState(
  entity: EntityView,
  intent: boolean | null = null,
): { checked: boolean; disabled: boolean; reconciling: boolean } {
  const power = powerState(entity);
  const checked = intent ?? power.pending ?? power.on;
  return {
    checked,
    disabled: false,
    reconciling:
      (intent !== null && intent !== power.reported) || power.pending !== null,
  };
}
