import { useQuery } from "@tanstack/react-query";
import { getRouteApi, Link } from "@tanstack/react-router";
import { Bot, FilePlus2, History, KeyRound, Unplug } from "lucide-react";
import { Tabs } from "radix-ui";
import { useState, type ReactNode } from "react";

import { CodeViewer } from "../components/code-viewer";
import { ReloadButton } from "../components/config-actions";
import { EventLog } from "../components/events";
import { MatterPanel } from "../components/matter";
import { TraceList } from "../components/traces";
import { UsersPanel } from "../components/users";
import type { DiscoveredDevice, DriverStatus } from "../lib/api";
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
  { value: "drivers", label: "Drivers" },
  { value: "discovery", label: "Discovery" },
  { value: "events", label: "Events" },
  { value: "traces", label: "Traces" },
  { value: "matter", label: "Matter" },
  { value: "users", label: "Users" },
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
      <div className="flex w-full items-center justify-end gap-1.5 border-t border-line px-3 py-2 md:w-auto md:border-t-0 md:border-l md:px-4">
        <Link
          to="/config"
          search={{ tab: "history" }}
          className="inline-flex h-7 items-center gap-1.5 rounded-[5px] px-2.5 text-[13px] font-medium text-ink-2 hover:bg-subtle hover:text-ink pointer-coarse:h-10"
        >
          <History className="size-3.5" />
          Config history
        </Link>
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
            to="/config"
            className="inline-flex h-7 items-center rounded-[5px] px-2.5 text-[13px] font-medium text-ink-2 hover:bg-subtle hover:text-ink"
          >
            Edit domusd.toml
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
        <CodeViewer
          value={BRIDGE_SNIPPET.trimEnd()}
          path="domusd.toml"
          lineNumbers={false}
          label="Example domusd.toml bridge configuration"
        />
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
            {attention > 0
              ? `${attention} ${attention === 1 ? "needs" : "need"} attention`
              : "All healthy"}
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
                <Th className="w-56">Driver</Th>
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
                    <Td className="font-medium whitespace-nowrap text-ink">
                      <span className="inline-flex items-center gap-2 whitespace-nowrap">
                        {driver.driver}
                        {driver.read_only && (
                          <Badge
                            tone="steel"
                            title="Shadow mode: this driver reports state but won't switch devices. Turn off read_only in its configuration to let it act."
                          >
                            Read-only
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

/** Why this person can't draft config changes, or null when they can. */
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

function DiscoveredRow({
  device,
  rooms,
  now,
  draftBlocker,
  agentEnabled,
}: {
  device: DiscoveredDevice;
  rooms: readonly { value: string; label: string }[];
  now: number;
  draftBlocker: string | null;
  agentEnabled: boolean;
}) {
  const navigate = route.useNavigate();
  const draft = useDraftDiscoveredDevice();
  const [picked, setPicked] = useState<string | undefined>(undefined);
  const room = picked ?? rooms[0]?.value;
  const roomLabel = rooms.find((item) => item.value === room)?.label;
  const maker = [device.manufacturer, device.model].filter(Boolean).join(" ");

  const draftInConfig = () => {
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
          setConfigDraft(result.path, result.content);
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
      <div className="flex flex-wrap items-center gap-1.5">
        <span
          className="mr-1 hidden text-[12px] text-ink-3 xl:inline"
          title={`First seen ${formatTimestamp(device.first_seen)}`}
        >
          {formatRelative(device.last_seen, now)}
        </span>
        {rooms.length > 0 && (
          <Select
            label="Room"
            value={room ?? ""}
            onValueChange={setPicked}
            options={rooms}
            className="w-44"
          />
        )}
        {draftBlocker === null && (
          <Button
            variant="default"
            onClick={draftInConfig}
            disabled={draft.isPending}
            title="Add this device to your topology as an unsaved draft, and open it in Config to review and save"
          >
            <FilePlus2 className="size-3.5 text-ink-3" />
            {draft.isPending ? "Drafting" : "Draft in Config"}
          </Button>
        )}
        {agentEnabled && (
          <Link
            to="/agent"
            search={{ new: true, prompt: adoptPrompt(device, roomLabel) }}
            className="inline-flex h-7 items-center gap-1.5 rounded-[5px] px-2.5 text-[13px] font-medium whitespace-nowrap text-ink-2 hover:bg-subtle hover:text-ink pointer-coarse:h-10"
          >
            <Bot className="size-3.5 text-ink-3" strokeWidth={1.75} />
            Adopt with Steward
          </Link>
        )}
      </div>
    </li>
  );
}

/** What someone can do with a discovered device, in a sentence. */
function discoveryHint(draftBlocker: string | null, agentEnabled: boolean) {
  if (draftBlocker !== null) {
    return agentEnabled
      ? `${draftBlocker} Steward can still help adopt one.`
      : draftBlocker;
  }
  return agentEnabled
    ? "Draft one into Config to review and save, or let Steward adopt it."
    : "Draft one into Config to review and save.";
}

function Discovery() {
  const discovery = useQuery(discoveryQuery);
  const entities = useQuery(entitiesQuery);
  const agent = useQuery(agentStatusQuery);
  const draftBlocker = useDraftBlocker();
  const agentEnabled = agent.data?.enabled === true;
  const now = useNow(30_000);
  const rooms = Object.entries(entities.data?.rooms ?? {}).map(
    ([value, label]) => ({ value, label }),
  );
  const devices = discovery.data?.devices ?? [];
  return (
    <>
      <p className="border-b border-line px-3 py-2.5 text-[13px] text-ink-2 md:px-4">
        {devices.length > 0
          ? `${devices.length} ${devices.length === 1 ? "device" : "devices"} found by your drivers but not in your topology yet. ${discoveryHint(draftBlocker, agentEnabled)}`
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
              draftBlocker={draftBlocker}
              agentEnabled={agentEnabled}
            />
          ))}
        </ul>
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
  const tab = search.tab ?? "drivers";
  return (
    <Tabs.Root
      value={tab}
      onValueChange={(next) => {
        if (isTab(next)) {
          void navigate({
            search: { tab: next === "drivers" ? undefined : next },
            replace: true,
          });
        }
      }}
      className="flex h-full min-h-0 flex-col"
    >
      <TabBar label="System">
        {TABS.map((item) => (
          <TabBarItem key={item.value} value={item.value}>
            {item.label}
          </TabBarItem>
        ))}
      </TabBar>
      <Tabs.Content
        value="drivers"
        className="min-h-0 flex-1 overflow-y-auto bg-surface outline-none data-[state=inactive]:hidden"
      >
        <KernelFacts />
        <Drivers />
      </Tabs.Content>
      <Tabs.Content
        value="discovery"
        className="min-h-0 flex-1 overflow-y-auto bg-surface outline-none data-[state=inactive]:hidden"
      >
        <Discovery />
      </Tabs.Content>
      <Tabs.Content
        value="matter"
        className="min-h-0 flex-1 overflow-y-auto bg-surface outline-none data-[state=inactive]:hidden"
      >
        <MatterPanel />
      </Tabs.Content>
      <Tabs.Content
        value="users"
        className="min-h-0 flex-1 overflow-y-auto bg-surface outline-none data-[state=inactive]:hidden"
      >
        <UsersPanel />
      </Tabs.Content>
      <Tabs.Content
        value="events"
        className="min-h-0 flex-1 overflow-y-auto bg-surface outline-none data-[state=inactive]:hidden"
      >
        <div className="px-3 py-3 md:px-4">
          <EventLog limit={120} filterable />
        </div>
      </Tabs.Content>
      <Tabs.Content
        value="traces"
        className="min-h-0 flex-1 overflow-y-auto bg-surface outline-none data-[state=inactive]:hidden"
      >
        <div className="px-3 py-3 md:px-4">
          <TraceList limit={60} />
        </div>
      </Tabs.Content>
    </Tabs.Root>
  );
}
