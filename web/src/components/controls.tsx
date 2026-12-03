import { useState } from "react";

import type { EntityView, LeasePriority } from "../lib/api";
import { useAcquireLease } from "../lib/mutations";
import {
  bool,
  num,
  observed as observedTrait,
  str,
  strings,
  winningLease,
} from "../lib/traits";
import { Fader } from "../ui/fader";
import { Lamp } from "../ui/lamp";
import { Rocker } from "../ui/rocker";

export type OverrideOptions = {
  priority?: LeasePriority;
  ttlSeconds?: number | null;
  reason?: string;
};

/**
 * Power state for an entity: the paddle follows the winning lease (what was
 * commanded); the lamp follows what the device reports.
 */
export function usePower(entity: EntityView | undefined) {
  const reported = bool(observedTrait(entity, "switchable")?.value, "on");
  const lease = winningLease(entity, "switchable");
  const commanded = bool(lease?.desired, "on");
  const target = commanded ?? reported ?? false;
  const converging = commanded !== null && commanded !== reported;
  return { reported, target, converging, lease };
}

export function PowerControl({
  entity,
  label,
  size = "md",
  options,
}: {
  entity: EntityView;
  label?: string;
  size?: "sm" | "md";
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
    <div className="flex items-center gap-3">
      <Rocker
        size={size}
        checked={target}
        disabled={pending}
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
      <Lamp
        tone={power.reported ? "lit" : "off"}
        size={size === "md" ? "lg" : "md"}
        pulse={power.converging || pending}
        label={power.reported ? "Reports on" : "Reports off"}
      />
    </div>
  );
}

export function BrightnessControl({
  entity,
  label,
  options,
}: {
  entity: EntityView;
  label?: string;
  options?: OverrideOptions;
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
  const [draft, setDraft] = useState<number | null>(null);
  const value = draft ?? commanded ?? reported ?? 0;
  const name = label ?? entity.name;
  return (
    <div className="grid gap-1">
      <div className="flex items-baseline justify-between">
        <span className="text-sm text-ink-2">Brightness</span>
        <span className="readout text-2xl font-semibold">
          {Math.round(value)}
          <span className="ml-0.5 text-base text-ink-2">%</span>
        </span>
      </div>
      <Fader
        label={`${name} brightness`}
        value={value}
        disabled={acquire.isPending}
        onChange={setDraft}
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
            { onSettled: () => setDraft(null) },
          );
        }}
      />
      {reported !== null &&
        commanded !== null &&
        Math.round(reported) !== Math.round(commanded) && (
          <span className="text-xs text-ink-3">
            Device reports {Math.round(reported)}%
          </span>
        )}
    </div>
  );
}

export function ColorTempControl({
  entity,
  options,
}: {
  entity: EntityView;
  options?: OverrideOptions;
}) {
  const acquire = useAcquireLease();
  const reported = num(observedTrait(entity, "color_temp")?.value, "kelvin");
  const commanded = num(winningLease(entity, "color_temp")?.desired, "kelvin");
  const [draft, setDraft] = useState<number | null>(null);
  const value = draft ?? commanded ?? reported ?? 2700;
  return (
    <div className="grid gap-1">
      <div className="flex items-baseline justify-between">
        <span className="text-sm text-ink-2">Color temperature</span>
        <span className="readout text-2xl font-semibold">
          {Math.round(value)}
          <span className="ml-0.5 text-base text-ink-2">K</span>
        </span>
      </div>
      <Fader
        label={`${entity.name} color temperature`}
        value={value}
        min={2000}
        max={6500}
        step={50}
        tone="signal"
        disabled={acquire.isPending}
        onChange={setDraft}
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
            { onSettled: () => setDraft(null) },
          );
        }}
      />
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

export function VolumeControl({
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
  const [draft, setDraft] = useState<number | null>(null);
  const value = draft ?? Math.round((commanded ?? reported ?? 0) * 100);
  return (
    <div className="grid gap-1">
      <div className="flex items-baseline justify-between">
        <span className="text-sm text-ink-2">Volume</span>
        <span className="readout text-xl font-semibold">
          {value}
          <span className="ml-0.5 text-sm text-ink-2">%</span>
        </span>
      </div>
      <Fader
        label={`${entity.name} volume`}
        value={value}
        tone="signal"
        disabled={acquire.isPending}
        onChange={setDraft}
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
            { onSettled: () => setDraft(null) },
          );
        }}
      />
    </div>
  );
}
