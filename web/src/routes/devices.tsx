import { useQuery } from "@tanstack/react-query";
import { getRouteApi } from "@tanstack/react-router";
import { ChevronDown, Search, TriangleAlert, X } from "lucide-react";
import { Collapsible } from "radix-ui";
import { useMemo } from "react";

import { PowerToggle, usePower } from "../components/controls";
import { DeviceLink } from "../components/device-link";
import {
  ConflictPill,
  DeviceIcon,
  MediaKey,
  Readout,
  useNoDrivers,
} from "../components/device-row";
import type { EntityView, TemperatureUnit } from "../lib/api";
import {
  automationConflict,
  deviceKind,
  entityQuality,
  humanize,
  readout,
} from "../lib/devices";
import { entitiesQuery } from "../lib/queries";
import { searchText } from "../lib/search";
import { useTemperatureUnit } from "../lib/units";
import { Button } from "../ui/button";
import { cx } from "../ui/cx";
import { Dot, type DotTone } from "../ui/dot";
import { Empty, ErrorState, Loading } from "../ui/state";

export type DevicesSearch = {
  room?: string;
  tag?: string;
  q?: string;
};

export function validateDevicesSearch(
  search: Record<string, unknown>,
): DevicesSearch {
  return {
    room: searchText(search, "room"),
    tag: searchText(search, "tag"),
    q: searchText(search, "q"),
  };
}

const route = getRouteApi("/devices");

type Attention = { entity: EntityView; tone: DotTone; note: string };

/**
 * Devices that need a look: unreachable, stale, or disagreeing with an
 * automation that targets them. Everything else stays out of the banner.
 */
export function needsAttention(
  all: readonly EntityView[],
  unit: TemperatureUnit,
): Attention[] {
  return all.flatMap((entity): Attention[] => {
    const quality = entityQuality(entity);
    if (quality === "unavailable") {
      return [{ entity, tone: "fault", note: "Unavailable" }];
    }
    if (quality === "stale") {
      return [{ entity, tone: "warn", note: "Stale reading" }];
    }
    const conflict = automationConflict(entity, unit);
    return conflict === null
      ? []
      : [{ entity, tone: "accent", note: conflict }];
  });
}

const QUALITY_DOT: Record<
  ReturnType<typeof entityQuality>,
  { tone: DotTone; label: string } | null
> = {
  ok: null,
  none: null,
  stale: { tone: "warn", label: "Stale reading" },
  unavailable: { tone: "fault", label: "Unavailable" },
};

function DeviceLine({
  entity,
  noDrivers,
  unit,
}: {
  entity: EntityView;
  noDrivers: boolean;
  unit: TemperatureUnit;
}) {
  const switchable = entity.declared_traits.includes("switchable");
  const power = usePower(entity);
  const kind = deviceKind(entity);
  const lit = (kind === "light" || kind === "switch") && power.on;
  const quality = entityQuality(entity);
  const dot = QUALITY_DOT[quality];
  const text = readout(entity, unit);
  const conflict = automationConflict(entity, unit);
  return (
    <li className="relative isolate grid min-h-11 grid-cols-[1rem_minmax(0,1fr)_auto] items-center gap-x-3 px-3 hover:bg-subtle/70 pointer-coarse:min-h-12 md:px-4">
      <DeviceIcon
        entity={entity}
        className={cx("size-4", lit ? "text-lit" : "text-ink-3")}
      />
      <span className="flex min-w-0 items-baseline gap-2.5">
        <DeviceLink
          id={entity.id}
          title={entity.id}
          className="min-w-0 shrink truncate text-[13.5px] font-medium text-ink after:absolute after:inset-0"
        >
          {entity.name}
        </DeviceLink>
        <Readout
          entity={entity}
          text={text}
          empty={noDrivers ? "—" : "No reading"}
          lit={lit}
          className="max-w-56 shrink text-[12.5px]"
        />
      </span>
      <span className="flex min-w-0 items-center gap-2.5">
        <ConflictPill text={conflict} />
        {dot && <Dot tone={dot.tone} size="sm" label={dot.label} />}
        {switchable && quality !== "unavailable" && (
          <span className="relative flex">
            <PowerToggle entity={entity} />
          </span>
        )}
        {kind === "media" && quality !== "unavailable" && (
          <span className="relative flex">
            <MediaKey entity={entity} label={entity.name} />
          </span>
        )}
        {!switchable && kind !== "media" && (
          <span className="hidden w-8 sm:block" aria-hidden />
        )}
      </span>
    </li>
  );
}

/** A compact, collapsible list of what needs a look, above the directory. */
function AttentionBanner({ items }: { items: Attention[] }) {
  if (items.length === 0) {
    return null;
  }
  const faults = items.filter((item) => item.tone === "fault").length;
  const warns = items.filter((item) => item.tone === "warn").length;
  let iconTone = "text-accent";
  if (faults > 0) {
    iconTone = "text-fault";
  } else if (warns > 0) {
    iconTone = "text-warn";
  }
  return (
    <Collapsible.Root className="group/attention rounded-[8px] border border-line bg-surface">
      <Collapsible.Trigger className="flex min-h-10 w-full items-center gap-2.5 rounded-[8px] px-3 text-left hover:bg-subtle/60 md:px-4">
        <TriangleAlert
          className={cx("size-4 shrink-0", iconTone)}
          strokeWidth={1.75}
        />
        <span className="text-[13px] font-semibold text-ink">
          Needs attention
        </span>
        <span className="text-[12.5px] text-ink-3 tabular-nums">
          {items.length} {items.length === 1 ? "device" : "devices"}
        </span>
        <ChevronDown className="ml-auto size-3.5 text-ink-3 transition-transform group-data-[state=open]/attention:rotate-180 motion-reduce:transition-none" />
      </Collapsible.Trigger>
      <Collapsible.Content className="disclose">
        <ul className="grid border-t border-line px-1.5 py-1.5 md:px-2.5">
          {items.map(({ entity, tone, note }) => (
            <li key={entity.id}>
              <DeviceLink
                id={entity.id}
                className="flex h-8 items-center gap-2.5 rounded-[5px] px-1.5 text-[13px] hover:bg-subtle"
              >
                <Dot tone={tone} size="sm" />
                <span className="min-w-0 flex-1 truncate font-medium text-ink">
                  {entity.name}
                </span>
                <span className="shrink-0 text-[12px] text-ink-3">{note}</span>
              </DeviceLink>
            </li>
          ))}
        </ul>
      </Collapsible.Content>
    </Collapsible.Root>
  );
}

function RoomPill({
  active,
  children,
  count,
  onClick,
}: {
  active: boolean;
  children: string;
  count: number;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      aria-pressed={active}
      onClick={onClick}
      className={cx(
        "inline-flex h-6 shrink-0 items-center gap-1.5 rounded-full border px-2.5 text-[12.5px] font-medium pointer-coarse:h-10",
        active
          ? "border-ink bg-ink text-surface"
          : "border-line bg-surface text-ink-2 hover:border-line-strong hover:text-ink",
      )}
    >
      {children}
      <span
        className={cx(
          "tabular-nums",
          active ? "text-surface/70" : "text-ink-3",
        )}
      >
        {count}
      </span>
    </button>
  );
}

/**
 * Every device, grouped by room in one calm column. Picking one opens its
 * inspector as a sheet over the list, which keeps its place and filters.
 */
export function DevicesRoute() {
  const search = route.useSearch();
  const navigate = route.useNavigate();
  const entities = useQuery(entitiesQuery);
  const noDrivers = useNoDrivers();
  const unit = useTemperatureUnit();

  const all = useMemo(() => entities.data?.entities ?? [], [entities.data]);
  const rooms = useMemo(() => entities.data?.rooms ?? {}, [entities.data]);
  const attention = useMemo(() => needsAttention(all, unit), [all, unit]);

  const set = (patch: Partial<DevicesSearch>) =>
    void navigate({
      search: (prev) => ({ ...prev, ...patch }),
      replace: true,
      resetScroll: false,
    });

  const query = search.q?.toLowerCase();
  const scoped = all.filter(
    (entity) =>
      (!search.tag || entity.tags.includes(search.tag)) &&
      (!query ||
        entity.name.toLowerCase().includes(query) ||
        entity.id.toLowerCase().includes(query)),
  );
  const filtered = scoped.filter(
    (entity) => !search.room || entity.room === search.room,
  );

  const roomIds = [
    ...new Set([...Object.keys(rooms), ...all.map((entity) => entity.room)]),
  ].filter((room) => all.some((entity) => entity.room === room));
  const groups = roomIds
    .map((room) => ({
      room,
      members: filtered.filter((entity) => entity.room === room),
    }))
    .filter((group) => group.members.length > 0);
  const filtering =
    search.room !== undefined ||
    search.tag !== undefined ||
    search.q !== undefined;

  return (
    <div className="flex h-full min-h-0 flex-col">
      <header className="shrink-0 border-b border-line bg-bg">
        <div className="mx-auto grid max-w-[880px] gap-2 px-3 pt-2.5 pb-2.5 md:px-4">
          <div className="flex items-center gap-3">
            <h1 className="shrink-0 text-[19px] leading-none font-semibold tracking-[-0.015em] text-ink">
              Devices
            </h1>
            <label className="ml-auto flex h-7 w-full max-w-72 items-center gap-2 rounded-[5px] border border-line bg-surface px-2 focus-within:border-focus pointer-coarse:h-10">
              <Search className="size-3.5 shrink-0 text-ink-3" />
              <span className="sr-only">Search devices</span>
              <input
                type="search"
                value={search.q ?? ""}
                onChange={(event) =>
                  set({ q: event.target.value || undefined })
                }
                placeholder="Search by name or id"
                className="w-full bg-transparent text-[13px] text-ink outline-none placeholder:text-ink-3"
              />
            </label>
          </div>
          <div className="no-scrollbar -mx-3 flex items-center gap-1.5 overflow-x-auto px-3 md:mx-0 md:px-0">
            <RoomPill
              active={search.room === undefined}
              count={scoped.length}
              onClick={() => set({ room: undefined })}
            >
              All rooms
            </RoomPill>
            {roomIds.map((room) => (
              <RoomPill
                key={room}
                active={search.room === room}
                count={scoped.filter((entity) => entity.room === room).length}
                onClick={() =>
                  set({ room: search.room === room ? undefined : room })
                }
              >
                {rooms[room] ?? humanize(room)}
              </RoomPill>
            ))}
            {search.tag !== undefined && (
              <button
                type="button"
                onClick={() => set({ tag: undefined })}
                className="inline-flex h-6 shrink-0 items-center gap-1 rounded-full border border-focus/40 px-2.5 text-[12.5px] font-medium text-focus"
              >
                Tagged {search.tag}
                <X className="size-3" aria-label="Clear tag" />
              </button>
            )}
          </div>
        </div>
      </header>

      <div className="min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto grid max-w-[880px] gap-3 p-3 md:gap-4 md:p-4">
          {entities.isSuccess && <AttentionBanner items={attention} />}
          {entities.isPending && <Loading rows={8} label="Loading devices" />}
          {entities.isError && (
            <ErrorState
              error={entities.error}
              title="Couldn't load devices"
              onRetry={() => void entities.refetch()}
            />
          )}
          {entities.isSuccess && all.length === 0 && (
            <Empty title="No devices in your topology">
              Declare entities in a TOML file under{" "}
              <code className="font-mono text-[12px] text-ink">topology/</code>,
              or adopt one from Discovery in System.
            </Empty>
          )}
          {entities.isSuccess && all.length > 0 && filtered.length === 0 && (
            <Empty
              title="No devices match these filters"
              action={
                filtering && (
                  <Button
                    size="xs"
                    onClick={() => void navigate({ search: {}, replace: true })}
                  >
                    Clear filters
                  </Button>
                )
              }
            />
          )}
          {groups.map(({ room, members }) => (
            <section
              key={room}
              aria-labelledby={`room-${room}`}
              className="overflow-hidden rounded-[8px] border border-line bg-surface"
            >
              <h2
                id={`room-${room}`}
                className="flex h-9 items-center justify-between border-b border-line px-3 text-[13px] font-semibold text-ink md:px-4"
              >
                {rooms[room] ?? humanize(room)}
                <span className="text-[12px] font-normal text-ink-3 tabular-nums">
                  {members.length}
                </span>
              </h2>
              <ul className="divide-y divide-line">
                {members.map((entity) => (
                  <DeviceLine
                    key={entity.id}
                    entity={entity}
                    noDrivers={noDrivers}
                    unit={unit}
                  />
                ))}
              </ul>
            </section>
          ))}
        </div>
      </div>
    </div>
  );
}
