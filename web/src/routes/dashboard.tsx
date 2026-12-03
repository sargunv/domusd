import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { ArrowRight, Lightbulb, Sparkles, Unplug } from "lucide-react";
import { useMemo, useState } from "react";

import { PowerToggle } from "../components/controls";
import {
  DeviceIcon,
  DeviceRow,
  MediaKey,
  MissingRow,
  readoutTone,
} from "../components/device-row";
import type { DashboardPage, EntityView } from "../lib/api";
import {
  deviceKind,
  entityQuality,
  humanize,
  isLit,
  readout,
} from "../lib/devices";
import { DASHBOARD_TTL_SECONDS, useActivateScene } from "../lib/mutations";
import { dashboardsQuery, driversQuery, entitiesQuery } from "../lib/queries";
import { findMetric, formatNumber, metricInfo } from "../lib/traits";
import { cx } from "../ui/cx";
import { Dot } from "../ui/dot";
import { Segmented } from "../ui/segmented";
import { Empty, ErrorState } from "../ui/state";

type Row =
  | { kind: "entity"; key: string; entity: EntityView; label?: string | null }
  | { kind: "missing"; key: string; label: string; target?: string | null };

type Panel = { key: string; title: string; rows: Row[] };
/** A non-room section's widgets, drawn as a strip of compact tiles. */
type Strip = { key: string; title: string; rows: Row[] };
type Scene = { id: string; label: string };
type Chip = {
  key: string;
  label: string;
  value: string;
  unit: string;
  entityId: string;
  stale: boolean;
};

type Home = {
  scenes: Scene[];
  chips: Chip[];
  strips: Strip[];
  panels: Panel[];
};

const ENTITY_WIDGETS = new Set([
  "toggle",
  "dimmer",
  "media_card",
  "status_badge",
]);

function chipsFor(entity: EntityView, metrics: readonly string[]): Chip[] {
  const chips: Chip[] = [];
  for (const metric of metrics) {
    const found = findMetric(entity, metric);
    if (found === null) {
      continue;
    }
    const info = metricInfo(metric);
    chips.push({
      key: `${entity.id}:${metric}`,
      label: info.label,
      value: formatNumber(found.value, info.digits),
      unit: info.unit,
      entityId: entity.id,
      stale: found.observed.quality !== "ok",
    });
  }
  return chips;
}

function entityRows(
  ids: readonly string[],
  entities: ReadonlyMap<string, EntityView>,
): Row[] {
  return ids.map((id) => {
    const entity = entities.get(id);
    return entity === undefined
      ? { kind: "missing", key: id, label: id, target: id }
      : { kind: "entity", key: id, entity };
  });
}

/** Reads a Starlark dashboard page into scenes, readings and panels of rows. */
function fromPage(
  page: DashboardPage,
  entities: ReadonlyMap<string, EntityView>,
  rooms: Record<string, string>,
): Home {
  const scenes: Scene[] = [];
  const chips: Chip[] = [];
  const strips: Strip[] = [];
  const panels: Panel[] = [];
  page.sections.forEach((section, sectionIndex) => {
    let loose: Strip | undefined;
    section.widgets.forEach((widget, index) => {
      const key = `${sectionIndex}:${index}`;
      const entity = widget.entity_id
        ? entities.get(widget.entity_id)
        : undefined;
      if (widget.type === "scene_button") {
        if (widget.scene) {
          scenes.push({
            id: widget.scene,
            label: widget.label ?? widget.scene,
          });
        }
        return;
      }
      if (widget.type === "metric_card") {
        if (entity !== undefined) {
          chips.push(...chipsFor(entity, widget.metrics ?? []));
        }
        return;
      }
      if (widget.type === "room_card") {
        panels.push({
          key,
          title:
            widget.title ??
            rooms[widget.room_id ?? ""] ??
            (widget.room_id ? humanize(widget.room_id) : "Room"),
          rows: entityRows(widget.entity_ids ?? [], entities),
        });
        return;
      }
      if (loose === undefined) {
        loose = {
          key: `section:${sectionIndex}`,
          title: section.title,
          rows: [],
        };
        strips.push(loose);
      }
      const label = widget.label ?? widget.title ?? null;
      if (!ENTITY_WIDGETS.has(widget.type)) {
        loose.rows.push({
          kind: "missing",
          key,
          label: label ?? widget.type,
          target: `A ${widget.type} widget`,
        });
      } else if (entity === undefined) {
        loose.rows.push({
          kind: "missing",
          key,
          label: label ?? widget.entity_id ?? widget.type,
          target: widget.entity_id,
        });
      } else if (
        !loose.rows.some(
          (row) => row.kind === "entity" && row.entity.id === entity.id,
        )
      ) {
        loose.rows.push({ kind: "entity", key, entity, label });
      }
    });
  });
  return {
    scenes,
    chips,
    strips: strips.filter((strip) => strip.rows.length > 0),
    panels: panels.filter((panel) => panel.rows.length > 0),
  };
}

/** Without a dashboard: one panel per room, with air readings up top. */
function fromTopology(
  all: readonly EntityView[],
  rooms: Record<string, string>,
): Home {
  const byRoom = new Map<string, EntityView[]>();
  for (const entity of all) {
    byRoom.set(entity.room, [...(byRoom.get(entity.room) ?? []), entity]);
  }
  const order = [...Object.keys(rooms), ...byRoom.keys()];
  const panels: Panel[] = [...new Set(order)]
    .filter((room) => byRoom.has(room))
    .map((room) => ({
      key: room,
      title: rooms[room] ?? humanize(room),
      rows: (byRoom.get(room) ?? []).map((entity) => ({
        kind: "entity" as const,
        key: entity.id,
        entity,
      })),
    }));
  const chips = all
    .filter((entity) => deviceKind(entity) === "air")
    .slice(0, 1)
    .flatMap((entity) =>
      chipsFor(entity, ["co2_ppm", "temp_c", "humidity_pct"]),
    );
  return { scenes: [], chips, strips: [], panels };
}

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
    <Link
      to="/entities/$id"
      params={{ id: chip.entityId }}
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
    </Link>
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
 * Shortcuts from the dashboard's non-room sections, as one line of compact
 * chips, so they don't repeat the room panels below at full size.
 */
function Shortcuts({
  strips,
  noDrivers,
}: {
  strips: Strip[];
  noDrivers: boolean;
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
}: {
  entity: EntityView;
  label?: string | null;
  noDrivers: boolean;
}) {
  const name = label ?? entity.name;
  const lit = isLit(entity);
  const text = readout(entity);
  const unavailable = entityQuality(entity) === "unavailable";
  return (
    <div
      className={cx(
        "relative inline-flex h-9 shrink-0 items-center gap-2 rounded-full border pr-1.5 pl-3 text-[13px] pointer-coarse:h-11",
        lit ? "border-lit/35 bg-lit-tint" : "border-line bg-surface",
        !entity.declared_traits.includes("switchable") &&
          deviceKind(entity) !== "media" &&
          "pr-3",
      )}
    >
      <DeviceIcon
        entity={entity}
        className={cx("size-3.5 shrink-0", lit ? "text-lit" : "text-ink-3")}
      />
      <Link
        to="/entities/$id"
        params={{ id: entity.id }}
        className="font-medium whitespace-nowrap text-ink after:absolute after:inset-0 after:rounded-full"
      >
        {name}
      </Link>
      <span
        className={cx(
          "text-[12.5px] whitespace-nowrap tabular-nums",
          readoutTone(entity, text === null, lit),
        )}
      >
        {text ?? (noDrivers ? "—" : "No reading")}
      </span>
      {!unavailable && entity.declared_traits.includes("switchable") && (
        <span className="relative z-10 ml-0.5 flex">
          <PowerToggle entity={entity} label={name} />
        </span>
      )}
      {!unavailable && deviceKind(entity) === "media" && (
        <span className="relative z-10 flex">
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
  const pages = dashboards.data?.dashboards ?? [];
  const page = pages.find((item) => item.id === pageId) ?? pages[0];

  const home = useMemo(
    () =>
      page === undefined
        ? fromTopology(all, rooms)
        : fromPage(page, byId, rooms),
    [page, all, byId, rooms],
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

  return (
    <div className="min-h-full">
      <div className="sticky top-0 z-10 flex min-h-14 flex-wrap items-center gap-x-4 gap-y-1.5 border-b border-line bg-bg/92 px-3 py-2.5 backdrop-blur-sm md:px-4">
        <div className="no-scrollbar -my-1 flex min-w-0 flex-1 items-center gap-1.5 overflow-x-auto py-1">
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
        <div className="no-scrollbar -mx-2 flex max-w-full items-center overflow-x-auto md:mx-0">
          {home.chips.map((chip) => (
            <ReadingChip key={chip.key} chip={chip} />
          ))}
          <LitChip count={litCount} />
        </div>
      </div>

      <div className="grid gap-3 p-3 md:gap-4 md:p-4">
        {noDrivers && <NoDriversBanner />}

        {home.strips.length > 0 && (
          <Shortcuts strips={home.strips} noDrivers={noDrivers} />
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
              <PanelView key={panel.key} panel={panel} noDrivers={noDrivers} />
            ))}
          </div>
        )}

        <p className="text-[12px] text-ink-3">
          Controls here hold a manual override for {DASHBOARD_TTL_SECONDS / 60}{" "}
          minutes, then hand back to your automations.
          {page === undefined &&
            " Add a Starlark dashboard to choose which rooms, scenes and readings appear."}
        </p>
      </div>
    </div>
  );
}
