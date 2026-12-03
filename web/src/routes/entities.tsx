import { useQuery } from "@tanstack/react-query";
import { getRouteApi, Link } from "@tanstack/react-router";
import { Boxes, Search } from "lucide-react";
import { useMemo } from "react";

import { usePower, PowerControl } from "../components/controls";
import { PageTitle } from "../components/shell";
import type { EntityView, LeasePriority } from "../lib/api";
import { entitiesQuery } from "../lib/queries";
import { priorityRank, summarizeValue, traitLabel } from "../lib/traits";
import { cx } from "../ui/cx";
import { Key } from "../ui/key";
import { Lamp, type LampTone } from "../ui/lamp";
import { PriorityBadge } from "../ui/priority";
import { Segmented } from "../ui/segmented";
import { ALL, Select } from "../ui/select";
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

function health(entity: EntityView): "ok" | "stale" | "unavailable" {
  const qualities = Object.values(entity.observed).map((obs) => obs.quality);
  if (qualities.includes("unavailable")) {
    return "unavailable";
  }
  if (qualities.includes("stale")) {
    return "stale";
  }
  return "ok";
}

function matches(entity: EntityView, status: EntityStatus): boolean {
  if (status === "overridden") {
    return entity.active_leases.length > 0;
  }
  return health(entity) === status;
}

function topPriority(entity: EntityView): LeasePriority | undefined {
  let top: LeasePriority | undefined;
  for (const lease of entity.active_leases) {
    if (top === undefined || priorityRank(lease.priority) > priorityRank(top)) {
      top = lease.priority;
    }
  }
  return top;
}

const HEALTH_LAMP: Record<ReturnType<typeof health>, LampTone> = {
  ok: "ok",
  stale: "warn",
  unavailable: "fault",
};

function EntityRow({ entity }: { entity: EntityView }) {
  const switchable = entity.declared_traits.includes("switchable");
  const power = usePower(entity);
  const top = topPriority(entity);
  const state = health(entity);
  const observed = Object.entries(entity.observed);
  return (
    <li className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-4 gap-y-2 px-4 py-3 hover:bg-cap/40 sm:px-5 lg:grid-cols-[minmax(14rem,20rem)_minmax(0,1fr)_11rem_5rem]">
      <Link
        to="/entities/$id"
        params={{ id: entity.id }}
        className="flex min-w-0 items-center gap-3 lg:order-1"
      >
        <Lamp
          tone={switchable && power.reported ? "lit" : HEALTH_LAMP[state]}
          label={switchable && power.reported ? "On" : `Signal ${state}`}
        />
        <span className="min-w-0">
          <span className="block truncate font-semibold">{entity.name}</span>
          <span className="block truncate font-mono text-xs text-ink-3">
            {entity.id}
          </span>
        </span>
      </Link>
      <div className="flex justify-end lg:order-4">
        {switchable && <PowerControl entity={entity} size="sm" />}
      </div>
      <div className="col-span-2 flex min-w-0 flex-wrap gap-x-4 gap-y-0.5 pl-5.5 text-sm text-ink-2 lg:order-2 lg:col-span-1 lg:pl-0">
        {observed.length === 0 ? (
          <span className="text-ink-3">No readings yet</span>
        ) : (
          observed.slice(0, 3).map(([kind, obs]) => (
            <span key={kind} className="min-w-0 truncate">
              <span className="text-ink-3">{traitLabel(kind)} </span>
              <span
                className={cx(
                  "font-medium",
                  obs.quality === "ok" ? "text-ink" : "text-warn",
                )}
              >
                {summarizeValue(obs.value)}
              </span>
            </span>
          ))
        )}
      </div>
      <div
        className={cx(
          "col-span-2 flex items-center gap-2 pl-5.5 lg:order-3 lg:col-span-1 lg:justify-end lg:pl-0",
          !top && !entity.matter_expose && "hidden lg:flex",
        )}
      >
        {top && <PriorityBadge priority={top} />}
        {entity.matter_expose && (
          <span
            className="rounded-[6px] border border-rule px-1.5 text-xs leading-5 text-ink-2"
            title="Exposed to Apple Home, Google Home and Alexa over Matter"
          >
            Matter
          </span>
        )}
      </div>
    </li>
  );
}

export function EntitiesRoute() {
  const search = route.useSearch();
  const navigate = route.useNavigate();
  const entities = useQuery(entitiesQuery);

  const all = useMemo(() => entities.data?.entities ?? [], [entities.data]);
  const rooms = entities.data?.rooms ?? {};
  const tags = useMemo(
    () => [...new Set(all.flatMap((entity) => entity.tags))].sort(),
    [all],
  );

  const set = (patch: Partial<EntitiesSearch>) =>
    void navigate({ search: (prev) => ({ ...prev, ...patch }), replace: true });

  const query = search.q?.toLowerCase();
  const filtered = all.filter(
    (entity) =>
      (!search.room || entity.room === search.room) &&
      (!search.tag || entity.tags.includes(search.tag)) &&
      (!search.status || matches(entity, search.status)) &&
      (!query ||
        entity.name.toLowerCase().includes(query) ||
        entity.id.toLowerCase().includes(query)),
  );

  const groups = new Map<string, EntityView[]>();
  for (const entity of filtered) {
    groups.set(entity.room, [...(groups.get(entity.room) ?? []), entity]);
  }
  const filtering =
    search.room !== undefined ||
    search.tag !== undefined ||
    search.status !== undefined ||
    search.q !== undefined;

  return (
    <>
      <PageTitle title="Devices">
        Everything in your topology, what each device reports, and who is
        holding it in its current state.
      </PageTitle>

      <div className="mb-5 flex flex-wrap items-center gap-3">
        <label className="cap flex h-10 min-w-56 flex-1 items-center gap-2 rounded-[9px] px-3 sm:flex-none">
          <Search className="size-4 text-ink-3" />
          <span className="sr-only">Search devices</span>
          <input
            type="search"
            value={search.q ?? ""}
            onChange={(event) => set({ q: event.target.value || undefined })}
            placeholder="Search by name or id"
            className="w-full bg-transparent text-[15px] outline-none placeholder:text-ink-3"
          />
        </label>
        <Select
          label="Room"
          value={search.room ?? ALL}
          onValueChange={(room) =>
            set({ room: room === ALL ? undefined : room })
          }
          options={[
            { value: ALL, label: "Any" },
            ...Object.entries(rooms).map(([id, name]) => ({
              value: id,
              label: name,
            })),
          ]}
        />
        <Select
          label="Tag"
          value={search.tag ?? ALL}
          onValueChange={(tag) => set({ tag: tag === ALL ? undefined : tag })}
          options={[
            { value: ALL, label: "Any" },
            ...tags.map((tag) => ({ value: tag, label: tag })),
          ]}
        />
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
              label: "Overridden",
              count: all.filter((e) => matches(e, "overridden")).length,
            },
            {
              value: "stale",
              label: "Stale",
              count: all.filter((e) => matches(e, "stale")).length,
            },
            {
              value: "unavailable",
              label: "Unavailable",
              count: all.filter((e) => matches(e, "unavailable")).length,
            },
          ]}
        />
      </div>

      {entities.isPending && <Loading rows={6} label="Loading devices" />}
      {entities.isError && (
        <ErrorState
          error={entities.error}
          title="Couldn't load devices"
          onRetry={() => void entities.refetch()}
        />
      )}
      {entities.isSuccess && all.length === 0 && (
        <Empty icon={<Boxes />} title="No devices in your topology">
          Declare entities in a TOML file under{" "}
          <code className="font-mono text-ink">topology/</code>, or adopt one
          from the discovery inbox in System.
        </Empty>
      )}
      {entities.isSuccess && all.length > 0 && filtered.length === 0 && (
        <Empty
          icon={<Search />}
          title="No devices match these filters"
          action={
            filtering && (
              <Key
                size="sm"
                onClick={() => void navigate({ search: {}, replace: true })}
              >
                Clear filters
              </Key>
            )
          }
        />
      )}

      <div className="grid gap-5">
        {[...groups].map(([room, members]) => (
          <section
            key={room}
            className="plate overflow-hidden rounded-[18px]"
            aria-labelledby={`room-${room}`}
          >
            <header className="flex items-baseline justify-between px-5 pt-4 pb-2">
              <h2
                id={`room-${room}`}
                className="font-display text-lg font-semibold"
              >
                {rooms[room] ?? room}
              </h2>
              <span className="text-sm text-ink-2 tabular-nums">
                {members.length}
              </span>
            </header>
            <ul className="divide-y divide-rule border-t border-rule">
              {members.map((entity) => (
                <EntityRow key={entity.id} entity={entity} />
              ))}
            </ul>
          </section>
        ))}
      </div>
    </>
  );
}
