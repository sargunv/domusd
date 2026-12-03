import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import {
  Box,
  CircleDot,
  DoorClosed,
  DoorOpen,
  Footprints,
  Gauge,
  Lightbulb,
  Pause,
  Play,
  Plug,
  Speaker,
  Thermometer,
  Tv,
  Unplug,
  Wind,
  Zap,
} from "lucide-react";

import type { EntityView } from "../lib/api";
import {
  deviceKind,
  entityQuality,
  pendingTarget,
  readout,
} from "../lib/devices";
import { useAcquireLease } from "../lib/mutations";
import { driversQuery } from "../lib/queries";
import { bool, observed, str } from "../lib/traits";
import { useTemperatureUnit } from "../lib/units";
import { Button } from "../ui/button";
import { cx } from "../ui/cx";
import { Dot } from "../ui/dot";
import {
  BrightnessSlider,
  mediaDesired,
  PowerToggle,
  ReadOnlyTip,
  usePower,
} from "./controls";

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
}: {
  entity: EntityView;
  label: string;
}) {
  const acquire = useAcquireLease();
  const value = observed(entity, "media_player")?.value;
  const playing = str(value, "state") === "playing";
  return (
    <ReadOnlyTip entity={entity}>
      <Button
        variant="ghost"
        size="icon"
        aria-label={playing ? `Pause ${label}` : `Play ${label}`}
        disabled={acquire.isPending || value === undefined || entity.read_only}
        onClick={() =>
          acquire.mutate({
            entityId: entity.id,
            label,
            desired: mediaDesired(entity, {
              state: playing ? "paused" : "playing",
            }),
            reason: playing ? "Paused from Home" : "Played from Home",
            quiet: true,
          })
        }
      >
        {playing ? (
          <Pause className="size-3.5" />
        ) : (
          <Play className="size-3.5" />
        )}
      </Button>
    </ReadOnlyTip>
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
 * One device as a dense row: icon, name, live readout and its quickest
 * control. The whole row opens the device; the control sits above that. Lights
 * the device reports as on sit on a warm tint, and lit dimmers carry a
 * brightness slider beneath their name. A command on its way shows as a
 * quiet "Off → On" until the device confirms it. With no drivers connected, missing readings show as a
 * quiet dash instead of repeating "No reading" on every row.
 */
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
  const power = usePower(entity);
  const lit = (kind === "light" || kind === "switch") && power.on;
  const quality = entityQuality(entity);
  const text = readout(entity, useTemperatureUnit());

  return (
    <li
      className={cx(
        "relative -mx-2 rounded-[5px] px-2 transition-colors duration-150 motion-reduce:transition-none",
        lit ? "bg-lit-tint" : "hover:bg-subtle",
      )}
    >
      <div className="flex h-9 items-center gap-2.5 pointer-coarse:h-11">
        <DeviceIcon
          entity={entity}
          className={cx("size-4 shrink-0", lit ? "text-lit" : "text-ink-3")}
        />
        <Link
          to="/entities/$id"
          params={{ id: entity.id }}
          className="min-w-0 flex-1 truncate text-[13.5px] font-medium text-ink after:absolute after:inset-0 after:rounded-[5px] hover:underline hover:decoration-line-strong hover:underline-offset-2"
        >
          {name}
        </Link>
        <Readout
          entity={entity}
          text={text}
          empty={noDrivers ? "—" : "No reading"}
          lit={lit}
          className="shrink justify-end text-right text-[12.5px]"
        />
        {switchable && quality !== "unavailable" && (
          <span className="relative z-10 flex">
            <PowerToggle entity={entity} label={name} />
          </span>
        )}
        {kind === "media" && quality !== "unavailable" && (
          <span className="relative z-10 flex">
            <MediaKey entity={entity} label={name} />
          </span>
        )}
      </div>
      {dimmable && lit && quality !== "unavailable" && (
        <div className="relative z-10 -mt-1.5 pb-1.5 pl-6.5 pointer-coarse:-mt-2">
          <BrightnessSlider entity={entity} label={name} showValue={false} />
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
