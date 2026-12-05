import { RotateCcw } from "lucide-react";
import { useEffect, useRef, useState } from "react";

import type { EntityView } from "../lib/api";
import {
  formatControlNumber,
  hasAutomationIntent,
  inFlight,
  powerState,
  powerToggleState,
} from "../lib/devices";
import { useAcquireLease } from "../lib/mutations";
import { num, observed as observedTrait, str, strings } from "../lib/traits";
import { cx } from "../ui/cx";
import { Select } from "../ui/select";
import { Slider } from "../ui/slider";
import { Toggle } from "../ui/toggle";
import { Tip } from "../ui/tooltip";

export type OverrideOptions = {
  ttlSeconds?: number | null;
  reason?: string;
};

/**
 * Power state for an entity: `on` is what the device reports, and `pending`
 * a newer command it hasn't confirmed yet.
 */
export function usePower(entity: EntityView | undefined) {
  return powerState(entity);
}

/**
 * A light or switch's power switch. It is never disabled while a command is
 * on its way: it moves to where you asked at once, pulses until the device
 * confirms, and a second tap sends the opposite straight away.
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
            ttlSeconds: controlTtl(entity, options),
            quiet: true,
          },
          {
            onSettled: () =>
              setIntent((current) => (current?.seq === mine ? null : current)),
          },
        );
      }}
    />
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

function PresetRow({
  presets,
  current,
  tolerance = 0,
  format,
  onPick,
}: {
  presets: readonly number[];
  current: number;
  tolerance?: number;
  format: (value: number) => string;
  onPick: (value: number) => void;
}) {
  return (
    <div className="flex flex-wrap gap-1.5 pt-1">
      {presets.map((preset) => {
        const active = Math.abs(current - preset) <= tolerance;
        return (
          <button
            key={preset}
            type="button"
            aria-pressed={active}
            onClick={() => onPick(preset)}
            className={cx(
              "inline-flex h-7 items-center rounded-[5px] border px-2 text-[12px] font-medium tabular-nums transition-colors disabled:pointer-events-none disabled:opacity-50 pointer-coarse:h-9 pointer-coarse:px-2.5",
              active
                ? "border-ink/60 bg-subtle text-ink"
                : "border-line bg-surface text-ink-2 hover:border-line-strong hover:text-ink",
            )}
          >
            {format(preset)}
          </button>
        );
      })}
    </div>
  );
}

/** A slim brightness slider with its percentage, for rows and inspectors. */
export function BrightnessSlider({
  entity,
  label,
  options,
  dim = false,
  showValue = true,
  presets,
  onDraftChange,
}: {
  entity: EntityView;
  label?: string;
  options?: OverrideOptions;
  dim?: boolean;
  showValue?: boolean;
  presets?: readonly number[];
  onDraftChange?: (value: number | null) => void;
}) {
  const acquire = useAcquireLease();
  const reported = num(
    observedTrait(entity, "dimmable")?.value,
    "brightness_pct",
  );
  const commanded = num(
    inFlight(entity, "dimmable")?.desired,
    "brightness_pct",
  );
  const level = useLevel(reported, commanded, 0);
  const name = label ?? entity.name;
  const onDraftRef = useRef(onDraftChange);
  useEffect(() => {
    onDraftRef.current = onDraftChange;
  });
  useEffect(() => () => onDraftRef.current?.(null), []);
  const commit = (next: number) => {
    acquire.mutate(
      {
        entityId: entity.id,
        label: name,
        desired: { kind: "dimmable", brightness_pct: next },
        reason: options?.reason ?? "Dimmed from the web console",
        ttlSeconds: options?.ttlSeconds,
        quiet: true,
      },
      {
        onSettled: () => {
          level.clear();
          onDraftChange?.(null);
        },
      },
    );
  };
  return (
    <div className="grid w-full gap-1">
      <div className="flex w-full items-center gap-2.5">
        <Slider
          label={`${name} brightness`}
          value={level.value}
          dim={dim}
          onChange={(next) => {
            level.setDraft(next);
            onDraftChange?.(next);
          }}
          onCancel={() => {
            level.clear();
            onDraftChange?.(null);
          }}
          onCommit={commit}
        />
        {showValue && (
          <span className="w-9 shrink-0 text-right text-[12.5px] text-ink-2 tabular-nums">
            {Math.round(level.value)}%
          </span>
        )}
      </div>
      {presets && presets.length > 0 && (
        <PresetRow
          presets={presets}
          current={level.value}
          tolerance={2}
          format={(v) => `${v}%`}
          onPick={(next) => {
            level.setDraft(next);
            onDraftChange?.(next);
            commit(next);
          }}
        />
      )}
    </div>
  );
}

export function ColorTempSlider({
  entity,
  options,
  presets,
}: {
  entity: EntityView;
  options?: OverrideOptions;
  presets?: readonly number[];
}) {
  const acquire = useAcquireLease();
  const reported = num(observedTrait(entity, "color_temp")?.value, "kelvin");
  const commanded = num(inFlight(entity, "color_temp")?.desired, "kelvin");
  const level = useLevel(reported, commanded, 2700);
  const commit = (kelvin: number) => {
    acquire.mutate(
      {
        entityId: entity.id,
        label: entity.name,
        desired: { kind: "color_temp", kelvin: Math.round(kelvin) },
        reason: options?.reason ?? "Color temperature set from the web console",
        ttlSeconds: options?.ttlSeconds,
        quiet: true,
      },
      { onSettled: level.clear },
    );
  };
  return (
    <div className="grid w-full gap-1">
      <div className="flex w-full items-center gap-2.5">
        <Slider
          label={`${entity.name} color temperature`}
          value={level.value}
          min={2000}
          max={6500}
          step={50}
          tone="ink"
          onChange={level.setDraft}
          onCancel={level.clear}
          onCommit={commit}
        />
        <span className="w-12 shrink-0 text-right text-[12.5px] text-ink-2 tabular-nums">
          {Math.round(level.value)} K
        </span>
      </div>
      {presets && presets.length > 0 && (
        <PresetRow
          presets={presets}
          current={level.value}
          tolerance={100}
          format={(v) => `${v} K`}
          onPick={(next) => {
            level.setDraft(next);
            commit(next);
          }}
        />
      )}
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
  const commanded = num(inFlight(entity, "media_player")?.desired, "volume");
  const level = useLevel(
    reported === null ? null : Math.round(reported * 100),
    commanded === null ? null : Math.round(commanded * 100),
    0,
  );
  return (
    <div className="flex w-full items-center gap-2.5">
      <Slider
        label={`${entity.name} volume`}
        value={level.value}
        tone="ink"
        onChange={level.setDraft}
        onCancel={level.clear}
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
  );
}

function controlTtl(
  entity: EntityView,
  options?: OverrideOptions,
): number | null | undefined {
  if (options?.ttlSeconds !== undefined) {
    return options.ttlSeconds;
  }
  if (entity.is_virtual && !hasAutomationIntent(entity)) {
    return 5;
  }
  return undefined;
}

/** Slider control for an entity's `number` trait (e.g. a virtual numeric setting). */
export function NumberSlider({
  entity,
  label,
  options,
  showValue = true,
  showReset = false,
  onDraftChange,
}: {
  entity: EntityView;
  label?: string;
  options?: OverrideOptions;
  showValue?: boolean;
  showReset?: boolean;
  onDraftChange?: (value: number | null) => void;
}) {
  const acquire = useAcquireLease();
  const meta = entity.trait_meta?.number;
  const reported = num(observedTrait(entity, "number")?.value, "value");
  const commanded = num(inFlight(entity, "number")?.desired, "value");
  const defaultVal = typeof meta?.default === "number" ? meta.default : null;
  const min = meta?.min ?? 0;
  const max = meta?.max ?? 100;
  const step = meta?.step ?? 1;
  const level = useLevel(reported, commanded, defaultVal ?? min);
  const name = label ?? entity.name;
  const onDraftRef = useRef(onDraftChange);
  useEffect(() => {
    onDraftRef.current = onDraftChange;
  });
  useEffect(() => () => onDraftRef.current?.(null), []);

  const commit = (next: number, reason?: string) => {
    acquire.mutate(
      {
        entityId: entity.id,
        label: name,
        desired: { kind: "number", value: next },
        reason: reason ?? options?.reason ?? "Changed from the web console",
        ttlSeconds: controlTtl(entity, options),
        quiet: true,
      },
      {
        onSettled: () => {
          level.clear();
          onDraftChange?.(null);
        },
      },
    );
  };

  const canReset =
    showReset &&
    defaultVal !== null &&
    reported !== null &&
    Math.abs(reported - defaultVal) > 1e-6;

  return (
    <div className="flex w-full items-center gap-2">
      <Slider
        label={name}
        value={level.value}
        min={min}
        max={max}
        step={step}
        tone="focus"
        disabled={acquire.isPending}
        onChange={(next) => {
          level.setDraft(next);
          onDraftChange?.(next);
        }}
        onCancel={() => {
          level.clear();
          onDraftChange?.(null);
        }}
        onCommit={(next) => commit(next)}
      />
      {showValue && (
        <span className="shrink-0 font-mono text-[12.5px] text-ink-2 tabular-nums">
          {formatControlNumber(level.value, meta?.unit)}
        </span>
      )}
      {canReset && (
        <Tip
          content={`Reset to default (${formatControlNumber(defaultVal, meta?.unit)})`}
        >
          <button
            type="button"
            aria-label={`Reset ${name} to default`}
            disabled={acquire.isPending}
            onClick={() => commit(defaultVal, "Reset to default")}
            className="inline-flex size-6 shrink-0 items-center justify-center rounded-[4px] text-ink-3 hover:bg-subtle hover:text-ink disabled:opacity-50"
          >
            <RotateCcw className="size-3.5" strokeWidth={1.75} />
          </button>
        </Tip>
      )}
    </div>
  );
}

/** Dropdown control for an entity's `select` trait. */
export function SelectControl({
  entity,
  label,
  options,
  showReset = false,
}: {
  entity: EntityView;
  label?: string;
  options?: OverrideOptions;
  showReset?: boolean;
}) {
  const acquire = useAcquireLease();
  const meta = entity.trait_meta?.select;
  const reported = str(observedTrait(entity, "select")?.value, "value");
  const commanded = str(inFlight(entity, "select")?.desired, "value");
  const defaultVal = typeof meta?.default === "string" ? meta.default : null;
  const current = commanded ?? reported ?? defaultVal ?? "";
  const name = label ?? entity.name;
  const choices = (meta?.options ?? []).map((opt) => ({
    value: opt,
    label: opt,
  }));

  const commit = (next: string, reason?: string) => {
    acquire.mutate({
      entityId: entity.id,
      label: name,
      desired: { kind: "select", value: next },
      reason: reason ?? options?.reason ?? "Changed from the web console",
      ttlSeconds: controlTtl(entity, options),
      quiet: true,
    });
  };

  const canReset =
    showReset &&
    defaultVal !== null &&
    reported !== null &&
    reported !== defaultVal;

  return (
    <span className="inline-flex items-center gap-1.5">
      {canReset && (
        <Tip content={`Reset to default (${defaultVal})`}>
          <button
            type="button"
            aria-label={`Reset ${name} to default`}
            disabled={acquire.isPending}
            onClick={() => commit(defaultVal, "Reset to default")}
            className="inline-flex size-6 shrink-0 items-center justify-center rounded-[4px] text-ink-3 hover:bg-subtle hover:text-ink disabled:opacity-50"
          >
            <RotateCcw className="size-3.5" strokeWidth={1.75} />
          </button>
        </Tip>
      )}
      <Select
        label={name}
        showLabel={false}
        value={current}
        options={choices}
        disabled={acquire.isPending}
        onValueChange={(next) => commit(next)}
      />
    </span>
  );
}
