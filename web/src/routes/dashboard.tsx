import { useQuery } from "@tanstack/react-query";
import { getRouteApi, Link } from "@tanstack/react-router";
import {
  ArrowRight,
  Clock,
  Lightbulb,
  RotateCcw,
  SlidersHorizontal,
  Sparkles,
  Unplug,
} from "lucide-react";
import { Tabs } from "radix-ui";
import { useMemo, useState } from "react";

import { PowerToggle } from "../components/controls";
import { DeviceLink } from "../components/device-link";
import {
  DeviceIcon,
  DeviceRow,
  MediaKey,
  MissingRow,
  Readout,
} from "../components/device-row";
import type { EntityView, TemperatureUnit } from "../lib/api";
import { deviceKind, entityQuality, isLit, readout } from "../lib/devices";
import {
  fromPage,
  fromTopology,
  type Chip,
  type Panel,
  type Row,
  type Scene,
  type Strip,
} from "../lib/home";
import {
  useActivateScene,
  useInvokeAction,
  useResetInput,
  useSetInput,
  useTriggerEntity,
} from "../lib/mutations";
import {
  dashboardsQuery,
  driversQuery,
  entitiesQuery,
  inputsQuery,
} from "../lib/queries";
import { formatScheduleSummary } from "../lib/schedule";
import { useNow } from "../lib/time";
import { buttonStyles } from "../ui/button";
import { cx } from "../ui/cx";
import { Dot } from "../ui/dot";
import { Select } from "../ui/select";
import { Slider } from "../ui/slider";
import { Empty, ErrorState } from "../ui/state";
import { TabBar, TabBarItem } from "../ui/tabs";
import { Toggle } from "../ui/toggle";
import { Tip } from "../ui/tooltip";

function ScenePill({ scene }: { scene: Scene }) {
  const activate = useActivateScene();
  return (
    <button
      type="button"
      disabled={activate.isPending}
      onClick={() => activate.mutate({ sceneId: scene.id, label: scene.label })}
      className={cx(
        "inline-flex h-7 shrink-0 items-center gap-1.5 rounded-full border border-line bg-surface px-3 text-[13px] font-medium text-ink pointer-coarse:h-10",
        "hover:border-line-strong active:bg-subtle disabled:opacity-70",
      )}
    >
      {activate.isPending && <Dot tone="accent" size="sm" pulse />}
      {scene.label}
    </button>
  );
}

function ReadingChip({ chip }: { chip: Chip }) {
  return (
    <DeviceLink
      id={chip.entityId}
      title={chip.stale ? "Stale reading" : undefined}
      className="inline-flex h-7 shrink-0 items-baseline gap-1.5 rounded-[5px] px-2 pt-[5px] text-[13px] hover:bg-subtle"
    >
      <span className="text-ink-3">{chip.label}</span>
      <span
        className={cx(
          "font-semibold tabular-nums",
          chip.stale ? "text-warn" : "text-ink",
        )}
      >
        {chip.value}
      </span>
      {chip.unit && <span className="text-[12px] text-ink-3">{chip.unit}</span>}
    </DeviceLink>
  );
}

function LitChip({ count }: { count: number }) {
  return (
    <span
      className="inline-flex h-7 shrink-0 items-center gap-1.5 px-2 text-[13px]"
      title="Lights and switches that are on"
    >
      <Lightbulb
        className={cx("size-3.5", count > 0 ? "text-lit" : "text-ink-3")}
        strokeWidth={2}
      />
      <span className="font-semibold text-ink tabular-nums">{count}</span>
      <span className="text-ink-3">on</span>
    </span>
  );
}

const GRID_COLS: Record<number, string> = {
  1: "grid-cols-1",
  2: "grid-cols-2",
  3: "grid-cols-2 sm:grid-cols-3",
  4: "grid-cols-2 sm:grid-cols-4",
  5: "grid-cols-3 sm:grid-cols-5",
  6: "grid-cols-3 sm:grid-cols-6",
};

function ActionTile({
  row,
  variant,
}: {
  row: Extract<Row, { kind: "action" }>;
  variant: "grid" | "row" | "chip";
}) {
  const invoke = useInvokeAction();
  const fire = () =>
    invoke.mutate({
      action: row.action,
      args: row.args,
      label: row.label,
    });
  if (variant === "chip") {
    return (
      <button
        type="button"
        disabled={invoke.isPending}
        onClick={fire}
        className={cx(
          "inline-flex h-9 shrink-0 items-center gap-1.5 rounded-full border border-line bg-surface px-3 text-[13px] font-medium text-ink pointer-coarse:h-11",
          "hover:border-line-strong active:bg-subtle disabled:opacity-70",
        )}
      >
        {invoke.isPending && <Dot tone="accent" size="sm" pulse />}
        {row.label}
      </button>
    );
  }
  if (variant === "grid") {
    return (
      <button
        type="button"
        disabled={invoke.isPending}
        onClick={fire}
        className={cx(
          "inline-flex min-h-10 items-center justify-center gap-1.5 rounded-[6px] border border-line bg-bg px-2.5 py-2 text-center text-[13px] leading-tight font-medium text-ink pointer-coarse:min-h-11",
          "transition-colors hover:border-line-strong hover:bg-subtle active:bg-subtle disabled:opacity-65",
        )}
      >
        {invoke.isPending && <Dot tone="accent" size="sm" pulse />}
        <span className="truncate">{row.label}</span>
      </button>
    );
  }
  return (
    <li className="flex min-h-10 items-center justify-between gap-2 py-1">
      <button
        type="button"
        disabled={invoke.isPending}
        onClick={fire}
        className={cx(
          "inline-flex w-full items-center justify-between gap-2 rounded-[6px] border border-line bg-bg px-3 py-1.5 text-[13.5px] font-medium text-ink",
          "hover:border-line-strong hover:bg-subtle disabled:opacity-65",
        )}
      >
        <span className="truncate">{row.label}</span>
        {invoke.isPending && <Dot tone="accent" size="sm" pulse />}
      </button>
    </li>
  );
}

function TriggerTile({
  row,
  variant,
}: {
  row: Extract<Row, { kind: "trigger" }>;
  variant: "grid" | "row" | "chip";
}) {
  const trigger = useTriggerEntity();
  const fire = () =>
    trigger.mutate({
      entityId: row.entityId,
      action: row.action,
      label: row.label,
    });
  if (variant === "chip") {
    return (
      <button
        type="button"
        disabled={trigger.isPending}
        onClick={fire}
        className={cx(
          "inline-flex h-9 shrink-0 items-center gap-1.5 rounded-full border border-line bg-surface px-3 text-[13px] font-medium text-ink pointer-coarse:h-11",
          "hover:border-line-strong active:bg-subtle disabled:opacity-55",
        )}
      >
        {trigger.isPending && <Dot tone="accent" size="sm" pulse />}
        {row.label}
      </button>
    );
  }
  if (variant === "grid") {
    return (
      <button
        type="button"
        disabled={trigger.isPending}
        onClick={fire}
        className={cx(
          "inline-flex min-h-9 items-center justify-center gap-1.5 rounded-[6px] border border-line bg-bg px-2 py-1.5 text-center text-[12.5px] leading-tight font-medium text-ink pointer-coarse:min-h-11",
          "transition-colors hover:border-line-strong hover:bg-subtle active:bg-subtle disabled:opacity-55",
        )}
      >
        {trigger.isPending && <Dot tone="accent" size="sm" pulse />}
        <span className="truncate">{row.label}</span>
      </button>
    );
  }
  return (
    <li className="flex min-h-10 items-center justify-between gap-2 py-1">
      <button
        type="button"
        disabled={trigger.isPending}
        onClick={fire}
        className={cx(
          "inline-flex w-full items-center justify-between gap-2 rounded-[6px] border border-line bg-bg px-3 py-1.5 text-[13.5px] font-medium text-ink",
          "hover:border-line-strong hover:bg-subtle disabled:opacity-55",
        )}
      >
        <span className="truncate">{row.label}</span>
        {trigger.isPending && <Dot tone="accent" size="sm" pulse />}
      </button>
    </li>
  );
}

function formatInputValue(value: number, unit?: string | null): string {
  const num = Number.isInteger(value)
    ? String(value)
    : Number(value.toFixed(2)).toString();
  return unit ? `${num} ${unit}` : num;
}

function InputScheduleReadout({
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
        className="inline-flex min-w-0 items-center gap-1 text-[12px] text-ink-3 tabular-nums hover:text-ink"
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

function InputRow({
  row,
  unit,
}: {
  row: Extract<Row, { kind: "input" }>;
  unit: TemperatureUnit;
}) {
  const { input } = row;
  const label = row.label ?? input.label;
  const setInput = useSetInput();
  const resetInput = useResetInput();
  const [draft, setDraft] = useState<number | null>(null);
  const now = new Date(useNow(30_000));
  const scheduleSummary = formatScheduleSummary(
    input.upcoming ?? [],
    unit,
    now,
  );
  const primaryAutomation = input.automations?.[0];

  const resetButton = input.overridden ? (
    <Tip content={`Reset to default (${String(input.default)})`}>
      <button
        type="button"
        aria-label={`Reset ${label} to default`}
        disabled={resetInput.isPending}
        onClick={() => resetInput.mutate({ key: input.key, label })}
        className="inline-flex size-6 shrink-0 items-center justify-center rounded-[4px] text-ink-3 hover:bg-subtle hover:text-ink disabled:opacity-50"
      >
        <RotateCcw className="size-3.5" strokeWidth={1.75} />
      </button>
    </Tip>
  ) : null;

  if (row.widget === "slider") {
    const current = typeof input.value === "number" ? input.value : 0;
    const shown = draft ?? current;
    const min = input.min ?? 0;
    const max = input.max ?? 100;
    const step = input.step ?? 1;
    return (
      <li className="grid min-h-10 gap-1 py-1.5">
        <div className="flex items-center justify-between gap-2">
          <span className="flex min-w-0 items-center gap-2 text-[13.5px] font-medium text-ink">
            <SlidersHorizontal
              className="size-3.5 shrink-0 text-ink-3"
              strokeWidth={1.75}
            />
            <span className="truncate">{label}</span>
          </span>
          <span className="flex shrink-0 items-center gap-1">
            <span className="font-mono text-[12.5px] text-ink-2 tabular-nums">
              {formatInputValue(shown, input.unit)}
            </span>
            {resetButton}
          </span>
        </div>
        <div className="pl-[22px]">
          <Slider
            label={label}
            value={shown}
            min={min}
            max={max}
            step={step}
            tone="focus"
            disabled={setInput.isPending}
            onChange={(next) => setDraft(next)}
            onCancel={() => setDraft(null)}
            onCommit={(next) => {
              setDraft(null);
              if (next !== current) {
                setInput.mutate({ key: input.key, value: next, label });
              }
            }}
          />
        </div>
        {scheduleSummary !== null && (
          <div className="pl-[22px]">
            <InputScheduleReadout
              summary={scheduleSummary}
              automation={primaryAutomation}
            />
          </div>
        )}
      </li>
    );
  }

  if (row.widget === "toggle") {
    const checked = Boolean(input.value);
    return (
      <li className="grid min-h-10 gap-1 py-1">
        <div className="flex items-center justify-between gap-2">
          <span className="flex min-w-0 items-center gap-2 text-[13.5px] font-medium text-ink">
            <SlidersHorizontal
              className="size-3.5 shrink-0 text-ink-3"
              strokeWidth={1.75}
            />
            <span className="truncate">{label}</span>
          </span>
          <span className="flex shrink-0 items-center gap-2">
            {resetButton}
            <Toggle
              label={label}
              checked={checked}
              tone="focus"
              pending={setInput.isPending}
              onCheckedChange={(next) =>
                setInput.mutate({ key: input.key, value: next, label })
              }
            />
          </span>
        </div>
        {scheduleSummary !== null && (
          <div className="pl-[22px]">
            <InputScheduleReadout
              summary={scheduleSummary}
              automation={primaryAutomation}
            />
          </div>
        )}
      </li>
    );
  }

  const current = typeof input.value === "string" ? input.value : "";
  const options = (input.options ?? []).map((opt) => ({
    value: opt,
    label: opt,
  }));
  return (
    <li className="grid min-h-10 gap-1 py-1">
      <div className="flex items-center justify-between gap-2">
        <span className="flex min-w-0 items-center gap-2 text-[13.5px] font-medium text-ink">
          <SlidersHorizontal
            className="size-3.5 shrink-0 text-ink-3"
            strokeWidth={1.75}
          />
          <span className="truncate">{label}</span>
        </span>
        <span className="flex shrink-0 items-center gap-1.5">
          {resetButton}
          <Select
            label={label}
            showLabel={false}
            value={current}
            options={options}
            disabled={setInput.isPending}
            onValueChange={(next) =>
              setInput.mutate({ key: input.key, value: next, label })
            }
          />
        </span>
      </div>
      {scheduleSummary !== null && (
        <div className="pl-[22px]">
          <InputScheduleReadout
            summary={scheduleSummary}
            automation={primaryAutomation}
          />
        </div>
      )}
    </li>
  );
}

function panelHeaderBadge(
  lit: number,
  entityCount: number,
  buttonCount: number,
) {
  if (lit > 0) {
    return (
      <span className="flex shrink-0 items-center gap-1.5 text-[12px] font-medium text-ink-2 tabular-nums">
        <Dot tone="lit" size="sm" />
        {lit} on
      </span>
    );
  }
  if (entityCount > 0) {
    return (
      <span className="shrink-0 text-[12px] text-ink-3 tabular-nums">
        {entityCount} {entityCount === 1 ? "device" : "devices"}
      </span>
    );
  }
  return (
    <span className="shrink-0 text-[12px] text-ink-3 tabular-nums">
      {buttonCount} {buttonCount === 1 ? "action" : "actions"}
    </span>
  );
}

function PanelView({
  panel,
  noDrivers,
  unit,
}: {
  panel: Panel;
  noDrivers: boolean;
  unit: TemperatureUnit;
}) {
  const entities = panel.rows.flatMap((row) =>
    row.kind === "entity" ? [row.entity] : [],
  );
  const buttons = panel.rows.filter(
    (row) => row.kind === "action" || row.kind === "trigger",
  );
  const lit = entities.filter(isLit).length;
  const isGrid =
    panel.layout === "grid" ||
    (entities.length === 0 &&
      buttons.length > 0 &&
      panel.columns !== undefined);
  const gridCols = GRID_COLS[panel.columns ?? 4] ?? GRID_COLS[4];
  const headerBadge = panelHeaderBadge(lit, entities.length, buttons.length);
  return (
    <section
      aria-label={panel.title}
      className="mb-3 break-inside-avoid rounded-[8px] border border-line bg-surface px-3.5 pt-2.5 pb-3"
    >
      <header className="flex h-8 items-center justify-between gap-2">
        <h2 className="truncate text-[15px] font-semibold tracking-[-0.01em] text-ink">
          {panel.title}
        </h2>
        {headerBadge}
      </header>
      {isGrid ? (
        <div className={cx("mt-1.5 grid gap-1.5", gridCols)}>
          {panel.rows.map((row) => {
            if (row.kind === "action") {
              return <ActionTile key={row.key} row={row} variant="grid" />;
            }
            if (row.kind === "trigger") {
              return <TriggerTile key={row.key} row={row} variant="grid" />;
            }
            if (row.kind === "missing") {
              return (
                <span
                  key={row.key}
                  title={
                    row.target
                      ? `${row.target} isn't in the topology`
                      : undefined
                  }
                  className="inline-flex min-h-9 items-center justify-center gap-1.5 rounded-[6px] border border-dashed border-line px-2 py-1.5 text-[12px] text-ink-3"
                >
                  <Unplug className="size-3.5 shrink-0" strokeWidth={1.75} />
                  <span className="truncate">{row.label}</span>
                </span>
              );
            }
            return null;
          })}
        </div>
      ) : (
        <ul className="mt-0.5 grid gap-px">
          {panel.rows.map((row) => {
            if (row.kind === "entity") {
              return (
                <DeviceRow
                  key={row.key}
                  entity={row.entity}
                  label={row.label}
                  noDrivers={noDrivers}
                />
              );
            }
            if (row.kind === "input") {
              return <InputRow key={row.key} row={row} unit={unit} />;
            }
            if (row.kind === "action") {
              return <ActionTile key={row.key} row={row} variant="row" />;
            }
            if (row.kind === "trigger") {
              return <TriggerTile key={row.key} row={row} variant="row" />;
            }
            return (
              <MissingRow key={row.key} label={row.label} target={row.target} />
            );
          })}
        </ul>
      )}
    </section>
  );
}

/**
 * Sections marked `layout = "strip"`, as one line of compact chips above the
 * cards.
 */
function Shortcuts({
  strips,
  noDrivers,
  unit,
}: {
  strips: Strip[];
  noDrivers: boolean;
  unit: TemperatureUnit;
}) {
  return (
    <div className="no-scrollbar -mx-3 -my-1 flex items-center gap-2 overflow-x-auto px-3 py-1 md:mx-0 md:flex-wrap md:px-0">
      {strips.map((strip) => (
        <section key={strip.key} aria-label={strip.title} className="contents">
          <h2 className="shrink-0 pr-0.5 text-[12px] font-medium text-ink-3 first:pl-0 [&:not(:first-child)]:pl-2">
            {strip.title}
          </h2>
          {strip.rows.map((row) => {
            if (row.kind === "entity") {
              return (
                <QuickChip
                  key={row.key}
                  entity={row.entity}
                  label={row.label}
                  noDrivers={noDrivers}
                  unit={unit}
                />
              );
            }
            if (row.kind === "action") {
              return <ActionTile key={row.key} row={row} variant="chip" />;
            }
            if (row.kind === "trigger") {
              return <TriggerTile key={row.key} row={row} variant="chip" />;
            }
            if (row.kind === "input") {
              return (
                <span
                  key={row.key}
                  className="inline-flex h-9 shrink-0 items-center gap-2 rounded-full border border-line bg-surface px-3 text-[13px] font-medium text-ink"
                >
                  <SlidersHorizontal
                    className="size-3.5 text-ink-3"
                    strokeWidth={1.75}
                  />
                  <span>{row.label ?? row.input.label}</span>
                  <span className="font-mono text-[12px] text-ink-2 tabular-nums">
                    {typeof row.input.value === "number"
                      ? formatInputValue(row.input.value, row.input.unit)
                      : String(row.input.value)}
                  </span>
                </span>
              );
            }
            return (
              <span
                key={row.key}
                title={
                  row.target ? `${row.target} isn't in the topology` : undefined
                }
                className="inline-flex h-9 shrink-0 items-center gap-2 rounded-full border border-dashed border-line px-3 text-[13px] text-ink-3"
              >
                <Unplug className="size-3.5" strokeWidth={1.75} />
                {row.label}
              </span>
            );
          })}
        </section>
      ))}
    </div>
  );
}

function QuickChip({
  entity,
  label,
  noDrivers,
  unit,
}: {
  entity: EntityView;
  label?: string | null;
  noDrivers: boolean;
  unit: TemperatureUnit;
}) {
  const name = label ?? entity.name;
  const lit = isLit(entity);
  const text = readout(entity, unit);
  const unavailable = entityQuality(entity) === "unavailable";
  return (
    <div
      className={cx(
        "relative isolate inline-flex h-9 shrink-0 items-center gap-2 rounded-full border pr-1.5 pl-3 text-[13px] pointer-coarse:h-11",
        "border-line bg-surface",
        !entity.declared_traits.includes("switchable") &&
          deviceKind(entity) !== "media" &&
          "pr-3",
      )}
    >
      <DeviceIcon
        entity={entity}
        className={cx("size-3.5 shrink-0", lit ? "text-lit" : "text-ink-3")}
      />
      <DeviceLink
        id={entity.id}
        className="font-medium whitespace-nowrap text-ink after:absolute after:inset-0 after:rounded-full"
      >
        {name}
      </DeviceLink>
      <Readout
        entity={entity}
        text={text}
        empty={noDrivers ? "—" : "No reading"}
        lit={lit}
        className="text-[12.5px] whitespace-nowrap"
      />
      {!unavailable && entity.declared_traits.includes("switchable") && (
        <span className="relative ml-0.5 flex">
          <PowerToggle entity={entity} label={name} />
        </span>
      )}
      {!unavailable && deviceKind(entity) === "media" && (
        <span className="relative flex">
          <MediaKey entity={entity} label={name} />
        </span>
      )}
    </div>
  );
}

/** One line in place of a "No reading" on every row. */
function NoDriversBanner() {
  return (
    <div
      role="status"
      className="flex flex-wrap items-center gap-x-3 gap-y-1.5 rounded-[8px] border border-line bg-surface px-3.5 py-2.5"
    >
      <Unplug className="size-4 shrink-0 text-ink-3" strokeWidth={1.75} />
      <p className="min-w-0 flex-1 text-[13px] text-ink-2">
        <span className="font-medium text-ink">No drivers connected yet</span>
        {" — "}configure a bridge in System to see live readings.
      </p>
      <Link to="/system" className={buttonStyles({ variant: "default" })}>
        Open System
        <ArrowRight className="size-3.5" />
      </Link>
    </div>
  );
}

function SkeletonHome() {
  return (
    <div role="status" aria-label="Loading your home">
      <div className="h-14 border-b border-line" />
      <div className="columns-1 gap-3 p-3 md:p-4 lg:columns-2 2xl:columns-3">
        {Array.from({ length: 6 }, (_, index) => (
          <div
            key={index}
            className="mb-3 grid break-inside-avoid gap-2 rounded-[8px] border border-line bg-surface p-3.5"
          >
            <div className="skeleton h-4 w-28 rounded-[4px]" />
            <div className="skeleton h-7 rounded-[4px]" />
            <div className="skeleton h-7 rounded-[4px]" />
            <div className="skeleton h-7 rounded-[4px]" />
          </div>
        ))}
      </div>
    </div>
  );
}

export type DashboardSearch = { page?: string };

export function validateDashboardSearch(
  search: Record<string, unknown>,
): DashboardSearch {
  return {
    page:
      typeof search.page === "string" && search.page ? search.page : undefined,
  };
}

const route = getRouteApi("/");

export function DashboardRoute() {
  const search = route.useSearch();
  const navigate = route.useNavigate();
  const dashboards = useQuery(dashboardsQuery);
  const entities = useQuery(entitiesQuery);
  const drivers = useQuery(driversQuery);
  const inputs = useQuery(inputsQuery);

  const all = useMemo(() => entities.data?.entities ?? [], [entities.data]);
  const byId = useMemo(
    () => new Map(all.map((entity) => [entity.id, entity])),
    [all],
  );
  const inputsByKey = useMemo(
    () => new Map((inputs.data?.inputs ?? []).map((item) => [item.key, item])),
    [inputs.data],
  );
  const rooms = useMemo(() => entities.data?.rooms ?? {}, [entities.data]);
  const unit = entities.data?.temperature_unit ?? "C";
  const pages = dashboards.data?.dashboards ?? [];
  const page = pages.find((item) => item.id === search.page) ?? pages[0];

  const home = useMemo(
    () =>
      page === undefined
        ? fromTopology(all, rooms, unit)
        : fromPage(page, byId, rooms, unit, inputsByKey),
    [page, all, byId, rooms, unit, inputsByKey],
  );

  if (dashboards.isPending || entities.isPending) {
    return <SkeletonHome />;
  }
  if (dashboards.isError || entities.isError) {
    return (
      <div className="p-3 md:p-4">
        <ErrorState
          error={dashboards.error ?? entities.error}
          title="Couldn't load your home"
          onRetry={() => {
            void dashboards.refetch();
            void entities.refetch();
          }}
        />
      </div>
    );
  }

  const litCount = all.filter(isLit).length;
  const noDrivers = drivers.isSuccess && drivers.data.drivers.length === 0;
  const multiPage = pages.length > 1 && page !== undefined;
  const hasPageBar = home.scenes.length > 0 || home.chips.length > 0;

  const pageBody = (
    <div className="min-h-0 flex-1 overflow-y-auto">
      {multiPage && hasPageBar && (
        <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-1.5 border-b border-line bg-bg px-3 py-2.5 md:px-4">
          {home.scenes.length > 0 && (
            <div className="no-scrollbar -my-1 flex min-w-0 items-center gap-1.5 overflow-x-auto py-1">
              <Sparkles
                className="mr-0.5 size-3.5 shrink-0 text-ink-3"
                aria-label="Scenes"
              />
              {home.scenes.map((scene) => (
                <ScenePill key={scene.id} scene={scene} />
              ))}
            </div>
          )}
          <div className="-mx-2 flex max-w-full flex-wrap items-center gap-y-0.5 md:mx-0">
            {home.chips.map((chip) => (
              <ReadingChip key={chip.key} chip={chip} />
            ))}
            <LitChip count={litCount} />
          </div>
        </div>
      )}

      <div className="grid gap-3 p-3 md:gap-4 md:p-4">
        {noDrivers && <NoDriversBanner />}

        {home.strips.length > 0 && (
          <Shortcuts strips={home.strips} noDrivers={noDrivers} unit={unit} />
        )}

        {home.panels.length === 0 && home.strips.length === 0 && (
          <Empty title="Nothing to show yet">
            Declare entities in a TOML file under{" "}
            <code className="font-mono text-[12px] text-ink">topology/</code>,
            or add a Starlark dashboard under{" "}
            <code className="font-mono text-[12px] text-ink">dashboards/</code>,
            then reload from System.
          </Empty>
        )}

        {home.panels.length > 0 && (
          <div className="-mb-3 columns-1 gap-3 lg:columns-2 2xl:columns-3">
            {home.panels.map((panel) => (
              <PanelView
                key={panel.key}
                panel={panel}
                noDrivers={noDrivers}
                unit={unit}
              />
            ))}
          </div>
        )}

        {page === undefined && home.panels.length > 0 && (
          <p className="text-[12px] text-ink-3">
            Add a Starlark dashboard to choose which rooms, scenes and readings
            appear.
          </p>
        )}
      </div>
    </div>
  );

  if (multiPage) {
    return (
      <Tabs.Root
        value={page.id}
        onValueChange={(next) => {
          void navigate({
            search: (prev) => ({
              ...prev,
              page: next === pages[0]?.id ? undefined : next,
            }),
            replace: true,
          });
        }}
        className="flex h-full min-h-0 flex-col"
      >
        <TabBar label="Dashboards">
          {pages.map((item) => (
            <TabBarItem key={item.id} value={item.id}>
              {item.title}
            </TabBarItem>
          ))}
        </TabBar>
        {pageBody}
      </Tabs.Root>
    );
  }

  return (
    <div className="flex h-full min-h-0 flex-col">
      <header className="flex min-h-14 shrink-0 flex-wrap items-center gap-x-4 gap-y-1.5 border-b border-line bg-bg px-3 py-2.5 md:px-4">
        <div className="no-scrollbar -my-1 flex min-w-full flex-1 items-center gap-1.5 overflow-x-auto py-1 md:min-w-0">
          <h1 className="mr-2 shrink-0 text-[19px] leading-none font-semibold tracking-[-0.015em] text-ink">
            {page?.title ?? "Home"}
          </h1>
          {home.scenes.length > 0 && (
            <>
              <Sparkles
                className="mr-0.5 ml-1 size-3.5 shrink-0 text-ink-3"
                aria-label="Scenes"
              />
              {home.scenes.map((scene) => (
                <ScenePill key={scene.id} scene={scene} />
              ))}
            </>
          )}
        </div>
        <div className="-mx-2 flex max-w-full flex-wrap items-center gap-y-0.5 md:mx-0">
          {home.chips.map((chip) => (
            <ReadingChip key={chip.key} chip={chip} />
          ))}
          <LitChip count={litCount} />
        </div>
      </header>
      {pageBody}
    </div>
  );
}
