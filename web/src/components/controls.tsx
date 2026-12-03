import { useState } from "react";

import type { EntityView, LeasePriority } from "../lib/api";
import { powerState } from "../lib/devices";
import { useAcquireLease } from "../lib/mutations";
import {
  bool,
  num,
  observed as observedTrait,
  str,
  strings,
  winningLease,
} from "../lib/traits";
import { Slider } from "../ui/slider";
import { Toggle } from "../ui/toggle";

export type OverrideOptions = {
  priority?: LeasePriority;
  ttlSeconds?: number | null;
  reason?: string;
};

/**
 * Power state for an entity: the switch follows the winning lease (what was
 * commanded); `reported` is what the device says.
 */
export function usePower(entity: EntityView | undefined) {
  return {
    ...powerState(entity),
    lease: winningLease(entity, "switchable"),
  };
}

export function PowerToggle({
  entity,
  label,
  options,
}: {
  entity: EntityView;
  label?: string;
  options?: OverrideOptions;
}) {
  const acquire = useAcquireLease();
  const power = usePower(entity);
  const pending = acquire.isPending;
  const target =
    pending && acquire.variables
      ? (bool(acquire.variables.desired, "on") ?? power.target)
      : power.target;
  const name = label ?? entity.name;
  return (
    <Toggle
      checked={target}
      disabled={pending}
      pending={pending}
      label={`${name} power`}
      onCheckedChange={(on) =>
        acquire.mutate({
          entityId: entity.id,
          label: name,
          desired: { kind: "switchable", on },
          reason:
            options?.reason ??
            `Turned ${on ? "on" : "off"} from the web console`,
          priority: options?.priority,
          ttlSeconds: options?.ttlSeconds,
          quiet: true,
        })
      }
    />
  );
}

/** The brightness the console should show: a drag, the lease, or the device. */
function useLevel(
  reported: number | null,
  commanded: number | null,
  fallback: number,
) {
  const [draft, setDraft] = useState<number | null>(null);
  return {
    value: draft ?? commanded ?? reported ?? fallback,
    setDraft,
    clear: () => setDraft(null),
  };
}

/** A slim brightness slider with its percentage, for rows and inspectors. */
export function BrightnessSlider({
  entity,
  label,
  options,
  dim = false,
  showValue = true,
}: {
  entity: EntityView;
  label?: string;
  options?: OverrideOptions;
  dim?: boolean;
  showValue?: boolean;
}) {
  const acquire = useAcquireLease();
  const reported = num(
    observedTrait(entity, "dimmable")?.value,
    "brightness_pct",
  );
  const commanded = num(
    winningLease(entity, "dimmable")?.desired,
    "brightness_pct",
  );
  const level = useLevel(reported, commanded, 0);
  const name = label ?? entity.name;
  return (
    <div className="flex items-center gap-2.5">
      <Slider
        label={`${name} brightness`}
        value={level.value}
        dim={dim}
        disabled={acquire.isPending}
        onChange={level.setDraft}
        onCommit={(next) => {
          acquire.mutate(
            {
              entityId: entity.id,
              label: name,
              desired: { kind: "dimmable", brightness_pct: next },
              reason: options?.reason ?? "Dimmed from the web console",
              priority: options?.priority,
              ttlSeconds: options?.ttlSeconds,
              quiet: true,
            },
            { onSettled: level.clear },
          );
        }}
      />
      {showValue && (
        <span className="w-9 shrink-0 text-right text-[12.5px] text-ink-2 tabular-nums">
          {Math.round(level.value)}%
        </span>
      )}
    </div>
  );
}

export function ColorTempSlider({
  entity,
  options,
}: {
  entity: EntityView;
  options?: OverrideOptions;
}) {
  const acquire = useAcquireLease();
  const reported = num(observedTrait(entity, "color_temp")?.value, "kelvin");
  const commanded = num(winningLease(entity, "color_temp")?.desired, "kelvin");
  const level = useLevel(reported, commanded, 2700);
  return (
    <div className="flex items-center gap-2.5">
      <Slider
        label={`${entity.name} color temperature`}
        value={level.value}
        min={2000}
        max={6500}
        step={50}
        tone="ink"
        disabled={acquire.isPending}
        onChange={level.setDraft}
        onCommit={(kelvin) => {
          acquire.mutate(
            {
              entityId: entity.id,
              label: entity.name,
              desired: { kind: "color_temp", kelvin: Math.round(kelvin) },
              reason:
                options?.reason ?? "Color temperature set from the web console",
              priority: options?.priority,
              ttlSeconds: options?.ttlSeconds,
              quiet: true,
            },
            { onSettled: level.clear },
          );
        }}
      />
      <span className="w-12 shrink-0 text-right text-[12.5px] text-ink-2 tabular-nums">
        {Math.round(level.value)} K
      </span>
    </div>
  );
}

/** Builds a full media_player value from what the device last reported. */
export function mediaDesired(
  entity: EntityView,
  patch: { state?: string; volume?: number },
): Record<string, unknown> {
  const current = observedTrait(entity, "media_player")?.value;
  return {
    kind: "media_player",
    state: patch.state ?? str(current, "state") ?? "idle",
    volume: patch.volume ?? num(current, "volume"),
    title: str(current, "title"),
    content_id: str(current, "content_id"),
    repeat: str(current, "repeat"),
    group_members: strings(current, "group_members"),
  };
}

export function VolumeSlider({
  entity,
  options,
}: {
  entity: EntityView;
  options?: OverrideOptions;
}) {
  const acquire = useAcquireLease();
  const reported = num(observedTrait(entity, "media_player")?.value, "volume");
  const commanded = num(
    winningLease(entity, "media_player")?.desired,
    "volume",
  );
  const level = useLevel(
    reported === null ? null : Math.round(reported * 100),
    commanded === null ? null : Math.round(commanded * 100),
    0,
  );
  return (
    <div className="flex items-center gap-2.5">
      <Slider
        label={`${entity.name} volume`}
        value={level.value}
        tone="ink"
        disabled={acquire.isPending}
        onChange={level.setDraft}
        onCommit={(next) => {
          acquire.mutate(
            {
              entityId: entity.id,
              label: entity.name,
              desired: mediaDesired(entity, { volume: next / 100 }),
              reason: options?.reason ?? "Volume set from the web console",
              priority: options?.priority,
              ttlSeconds: options?.ttlSeconds,
              quiet: true,
            },
            { onSettled: level.clear },
          );
        }}
      />
      <span className="w-9 shrink-0 text-right text-[12.5px] text-ink-2 tabular-nums">
        {Math.round(level.value)}%
      </span>
    </div>
  );
}
