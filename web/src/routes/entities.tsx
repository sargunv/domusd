import { useQuery } from "@tanstack/react-query";
import { getRouteApi, Link, Outlet, useParams } from "@tanstack/react-router";
import { MousePointerClick, Search, X } from "lucide-react";
import { useMemo } from "react";

import { PowerToggle, usePower } from "../components/controls";
import { DeviceIcon, Readout, useNoDrivers } from "../components/device-row";
import { activeOverride } from "../components/lease";
import type { EntityView } from "../lib/api";
import { deviceKind, entityQuality, humanize, readout } from "../lib/devices";
import { entitiesQuery } from "../lib/queries";
import { useTemperatureUnit } from "../lib/units";
import { Button } from "../ui/button";
import { cx } from "../ui/cx";
import { Dot, type DotTone } from "../ui/dot";
import { PriorityBadge, priorityLabel } from "../ui/priority";
import { Segmented } from "../ui/segmented";
import { Empty, ErrorState, Loading } from "../ui/state";

export const STATUSES = ["overridden", "stale", "unavailable"] as const;
export type EntityStatus = (typeof STATUSES)[number];

export type EntitiesSearch = {
  room?: string;
  tag?: string;
  status?: EntityStatus;
  q?: string;
};

function isStatus(value: unknown): value is EntityStatus {
  return STATUSES.some((status) => status === value);
}

export function validateEntitiesSearch(
  search: Record<string, unknown>,
): EntitiesSearch {
  const text = (key: string) => {
    const value = search[key];
    return typeof value === "string" && value !== "" ? value : undefined;
  };
  return {
    room: text("room"),
    tag: text("tag"),
    status: isStatus(search.status) ? search.status : undefined,
    q: text("q"),
  };
}

const route = getRouteApi("/entities");

function matches(entity: EntityView, status: EntityStatus): boolean {
  if (status === "overridden") {
    return entity.active_leases.some((lease) => lease.priority === "manual");
  }
  return entityQuality(entity) === status;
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

function EntityRow({
  entity,
  selected,
  noDrivers,
}: {
  entity: EntityView;
  selected: boolean;
  noDrivers: boolean;
}) {
  const switchable = entity.declared_traits.includes("switchable");
  const power = usePower(entity);
  const kind = deviceKind(entity);
  const lit = (kind === "light" || kind === "switch") && power.on;
  const quality = entityQuality(entity);
  const dot = QUALITY_DOT[quality];
  const override = activeOverride(entity);
  const text = readout(entity, useTemperatureUnit());
  return (
    <li
      className={cx(
        "relative grid h-11 grid-cols-[1rem_minmax(0,1fr)_auto] items-center gap-x-3 border-b border-line px-3 pointer-coarse:h-12 md:px-4",
        selected
          ? "bg-subtle shadow-[inset_2px_0_0_var(--ink)]"
          : "hover:bg-subtle/60",
      )}
    >
      <DeviceIcon
        entity={entity}
        className={cx("size-4", lit ? "text-lit" : "text-ink-3")}
      />
      <span className="flex min-w-0 items-baseline gap-2.5">
        <Link
          to="/entities/$id"
          params={{ id: entity.id }}
          search={(prev) => prev}
          aria-current={selected ? "page" : undefined}
          title={entity.id}
          className="min-w-0 shrink truncate text-[13.5px] font-medium text-ink after:absolute after:inset-0"
        >
          {entity.name}
        </Link>
        <Readout
          entity={entity}
          text={text}
          empty={noDrivers ? "—" : "No reading"}
          lit={lit}
          className="max-w-48 shrink-0 text-[12.5px]"
        />
      </span>
      <span className="flex min-w-0 items-center gap-2.5">
        {override && <PriorityBadge priority={override.priority} />}
        {dot && <Dot tone={dot.tone} size="sm" label={dot.label} />}
        {switchable && quality !== "unavailable" ? (
          <span className="relative z-10 flex">
            <PowerToggle entity={entity} />
          </span>
        ) : (
          <span className="w-8" aria-hidden />
        )}
      </span>
    </li>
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

export function DevicesLayout() {
  const search = route.useSearch();
  const navigate = route.useNavigate();
  const params = useParams({ strict: false });
  const selected = params.id;
  const entities = useQuery(entitiesQuery);
  const noDrivers = useNoDrivers();

  const all = useMemo(() => entities.data?.entities ?? [], [entities.data]);
  const rooms = useMemo(() => entities.data?.rooms ?? {}, [entities.data]);

  const set = (patch: Partial<EntitiesSearch>) =>
    void navigate({ search: (prev) => ({ ...prev, ...patch }), replace: true });

  const query = search.q?.toLowerCase();
  const scoped = all.filter(
    (entity) =>
      (!search.tag || entity.tags.includes(search.tag)) &&
      (!search.status || matches(entity, search.status)) &&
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
    search.status !== undefined ||
    search.q !== undefined;
  const count = (status: EntityStatus) =>
    all.filter((entity) => matches(entity, status)).length;

  return (
    <div className="lg:flex lg:h-full">
      <section
        aria-label="Devices"
        className={cx(
          "min-w-0 lg:flex lg:h-full lg:min-w-[360px] lg:flex-1 lg:flex-col lg:overflow-hidden",
          selected !== undefined && "hidden",
        )}
      >
        <div className="sticky top-0 z-10 shrink-0 border-b border-line bg-surface">
          <div className="flex flex-wrap items-center gap-2 px-3 pt-2.5 pb-2 md:px-4">
            <label className="flex h-7 min-w-44 flex-1 items-center gap-2 rounded-[5px] border border-line bg-bg px-2 focus-within:border-focus pointer-coarse:h-10">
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
            <Segmented
              label="Status"
              value={search.status ?? "all"}
              onValueChange={(status) =>
                set({ status: status === "all" ? undefined : status })
              }
              options={[
                { value: "all", label: "All", count: all.length },
                {
                  value: "overridden",
                  label: "Manual",
                  count: count("overridden"),
                },
                { value: "stale", label: "Stale", count: count("stale") },
                {
                  value: "unavailable",
                  label: "Unavailable",
                  count: count("unavailable"),
                },
              ]}
            />
          </div>
          <div className="no-scrollbar flex items-center gap-1.5 overflow-x-auto px-3 pb-2.5 md:px-4">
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

        <div className="bg-surface lg:min-h-0 lg:flex-1 lg:overflow-y-auto">
          {entities.isPending && (
            <Loading rows={8} className="p-3 md:p-4" label="Loading devices" />
          )}
          {entities.isError && (
            <div className="p-3 md:p-4">
              <ErrorState
                error={entities.error}
                title="Couldn't load devices"
                onRetry={() => void entities.refetch()}
              />
            </div>
          )}
          {entities.isSuccess && all.length === 0 && (
            <Empty title="No devices in your topology" className="px-3 md:px-4">
              Declare entities in a TOML file under{" "}
              <code className="font-mono text-[12px] text-ink">topology/</code>,
              or adopt one from Discovery in System.
            </Empty>
          )}
          {entities.isSuccess && all.length > 0 && filtered.length === 0 && (
            <Empty
              title="No devices match these filters"
              className="px-3 md:px-4"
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
            <section key={room} aria-labelledby={`room-${room}`}>
              <h2
                id={`room-${room}`}
                className="flex h-7 items-center justify-between border-b border-line bg-bg px-3 text-[12px] font-semibold text-ink-2 md:px-4 lg:sticky lg:top-0 lg:z-[1]"
              >
                {rooms[room] ?? humanize(room)}
                <span className="font-normal text-ink-3 tabular-nums">
                  {members.length}
                </span>
              </h2>
              <ul>
                {members.map((entity) => (
                  <EntityRow
                    key={entity.id}
                    entity={entity}
                    selected={entity.id === selected}
                    noDrivers={noDrivers}
                  />
                ))}
              </ul>
            </section>
          ))}
        </div>
      </section>

      <aside
        aria-label="Inspector"
        className={cx(
          "min-w-0 bg-surface lg:h-full lg:w-[460px] lg:shrink-0 lg:overflow-y-auto lg:border-l lg:border-line xl:w-[520px]",
          selected === undefined && "hidden lg:block",
        )}
      >
        <Outlet />
      </aside>
    </div>
  );
}

/** The inspector before anything is picked: what needs a look. */
export function DevicesIndex() {
  const entities = useQuery(entitiesQuery);
  const all = entities.data?.entities ?? [];
  const attention = all
    .map((entity) => {
      const quality = entityQuality(entity);
      if (quality === "unavailable") {
        return { entity, tone: "fault" as const, note: "Unavailable" };
      }
      if (quality === "stale") {
        return { entity, tone: "warn" as const, note: "Stale reading" };
      }
      const override = activeOverride(entity);
      return override === undefined
        ? null
        : {
            entity,
            tone: "focus" as const,
            note: `${priorityLabel(override.priority)} override`,
          };
    })
    .filter((item) => item !== null)
    .slice(0, 12);
  return (
    <div className="grid gap-4 p-4">
      <div className="flex items-start gap-3 text-[13px] text-ink-2">
        <MousePointerClick className="mt-0.5 size-4 shrink-0 text-ink-3" />
        <p>
          Pick a device to control it, see who's in control and why, and read
          its recent events.
        </p>
      </div>
      {attention.length > 0 && (
        <section>
          <h2 className="mb-1 text-[13px] font-semibold text-ink">
            Worth a look
          </h2>
          <ul className="grid">
            {attention.map(({ entity, tone, note }) => (
              <li key={entity.id}>
                <Link
                  to="/entities/$id"
                  params={{ id: entity.id }}
                  search={(prev) => prev}
                  className="-mx-2 flex h-8 items-center gap-2.5 rounded-[5px] px-2 text-[13px] hover:bg-subtle"
                >
                  <Dot tone={tone} size="sm" />
                  <span className="min-w-0 flex-1 truncate font-medium text-ink">
                    {entity.name}
                  </span>
                  <span className="shrink-0 text-[12px] text-ink-3">
                    {note}
                  </span>
                </Link>
              </li>
            ))}
          </ul>
        </section>
      )}
    </div>
  );
}
