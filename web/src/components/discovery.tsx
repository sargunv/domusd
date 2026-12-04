import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import { Bot, FilePlus2, Search, X } from "lucide-react";
import { useMemo, useRef, useState } from "react";

import type { DiscoveredDevice } from "../lib/api";
import {
  entityTableLine,
  getConfigDrafts,
  requestConfigJump,
  setConfigDraft,
} from "../lib/config-drafts";
import { adoptPrompt } from "../lib/discovery";
import { useDraftDiscoveredDevice } from "../lib/mutations";
import {
  agentStatusQuery,
  authMeQuery,
  discoveryQuery,
  entitiesQuery,
  healthQuery,
} from "../lib/queries";
import { formatRelative, formatTimestamp, useNow } from "../lib/time";
import { traitLabel } from "../lib/traits";
import { Badge } from "../ui/badge";
import { Button, buttonStyles } from "../ui/button";
import { cx } from "../ui/cx";
import { Input } from "../ui/input";
import { ALL, Select } from "../ui/select";
import { Empty, ErrorState, Loading } from "../ui/state";

const NO_ROOM = "__none__";

function useDraftBlocker(): string | null {
  const me = useQuery(authMeQuery);
  const health = useQuery(healthQuery);
  if (health.data?.git_mode === "readonly") {
    return "The configuration is mounted read-only.";
  }
  if (me.data !== undefined && me.data.role !== "admin") {
    return "Only admins can change the configuration.";
  }
  return null;
}

function hasWholePhrase(haystack: string, needle: string): boolean {
  if (needle.length < 2) {
    return false;
  }
  const escaped = needle.replaceAll(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return new RegExp(`(?:^|[^a-z0-9])${escaped}(?:$|[^a-z0-9])`).test(haystack);
}

/**
 * Only pre-select a room when the device name or external ID explicitly
 * mentions one of the household's rooms as a whole word/phrase (preferring
 * the longest match, e.g. "Master Bedroom" over "Bedroom").
 */
function inferRoom(
  device: DiscoveredDevice,
  rooms: readonly { value: string; label: string }[],
): string | undefined {
  const haystack = `${device.name} ${device.external_id}`
    .toLowerCase()
    .replaceAll(/[_-]+/g, " ");
  let best: { value: string; score: number } | undefined;
  for (const room of rooms) {
    const idNeedle = room.value.toLowerCase().replaceAll(/[_-]+/g, " ").trim();
    const labelNeedle = room.label.toLowerCase().trim();
    for (const needle of [labelNeedle, idNeedle]) {
      if (
        hasWholePhrase(haystack, needle) &&
        (best === undefined || needle.length > best.score)
      ) {
        best = { value: room.value, score: needle.length };
      }
    }
  }
  return best?.value;
}

/** Native drivers sort ahead of Home Assistant bridge noise. */
function driverRank(driver: string): number {
  return driver === "home_assistant" ? 1 : 0;
}

function DiscoveredRow({
  device,
  rooms,
  roomsPending,
  now,
  draftBlocker,
  agentEnabled,
}: {
  device: DiscoveredDevice;
  rooms: readonly { value: string; label: string }[];
  roomsPending: boolean;
  now: number;
  draftBlocker: string | null;
  agentEnabled: boolean;
}) {
  const navigate = useNavigate();
  const draft = useDraftDiscoveredDevice();
  const inferred = useMemo(() => inferRoom(device, rooms), [device, rooms]);
  const [picked, setPicked] = useState<string | undefined>(undefined);
  const room = picked === NO_ROOM ? undefined : (picked ?? inferred);
  const roomLabel = rooms.find((item) => item.value === room)?.label;
  const maker = [device.manufacturer, device.model].filter(Boolean).join(" ");
  const needsRoom = roomsPending || (rooms.length > 0 && room === undefined);

  const roomOptions = useMemo(
    () => [{ value: NO_ROOM, label: "Choose room…" }, ...rooms],
    [rooms],
  );

  const draftInConfig = () => {
    if (needsRoom) {
      return;
    }
    draft.mutate(
      {
        driver: device.driver,
        external_id: device.external_id,
        room: room ?? null,
      },
      {
        onSuccess: (result) => {
          const existing = getConfigDrafts()[result.path];
          if (
            existing !== undefined &&
            existing !== result.content &&
            !window.confirm(
              `Replace your unsaved edits to ${result.path} with this draft?`,
            )
          ) {
            return;
          }
          setConfigDraft(
            result.path,
            result.content,
            `Drafted ${result.entity_id} from Discovery — review the drafted block, then click Save & reload.`,
          );
          requestConfigJump(
            result.path,
            entityTableLine(result.content, result.entity_id) ?? 0,
          );
          void navigate({ to: "/config", search: { file: result.path } });
        },
      },
    );
  };

  return (
    <li className="grid gap-x-4 gap-y-2 border-b border-line bg-surface px-3 py-2.5 md:px-4 xl:grid-cols-[minmax(0,1fr)_auto] xl:items-center">
      <div className="grid min-w-0 gap-1">
        <div className="flex min-w-0 flex-wrap items-baseline gap-x-2 gap-y-0.5">
          <span className="min-w-0 truncate text-[13.5px] font-medium text-ink">
            {device.name}
          </span>
          <span className="truncate text-[12px] text-ink-3">
            {maker || "Unknown maker"}
          </span>
          <span
            className="ml-auto shrink-0 text-[12px] text-ink-3 xl:hidden"
            title={`First seen ${formatTimestamp(device.first_seen)}`}
          >
            {formatRelative(device.last_seen, now)}
          </span>
        </div>
        <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
          <span
            className="min-w-0 font-mono text-[11.5px] break-all text-ink-3"
            title={`${device.driver}: ${device.external_id}`}
          >
            {device.driver}: {device.external_id}
          </span>
          {device.suggested_traits.map((trait) => (
            <Badge key={trait}>{traitLabel(trait)}</Badge>
          ))}
        </div>
      </div>
      <div className="flex flex-wrap items-center gap-1.5 pointer-coarse:gap-2">
        <span
          className="mr-1 hidden text-[12px] text-ink-3 xl:inline"
          title={`First seen ${formatTimestamp(device.first_seen)}`}
        >
          {formatRelative(device.last_seen, now)}
        </span>
        {rooms.length > 0 && (
          <Select
            label="Room"
            value={room ?? NO_ROOM}
            onValueChange={setPicked}
            options={roomOptions}
            muted={needsRoom}
            className="w-48"
          />
        )}
        {draftBlocker === null && (
          <Button
            variant="default"
            onClick={draftInConfig}
            disabled={draft.isPending || needsRoom}
            title={
              needsRoom
                ? "Choose a room first, then draft into Config"
                : "Add this device to your topology as an unsaved draft and open Config to review and save"
            }
          >
            <FilePlus2 className="size-3.5 text-ink-3" />
            {draft.isPending ? "Drafting" : "Draft in Config"}
          </Button>
        )}
        {agentEnabled && (
          <Link
            to="/agent"
            search={{ new: true, prompt: adoptPrompt(device, roomLabel) }}
            className={buttonStyles({ variant: "ghost" })}
          >
            <Bot className="size-3.5 text-ink-3" strokeWidth={1.75} />
            Adopt with Steward
          </Link>
        )}
      </div>
    </li>
  );
}

function discoveryHint(
  draftBlocker: string | null,
  agentEnabled: boolean,
  hasRooms: boolean,
) {
  if (draftBlocker !== null) {
    return agentEnabled
      ? `${draftBlocker} Steward can still help adopt one.`
      : draftBlocker;
  }
  const lead = hasRooms
    ? "Pick a room and draft into Config to review and save"
    : "Draft one into Config to review and save";
  return agentEnabled ? `${lead}, or let Steward adopt it.` : `${lead}.`;
}

/** Devices discovered by drivers that aren't in the topology yet. */
export function DiscoveryPanel() {
  const discovery = useQuery(discoveryQuery);
  const entities = useQuery(entitiesQuery);
  const agent = useQuery(agentStatusQuery);
  const draftBlocker = useDraftBlocker();
  const agentEnabled = agent.data?.enabled === true;
  const now = useNow(30_000);
  const [query, setQuery] = useState("");
  const [driverFilter, setDriverFilter] = useState<string>(ALL);
  const searchInputRef = useRef<HTMLInputElement>(null);

  const rooms = useMemo(
    () =>
      Object.entries(entities.data?.rooms ?? {}).map(([value, label]) => ({
        value,
        label,
      })),
    [entities.data?.rooms],
  );

  const allDevices = useMemo(() => {
    const raw = discovery.data?.devices ?? [];
    return [...raw].sort(
      (a, b) =>
        driverRank(a.driver) - driverRank(b.driver) ||
        a.driver.localeCompare(b.driver) ||
        a.name.localeCompare(b.name),
    );
  }, [discovery.data?.devices]);

  const driverCounts = useMemo(() => {
    const counts = new Map<string, number>();
    for (const dev of allDevices) {
      counts.set(dev.driver, (counts.get(dev.driver) ?? 0) + 1);
    }
    return [...counts.entries()].sort(
      ([a], [b]) => driverRank(a) - driverRank(b) || a.localeCompare(b),
    );
  }, [allDevices]);

  const effectiveDriver =
    driverFilter !== ALL &&
    !driverCounts.some(([driver]) => driver === driverFilter)
      ? ALL
      : driverFilter;

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return allDevices.filter((dev) => {
      if (effectiveDriver !== ALL && dev.driver !== effectiveDriver) {
        return false;
      }
      if (q === "") {
        return true;
      }
      const haystack = [
        dev.name,
        dev.driver,
        dev.external_id,
        dev.manufacturer ?? "",
        dev.model ?? "",
        ...dev.suggested_traits,
        ...dev.suggested_traits.map(traitLabel),
      ]
        .join(" ")
        .toLowerCase();
      return haystack.includes(q);
    });
  }, [allDevices, effectiveDriver, query]);

  const isFiltered = query.trim() !== "" || effectiveDriver !== ALL;

  return (
    <>
      <div className="grid gap-2.5 border-b border-line bg-bg px-3 py-2.5 md:px-4">
        <p className="text-[13px] text-ink-2">
          {allDevices.length > 0
            ? `${allDevices.length} ${allDevices.length === 1 ? "device" : "devices"} found by your drivers but not in your topology yet. ${discoveryHint(draftBlocker, agentEnabled, rooms.length > 0)}`
            : "Devices your drivers find but your topology doesn't use yet show up here."}
        </p>

        {allDevices.length > 0 && (
          <div className="flex flex-wrap items-center gap-2">
            <div className="relative min-w-48 flex-1 sm:max-w-xs">
              <Search
                className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-ink-3"
                aria-hidden
              />
              <label>
                <span className="sr-only">Search discovered devices</span>
                <Input
                  ref={searchInputRef}
                  size="sm"
                  value={query}
                  onChange={(e) => setQuery(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Escape" && query !== "") {
                      e.preventDefault();
                      setQuery("");
                    }
                  }}
                  placeholder="Search devices, drivers, IDs…"
                  className={cx(
                    "pl-8",
                    query !== "" && "pr-8 pointer-coarse:pr-10",
                  )}
                />
              </label>
              {query !== "" && (
                <button
                  type="button"
                  aria-label="Clear search"
                  onClick={() => {
                    setQuery("");
                    searchInputRef.current?.focus();
                  }}
                  className="absolute inset-y-0 right-0.5 my-auto flex size-6 items-center justify-center rounded-[4px] text-ink-3 hover:bg-subtle hover:text-ink pointer-coarse:size-8"
                >
                  <X className="size-3.5" aria-hidden />
                </button>
              )}
            </div>

            {driverCounts.length > 1 && (
              <div
                role="group"
                aria-label="Filter by driver"
                className="flex flex-wrap items-center gap-1.5"
              >
                <button
                  type="button"
                  aria-pressed={effectiveDriver === ALL}
                  onClick={() => setDriverFilter(ALL)}
                  className={cx(
                    "inline-flex h-7 items-center gap-1.5 rounded-full border px-2.5 text-[12px] font-medium transition-colors pointer-coarse:h-9",
                    effectiveDriver === ALL
                      ? "border-ink/60 bg-subtle text-ink"
                      : "border-line bg-surface text-ink-2 hover:border-line-strong hover:text-ink",
                  )}
                >
                  All
                  <span className="text-[11px] text-ink-3 tabular-nums">
                    {allDevices.length}
                  </span>
                </button>
                {driverCounts.map(([driver, count]) => {
                  const active = effectiveDriver === driver;
                  return (
                    <button
                      key={driver}
                      type="button"
                      aria-pressed={active}
                      onClick={() => setDriverFilter(driver)}
                      className={cx(
                        "inline-flex h-7 items-center gap-1.5 rounded-full border px-2.5 font-mono text-[12px] transition-colors pointer-coarse:h-9",
                        active
                          ? "border-ink/60 bg-subtle font-medium text-ink"
                          : "border-line bg-surface text-ink-2 hover:border-line-strong hover:text-ink",
                      )}
                    >
                      {driver}
                      <span className="font-sans text-[11px] text-ink-3 tabular-nums">
                        {count}
                      </span>
                    </button>
                  );
                })}
              </div>
            )}

            {isFiltered && (
              <span
                role="status"
                aria-live="polite"
                className="ml-auto text-[12px] text-ink-3 tabular-nums"
              >
                Showing {filtered.length} of {allDevices.length}
              </span>
            )}
          </div>
        )}
      </div>

      {discovery.isPending && <Loading rows={3} className="p-3 md:p-4" />}
      {discovery.isError && (
        <div className="px-3 py-3 md:px-4">
          <ErrorState
            error={discovery.error}
            title="Couldn't load discovered devices"
            onRetry={() => void discovery.refetch()}
          />
        </div>
      )}
      {discovery.isSuccess && allDevices.length === 0 && (
        <div className="px-3 py-3 md:px-4">
          <Empty title="Nothing waiting">
            Every device your drivers can see is already in your topology.
          </Empty>
        </div>
      )}
      {discovery.isSuccess &&
        allDevices.length > 0 &&
        filtered.length === 0 && (
          <div className="px-3 py-6 md:px-4">
            <Empty title="No matching devices">
              No discovered devices match your current filter.{" "}
              <button
                type="button"
                onClick={() => {
                  setQuery("");
                  setDriverFilter(ALL);
                }}
                className="font-medium text-ink underline decoration-line-strong underline-offset-2"
              >
                Reset filters
              </button>
            </Empty>
          </div>
        )}
      {filtered.length > 0 && (
        <ul>
          {filtered.map((device) => (
            <DiscoveredRow
              key={`${device.driver}:${device.external_id}`}
              device={device}
              rooms={rooms}
              roomsPending={entities.isPending}
              now={now}
              draftBlocker={draftBlocker}
              agentEnabled={agentEnabled}
            />
          ))}
        </ul>
      )}
    </>
  );
}
