import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import {
  Box,
  CircleDot,
  Clock,
  DoorClosed,
  DoorOpen,
  Footprints,
  Gauge,
  Lightbulb,
  Pause,
  Play,
  Plug,
  SlidersHorizontal,
  Speaker,
  Thermometer,
  Tv,
  Unplug,
  Wind,
  Zap,
} from "lucide-react";
import { useState } from "react";

import type { EntityView } from "../lib/api";
import {
  automationConflict,
  brightness,
  deviceKind,
  entityQuality,
  formatControlNumber,
  pendingTarget,
  readout,
} from "../lib/devices";
import { useAcquireLease } from "../lib/mutations";
import { driversQuery } from "../lib/queries";
import { formatScheduleSummary } from "../lib/schedule";
import { useNow } from "../lib/time";
import { bool, observed, str } from "../lib/traits";
import { useTemperatureUnit } from "../lib/units";
import { Button } from "../ui/button";
import { cx } from "../ui/cx";
import { Dot } from "../ui/dot";
import {
  BrightnessSlider,
  mediaDesired,
  NumberSlider,
  PowerToggle,
  SelectControl,
  usePower,
  type OverrideOptions,
} from "./controls";
import { DeviceLink } from "./device-link";

/**
 * Whether the kernel has no drivers at all, in which case every reading is
 * missing and views show a quiet dash rather than "No reading" on each row.
 */
export function useNoDrivers(): boolean {
  return (
    useQuery({
      ...driversQuery,
      select: (data) => data.drivers.length === 0,
    }).data === true
  );
}

/** The icon for an entity, picked from what it can do. */
export function DeviceIcon({
  entity,
  className,
}: {
  entity: EntityView;
  className?: string;
}) {
  const props = { className, strokeWidth: 1.75, "aria-hidden": true } as const;
  switch (deviceKind(entity)) {
    case "light":
      return <Lightbulb {...props} />;
    case "switch":
      return <Plug {...props} />;
    case "control":
      return <SlidersHorizontal {...props} />;
    case "media":
      return /speaker|sonos|audio/i.test(entity.name) ? (
        <Speaker {...props} />
      ) : (
        <Tv {...props} />
      );
    case "climate":
      return <Thermometer {...props} />;
    case "air":
      return <Wind {...props} />;
    case "contact":
      return bool(observed(entity, "contact_sensor")?.value, "open") ===
        true ? (
        <DoorOpen {...props} />
      ) : (
        <DoorClosed {...props} />
      );
    case "presence":
      return <Footprints {...props} />;
    case "energy":
      return <Zap {...props} />;
    case "sensor":
      return <Gauge {...props} />;
    case "button":
      return <CircleDot {...props} />;
    case "other":
      return <Box {...props} />;
  }
}

export function MediaKey({
  entity,
  label,
  options,
}: {
  entity: EntityView;
  label: string;
  options?: OverrideOptions;
}) {
  const acquire = useAcquireLease();
  const value = observed(entity, "media_player")?.value;
  const playing = str(value, "state") === "playing";
  return (
    <Button
      variant="ghost"
      size="icon"
      aria-label={playing ? `Pause ${label}` : `Play ${label}`}
      disabled={value === undefined}
      onClick={() =>
        acquire.mutate({
          entityId: entity.id,
          label,
          desired: mediaDesired(entity, {
            state: playing ? "paused" : "playing",
          }),
          reason:
            options?.reason ??
            (playing ? "Paused from Home" : "Played from Home"),
          ttlSeconds: options?.ttlSeconds,
          quiet: true,
        })
      }
    >
      {playing ? <Pause className="size-3.5" /> : <Play className="size-3.5" />}
    </Button>
  );
}

/**
 * A device's reading, followed by where it's heading while a command is on
 * its way: "Off → On" with a quiet slate dot. The reading stays the device's
 * own word until it confirms.
 */
export function Readout({
  entity,
  text,
  empty,
  lit,
  className,
}: {
  entity: EntityView;
  text: string | null;
  empty: string;
  lit: boolean;
  className?: string;
}) {
  const pending = pendingTarget(entity);
  return (
    <span
      title={
        pending === null
          ? undefined
          : `Sent. Waiting for the device to confirm ${pending}.`
      }
      className={cx(
        "inline-flex min-w-0 items-center gap-1.5 tabular-nums",
        className,
      )}
    >
      {pending !== null && <Dot tone="steel" size="sm" pulse />}
      <span
        className={cx(
          "min-w-0 truncate",
          readoutTone(entity, text === null, lit),
        )}
      >
        {text ?? empty}
      </span>
      {pending !== null && (
        <span className="shrink-0 whitespace-nowrap text-ink-3">
          <span aria-hidden>→ </span>
          <span className="sr-only">heading to </span>
          {pending}
        </span>
      )}
    </span>
  );
}

export function readoutTone(
  entity: EntityView,
  empty: boolean,
  lit: boolean,
): string {
  if (empty) {
    return "text-ink-3";
  }
  if (lit) {
    return "font-medium text-ink";
  }
  const quality = entityQuality(entity);
  if (quality === "unavailable") {
    return "text-fault";
  }
  if (quality === "stale") {
    return "text-warn";
  }
  if (bool(observed(entity, "contact_sensor")?.value, "open") === true) {
    return "text-warn";
  }
  return "text-ink-2";
}

/**
 * A compact pill saying what the automations targeting a device want when
 * the device disagrees: "Auto wants Off". Nothing renders otherwise.
 */
export function ConflictPill({
  text,
  className,
}: {
  text: string | null;
  className?: string;
}) {
  if (text === null) {
    return null;
  }
  return (
    <span
      title="An automation targets this device and wants something else. Open it to resume auto."
      className={cx(
        "inline-flex h-5 shrink-0 items-center gap-1 rounded-full border border-accent/35 bg-accent/8 px-1.5 text-[11.5px] leading-none font-medium whitespace-nowrap text-accent",
        className,
      )}
    >
      {text}
    </span>
  );
}

/**
 * One device as a dense row: icon, name, live readout and its quickest
 * control. The whole row opens the device's inspector sheet in place; the
 * control sits above that. Lit rows stay on the calm card surface, with
 * amber only on the icon, the switch and the slider. A command on its way
 * shows as a quiet "Off → On" until the device confirms it, and a device
 * an automation disagrees with carries a small "Auto wants Off" pill. With
 * no drivers connected, missing readings show as a quiet dash instead of
 * repeating "No reading" on every row.
 */
function ScheduleCaption({
  summary,
  automation,
}: {
  summary: string;
  automation?: string;
}) {
  const inner = (
    <>
      <Clock className="size-3 shrink-0" strokeWidth={1.75} />
      <span className="truncate">{summary}</span>
    </>
  );
  if (automation !== undefined) {
    return (
      <Link
        to="/automations"
        search={{ automation }}
        className="relative inline-flex min-w-0 items-center gap-1 text-[12px] text-ink-3 tabular-nums hover:text-ink"
      >
        {inner}
      </Link>
    );
  }
  return (
    <span className="inline-flex min-w-0 items-center gap-1 text-[12px] text-ink-3 tabular-nums">
      {inner}
    </span>
  );
}

export function DeviceRow({
  entity,
  label,
  noDrivers = false,
}: {
  entity: EntityView;
  label?: string | null;
  noDrivers?: boolean;
}) {
  const name = label ?? entity.name;
  const kind = deviceKind(entity);
  const switchable = entity.declared_traits.includes("switchable");
  const dimmable = entity.declared_traits.includes("dimmable");
  const isNumber = entity.declared_traits.includes("number");
  const isSelect = entity.declared_traits.includes("select");
  const power = usePower(entity);
  const lit = (kind === "light" || kind === "switch") && power.on;
  const quality = entityQuality(entity);
  const unit = useTemperatureUnit();
  const now = new Date(useNow(30_000));
  const [draftBrightness, setDraftBrightness] = useState<number | null>(null);
  const [draftNumber, setDraftNumber] = useState<number | null>(null);
  const reportedBrightness = brightness(entity);
  const showDimmable = dimmable && lit && quality !== "unavailable";
  const conflict = automationConflict(entity, unit);
  const meterPct = Math.max(0, Math.min(100, reportedBrightness ?? 0));
  const scheduleSummary = formatScheduleSummary(
    entity.schedule_upcoming ?? [],
    unit,
    now,
  );
  const primaryScheduleReader = entity.schedule_readers?.[0];

  if (isNumber) {
    const numberText =
      draftNumber !== null
        ? formatControlNumber(draftNumber, entity.trait_meta?.number?.unit)
        : readout(entity, unit);
    return (
      <li className="relative isolate -mx-2 grid gap-1 rounded-[5px] px-2 py-1.5 transition-colors duration-150 hover:bg-subtle motion-reduce:transition-none">
        <div className="flex items-center gap-2.5">
          <DeviceIcon entity={entity} className="size-4 shrink-0 text-ink-3" />
          <DeviceLink
            id={entity.id}
            className="min-w-0 flex-1 truncate text-[13.5px] font-medium text-ink after:absolute after:inset-0 after:rounded-[5px] hover:underline hover:decoration-line-strong hover:underline-offset-2"
          >
            {name}
          </DeviceLink>
          <ConflictPill text={conflict} />
          <span className="shrink-0 font-mono text-[12.5px] text-ink-2 tabular-nums">
            {numberText ?? (noDrivers ? "—" : "No reading")}
          </span>
        </div>
        <div className="relative pl-6.5">
          <NumberSlider
            entity={entity}
            label={name}
            showValue={false}
            showReset
            onDraftChange={setDraftNumber}
          />
        </div>
        {scheduleSummary !== null && (
          <div className="pl-6.5">
            <ScheduleCaption
              summary={scheduleSummary}
              automation={primaryScheduleReader}
            />
          </div>
        )}
      </li>
    );
  }

  const text =
    showDimmable && draftBrightness !== null
      ? `${Math.round(draftBrightness)}%`
      : readout(entity, unit);

  return (
    <li className="relative isolate -mx-2 rounded-[5px] px-2 transition-colors duration-150 hover:bg-subtle motion-reduce:transition-none">
      <div className="flex h-9 items-center gap-2.5 pointer-coarse:h-11">
        <DeviceIcon
          entity={entity}
          className={cx("size-4 shrink-0", lit ? "text-lit" : "text-ink-3")}
        />
        <DeviceLink
          id={entity.id}
          className="min-w-0 flex-1 truncate text-[13.5px] font-medium text-ink after:absolute after:inset-0 after:rounded-[5px] hover:underline hover:decoration-line-strong hover:underline-offset-2"
        >
          {name}
        </DeviceLink>
        <ConflictPill text={conflict} />
        {showDimmable && (
          <div className="relative hidden w-20 shrink-0 pointer-fine:block sm:w-24">
            <BrightnessSlider
              entity={entity}
              label={name}
              showValue={false}
              onDraftChange={setDraftBrightness}
            />
          </div>
        )}
        {!isSelect && (
          <Readout
            entity={entity}
            text={text}
            empty={noDrivers ? "—" : "No reading"}
            lit={lit}
            className={cx(
              "shrink justify-end text-right text-[12.5px]",
              showDimmable && "min-w-9",
            )}
          />
        )}
        {isSelect && quality !== "unavailable" && (
          <span className="relative flex">
            <SelectControl entity={entity} label={name} showReset />
          </span>
        )}
        {switchable && quality !== "unavailable" && (
          <span className="relative flex">
            <PowerToggle entity={entity} label={name} />
          </span>
        )}
        {kind === "media" && quality !== "unavailable" && (
          <span className="relative flex">
            <MediaKey entity={entity} label={name} />
          </span>
        )}
      </div>
      {scheduleSummary !== null && (
        <div className="pb-1.5 pl-6.5">
          <ScheduleCaption
            summary={scheduleSummary}
            automation={primaryScheduleReader}
          />
        </div>
      )}
      {showDimmable && reportedBrightness !== null && (
        <div
          aria-hidden
          className="pointer-events-none absolute right-2 bottom-0.5 left-8.5 h-0.5 overflow-hidden rounded-full bg-subtle pointer-fine:hidden"
        >
          <div
            className="h-full rounded-full bg-lit transition-[width] duration-150 motion-reduce:transition-none"
            style={{ width: `${meterPct}%` }}
          />
        </div>
      )}
    </li>
  );
}

/** A dashboard row whose target isn't in the topology. */
export function MissingRow({
  label,
  target,
}: {
  label: string;
  target?: string | null;
}) {
  return (
    <li className="-mx-2 flex h-9 items-center gap-2.5 px-2">
      <Unplug className="size-4 shrink-0 text-ink-3" strokeWidth={1.75} />
      <span className="min-w-0 flex-1 truncate text-[13.5px] text-ink-2">
        {label}
      </span>
      <span className="shrink-0 text-[12.5px] text-ink-3">
        {target ? `${target} isn't in the topology` : "No target"}
      </span>
    </li>
  );
}
