import { Link } from "@tanstack/react-router";
import {
  ChevronRight,
  CircleHelp,
  Pause,
  Play,
  Sparkles,
  Unplug,
} from "lucide-react";
import type { ReactNode } from "react";

import type { DashboardWidget, EntityView } from "../lib/api";
import { useAcquireLease, useActivateScene } from "../lib/mutations";
import { formatRelative, useNow } from "../lib/time";
import {
  findMetric,
  formatNumber,
  metricInfo,
  observed,
  str,
  summarizeValue,
} from "../lib/traits";
import { cx } from "../ui/cx";
import { Key } from "../ui/key";
import { Lamp, type LampTone } from "../ui/lamp";
import {
  BrightnessControl,
  mediaDesired,
  PowerControl,
  usePower,
  VolumeControl,
} from "./controls";

type Entities = ReadonlyMap<string, EntityView>;

/** How many grid columns a widget spans on wide screens. */
export function widgetSpan(type: string): string {
  switch (type) {
    case "dimmer":
    case "metric_card":
    case "media_card":
    case "room_card":
      return "col-span-2";
    default:
      return "col-span-1";
  }
}

function Tile({
  children,
  className,
}: {
  children: ReactNode;
  className?: string;
}) {
  return (
    <div
      className={cx(
        "flex h-full min-h-36 flex-col rounded-[12px] border border-rule bg-plate p-3.5",
        className,
      )}
    >
      {children}
    </div>
  );
}

function TileTitle({
  children,
  entityId,
}: {
  children: ReactNode;
  entityId?: string | null;
}) {
  return (
    <div className="flex items-start justify-between gap-2">
      <h3 className="font-display leading-tight font-semibold">{children}</h3>
      {entityId && (
        <Link
          to="/entities/$id"
          params={{ id: entityId }}
          aria-label="Open entity details"
          className="-m-1 rounded-md p-1 text-ink-3 hover:text-ink"
        >
          <ChevronRight className="size-4" />
        </Link>
      )}
    </div>
  );
}

function Missing({ widget }: { widget: DashboardWidget }) {
  const target = widget.entity_id ?? widget.scene ?? widget.room_id;
  return (
    <Tile className="border-dashed">
      <TileTitle>
        {widget.label ?? widget.title ?? target ?? widget.type}
      </TileTitle>
      <p className="mt-auto flex items-center gap-2 text-sm text-ink-2">
        <Unplug className="size-4 shrink-0" />
        {target
          ? `${target} isn't in the topology.`
          : "This widget has no target."}
      </p>
    </Tile>
  );
}

function SceneButton({ widget }: { widget: DashboardWidget }) {
  const activate = useActivateScene();
  const scene = widget.scene;
  if (!scene) {
    return <Missing widget={widget} />;
  }
  const label = widget.label ?? scene;
  return (
    <button
      type="button"
      disabled={activate.isPending}
      onClick={() => activate.mutate({ sceneId: scene, label })}
      className={cx(
        "cap flex h-full min-h-36 w-full flex-col justify-between rounded-[12px] p-3.5 text-left",
        "active:cap-pressed disabled:opacity-70",
      )}
    >
      <Sparkles
        className={cx(
          "size-5 text-ink-2",
          activate.isPending && "animate-converge",
        )}
      />
      <span>
        <span className="block font-display text-lg leading-tight font-semibold">
          {label}
        </span>
        <span className="text-sm text-ink-2">
          {activate.isPending ? "Activating" : "Activate scene"}
        </span>
      </span>
    </button>
  );
}

function ToggleTile({
  widget,
  entity,
}: {
  widget: DashboardWidget;
  entity: EntityView;
}) {
  const power = usePower(entity);
  const label = widget.label ?? entity.name;
  return (
    <Tile>
      <TileTitle entityId={entity.id}>{label}</TileTitle>
      <div className="mt-auto flex items-end justify-between gap-3">
        <span className="text-sm text-ink-2">
          {summarizeValue(observed(entity, "switchable")?.value)}
          {power.converging && (
            <span className="block text-xs text-ink-3">
              Turning {power.target ? "on" : "off"}
            </span>
          )}
        </span>
        <PowerControl entity={entity} label={label} />
      </div>
    </Tile>
  );
}

function DimmerTile({
  widget,
  entity,
}: {
  widget: DashboardWidget;
  entity: EntityView;
}) {
  const label = widget.label ?? entity.name;
  const switchable = entity.declared_traits.includes("switchable");
  return (
    <Tile>
      <TileTitle entityId={entity.id}>{label}</TileTitle>
      <div className="mt-auto flex items-end gap-4">
        <div className="min-w-0 flex-1">
          <BrightnessControl entity={entity} label={label} />
        </div>
        {switchable && <PowerControl entity={entity} label={label} size="sm" />}
      </div>
    </Tile>
  );
}

function RoomCard({
  widget,
  entities,
}: {
  widget: DashboardWidget;
  entities: Entities;
}) {
  const members = (widget.entity_ids ?? [])
    .map((id) => entities.get(id))
    .filter((entity): entity is EntityView => entity !== undefined);
  const lit = members.filter(
    (entity) => observed(entity, "switchable")?.value.on === true,
  ).length;
  const switchables = members.filter((entity) =>
    entity.declared_traits.includes("switchable"),
  ).length;
  return (
    <Tile>
      <div className="flex items-baseline justify-between gap-2">
        <h3 className="font-display text-lg leading-tight font-semibold">
          {widget.title ?? widget.room_id ?? "Room"}
        </h3>
        {switchables > 0 && (
          <span className="text-sm text-ink-2">
            {lit} of {switchables} on
          </span>
        )}
      </div>
      {members.length === 0 ? (
        <p className="mt-auto text-sm text-ink-2">No entities in this room.</p>
      ) : (
        <ul className="mt-2 grid gap-1">
          {members.map((entity) => (
            <RoomRow key={entity.id} entity={entity} />
          ))}
        </ul>
      )}
    </Tile>
  );
}

function RoomRow({ entity }: { entity: EntityView }) {
  const switchable = entity.declared_traits.includes("switchable");
  const first = Object.values(entity.observed)[0];
  return (
    <li className="flex items-center gap-2.5 rounded-[8px] py-1 pr-1 pl-2 hover:bg-cap/50">
      <Link
        to="/entities/$id"
        params={{ id: entity.id }}
        className="min-w-0 flex-1"
      >
        <span className="block truncate text-[15px] font-medium">
          {entity.name}
        </span>
        <span className="block truncate text-xs text-ink-2">
          {switchable
            ? summarizeValue(observed(entity, "switchable")?.value)
            : summarizeValue(first?.value)}
        </span>
      </Link>
      {switchable ? (
        <PowerControl entity={entity} size="sm" />
      ) : (
        <Lamp tone={first?.quality === "ok" ? "steel" : "off"} size="sm" />
      )}
    </li>
  );
}

function MetricCard({
  widget,
  entity,
}: {
  widget: DashboardWidget;
  entity: EntityView;
}) {
  const now = useNow(30_000);
  const metrics = widget.metrics ?? [];
  const readings = metrics.map((name) => ({
    name,
    info: metricInfo(name),
    reading: findMetric(entity, name),
  }));
  const freshest = readings
    .map((item) => item.reading?.observed.last_reported)
    .filter((value): value is string => value !== undefined)
    .sort()
    .at(-1);
  const stale = readings.some(
    (item) => item.reading && item.reading.observed.quality !== "ok",
  );
  return (
    <Tile>
      <TileTitle entityId={entity.id}>{widget.label ?? entity.name}</TileTitle>
      {metrics.length === 0 ? (
        <p className="mt-auto text-sm text-ink-2">No metrics configured.</p>
      ) : (
        <dl className="well mt-auto grid grid-cols-[repeat(auto-fit,minmax(6.5rem,1fr))] gap-px overflow-hidden rounded-[10px]">
          {readings.map(({ name, info, reading }) => (
            <div key={name} className="bg-well px-3 py-2">
              <dt className="text-xs text-ink-2">{info.label}</dt>
              <dd className="readout text-2xl font-semibold">
                {reading ? formatNumber(reading.value, info.digits) : "–"}
                <span className="ml-1 text-sm font-medium text-ink-2">
                  {info.unit}
                </span>
              </dd>
            </div>
          ))}
        </dl>
      )}
      {freshest && (
        <p
          className={cx(
            "mt-2 flex items-center gap-1.5 text-xs",
            stale ? "text-warn" : "text-ink-3",
          )}
        >
          {stale && <Lamp tone="warn" size="sm" />}
          {stale ? "Stale reading, " : "Updated "}
          {formatRelative(freshest, now)}
        </p>
      )}
    </Tile>
  );
}

function MediaCard({
  widget,
  entity,
}: {
  widget: DashboardWidget;
  entity: EntityView;
}) {
  const acquire = useAcquireLease();
  const value = observed(entity, "media_player")?.value;
  const state = str(value, "state") ?? "unknown";
  const title = str(value, "title");
  const playing = state === "playing";
  const label = widget.label ?? entity.name;
  return (
    <Tile>
      <TileTitle entityId={entity.id}>{label}</TileTitle>
      <div className="mt-2 flex items-center gap-3">
        <Key
          size="icon"
          aria-label={playing ? "Pause" : "Play"}
          disabled={acquire.isPending || !value}
          onClick={() =>
            acquire.mutate({
              entityId: entity.id,
              label,
              desired: mediaDesired(entity, {
                state: playing ? "paused" : "playing",
              }),
              reason: playing
                ? "Paused from the dashboard"
                : "Played from the dashboard",
              quiet: true,
            })
          }
        >
          {playing ? <Pause className="size-4" /> : <Play className="size-4" />}
        </Key>
        <div className="min-w-0">
          <p className="truncate font-medium">{title ?? "Nothing playing"}</p>
          <p className="text-sm text-ink-2 capitalize">{state}</p>
        </div>
      </div>
      <div className="mt-auto pt-2">
        <VolumeControl entity={entity} />
      </div>
    </Tile>
  );
}

function statusTone(entity: EntityView): { tone: LampTone; text: string } {
  const first = Object.values(entity.observed)[0];
  if (!first) {
    return { tone: "off", text: "No reading" };
  }
  if (first.quality === "unavailable") {
    return { tone: "fault", text: "Unavailable" };
  }
  const value = first.value;
  const active =
    value.on === true || value.open === true || value.active === true;
  return {
    tone: active ? "lit" : "ok",
    text: summarizeValue(value),
  };
}

function StatusBadge({
  widget,
  entity,
}: {
  widget: DashboardWidget;
  entity: EntityView;
}) {
  const status = statusTone(entity);
  return (
    <Link
      to="/entities/$id"
      params={{ id: entity.id }}
      className="flex h-full min-h-36 flex-col justify-between rounded-[12px] border border-rule bg-plate p-3.5 hover:border-ink-3"
    >
      <Lamp tone={status.tone} size="lg" />
      <span>
        <span className="block font-display leading-tight font-semibold">
          {widget.label ?? entity.name}
        </span>
        <span className="text-sm text-ink-2">{status.text}</span>
      </span>
    </Link>
  );
}

export function Widget({
  widget,
  entities,
}: {
  widget: DashboardWidget;
  entities: Entities;
}) {
  const entity = widget.entity_id ? entities.get(widget.entity_id) : undefined;
  switch (widget.type) {
    case "scene_button":
      return <SceneButton widget={widget} />;
    case "room_card":
      return <RoomCard widget={widget} entities={entities} />;
    case "toggle":
      return entity ? (
        <ToggleTile widget={widget} entity={entity} />
      ) : (
        <Missing widget={widget} />
      );
    case "dimmer":
      return entity ? (
        <DimmerTile widget={widget} entity={entity} />
      ) : (
        <Missing widget={widget} />
      );
    case "metric_card":
      return entity ? (
        <MetricCard widget={widget} entity={entity} />
      ) : (
        <Missing widget={widget} />
      );
    case "media_card":
      return entity ? (
        <MediaCard widget={widget} entity={entity} />
      ) : (
        <Missing widget={widget} />
      );
    case "status_badge":
      return entity ? (
        <StatusBadge widget={widget} entity={entity} />
      ) : (
        <Missing widget={widget} />
      );
    default:
      return (
        <Tile className="border-dashed">
          <TileTitle>{widget.label ?? widget.title ?? widget.type}</TileTitle>
          <p className="mt-auto flex items-center gap-2 text-sm text-ink-2">
            <CircleHelp className="size-4 shrink-0" />
            This console doesn't know how to draw a {widget.type} widget yet.
          </p>
        </Tile>
      );
  }
}
