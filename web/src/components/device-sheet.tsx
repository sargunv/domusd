import { useQuery } from "@tanstack/react-query";
import { Link, useSearch } from "@tanstack/react-router";
import {
  ArrowUpRight,
  Bot,
  ChevronDown,
  Clock,
  Minus,
  Plus,
  Workflow,
  X,
} from "lucide-react";
import { Collapsible, Dialog } from "radix-ui";
import { Fragment, useState, type ReactNode } from "react";

import type { EntityView, TemperatureUnit } from "../lib/api";
import { automationTitle } from "../lib/automations";
import {
  automationConflict,
  automationWant,
  deviceKind,
  entityQuality,
  hasAutomationIntent,
  humanize,
  isLit,
  readout,
} from "../lib/devices";
import { useAcquireLease, useTriggerEntity } from "../lib/mutations";
import { entitiesQuery, explainQuery } from "../lib/queries";
import {
  automationOwners,
  formatScheduleSummary,
  formatScheduleTime,
} from "../lib/schedule";
import { formatRelative, formatTimestamp, useNow } from "../lib/time";
import {
  formatTemperature,
  isTraitKind,
  num,
  observed,
  str,
  summarizeValue,
  traitLabel,
} from "../lib/traits";
import { useTemperatureUnit } from "../lib/units";
import { Badge } from "../ui/badge";
import { Button } from "../ui/button";
import { cx } from "../ui/cx";
import { Dot } from "../ui/dot";
import { Segmented } from "../ui/segmented";
import { Empty, ErrorState, Loading } from "../ui/state";
import { Term } from "../ui/tooltip";
import {
  BrightnessSlider,
  ColorTempSlider,
  NumberSlider,
  PowerToggle,
  SelectControl,
  VolumeSlider,
  type OverrideOptions,
} from "./controls";
import { useDeviceSheet } from "./device-link";
import { DeviceIcon, MediaKey, Readout } from "./device-row";
import { EventLog } from "./events";
import { Arbitration } from "./explain";
import { activeOverride, overrideSummary, ReleaseButton } from "./lease";
import { TraceList } from "./traces";

const QUALITY = {
  ok: { tone: "ok", text: "Fresh" },
  stale: { tone: "warn", text: "Stale" },
  unavailable: { tone: "fault", text: "Unavailable" },
} as const;

const TTLS = [
  { value: "1800", label: "30m" },
  { value: "3600", label: "1h" },
  { value: "7200", label: "2h" },
  { value: "none", label: "Indefinite" },
] as const;

type Ttl = (typeof TTLS)[number]["value"];

/** A small heading inside the sheet, quieter than the device's name. */
function Heading({
  children,
  aside,
}: {
  children: ReactNode;
  aside?: ReactNode;
}) {
  return (
    <div className="flex min-h-7 items-center justify-between gap-3">
      <h3 className="text-[12px] font-semibold tracking-[0.02em] text-ink-3 uppercase">
        {children}
      </h3>
      {aside}
    </div>
  );
}

function Field({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="grid min-h-9 grid-cols-[6.5rem_minmax(0,1fr)] items-start gap-x-3 py-1">
      <span className="pt-1.5 text-[13px] text-ink-2 pointer-coarse:pt-2.5">
        {label}
      </span>
      <div className="flex min-h-7 min-w-0 items-center pointer-coarse:min-h-10">
        {children}
      </div>
    </div>
  );
}

/** Nudges a thermostat's target by half a degree in the household's unit. */
function ClimateStepper({
  entity,
  unit,
  options,
}: {
  entity: EntityView;
  unit: TemperatureUnit;
  options: OverrideOptions;
}) {
  const acquire = useAcquireLease();
  const value = observed(entity, "climate")?.value;
  const target = num(value, "target_temp_c");
  const mode = str(value, "mode") ?? "heat";
  const step = unit === "F" ? 5 / 9 / 2 : 0.5;
  const nudge = (direction: 1 | -1) => {
    if (target === null) {
      return;
    }
    acquire.mutate({
      entityId: entity.id,
      label: entity.name,
      desired: {
        kind: "climate",
        mode,
        current_temp_c: num(value, "current_temp_c"),
        target_temp_c: Math.round((target + direction * step) * 100) / 100,
      },
      reason: options.reason ?? "Target set from the web console",
      ttlSeconds: options.ttlSeconds,
      quiet: true,
    });
  };
  return (
    <span className="inline-flex items-center gap-2">
      <Button
        variant="subtle"
        size="icon"
        aria-label={`Lower ${entity.name} target`}
        disabled={target === null}
        onClick={() => nudge(-1)}
      >
        <Minus className="size-3.5" />
      </Button>
      <span className="min-w-16 text-center text-[13.5px] font-medium text-ink tabular-nums">
        {target === null ? "—" : formatTemperature(target, unit)}
      </span>
      <Button
        variant="subtle"
        size="icon"
        aria-label={`Raise ${entity.name} target`}
        disabled={target === null}
        onClick={() => nudge(1)}
      >
        <Plus className="size-3.5" />
      </Button>
    </span>
  );
}

function formatActionLabel(name: string): string {
  return name
    .replaceAll("_", " ")
    .replace(/\bhdmi\b/gi, "HDMI")
    .replace(/\b\w/g, (ch) => ch.toUpperCase());
}

function TriggerPad({ entity }: { entity: EntityView }) {
  const trigger = useTriggerEntity();
  const actions = entity.trigger_actions ?? [];
  if (actions.length === 0) {
    return (
      <Field label="Trigger">
        <Button
          variant="subtle"
          size="sm"
          disabled={trigger.isPending}
          onClick={() =>
            trigger.mutate({ entityId: entity.id, label: entity.name })
          }
        >
          Trigger
        </Button>
      </Field>
    );
  }
  return (
    <div className="mt-1.5 grid gap-1.5">
      <span className="text-[13px] text-ink-2">Actions</span>
      <div className="flex flex-wrap gap-1.5">
        {actions.map((action) => {
          const label = formatActionLabel(action);
          return (
            <Button
              key={action}
              variant="subtle"
              size="sm"
              disabled={trigger.isPending}
              onClick={() =>
                trigger.mutate({
                  entityId: entity.id,
                  action,
                  label: `${entity.name}: ${label}`,
                })
              }
            >
              {label}
            </Button>
          );
        })}
      </div>
    </div>
  );
}

function Controls({
  entity,
  unit,
  options,
}: {
  entity: EntityView;
  unit: TemperatureUnit;
  options: OverrideOptions;
}) {
  const traits = entity.declared_traits;
  const unavailable = entityQuality(entity) === "unavailable";
  const rows: ReactNode[] = [];
  if (traits.includes("switchable")) {
    rows.push(
      <Field key="power" label="Power">
        <PowerToggle entity={entity} options={options} />
      </Field>,
    );
  }
  if (traits.includes("dimmable")) {
    rows.push(
      <Field key="brightness" label="Brightness">
        <BrightnessSlider
          entity={entity}
          options={options}
          dim={!isLit(entity)}
          presets={[25, 50, 75, 100]}
        />
      </Field>,
    );
  }
  if (traits.includes("color_temp")) {
    rows.push(
      <Field key="kelvin" label="Color temp">
        <ColorTempSlider
          entity={entity}
          options={options}
          presets={[2700, 3500, 5000]}
        />
      </Field>,
    );
  }
  if (traits.includes("media_player")) {
    rows.push(
      <Field key="playback" label="Playback">
        <span className="inline-flex min-w-0 items-center gap-2 text-[13px] text-ink-2">
          <MediaKey entity={entity} label={entity.name} options={options} />
          <span className="min-w-0 truncate">
            {str(observed(entity, "media_player")?.value, "state") ?? "Unknown"}
          </span>
        </span>
      </Field>,
      <Field key="volume" label="Volume">
        <VolumeSlider entity={entity} options={options} />
      </Field>,
    );
  }
  if (traits.includes("climate")) {
    rows.push(
      <Field key="climate" label="Target">
        <ClimateStepper entity={entity} unit={unit} options={options} />
      </Field>,
    );
  }
  if (traits.includes("number")) {
    rows.push(
      <Field key="number" label="Value">
        <NumberSlider entity={entity} options={options} showReset />
      </Field>,
    );
  }
  if (traits.includes("select")) {
    rows.push(
      <Field key="select" label="Selection">
        <SelectControl entity={entity} options={options} showReset />
      </Field>,
    );
  }
  if (traits.includes("trigger_only")) {
    rows.push(<TriggerPad key="trigger_only" entity={entity} />);
  }
  if (rows.length === 0) {
    return null;
  }
  return (
    <section className="grid min-w-0 grid-cols-[minmax(0,1fr)] gap-1">
      <Heading>Controls</Heading>
      {unavailable && (
        <p className="text-[12.5px] text-fault">
          The device isn't reachable, so changes may not land.
        </p>
      )}
      <div className="grid min-w-0 grid-cols-[minmax(0,1fr)]">{rows}</div>
    </section>
  );
}

/** What each automation targeting this device asks for, trait by trait. */
function wantsSummary(entity: EntityView, unit: TemperatureUnit): string[] {
  return Object.keys(entity.automation_wants ?? {}).flatMap((kind) => {
    if (!isTraitKind(kind)) {
      return [];
    }
    const want = automationWant(entity, kind);
    return want === undefined
      ? []
      : [`${traitLabel(kind)} ${summarizeValue(want, unit)}`];
  });
}

function AutomationLink({ name }: { name: string }) {
  return (
    <Link
      to="/automations"
      search={{ automation: name }}
      className="inline-flex items-center gap-0.5 font-medium text-ink underline decoration-line-strong underline-offset-2 hover:text-focus hover:decoration-focus"
    >
      {automationTitle(name)}
      <ArrowUpRight className="size-3.5 shrink-0 text-ink-3" />
    </Link>
  );
}

/**
 * Only for devices an automation targets: which automation owns it, whether
 * the device agrees with it, its next scheduled change (if any), and a
 * one-click Resume auto that clears a person's override.
 */
function AutomationStatus({
  entity,
  unit,
}: {
  entity: EntityView;
  unit: TemperatureUnit;
}) {
  const nowMs = useNow(15_000);
  const nowDate = new Date(nowMs);
  const nextScheduled = entity.next_scheduled ?? null;
  const scheduleReaders = entity.schedule_readers ?? [];
  const scheduleSummary = formatScheduleSummary(
    entity.schedule_upcoming ?? [],
    unit,
    nowDate,
  );
  if (
    !hasAutomationIntent(entity) &&
    nextScheduled === null &&
    scheduleSummary === null
  ) {
    return null;
  }
  if (!hasAutomationIntent(entity) && nextScheduled === null) {
    return (
      <section
        aria-label="Schedule"
        className="grid min-w-0 gap-1 rounded-[8px] border border-line bg-bg px-3 py-2.5"
      >
        <div className="flex items-start gap-2.5">
          <Clock
            className="mt-0.5 size-4 shrink-0 text-ink-3"
            strokeWidth={1.75}
          />
          <div className="grid min-w-0 flex-1 gap-0.5">
            <p className="text-[13.5px] font-semibold [overflow-wrap:anywhere] text-ink">
              Used by{" "}
              {scheduleReaders.map((name, index) => (
                <Fragment key={name}>
                  {index > 0 && ", "}
                  <AutomationLink name={name} />
                </Fragment>
              ))}
            </p>
            <p className="text-[12.5px] text-ink-2 tabular-nums">
              {scheduleSummary}
            </p>
          </div>
        </div>
      </section>
    );
  }
  const conflict = automationConflict(entity, unit);
  const override = activeOverride(entity);
  const wants = wantsSummary(entity, unit);
  const owners = automationOwners(entity);
  const primaryOwner = owners.length === 1 ? owners[0] : undefined;

  let headline: ReactNode = "Following automation";
  if (conflict !== null) {
    headline = override !== undefined ? "Manual override" : conflict;
  } else if (override !== undefined) {
    headline = "Overridden, matches automation";
  } else if (primaryOwner !== undefined) {
    headline = (
      <>
        Following <AutomationLink name={primaryOwner} />
      </>
    );
  } else if (owners.length > 1) {
    headline = "Following automations";
  }

  const showOwnersInWants =
    owners.length > 1 ||
    (primaryOwner !== undefined &&
      (conflict !== null || override !== undefined));

  let wantsPrefix: ReactNode = "Automation wants ";
  if (showOwnersInWants) {
    wantsPrefix = (
      <>
        {owners.map((owner, index) => (
          <Fragment key={owner}>
            {index > 0 && ", "}
            <AutomationLink name={owner} />
          </Fragment>
        ))}{" "}
        {owners.length === 1 ? "wants" : "want"}{" "}
      </>
    );
  } else if (primaryOwner !== undefined) {
    wantsPrefix = "Wants ";
  }

  return (
    <section
      aria-label="Automation"
      className={cx(
        "grid min-w-0 gap-2 rounded-[8px] border px-3 py-2.5",
        conflict === null
          ? "border-line bg-bg"
          : "border-accent/35 bg-accent/6",
      )}
    >
      <div className="flex items-start gap-2.5">
        <Workflow
          className={cx(
            "mt-0.5 size-4 shrink-0",
            conflict === null ? "text-ink-3" : "text-accent",
          )}
          strokeWidth={1.75}
        />
        <div className="grid min-w-0 flex-1 gap-0.5">
          <p className="text-[13.5px] font-semibold [overflow-wrap:anywhere] text-ink">
            {headline}
          </p>
          {wants.length > 0 && (
            <p className="text-[12.5px] [overflow-wrap:anywhere] text-ink-2">
              {wantsPrefix}
              <span className="font-medium text-ink">{wants.join(", ")}</span>
            </p>
          )}
          {nextScheduled !== null && (
            <p className="inline-flex flex-wrap items-center gap-1 text-[12.5px] text-ink-3 tabular-nums">
              <Clock className="size-3 shrink-0" strokeWidth={1.75} />
              <span>Next:</span>
              <span className="font-medium text-ink-2">
                {summarizeValue(nextScheduled.desired, unit)}
              </span>
              <span>·</span>
              <span>
                {formatScheduleTime(nextScheduled.at, nowDate, {
                  includeToday: true,
                })}
              </span>
            </p>
          )}
          {override !== undefined && (
            <p
              className="text-[12.5px] [overflow-wrap:anywhere] text-ink-3"
              title={override.reason || undefined}
            >
              {overrideSummary(override, nowMs)}
            </p>
          )}
        </div>
        {override !== undefined && (
          <ReleaseButton
            lease={override}
            label={entity.name}
            variant={conflict === null ? "subtle" : "primary"}
          />
        )}
      </div>
    </section>
  );
}

function Observed({
  entity,
  unit,
}: {
  entity: EntityView;
  unit: TemperatureUnit;
}) {
  const now = useNow(15_000);
  const kinds = [
    ...new Set([...entity.declared_traits, ...Object.keys(entity.observed)]),
  ];
  if (kinds.length === 0) {
    return null;
  }
  return (
    <section className="min-w-0">
      <Heading>Reported</Heading>
      <dl className="divide-y divide-line">
        {kinds.map((kind) => {
          const obs = entity.observed[kind];
          return (
            <div
              key={kind}
              className="grid grid-cols-[6.5rem_minmax(0,1fr)_auto] items-baseline gap-x-3 py-1.5"
            >
              <dt className="text-[12.5px] text-ink-3">{traitLabel(kind)}</dt>
              <dd
                className="min-w-0 truncate text-[13px] font-medium text-ink tabular-nums"
                title={obs ? summarizeValue(obs.value, unit) : undefined}
              >
                {obs ? summarizeValue(obs.value, unit) : "No reading yet"}
              </dd>
              {obs ? (
                <dd
                  className="flex items-center gap-1.5 text-[11.5px] whitespace-nowrap text-ink-3"
                  title={`${QUALITY[obs.quality].text}. Last reported ${formatTimestamp(obs.last_reported)} by ${obs.source_driver}.`}
                >
                  <Dot tone={QUALITY[obs.quality].tone} size="sm" />
                  {formatRelative(obs.last_changed, now)}
                </dd>
              ) : (
                <dd />
              )}
            </div>
          );
        })}
      </dl>
    </section>
  );
}

function Technical({ entity }: { entity: EntityView }) {
  const [open, setOpen] = useState(false);
  const explain = useQuery({ ...explainQuery(entity.id), enabled: open });
  const auto = hasAutomationIntent(entity);
  return (
    <Collapsible.Root
      open={open}
      onOpenChange={setOpen}
      className="group/tech min-w-0"
    >
      <Collapsible.Trigger className="-mx-1.5 flex h-8 w-[calc(100%+0.75rem)] items-center gap-1.5 rounded-[5px] px-1.5 text-[12px] font-semibold tracking-[0.02em] text-ink-3 uppercase hover:bg-subtle hover:text-ink">
        Technical details
        <ChevronDown className="ml-auto size-3.5 transition-transform group-data-[state=open]/tech:rotate-180 motion-reduce:transition-none" />
      </Collapsible.Trigger>
      <Collapsible.Content className="disclose min-w-0">
        <div className="grid min-w-0 grid-cols-[minmax(0,1fr)] gap-4 pt-2">
          <dl className="grid grid-cols-[6.5rem_minmax(0,1fr)] gap-x-3 gap-y-1 text-[12.5px]">
            <dt className="text-ink-3">Entity id</dt>
            <dd className="min-w-0 font-mono break-all text-ink-2">
              {entity.id}
            </dd>
            <dt className="text-ink-3">Traits</dt>
            <dd className="min-w-0 [overflow-wrap:anywhere] text-ink-2">
              {entity.declared_traits.map(traitLabel).join(", ") || "None"}
            </dd>
            {entity.tags.length > 0 && (
              <>
                <dt className="text-ink-3">Tags</dt>
                <dd className="flex min-w-0 flex-wrap gap-1">
                  {entity.tags.map((tag) => (
                    <Badge key={tag} title={tag} className="max-w-full min-w-0">
                      <span className="truncate">{tag}</span>
                    </Badge>
                  ))}
                </dd>
              </>
            )}
          </dl>
          <div className="min-w-0">
            <Heading>Who's in control</Heading>
            {explain.isPending && <Loading rows={2} />}
            {explain.isError && (
              <ErrorState
                error={explain.error}
                title="Couldn't explain this device"
                onRetry={() => void explain.refetch()}
              />
            )}
            {explain.isSuccess && (
              <Arbitration report={explain.data} auto={auto} />
            )}
          </div>
          <div className="min-w-0">
            <Heading>Recent events</Heading>
            <EventLog entityId={entity.id} limit={12} />
          </div>
          <div className="min-w-0">
            <Heading>Traces</Heading>
            <TraceList entityId={entity.id} limit={5} />
          </div>
        </div>
      </Collapsible.Content>
    </Collapsible.Root>
  );
}

function Duration({
  ttl,
  onChange,
}: {
  ttl: Ttl;
  onChange: (ttl: Ttl) => void;
}) {
  return (
    <Collapsible.Root className="group/duration">
      <Collapsible.Trigger className="-mx-1.5 inline-flex h-7 items-center gap-1.5 rounded-[5px] px-1.5 text-[12.5px] text-ink-2 hover:bg-subtle hover:text-ink">
        <span className="text-ink-3">
          <Term tip="How long manual changes hold before automations resume control of this device.">
            Override for
          </Term>
        </span>
        <span className="font-medium text-ink">
          {TTLS.find((item) => item.value === ttl)?.label}
        </span>
        <ChevronDown className="size-3.5 text-ink-3 transition-transform group-data-[state=open]/duration:rotate-180 motion-reduce:transition-none" />
      </Collapsible.Trigger>
      <Collapsible.Content className="disclose">
        <div className="mt-1.5 grid gap-1.5 rounded-[6px] bg-bg p-2.5">
          <Segmented
            label="Override duration"
            value={ttl}
            onValueChange={onChange}
            options={TTLS}
          />
          <p className="text-[12px] leading-relaxed text-ink-3">
            Changes you make here hold for this long, then the automation takes
            the device back.
          </p>
        </div>
      </Collapsible.Content>
    </Collapsible.Root>
  );
}

function stewardPrompt(entity: EntityView, room: string): string {
  return `Tell me about ${entity.name} (${entity.id}) in ${room}: its current state, who or what is controlling it, and anything unusual in its recent events.`;
}

function SheetBody({ entity, room }: { entity: EntityView; room: string }) {
  const unit = useTemperatureUnit();
  const [ttl, setTtl] = useState<Ttl>("3600");
  const options: OverrideOptions = {
    ttlSeconds: ttl === "none" ? null : Number(ttl),
    reason: "Changed from the web console",
  };
  const quality = entityQuality(entity);
  const kind = deviceKind(entity);
  const lit = isLit(entity);
  const text = readout(entity, unit);
  const auto = hasAutomationIntent(entity);
  return (
    <>
      <header className="flex shrink-0 items-start gap-3 border-b border-line px-4 pt-4 pb-3">
        <span
          className={cx(
            "flex size-9 shrink-0 items-center justify-center rounded-[8px] bg-subtle",
            lit ? "text-lit" : "text-ink-3",
          )}
        >
          <DeviceIcon entity={entity} className="size-[18px]" />
        </span>
        <div className="grid min-w-0 flex-1 gap-0.5">
          <Dialog.Title className="truncate text-[17px] leading-snug font-semibold tracking-[-0.015em] text-ink">
            {entity.name}
          </Dialog.Title>
          <Dialog.Description className="flex flex-wrap items-center gap-x-2 gap-y-1 text-[12.5px] text-ink-3">
            <span>{room}</span>
            {entity.is_virtual && <Badge tone="neutral">Virtual</Badge>}
            {entity.matter_expose && <Badge tone="focus">Matter</Badge>}
            {quality === "stale" && <Badge tone="warn">Stale</Badge>}
            {quality === "unavailable" && (
              <Badge tone="fault">Unavailable</Badge>
            )}
          </Dialog.Description>
        </div>
        <Dialog.Close asChild>
          <Button
            variant="ghost"
            size="icon"
            aria-label="Close"
            className="-mt-0.5 -mr-1.5"
          >
            <X className="size-4" />
          </Button>
        </Dialog.Close>
      </header>

      <div className="grid min-h-0 min-w-0 flex-1 grid-cols-[minmax(0,1fr)] content-start gap-5 overflow-x-hidden overflow-y-auto overscroll-contain px-4 py-4">
        <div className="grid min-w-0 gap-1">
          <span className="text-[12px] text-ink-3">
            {kind === "light" || kind === "switch" ? "Device says" : "Now"}
          </span>
          <Readout
            entity={entity}
            text={text}
            empty="No reading yet"
            lit={lit}
            className="text-[22px] leading-tight font-semibold tracking-[-0.01em]"
          />
        </div>

        <AutomationStatus entity={entity} unit={unit} />

        <Controls entity={entity} unit={unit} options={options} />

        {auto && <Duration ttl={ttl} onChange={setTtl} />}

        <Observed entity={entity} unit={unit} />

        <Technical entity={entity} />
      </div>

      <footer className="flex shrink-0 items-center gap-2 border-t border-line px-4 py-3 pb-[max(0.75rem,env(safe-area-inset-bottom))]">
        <Link
          to="/agent"
          search={{ new: true, prompt: stewardPrompt(entity, room) }}
          className="inline-flex h-8 items-center gap-2 rounded-[5px] border border-line bg-surface px-3 text-[13px] font-medium text-ink hover:border-line-strong hover:bg-subtle pointer-coarse:h-10"
        >
          <Bot className="size-4 text-ink-3" strokeWidth={1.75} />
          Ask Steward about this device
        </Link>
      </footer>
    </>
  );
}

/**
 * The device inspector: a right-hand sheet (full height and width on
 * phones) opened by `?device=<id>` over whatever page is showing, so
 * opening a device never leaves Home or Devices.
 */
export function DeviceSheet() {
  const search: { device?: string } = useSearch({ strict: false });
  const id = search.device;
  const sheet = useDeviceSheet();
  const entities = useQuery({ ...entitiesQuery, enabled: id !== undefined });
  const entity = entities.data?.entities.find((item) => item.id === id);
  const rooms = entities.data?.rooms ?? {};
  const room =
    entity === undefined ? "" : (rooms[entity.room] ?? humanize(entity.room));

  return (
    <Dialog.Root
      open={id !== undefined}
      onOpenChange={(open) => {
        if (!open) {
          sheet.close();
        }
      }}
    >
      <Dialog.Portal>
        <Dialog.Overlay className="sheet-overlay fixed inset-0 z-40 bg-ink/20 dark:bg-black/45" />
        <Dialog.Content className="sheet-content fixed inset-y-0 right-0 z-50 flex w-full flex-col bg-surface shadow-[-12px_0_40px_-16px_rgb(0_0_0/0.35)] outline-none sm:w-[520px] sm:max-w-full sm:border-l sm:border-line">
          {entity !== undefined && (
            <SheetBody key={entity.id} entity={entity} room={room} />
          )}
          {entity === undefined && (
            <>
              <header className="flex shrink-0 items-center gap-3 border-b border-line px-4 py-3">
                <Dialog.Title className="min-w-0 flex-1 truncate text-[15px] font-semibold text-ink">
                  {id ?? "Device"}
                </Dialog.Title>
                <Dialog.Close asChild>
                  <Button variant="ghost" size="icon" aria-label="Close">
                    <X className="size-4" />
                  </Button>
                </Dialog.Close>
              </header>
              <div className="p-4">
                {entities.isPending && (
                  <Loading rows={5} label="Loading device" />
                )}
                {entities.isError && (
                  <ErrorState
                    error={entities.error}
                    title="Couldn't load this device"
                    onRetry={() => void entities.refetch()}
                  />
                )}
                {entities.isSuccess && (
                  <Empty title={`No device called ${id ?? ""}`}>
                    It may have been renamed or removed from the topology.
                  </Empty>
                )}
              </div>
            </>
          )}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
