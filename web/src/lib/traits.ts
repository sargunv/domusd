import type {
  EntityView,
  Lease,
  LeasePriority,
  ObservedTrait,
  TemperatureUnit,
  TraitKind,
} from "./api";

type Value = Record<string, unknown>;

export function num(value: Value | undefined, key: string): number | null {
  const field = value?.[key];
  return typeof field === "number" && Number.isFinite(field) ? field : null;
}

export function bool(value: Value | undefined, key: string): boolean | null {
  const field = value?.[key];
  return typeof field === "boolean" ? field : null;
}

export function str(value: Value | undefined, key: string): string | null {
  const field = value?.[key];
  return typeof field === "string" ? field : null;
}

export function strings(value: Value | undefined, key: string): string[] {
  const field = value?.[key];
  return Array.isArray(field)
    ? field.filter((item): item is string => typeof item === "string")
    : [];
}

export const TRAIT_LABELS: Record<TraitKind, string> = {
  switchable: "Power",
  dimmable: "Brightness",
  color_temp: "Color temperature",
  color_rgb: "Color",
  contact_sensor: "Contact",
  button: "Button",
  air_quality: "Air quality",
  media_player: "Media",
  climate: "Climate",
  energy_meter: "Energy",
  sensor: "Sensor",
  binary_sensor: "Presence",
  trigger_only: "Trigger",
  number: "Value",
  select: "Selection",
};

export function isTraitKind(kind: string): kind is TraitKind {
  return Object.hasOwn(TRAIT_LABELS, kind);
}

export function traitLabel(kind: string): string {
  return isTraitKind(kind) ? TRAIT_LABELS[kind] : kind.replaceAll("_", " ");
}

function flag(value: boolean | null, yes: string, no: string): string {
  if (value === null) {
    return "Unknown";
  }
  return value ? yes : no;
}

/** Weakest to strongest: a manual change beats the steward and automations. */
export const PRIORITIES: readonly LeasePriority[] = [
  "automation",
  "agent",
  "manual",
];

export function priorityRank(priority: LeasePriority): number {
  return PRIORITIES.indexOf(priority);
}

type Metric = { label: string; unit: string; digits: number };

export const METRICS: Record<string, Metric> = {
  co2_ppm: { label: "CO₂", unit: "ppm", digits: 0 },
  temp_c: { label: "Temperature", unit: "°C", digits: 1 },
  current_temp_c: { label: "Temperature", unit: "°C", digits: 1 },
  target_temp_c: { label: "Target", unit: "°C", digits: 1 },
  humidity_pct: { label: "Humidity", unit: "%", digits: 0 },
  voc_ppb: { label: "VOC", unit: "ppb", digits: 0 },
  pm25_ugm3: { label: "PM2.5", unit: "µg/m³", digits: 0 },
  power_w: { label: "Power", unit: "W", digits: 0 },
  energy_kwh: { label: "Energy", unit: "kWh", digits: 2 },
  brightness_pct: { label: "Brightness", unit: "%", digits: 0 },
  kelvin: { label: "Color temperature", unit: "K", digits: 0 },
  volume: { label: "Volume", unit: "%", digits: 0 },
};

/** Metrics the kernel always reports in degrees Celsius. */
const CELSIUS_METRICS = new Set(["temp_c", "current_temp_c", "target_temp_c"]);

/** Sensor units that mean degrees Celsius. */
const CELSIUS_UNITS = new Set(["°C", "C", "℃", "celsius"]);

/** Converts a Celsius reading into the household's unit. */
export function toTemperatureUnit(
  celsius: number,
  unit: TemperatureUnit,
): number {
  return unit === "F" ? (celsius * 9) / 5 + 32 : celsius;
}

export function temperatureSymbol(unit: TemperatureUnit): string {
  return unit === "F" ? "°F" : "°C";
}

/** A Celsius reading in the household's unit, e.g. "70.7 °F". */
export function formatTemperature(
  celsius: number,
  unit: TemperatureUnit,
  digits = 1,
): string {
  return `${formatNumber(toTemperatureUnit(celsius, unit), digits)} ${temperatureSymbol(unit)}`;
}

/**
 * A metric's label, unit and precision. Temperatures take the household's
 * unit; use {@link metricValue} to convert the reading to match.
 */
export function metricInfo(name: string, unit: TemperatureUnit = "C"): Metric {
  const info = METRICS[name] ?? {
    label: name.replaceAll("_", " "),
    unit: "",
    digits: 1,
  };
  return CELSIUS_METRICS.has(name)
    ? { ...info, unit: temperatureSymbol(unit) }
    : info;
}

/** A metric's reading in the unit {@link metricInfo} reports. */
export function metricValue(
  name: string,
  value: number,
  unit: TemperatureUnit = "C",
): number {
  return CELSIUS_METRICS.has(name) ? toTemperatureUnit(value, unit) : value;
}

export function formatNumber(value: number, digits: number): string {
  return value.toLocaleString(undefined, {
    minimumFractionDigits: digits,
    maximumFractionDigits: digits,
  });
}

/** Finds a numeric field by name across all of an entity's observed traits. */
export function findMetric(
  entity: EntityView | undefined,
  metric: string,
): { value: number; observed: ObservedTrait } | null {
  if (!entity) {
    return null;
  }
  for (const observed of Object.values(entity.observed)) {
    const value = num(observed.value, metric);
    if (value !== null) {
      return { value, observed };
    }
  }
  return null;
}

export function observed(
  entity: EntityView | undefined,
  kind: TraitKind,
): ObservedTrait | undefined {
  return entity?.observed[kind];
}

/** The override currently in effect for one trait, if any. */
export function winningLease(
  entity: EntityView | undefined,
  kind: TraitKind,
): Lease | undefined {
  let best: Lease | undefined;
  for (const lease of entity?.active_leases ?? []) {
    if (lease.trait_kind !== kind) {
      continue;
    }
    if (
      best === undefined ||
      priorityRank(lease.priority) > priorityRank(best.priority) ||
      (lease.priority === best.priority && lease.acquired_at > best.acquired_at)
    ) {
      best = lease;
    }
  }
  return best;
}

const MEDIA_STATES: Record<string, string> = {
  idle: "Idle",
  playing: "Playing",
  paused: "Paused",
  off: "Off",
  buffering: "Buffering",
  unknown: "Unknown",
};

/**
 * A short, human summary of a trait value, e.g. "On" or "812 ppm CO₂".
 * Temperatures show in `unit`.
 */
export function summarizeValue(
  value: Value | undefined,
  unit: TemperatureUnit = "C",
): string {
  if (!value) {
    return "No reading";
  }
  const kind = str(value, "kind");
  switch (kind) {
    case "switchable": {
      return flag(bool(value, "on"), "On", "Off");
    }
    case "dimmable": {
      const pct = num(value, "brightness_pct");
      return pct === null ? "Unknown" : `${Math.round(pct)}%`;
    }
    case "color_temp": {
      const k = num(value, "kelvin");
      return k === null ? "Unknown" : `${k} K`;
    }
    case "color_rgb": {
      return `rgb(${num(value, "r") ?? 0}, ${num(value, "g") ?? 0}, ${num(value, "b") ?? 0})`;
    }
    case "contact_sensor": {
      return flag(bool(value, "open"), "Open", "Closed");
    }
    case "button": {
      const id = str(value, "button_id") ?? "button";
      const press = str(value, "press") ?? "press";
      return `${id}: ${press}`;
    }
    case "binary_sensor": {
      return flag(bool(value, "active"), "Active", "Clear");
    }
    case "media_player": {
      const state = MEDIA_STATES[str(value, "state") ?? "unknown"] ?? "Unknown";
      const title = str(value, "title");
      const volume = num(value, "volume");
      const parts = [title ? `${state}: ${title}` : state];
      if (volume !== null) {
        parts.push(`volume ${Math.round(volume * 100)}%`);
      }
      return parts.join(", ");
    }
    case "climate": {
      const mode = str(value, "mode") ?? "unknown";
      const current = num(value, "current_temp_c");
      const target = num(value, "target_temp_c");
      const parts = [mode.charAt(0).toUpperCase() + mode.slice(1)];
      if (current !== null) {
        parts.push(formatTemperature(current, unit));
      }
      if (target !== null) {
        parts.push(`target ${formatTemperature(target, unit)}`);
      }
      return parts.join(", ");
    }
    case "sensor": {
      const reading = num(value, "value");
      const sensorUnit = str(value, "unit") ?? "";
      if (reading === null) {
        return "Unknown";
      }
      return CELSIUS_UNITS.has(sensorUnit.trim())
        ? formatTemperature(reading, unit)
        : `${formatNumber(reading, 1)} ${sensorUnit}`.trim();
    }
    case "trigger_only":
      return str(value, "action") ?? "Ready";
    case "number": {
      const reading = num(value, "value");
      if (reading === null) {
        return "Unknown";
      }
      return Number.isInteger(reading)
        ? String(reading)
        : Number(reading.toFixed(2)).toString();
    }
    case "select":
      return str(value, "value") ?? "Unknown";
    default: {
      const parts: string[] = [];
      for (const [key, field] of Object.entries(value)) {
        if (key === "kind" || typeof field !== "number") {
          continue;
        }
        const info = metricInfo(key, unit);
        parts.push(
          `${formatNumber(metricValue(key, field, unit), info.digits)} ${info.unit} ${info.label}`
            .replace(/\s+/g, " ")
            .trim(),
        );
      }
      return parts.length > 0 ? parts.join(", ") : "No reading";
    }
  }
}
