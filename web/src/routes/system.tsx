import { useQuery } from "@tanstack/react-query";
import { getRouteApi, Link } from "@tanstack/react-router";
import { ChevronRight, KeyRound, RefreshCw, Undo2, Unplug } from "lucide-react";
import { Tabs } from "radix-ui";
import { useEffect, useState, type ReactNode } from "react";

import { EventLog } from "../components/events";
import { MatterPanel } from "../components/matter";
import { TraceList } from "../components/traces";
import { UsersPanel } from "../components/users";
import type { DiscoveredDevice, DriverStatus } from "../lib/api";
import { useReloadConfig, useRollbackConfig } from "../lib/mutations";
import {
  configHistoryQuery,
  discoveryQuery,
  driversQuery,
  entitiesQuery,
  healthQuery,
} from "../lib/queries";
import {
  formatRelative,
  formatTimestamp,
  formatUptime,
  useNow,
} from "../lib/time";
import { traitLabel } from "../lib/traits";
import { Badge } from "../ui/badge";
import { Button } from "../ui/button";
import { CopyButton } from "../ui/copy";
import { cx } from "../ui/cx";
import { Dot, type DotTone } from "../ui/dot";
import { Select } from "../ui/select";
import { Empty, ErrorState, Loading } from "../ui/state";
import { TabBar, TabBarItem } from "../ui/tabs";

const TABS = [
  { value: "overview", label: "Overview" },
  { value: "discovery", label: "Discovery" },
  { value: "config", label: "Config" },
  { value: "matter", label: "Matter" },
  { value: "users", label: "Users" },
  { value: "events", label: "Events" },
] as const;

export type SystemTab = (typeof TABS)[number]["value"];
export type SystemSearch = { tab?: SystemTab };

function isTab(value: unknown): value is SystemTab {
  return TABS.some((tab) => tab.value === value);
}

export function validateSystemSearch(
  search: Record<string, unknown>,
): SystemSearch {
  return { tab: isTab(search.tab) ? search.tab : undefined };
}

const route = getRouteApi("/system");

/** A table header cell: small, quiet, sentence case. */
function Th({
  children,
  className,
}: {
  children?: ReactNode;
  className?: string;
}) {
  return (
    <th
      scope="col"
      className={cx(
        "h-8 px-3 text-left text-[12px] font-medium text-ink-3 first:pl-3 md:first:pl-4",
        className,
      )}
    >
      {children}
    </th>
  );
}

function Td({
  children,
  className,
}: {
  children?: ReactNode;
  className?: string;
}) {
  return (
    <td
      className={cx(
        "h-10 px-3 align-middle text-[13px] first:pl-3 md:first:pl-4",
        className,
      )}
    >
      {children}
    </td>
  );
}

function Pane({
  children,
  className,
}: {
  children: ReactNode;
  className?: string;
}) {
  return <div className={cx("px-3 py-3 md:px-4", className)}>{children}</div>;
}

/* ---------------------------------------------------------------------------
 * Overview: kernel facts and driver health
 * ------------------------------------------------------------------------- */

function ReloadButton() {
  const reload = useReloadConfig();
  return (
    <Button disabled={reload.isPending} onClick={() => reload.mutate()}>
      <RefreshCw
        className={cx("size-3.5", reload.isPending && "animate-spin")}
      />
      {reload.isPending ? "Reloading" : "Reload config"}
    </Button>
  );
}

const GIT_MODE = {
  embedded: "Embedded Git",
  remote: "Remote Git",
  readonly: "Read-only",
} as const;

function KernelFacts() {
  const health = useQuery(healthQuery);
  if (health.isError) {
    return (
      <Pane>
        <ErrorState
          error={health.error}
          title="Couldn't reach the kernel"
          onRetry={() => void health.refetch()}
        />
      </Pane>
    );
  }
  const h = health.data;
  const facts: { label: string; value: ReactNode }[] = [
    { label: "Home", value: h?.home_name ?? "…" },
    {
      label: "Version",
      value: h ? (
        <span className="font-mono text-[13px]">{h.version}</span>
      ) : (
        "…"
      ),
    },
    { label: "Uptime", value: h ? formatUptime(h.uptime_seconds) : "…" },
    { label: "Config", value: h ? GIT_MODE[h.git_mode] : "…" },
    { label: "Entities", value: h?.entities_count ?? "…" },
    { label: "Automations", value: h?.automations_count ?? "…" },
    { label: "Dashboards", value: h?.dashboards_count ?? "…" },
  ];
  return (
    <div className="flex flex-wrap items-stretch border-b border-line bg-surface">
      <dl className="hairline-grid flex-1 grid-cols-2 sm:grid-cols-4 xl:grid-cols-7">
        {facts.map((fact) => (
          <div key={fact.label} className="bg-surface px-3 py-2.5 md:px-4">
            <dt className="text-[12px] text-ink-3">{fact.label}</dt>
            <dd className="truncate text-[14px] font-semibold text-ink tabular-nums">
              {fact.value}
            </dd>
          </div>
        ))}
      </dl>
      <div className="flex w-full items-center justify-end border-t border-line px-3 py-2 md:w-auto md:border-t-0 md:border-l md:px-4">
        <ReloadButton />
      </div>
    </div>
  );
}

const BRIDGE_SNIPPET = `[bridges.home_assistant]
url = "http://homeassistant.local:8123"
read_only = true          # shadow mode: observe, never command
token_env = "DOMUSD_HA_TOKEN"
`;

const BRIDGES = [
  "Zigbee2MQTT",
  "LIFX",
  "Awair",
  "ESPHome",
  "LG webOS",
  "Lutron Caséta",
  "Sonos",
] as const;

/** The empty drivers state: what to do next, right where it's needed. */
function ConnectDriver() {
  return (
    <div className="grid gap-x-8 gap-y-4 rounded-[8px] border border-line p-4 lg:grid-cols-[minmax(0,1fr)_minmax(0,1.1fr)]">
      <div className="grid content-start justify-items-start gap-3">
        <div className="flex items-center gap-2.5">
          <span className="flex size-8 items-center justify-center rounded-[6px] bg-subtle text-ink-2">
            <Unplug className="size-4" strokeWidth={1.75} />
          </span>
          <h3 className="text-[17px] font-semibold tracking-[-0.01em] text-ink">
            Connect your first driver
          </h3>
        </div>
        <p className="max-w-prose text-[13.5px] leading-relaxed text-ink-2">
          Drivers connect domusd to your devices. Until one is running, Home and
          Devices show what you've commanded but no live readings.
        </p>
        <ol className="grid gap-1.5 text-[13px] text-ink-2">
          {[
            <>
              Add a bridge to{" "}
              <code className="font-mono text-[12px] text-ink">
                domusd.toml
              </code>
              , like the Home Assistant example.
            </>,
            <>
              Put its token in{" "}
              <code className="font-mono text-[12px] text-ink">
                DOMUSD_HA_TOKEN
              </code>{" "}
              on the kernel.
            </>,
            <>Commit the change and reload the configuration.</>,
          ].map((step, index) => (
            <li key={index} className="flex gap-2.5">
              <span className="flex size-5 shrink-0 items-center justify-center rounded-full border border-line text-[11px] font-semibold text-ink-2 tabular-nums">
                {index + 1}
              </span>
              <span className="pt-px">{step}</span>
            </li>
          ))}
        </ol>
        <div className="flex flex-wrap items-center gap-2 pt-1">
          <ReloadButton />
          <Link
            to="/system"
            search={{ tab: "config" }}
            className="inline-flex h-7 items-center rounded-[5px] px-2.5 text-[13px] font-medium text-ink-2 hover:bg-subtle hover:text-ink"
          >
            Config history
          </Link>
        </div>
      </div>
      <div className="grid min-w-0 content-start gap-2">
        <div className="flex items-center justify-between gap-2">
          <span className="text-[12px] font-medium text-ink-3">
            domusd.toml
          </span>
          <CopyButton text={BRIDGE_SNIPPET} label="Copy" />
        </div>
        <pre className="overflow-x-auto rounded-[6px] border border-line bg-bg p-3 font-mono text-[12.5px] leading-relaxed text-ink">
          <code>{BRIDGE_SNIPPET}</code>
        </pre>
        <p className="text-[12px] text-ink-3">Also built in:</p>
        <ul className="flex flex-wrap gap-1.5">
          {BRIDGES.map((name) => (
            <li key={name}>
              <Badge>{name}</Badge>
            </li>
          ))}
        </ul>
      </div>
    </div>
  );
}

const DRIVER: Record<
  DriverStatus,
  { tone: DotTone; text: string; hint?: string; rank: number }
> = {
  auth_expired: {
    tone: "fault",
    text: "Sign-in expired",
    hint: "Renew this driver's credentials, then reload the configuration.",
    rank: 0,
  },
  unreachable: {
    tone: "fault",
    text: "Unreachable",
    hint: "Check that the service is running and reachable from the kernel.",
    rank: 1,
  },
  degraded: {
    tone: "warn",
    text: "Degraded",
    hint: "Some devices may report late or not at all.",
    rank: 2,
  },
  healthy: { tone: "ok", text: "Healthy", rank: 3 },
};

function Drivers() {
  const drivers = useQuery(driversQuery);
  const now = useNow(15_000);
  const list = [...(drivers.data?.drivers ?? [])].sort(
    (a, b) =>
      DRIVER[a.status].rank - DRIVER[b.status].rank ||
      a.driver.localeCompare(b.driver),
  );
  const attention = list.filter((driver) => driver.status !== "healthy").length;
  return (
    <section aria-labelledby="drivers-title">
      <div className="flex h-10 items-center justify-between gap-3 px-3 md:px-4">
        <h2 id="drivers-title" className="text-[13px] font-semibold text-ink">
          Drivers
        </h2>
        {drivers.isSuccess && list.length > 0 && (
          <span className="flex items-center gap-1.5 text-[12px] text-ink-2">
            <Dot tone={attention > 0 ? "warn" : "ok"} size="sm" />
            {attention > 0 ? `${attention} need attention` : "All healthy"}
          </span>
        )}
      </div>
      {drivers.isPending && <Loading rows={3} className="px-3 md:px-4" />}
      {drivers.isError && (
        <Pane>
          <ErrorState
            error={drivers.error}
            title="Couldn't load driver health"
            onRetry={() => void drivers.refetch()}
          />
        </Pane>
      )}
      {drivers.isSuccess && list.length === 0 && (
        <Pane className="pt-0">
          <ConnectDriver />
        </Pane>
      )}
      {list.length > 0 && (
        <div className="overflow-x-auto">
          <table className="w-full min-w-[36rem] border-collapse">
            <thead className="border-y border-line bg-bg">
              <tr>
                <Th className="w-48">Driver</Th>
                <Th className="w-40">Status</Th>
                <Th>Detail</Th>
                <Th className="w-36 text-right">Last heard</Th>
              </tr>
            </thead>
            <tbody className="divide-y divide-line bg-surface">
              {list.map((driver) => {
                const status = DRIVER[driver.status];
                return (
                  <tr key={driver.driver}>
                    <Td className="font-medium text-ink">
                      <span className="inline-flex flex-wrap items-center gap-x-2 gap-y-1">
                        {driver.driver}
                        {driver.read_only && (
                          <Badge
                            tone="steel"
                            title="This driver reports state but won't switch devices. Turn off read_only in its configuration to let it act."
                          >
                            Shadow (read-only)
                          </Badge>
                        )}
                      </span>
                    </Td>
                    <Td>
                      <span
                        className={cx(
                          "inline-flex items-center gap-1.5",
                          driver.status === "healthy"
                            ? "text-ink-2"
                            : "font-medium text-ink",
                        )}
                      >
                        {driver.status === "auth_expired" ? (
                          <KeyRound className="size-3.5 text-fault" />
                        ) : (
                          <Dot
                            tone={status.tone}
                            size="sm"
                            pulse={driver.status !== "healthy"}
                          />
                        )}
                        {status.text}
                      </span>
                    </Td>
                    <Td className="text-ink-2">
                      {driver.message ?? status.hint ?? ""}
                    </Td>
                    <Td className="text-right text-[12.5px] text-ink-3">
                      <span title={formatTimestamp(driver.last_seen)}>
                        {formatRelative(driver.last_seen, now)}
                      </span>
                    </Td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}

/* ---------------------------------------------------------------------------
 * Discovery
 * ------------------------------------------------------------------------- */

function slug(text: string): string {
  return (
    text
      .toLowerCase()
      .normalize("NFKD")
      .replace(/[^a-z0-9]+/g, "_")
      .replace(/^_+|_+$/g, "") || "device"
  );
}

function tomlString(text: string): string {
  return JSON.stringify(text);
}

/** A topology snippet that adopts a discovered device as an entity. */
export function adoptionToml(device: DiscoveredDevice, room: string): string {
  const id = `${room}.${slug(device.name)}`;
  const key = `entities.${tomlString(id)}`;
  const traits =
    device.suggested_traits.length > 0 ? device.suggested_traits : ["sensor"];
  const lines = [
    `[${key}]`,
    `name = ${tomlString(device.name)}`,
    `room = ${tomlString(room)}`,
    "tags = []",
  ];
  for (const trait of traits) {
    lines.push(
      "",
      `[${key}.traits.${trait}]`,
      `driver = ${tomlString(device.driver)}`,
      `device = ${tomlString(device.external_id)}`,
    );
  }
  return `${lines.join("\n")}\n`;
}

function DiscoveredRow({
  device,
  rooms,
  now,
}: {
  device: DiscoveredDevice;
  rooms: readonly { value: string; label: string }[];
  now: number;
}) {
  const [room, setRoom] = useState(rooms[0]?.value ?? "unassigned");
  const toml = adoptionToml(device, room);
  const maker = [device.manufacturer, device.model].filter(Boolean).join(" ");
  return (
    <li className="border-b border-line bg-surface">
      <details className="group">
        <summary className="grid cursor-pointer list-none grid-cols-[1rem_minmax(0,1fr)_auto] items-center gap-x-3 px-3 py-2 hover:bg-subtle/60 md:grid-cols-[1rem_minmax(0,1.2fr)_minmax(0,1fr)_minmax(0,1fr)_auto] md:px-4 [&::-webkit-details-marker]:hidden">
          <ChevronRight className="size-3.5 text-ink-3 transition-transform group-open:rotate-90 motion-reduce:transition-none" />
          <span className="grid min-w-0 leading-tight">
            <span className="truncate text-[13.5px] font-medium text-ink">
              {device.name}
            </span>
            <span className="truncate text-[12px] text-ink-3">
              {maker || "Unknown maker"}
            </span>
          </span>
          <span
            className="hidden min-w-0 truncate font-mono text-[11.5px] text-ink-3 md:block"
            title={device.external_id}
          >
            {device.driver}: {device.external_id}
          </span>
          <span className="hidden flex-wrap gap-1 md:flex">
            {device.suggested_traits.map((trait) => (
              <Badge key={trait}>{traitLabel(trait)}</Badge>
            ))}
          </span>
          <span
            className="text-[12px] text-ink-3"
            title={`First seen ${formatTimestamp(device.first_seen)}`}
          >
            {formatRelative(device.last_seen, now)}
          </span>
        </summary>
        <div className="grid gap-2 px-3 pb-3 pl-10 md:px-4 md:pl-11">
          <div className="flex flex-wrap items-center gap-2">
            {rooms.length > 0 && (
              <Select
                label="Room"
                value={room}
                onValueChange={setRoom}
                options={rooms}
                className="min-w-40"
              />
            )}
            <CopyButton text={toml} label="Copy TOML" />
            <span className="text-[12px] text-ink-3">
              Paste into a file under{" "}
              <code className="font-mono">topology/</code>, commit, and reload.
            </span>
          </div>
          <pre className="overflow-x-auto rounded-[5px] border border-line bg-bg p-2.5 font-mono text-[12px] leading-relaxed text-ink">
            <code>{toml}</code>
          </pre>
        </div>
      </details>
    </li>
  );
}

function Discovery() {
  const discovery = useQuery(discoveryQuery);
  const entities = useQuery(entitiesQuery);
  const now = useNow(30_000);
  const rooms = Object.entries(entities.data?.rooms ?? {}).map(
    ([value, label]) => ({ value, label }),
  );
  const devices = discovery.data?.devices ?? [];
  return (
    <>
      <p className="border-b border-line px-3 py-2.5 text-[13px] text-ink-2 md:px-4">
        {devices.length > 0
          ? `${devices.length} ${devices.length === 1 ? "device" : "devices"} found by your drivers but not in your topology yet. Open one to copy a snippet that adopts it.`
          : "Devices your drivers find but your topology doesn't use yet show up here."}
      </p>
      {discovery.isPending && <Loading rows={3} className="p-3 md:p-4" />}
      {discovery.isError && (
        <Pane>
          <ErrorState
            error={discovery.error}
            title="Couldn't load discovered devices"
            onRetry={() => void discovery.refetch()}
          />
        </Pane>
      )}
      {discovery.isSuccess && devices.length === 0 && (
        <Pane>
          <Empty title="Nothing waiting">
            Every device your drivers can see is already in your topology.
          </Empty>
        </Pane>
      )}
      {devices.length > 0 && (
        <ul>
          {devices.map((device) => (
            <DiscoveredRow
              key={`${device.driver}:${device.external_id}`}
              device={device}
              rooms={rooms}
              now={now}
            />
          ))}
        </ul>
      )}
    </>
  );
}

/* ---------------------------------------------------------------------------
 * Config and Git
 * ------------------------------------------------------------------------- */

/** How long Rollback stays armed waiting for a second press. */
const ROLLBACK_ARM_MS = 4000;

/** Reverts the latest commit: the first press arms it, the second fires. */
function RollbackButton({
  disabled,
  title,
}: {
  disabled: boolean;
  title: string;
}) {
  const rollback = useRollbackConfig();
  const [armed, setArmed] = useState(false);

  useEffect(() => {
    if (!armed) {
      return;
    }
    const timer = window.setTimeout(() => setArmed(false), ROLLBACK_ARM_MS);
    return () => window.clearTimeout(timer);
  }, [armed]);

  let label = "Roll back";
  if (rollback.isPending) {
    label = "Rolling back";
  } else if (armed) {
    label = "Confirm rollback";
  }

  return (
    <Button
      variant={armed ? "danger" : "default"}
      disabled={disabled || rollback.isPending}
      onClick={() => {
        if (!armed) {
          setArmed(true);
          return;
        }
        setArmed(false);
        rollback.mutate();
      }}
      onBlur={() => setArmed(false)}
      title={title}
      aria-live="polite"
    >
      <Undo2
        className={cx("size-3.5", rollback.isPending && "animate-pulse-soft")}
      />
      {label}
    </Button>
  );
}

const MODE_TEXT = {
  embedded:
    "Tracked in a Git repository inside domusd. Every change is a commit you can roll back.",
  remote: "Synced from a remote Git repository.",
  readonly: "Read from a mounted directory; domusd won't write to it.",
} as const;

function ConfigHistory() {
  const history = useQuery(configHistoryQuery);
  const now = useNow(30_000);
  const commits = history.data?.commits ?? [];
  const readonly = history.data?.mode === "readonly";
  const latest = commits[0];
  return (
    <>
      <div className="flex flex-wrap items-center gap-2 border-b border-line px-3 py-2 md:px-4">
        <p className="min-w-0 flex-1 text-[13px] text-ink-2">
          {history.data
            ? MODE_TEXT[history.data.mode]
            : "Loading configuration history"}
        </p>
        <RollbackButton
          disabled={readonly || latest === undefined}
          title={
            readonly
              ? "Read-only configuration can't be rolled back"
              : `Revert ${latest ? `"${latest.message}"` : "the latest commit"} and reload`
          }
        />
        <ReloadButton />
      </div>
      {history.isPending && <Loading rows={4} className="p-3 md:p-4" />}
      {history.isError && (
        <Pane>
          <ErrorState
            error={history.error}
            title="Couldn't load configuration history"
            onRetry={() => void history.refetch()}
          />
        </Pane>
      )}
      {history.isSuccess && commits.length === 0 && (
        <Pane>
          <Empty title="No history">
            {readonly
              ? "Read-only configuration has no commit history."
              : "Commit a change to your configuration to see it here."}
          </Empty>
        </Pane>
      )}
      {commits.length > 0 && (
        <ol className="divide-y divide-line bg-surface">
          {commits.map((commit, index) => (
            <li
              key={commit.hash}
              className="grid grid-cols-[4.5rem_minmax(0,1fr)_auto] items-baseline gap-x-3 px-3 py-2 md:grid-cols-[4.5rem_minmax(0,1fr)_10rem_7rem] md:px-4"
            >
              <span className="font-mono text-[12px] text-ink-3">
                {commit.hash.slice(0, 7)}
              </span>
              <span className="flex min-w-0 items-baseline gap-2">
                <span className="min-w-0 text-[13.5px] break-words text-ink">
                  {commit.message}
                </span>
                {index === 0 && <Badge tone="ok">Running</Badge>}
              </span>
              <span className="hidden truncate text-[12.5px] text-ink-2 md:block">
                {commit.author}
              </span>
              <time
                dateTime={commit.timestamp}
                title={formatTimestamp(commit.timestamp)}
                className="text-right text-[12.5px] text-ink-3"
              >
                {formatRelative(commit.timestamp, now)}
              </time>
            </li>
          ))}
        </ol>
      )}
    </>
  );
}

/* ---------------------------------------------------------------------------
 * The page
 * ------------------------------------------------------------------------- */

export function SystemRoute() {
  const search = route.useSearch();
  const navigate = route.useNavigate();
  const tab = search.tab ?? "overview";
  return (
    <Tabs.Root
      value={tab}
      onValueChange={(next) => {
        if (isTab(next)) {
          void navigate({
            search: { tab: next === "overview" ? undefined : next },
            replace: true,
          });
        }
      }}
      className="flex min-h-full flex-col"
    >
      <TabBar label="System" className="sticky top-0 z-10">
        {TABS.map((item) => (
          <TabBarItem key={item.value} value={item.value}>
            {item.label}
          </TabBarItem>
        ))}
      </TabBar>
      <Tabs.Content
        value="overview"
        className="flex-1 bg-surface outline-none data-[state=inactive]:hidden"
      >
        <KernelFacts />
        <Drivers />
      </Tabs.Content>
      <Tabs.Content
        value="discovery"
        className="flex-1 bg-surface outline-none data-[state=inactive]:hidden"
      >
        <Discovery />
      </Tabs.Content>
      <Tabs.Content
        value="config"
        className="flex-1 bg-surface outline-none data-[state=inactive]:hidden"
      >
        <ConfigHistory />
      </Tabs.Content>
      <Tabs.Content
        value="matter"
        className="flex-1 bg-surface outline-none data-[state=inactive]:hidden"
      >
        <MatterPanel />
      </Tabs.Content>
      <Tabs.Content
        value="users"
        className="flex-1 bg-surface outline-none data-[state=inactive]:hidden"
      >
        <UsersPanel />
      </Tabs.Content>
      <Tabs.Content
        value="events"
        className="flex-1 bg-surface outline-none data-[state=inactive]:hidden"
      >
        <div className="grid xl:grid-cols-2 xl:divide-x xl:divide-line">
          <section
            aria-labelledby="events-title"
            className="min-w-0 border-b border-line xl:border-b-0"
          >
            <h2
              id="events-title"
              className="flex h-10 items-center px-3 text-[13px] font-semibold text-ink md:px-4"
            >
              Live events
            </h2>
            <div className="px-3 pb-3 md:px-4">
              <EventLog limit={80} filterable />
            </div>
          </section>
          <section aria-labelledby="traces-title" className="min-w-0">
            <h2
              id="traces-title"
              className="flex h-10 items-center px-3 text-[13px] font-semibold text-ink md:px-4"
            >
              Traces
            </h2>
            <div className="px-3 pb-3 md:px-4">
              <TraceList limit={40} />
            </div>
          </section>
        </div>
      </Tabs.Content>
    </Tabs.Root>
  );
}
