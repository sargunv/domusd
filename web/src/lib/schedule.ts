import type { EntityView, ScheduledTransition, TemperatureUnit } from "./api";
import { bool, summarizeValue } from "./traits";

const TIME_FMT = new Intl.DateTimeFormat(undefined, {
  hour: "numeric",
  minute: "2-digit",
});

const WEEKDAY_FMT = new Intl.DateTimeFormat(undefined, {
  weekday: "short",
});

function startOfLocalDay(date: Date): number {
  return new Date(
    date.getFullYear(),
    date.getMonth(),
    date.getDate(),
  ).getTime();
}

function dayDiff(target: Date, now: Date): number {
  return Math.round(
    (startOfLocalDay(target) - startOfLocalDay(now)) / 86_400_000,
  );
}

/** Human-friendly local timestamp for an upcoming scheduled transition. */
export function formatScheduleTime(
  iso: string,
  now: Date = new Date(),
  options: { includeToday?: boolean } = {},
): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) {
    return iso;
  }
  const time = TIME_FMT.format(date);
  const diff = dayDiff(date, now);
  if (diff === 0) {
    return options.includeToday ? `Today ${time}` : time;
  }
  if (diff === 1) {
    return `Tomorrow ${time}`;
  }
  return `${WEEKDAY_FMT.format(date)} ${time}`;
}

/**
 * Automation names currently managing or scheduled for this entity (extracted
 * from `auto:<name>` automation leases and `next_scheduled`).
 */
export function automationOwners(entity: EntityView): string[] {
  const names: string[] = [];
  const push = (name: string) => {
    if (name !== "" && !names.includes(name)) {
      names.push(name);
    }
  };
  for (const lease of entity.active_leases) {
    if (lease.priority === "automation" && lease.owner.startsWith("auto:")) {
      push(lease.owner.slice(5));
    }
  }
  if (entity.next_scheduled?.automation) {
    push(entity.next_scheduled.automation);
  }
  return names;
}

function uniformSwitchState(tr: ScheduledTransition): boolean | null {
  if (tr.changes.length === 0) {
    return null;
  }
  let shared: boolean | null = null;
  for (const change of tr.changes) {
    if (change.desired.kind !== "switchable") {
      return null;
    }
    const on = bool(change.desired, "on");
    if (on === null) {
      return null;
    }
    if (shared === null) {
      shared = on;
    } else if (shared !== on) {
      return null;
    }
  }
  return shared;
}

function sameEntitySet(
  a: ScheduledTransition,
  b: ScheduledTransition,
): boolean {
  if (a.changes.length !== b.changes.length) {
    return false;
  }
  const idsA = a.changes.map((c) => c.entity_id).sort();
  const idsB = b.changes.map((c) => c.entity_id).sort();
  return idsA.every((id, index) => id === idsB[index]);
}

/**
 * Compact live schedule readout for a mutable input or overview row.
 * Recognizes paired on/off windows cleanly and falls back to the next
 * transition summary for arbitrary traits.
 */
export function formatScheduleSummary(
  transitions: readonly ScheduledTransition[],
  unit: TemperatureUnit = "C",
  now: Date = new Date(),
): string | null {
  const first = transitions[0];
  if (first === undefined) {
    return null;
  }
  const firstSwitch = uniformSwitchState(first);
  const second = transitions[1];
  if (
    firstSwitch === true &&
    second !== undefined &&
    uniformSwitchState(second) === false &&
    sameEntitySet(first, second)
  ) {
    const start = new Date(first.at);
    const end = new Date(second.at);
    const startLabel = formatScheduleTime(first.at, now, {
      includeToday: true,
    });
    const endLabel =
      dayDiff(start, end) === 0
        ? TIME_FMT.format(end)
        : formatScheduleTime(second.at, now);
    return `${startLabel} – ${endLabel}`;
  }
  if (firstSwitch === false) {
    return `On until ${formatScheduleTime(first.at, now)}`;
  }
  const firstChange = first.changes[0];
  if (firstChange === undefined) {
    return null;
  }
  const value = summarizeValue(firstChange.desired, unit);
  return `Next: ${value} · ${formatScheduleTime(first.at, now)}`;
}

/** Concise description of what one scheduled transition changes. */
export function describeTransition(
  tr: ScheduledTransition,
  byId: ReadonlyMap<string, EntityView>,
  unit: TemperatureUnit = "C",
): string {
  if (tr.changes.length === 0) {
    return "";
  }
  const summaries = tr.changes.map((c) => summarizeValue(c.desired, unit));
  const uniqueValues = [...new Set(summaries)];
  if (uniqueValues.length === 1) {
    const names = tr.changes.map(
      (c) => byId.get(c.entity_id)?.name ?? c.entity_id,
    );
    const target =
      names.length <= 2 ? names.join(", ") : `${names.length} devices`;
    return `${uniqueValues[0]} · ${target}`;
  }
  return tr.changes
    .map((c, index) => {
      const name = byId.get(c.entity_id)?.name ?? c.entity_id;
      return `${name}: ${summaries[index]}`;
    })
    .join(", ");
}
