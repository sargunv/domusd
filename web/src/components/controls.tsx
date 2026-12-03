import { useRef, useState, type ReactNode } from "react";

import type { EntityView } from "../lib/api";
import { inFlight, powerState, powerToggleState } from "../lib/devices";
import { useAcquireLease } from "../lib/mutations";
import { num, observed as observedTrait, str, strings } from "../lib/traits";
import { cx } from "../ui/cx";
import { Slider } from "../ui/slider";
import { Toggle } from "../ui/toggle";
import { Tip } from "../ui/tooltip";

export type OverrideOptions = {
  ttlSeconds?: number | null;
  reason?: string;
};

export const READ_ONLY_HINT =
  "Read-only shadow mode: domusd watches this device but won't switch it.";

/**
 * Power state for an entity: `on` is what the device reports, and `pending`
 * a newer command it hasn't confirmed yet.
 */
export function usePower(entity: EntityView | undefined) {
  return powerState(entity);
}

/**
 * Wraps a control on a read-only device so its tip still opens while the
 * control itself is disabled.
 */
export function ReadOnlyTip({
  entity,
  children,
  className,
}: {
  entity: EntityView;
  children: ReactNode;
  className?: string;
}) {
  if (!entity.read_only) {
    return children;
  }
  return (
    <Tip content={READ_ONLY_HINT}>
      <span className={cx("inline-flex cursor-not-allowed", className)}>
        {children}
      </span>
    </Tip>
  );
}

/**
 * A light or switch's power switch. It is never disabled while a command is
 * on its way: it moves to where you asked at once, pulses until the device
 * confirms, and a second tap sends the opposite straight away. Only
 * read-only (shadow) devices refuse taps.
 */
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
  // The latest tap, held until its request settles and the kernel's view
  // (the override, then the device's report) takes over.
  const [intent, setIntent] = useState<{ on: boolean; seq: number } | null>(
    null,
  );
  const seq = useRef(0);
  const view = powerToggleState(entity, intent?.on ?? null);
  const name = label ?? entity.name;
  return (
    <ReadOnlyTip entity={entity}>
      <Toggle
        checked={view.checked}
        disabled={view.disabled}
        pending={view.reconciling}
        label={`${name} power`}
        onCheckedChange={(on) => {
          seq.current += 1;
          const mine = seq.current;
          setIntent({ on, seq: mine });
          acquire.mutate(
            {
              entityId: entity.id,
              label: name,
              desired: { kind: "switchable", on },
              reason:
                options?.reason ??
                `Turned ${on ? "on" : "off"} from the web console`,
              ttlSeconds: options?.ttlSeconds,
              quiet: true,
            },
            {
              onSettled: () =>
                setIntent((current) =>
                  current?.seq === mine ? null : current,
                ),
            },
          );
        }}
      />
    </ReadOnlyTip>
  );
}

/**
 * Where a slider's thumb sits: a drag in progress, then a command still on
 * its way, then what the device reports.
 */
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
  const commanded = entity.read_only
    ? null
    : num(inFlight(entity, "dimmable")?.desired, "brightness_pct");
  const level = useLevel(reported, commanded, 0);
  const name = label ?? entity.name;
  return (
    <ReadOnlyTip entity={entity} className="w-full">
      <div className="flex w-full items-center gap-2.5">
        <Slider
          label={`${name} brightness`}
          value={level.value}
          dim={dim}
          disabled={entity.read_only}
          onChange={level.setDraft}
          onCommit={(next) => {
            acquire.mutate(
              {
                entityId: entity.id,
                label: name,
                desired: { kind: "dimmable", brightness_pct: next },
                reason: options?.reason ?? "Dimmed from the web console",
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
    </ReadOnlyTip>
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
  const commanded = entity.read_only
    ? null
    : num(inFlight(entity, "color_temp")?.desired, "kelvin");
  const level = useLevel(reported, commanded, 2700);
  return (
    <ReadOnlyTip entity={entity} className="w-full">
      <div className="flex w-full items-center gap-2.5">
        <Slider
          label={`${entity.name} color temperature`}
          value={level.value}
          min={2000}
          max={6500}
          step={50}
          tone="ink"
          disabled={entity.read_only}
          onChange={level.setDraft}
          onCommit={(kelvin) => {
            acquire.mutate(
              {
                entityId: entity.id,
                label: entity.name,
                desired: { kind: "color_temp", kelvin: Math.round(kelvin) },
                reason:
                  options?.reason ??
                  "Color temperature set from the web console",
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
    </ReadOnlyTip>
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
  const commanded = entity.read_only
    ? null
    : num(inFlight(entity, "media_player")?.desired, "volume");
  const level = useLevel(
    reported === null ? null : Math.round(reported * 100),
    commanded === null ? null : Math.round(commanded * 100),
    0,
  );
  return (
    <ReadOnlyTip entity={entity} className="w-full">
      <div className="flex w-full items-center gap-2.5">
        <Slider
          label={`${entity.name} volume`}
          value={level.value}
          tone="ink"
          disabled={entity.read_only}
          onChange={level.setDraft}
          onCommit={(next) => {
            acquire.mutate(
              {
                entityId: entity.id,
                label: entity.name,
                desired: mediaDesired(entity, { volume: next / 100 }),
                reason: options?.reason ?? "Volume set from the web console",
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
    </ReadOnlyTip>
  );
}
