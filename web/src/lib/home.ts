import type { DashboardPage, EntityView, TemperatureUnit } from "./api";
import { deviceKind, humanize } from "./devices";
import { findMetric, formatNumber, metricInfo, metricValue } from "./traits";

/** One line in a panel: a device, or a widget whose target is missing. */
export type Row =
  | { kind: "entity"; key: string; entity: EntityView; label?: string | null }
  | { kind: "missing"; key: string; label: string; target?: string | null };

/** A card in the column grid: a room, or a dashboard section of devices. */
export type Panel = { key: string; title: string; rows: Row[] };
/** A section with `layout = "strip"`, drawn as one line of compact chips. */
export type Strip = { key: string; title: string; rows: Row[] };
export type Scene = { id: string; label: string };
export type Chip = {
  key: string;
  label: string;
  value: string;
  unit: string;
  entityId: string;
  stale: boolean;
};

export type Home = {
  scenes: Scene[];
  chips: Chip[];
  strips: Strip[];
  panels: Panel[];
};

/** Widgets that draw as a device row. */
export const ENTITY_WIDGETS: ReadonlySet<string> = new Set([
  "toggle",
  "dimmer",
  "media_card",
  "climate_card",
  "status_badge",
]);

/**
 * Header readings for an entity's metrics, in the household's unit. A
 * `label` replaces the metric's own name when the card shows one metric.
 */
export function chipsFor(
  entity: EntityView,
  metrics: readonly string[],
  unit: TemperatureUnit,
  options: { label?: string | null; keyPrefix?: string } = {},
): Chip[] {
  const chips: Chip[] = [];
  const custom =
    metrics.length === 1 && options.label ? options.label : undefined;
  for (const metric of metrics) {
    const found = findMetric(entity, metric);
    if (found === null) {
      continue;
    }
    const info = metricInfo(metric, unit);
    chips.push({
      key: `${options.keyPrefix ?? entity.id}:${metric}`,
      label: custom ?? info.label,
      value: formatNumber(metricValue(metric, found.value, unit), info.digits),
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

/**
 * Reads a Starlark dashboard page into the Home view. Scenes and metric
 * cards go to the sticky header; room cards and every section of device
 * widgets become cards in the column grid, in page order. Only a section
 * marked `layout = "strip"` collapses into a line of shortcuts.
 */
export function fromPage(
  page: DashboardPage,
  entities: ReadonlyMap<string, EntityView>,
  rooms: Record<string, string>,
  unit: TemperatureUnit = "C",
): Home {
  const scenes: Scene[] = [];
  const chips: Chip[] = [];
  const strips: Strip[] = [];
  const panels: Panel[] = [];
  page.sections.forEach((section, sectionIndex) => {
    const strip = section.layout === "strip";
    let group: Panel | undefined;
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
          chips.push(
            ...chipsFor(entity, widget.metrics ?? [], unit, {
              label: widget.label,
              keyPrefix: key,
            }),
          );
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
      if (group === undefined) {
        group = {
          key: `section:${sectionIndex}`,
          title: section.title,
          rows: [],
        };
        (strip ? strips : panels).push(group);
      }
      const label = widget.label ?? widget.title ?? null;
      if (!ENTITY_WIDGETS.has(widget.type)) {
        group.rows.push({
          kind: "missing",
          key,
          label: label ?? widget.type,
          target: `A ${widget.type} widget`,
        });
      } else if (entity === undefined) {
        group.rows.push({
          kind: "missing",
          key,
          label: label ?? widget.entity_id ?? widget.type,
          target: widget.entity_id,
        });
      } else if (
        !group.rows.some(
          (row) => row.kind === "entity" && row.entity.id === entity.id,
        )
      ) {
        group.rows.push({ kind: "entity", key, entity, label });
      }
    });
  });
  return {
    scenes,
    chips,
    strips: strips.filter((item) => item.rows.length > 0),
    panels: panels.filter((item) => item.rows.length > 0),
  };
}

/** Without a dashboard: one panel per room, with air readings up top. */
export function fromTopology(
  all: readonly EntityView[],
  rooms: Record<string, string>,
  unit: TemperatureUnit = "C",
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
      chipsFor(entity, ["co2_ppm", "temp_c", "humidity_pct"], unit),
    );
  return { scenes: [], chips, strips: [], panels };
}
