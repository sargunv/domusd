import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { ArrowRight, Eye, Lightbulb, Sparkles, Unplug } from "lucide-react";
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
import {
  deviceKind,
  entityQuality,
  isControllable,
  isLit,
  readout,
} from "../lib/devices";
import {
  fromPage,
  fromTopology,
  type Chip,
  type Panel,
  type Scene,
  type Strip,
} from "../lib/home";
import { useActivateScene } from "../lib/mutations";
import { dashboardsQuery, driversQuery, entitiesQuery } from "../lib/queries";
import { cx } from "../ui/cx";
import { Dot } from "../ui/dot";
import { Segmented } from "../ui/segmented";
import { Empty, ErrorState } from "../ui/state";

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

function PanelView({ panel, noDrivers }: { panel: Panel; noDrivers: boolean }) {
  const entities = panel.rows.flatMap((row) =>
    row.kind === "entity" ? [row.entity] : [],
  );
  const lit = entities.filter(isLit).length;
  return (
    <section
      aria-label={panel.title}
      className="mb-3 break-inside-avoid rounded-[8px] border border-line bg-surface px-3.5 pt-2.5 pb-2"
    >
      <header className="flex h-8 items-center justify-between gap-2">
        <h2 className="truncate text-[15px] font-semibold tracking-[-0.01em] text-ink">
          {panel.title}
        </h2>
        {lit > 0 ? (
          <span className="flex shrink-0 items-center gap-1.5 text-[12px] font-medium text-ink-2 tabular-nums">
            <Dot tone="lit" size="sm" />
            {lit} on
          </span>
        ) : (
          <span className="shrink-0 text-[12px] text-ink-3 tabular-nums">
            {entities.length} {entities.length === 1 ? "device" : "devices"}
          </span>
        )}
      </header>
      <ul className="mt-0.5 grid gap-px">
        {panel.rows.map((row) =>
          row.kind === "entity" ? (
            <DeviceRow
              key={row.key}
              entity={row.entity}
              label={row.label}
              noDrivers={noDrivers}
            />
          ) : (
            <MissingRow key={row.key} label={row.label} target={row.target} />
          ),
        )}
      </ul>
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
          {strip.rows.map((row) =>
            row.kind === "entity" ? (
              <QuickChip
                key={row.key}
                entity={row.entity}
                label={row.label}
                noDrivers={noDrivers}
                unit={unit}
              />
            ) : (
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
            ),
          )}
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
      <Link
        to="/system"
        className="inline-flex h-7 shrink-0 items-center gap-1 rounded-[5px] border border-line px-2.5 text-[13px] font-medium text-ink hover:border-line-strong hover:bg-subtle pointer-coarse:h-10"
      >
        Open System
        <ArrowRight className="size-3.5" />
      </Link>
    </div>
  );
}

/**
 * One calm line while every controllable device is read-only: the console
 * mirrors the house but won't switch anything yet.
 */
function ShadowBanner() {
  return (
    <div
      role="status"
      className="flex flex-wrap items-center gap-x-3 gap-y-1.5 rounded-[8px] border border-line bg-surface px-3.5 py-2.5"
    >
      <Eye className="size-4 shrink-0 text-steel" strokeWidth={1.75} />
      <p className="min-w-0 flex-1 text-[13px] text-ink-2">
        <span className="font-medium text-ink">Shadow mode (read-only).</span>{" "}
        domusd is watching your devices but won't switch them until you turn off
        a driver's{" "}
        <code className="font-mono text-[12px] text-ink">read_only</code>{" "}
        setting.
      </p>
      <Link
        to="/system"
        className="inline-flex h-7 shrink-0 items-center gap-1 rounded-[5px] border border-line px-2.5 text-[13px] font-medium text-ink hover:border-line-strong hover:bg-subtle pointer-coarse:h-10"
      >
        Drivers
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

export function DashboardRoute() {
  const dashboards = useQuery(dashboardsQuery);
  const entities = useQuery(entitiesQuery);
  const drivers = useQuery(driversQuery);
  const [pageId, setPageId] = useState<string | null>(null);

  const all = useMemo(() => entities.data?.entities ?? [], [entities.data]);
  const byId = useMemo(
    () => new Map(all.map((entity) => [entity.id, entity])),
    [all],
  );
  const rooms = useMemo(() => entities.data?.rooms ?? {}, [entities.data]);
  const unit = entities.data?.temperature_unit ?? "C";
  const pages = dashboards.data?.dashboards ?? [];
  const page = pages.find((item) => item.id === pageId) ?? pages[0];

  const home = useMemo(
    () =>
      page === undefined
        ? fromTopology(all, rooms, unit)
        : fromPage(page, byId, rooms, unit),
    [page, all, byId, rooms, unit],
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
  const controllable = all.filter(isControllable);
  const shadow =
    drivers.isSuccess &&
    drivers.data.drivers.length > 0 &&
    controllable.length > 0 &&
    controllable.every((entity) => entity.read_only);

  return (
    <div className="flex h-full min-h-0 flex-col">
      <header className="flex min-h-14 shrink-0 flex-wrap items-center gap-x-4 gap-y-1.5 border-b border-line bg-bg px-3 py-2.5 md:px-4">
        <div className="no-scrollbar -my-1 flex min-w-full flex-1 items-center gap-1.5 overflow-x-auto py-1 md:min-w-0">
          <h1 className="mr-2 shrink-0 text-[19px] leading-none font-semibold tracking-[-0.015em] text-ink">
            {page?.title ?? "Home"}
          </h1>
          {pages.length > 1 && page !== undefined && (
            <Segmented
              label="Dashboard"
              value={page.id}
              onValueChange={setPageId}
              options={pages.map((item) => ({
                value: item.id,
                label: item.title,
              }))}
              className="mr-1.5"
            />
          )}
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

      <div className="min-h-0 flex-1 overflow-y-auto">
        <div className="grid gap-3 p-3 md:gap-4 md:p-4">
          {noDrivers && <NoDriversBanner />}
          {shadow && <ShadowBanner />}

          {home.strips.length > 0 && (
            <Shortcuts strips={home.strips} noDrivers={noDrivers} unit={unit} />
          )}

          {home.panels.length === 0 && home.strips.length === 0 && (
            <Empty title="Nothing to show yet">
              Declare entities in a TOML file under{" "}
              <code className="font-mono text-[12px] text-ink">topology/</code>,
              or add a Starlark dashboard under{" "}
              <code className="font-mono text-[12px] text-ink">
                dashboards/
              </code>
              , then reload from System.
            </Empty>
          )}

          {home.panels.length > 0 && (
            <div className="-mb-3 columns-1 gap-3 lg:columns-2 2xl:columns-3">
              {home.panels.map((panel) => (
                <PanelView
                  key={panel.key}
                  panel={panel}
                  noDrivers={noDrivers}
                />
              ))}
            </div>
          )}

          {page === undefined && home.panels.length > 0 && (
            <p className="text-[12px] text-ink-3">
              Add a Starlark dashboard to choose which rooms, scenes and
              readings appear.
            </p>
          )}
        </div>
      </div>
    </div>
  );
}
