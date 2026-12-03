import { useQuery } from "@tanstack/react-query";
import {
  GitCommitHorizontal,
  Inbox,
  KeyRound,
  RefreshCw,
  ServerCog,
  Undo2,
} from "lucide-react";
import { useEffect, useState } from "react";

import { PageTitle } from "../components/shell";
import { TraceList } from "../components/traces";
import type { DiscoveredDevice, DriverHealth, DriverStatus } from "../lib/api";
import { useReloadConfig, useRollbackConfig } from "../lib/mutations";
import {
  configHistoryQuery,
  discoveryQuery,
  driversQuery,
  entitiesQuery,
} from "../lib/queries";
import { formatRelative, formatTimestamp, useNow } from "../lib/time";
import { traitLabel } from "../lib/traits";
import { CopyButton } from "../ui/copy";
import { cx } from "../ui/cx";
import { Key } from "../ui/key";
import { Lamp, type LampTone } from "../ui/lamp";
import { Plate } from "../ui/plate";
import { Select } from "../ui/select";
import { Empty, ErrorState, Loading } from "../ui/state";

const DRIVER: Record<
  DriverStatus,
  { tone: LampTone; text: string; hint?: string; rank: number }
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

function DriverCell({ driver, now }: { driver: DriverHealth; now: number }) {
  const status = DRIVER[driver.status];
  const attention = driver.status !== "healthy";
  return (
    <li
      className={cx(
        "flex flex-col gap-2 rounded-[12px] border p-3.5",
        driver.status === "auth_expired" || driver.status === "unreachable"
          ? "border-fault/50 bg-[color-mix(in_oklab,var(--fault)_7%,transparent)]"
          : "border-rule",
        driver.status === "degraded" &&
          "border-warn/50 bg-[color-mix(in_oklab,var(--warn)_7%,transparent)]",
      )}
    >
      <div className="flex items-center justify-between gap-2">
        <span className="truncate font-semibold">{driver.driver}</span>
        {driver.status === "auth_expired" ? (
          <KeyRound className="size-4 text-fault" />
        ) : (
          <Lamp tone={status.tone} pulse={attention} />
        )}
      </div>
      <p
        className={cx(
          "font-display text-lg leading-none font-semibold",
          attention ? "text-ink" : "text-ink-2",
        )}
      >
        {status.text}
      </p>
      {(driver.message ?? status.hint) && (
        <p className="text-sm text-ink-2">{driver.message ?? status.hint}</p>
      )}
      <p
        className="mt-auto text-xs text-ink-3"
        title={formatTimestamp(driver.last_seen)}
      >
        Last heard {formatRelative(driver.last_seen, now)}
      </p>
    </li>
  );
}

function Drivers() {
  const drivers = useQuery(driversQuery);
  const now = useNow(15_000);
  const list = [...(drivers.data?.drivers ?? [])].sort(
    (a, b) =>
      DRIVER[a.status].rank - DRIVER[b.status].rank ||
      a.driver.localeCompare(b.driver),
  );
  const attention = list.filter((driver) => driver.status !== "healthy");
  return (
    <Plate
      title="Drivers"
      aside={
        drivers.isSuccess &&
        list.length > 0 && (
          <span className="flex items-center gap-2">
            <Lamp tone={attention.length > 0 ? "warn" : "ok"} size="sm" />
            {attention.length > 0
              ? `${attention.length} need attention`
              : "All healthy"}
          </span>
        )
      }
    >
      {drivers.isPending && <Loading rows={2} />}
      {drivers.isError && (
        <ErrorState
          error={drivers.error}
          title="Couldn't load driver health"
          onRetry={() => void drivers.refetch()}
        />
      )}
      {drivers.isSuccess && list.length === 0 && (
        <Empty icon={<ServerCog />} title="No drivers running">
          Drivers connect domusd to your devices. Configure one in{" "}
          <code className="font-mono text-ink">domusd.toml</code>.
        </Empty>
      )}
      {list.length > 0 && (
        <ul className="grid grid-cols-[repeat(auto-fill,minmax(14rem,1fr))] gap-3">
          {list.map((driver) => (
            <DriverCell key={driver.driver} driver={driver} now={now} />
          ))}
        </ul>
      )}
    </Plate>
  );
}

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

function DiscoveredCard({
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
    <li className="grid gap-3 rounded-[14px] border border-rule p-4 lg:grid-cols-[minmax(0,1fr)_minmax(0,1.3fr)]">
      <div className="grid content-start gap-2">
        <div>
          <p className="font-display text-lg leading-tight font-semibold">
            {device.name}
          </p>
          <p className="text-sm text-ink-2">
            {maker ? `${maker}, via ${device.driver}` : `Via ${device.driver}`}
          </p>
        </div>
        <p className="font-mono text-xs break-all text-ink-3">
          {device.external_id}
        </p>
        {device.suggested_traits.length > 0 && (
          <ul className="flex flex-wrap gap-1.5" aria-label="Suggested traits">
            {device.suggested_traits.map((trait) => (
              <li
                key={trait}
                className="rounded-[6px] border border-rule px-1.5 text-sm leading-6 text-ink-2"
              >
                {traitLabel(trait)}
              </li>
            ))}
          </ul>
        )}
        <p
          className="text-xs text-ink-3"
          title={`First seen ${formatTimestamp(device.first_seen)}`}
        >
          Last seen {formatRelative(device.last_seen, now)}
        </p>
      </div>
      <div className="grid min-w-0 content-start gap-2">
        <div className="flex flex-wrap items-center justify-between gap-2">
          {rooms.length > 0 ? (
            <Select
              label="Room"
              value={room}
              onValueChange={setRoom}
              options={rooms}
              className="h-8 min-w-0 text-sm"
            />
          ) : (
            <span className="text-sm text-ink-2">Add to your topology</span>
          )}
          <CopyButton text={toml} label="Copy TOML" />
        </div>
        <pre className="well overflow-x-auto rounded-[10px] p-3 font-mono text-[13px] leading-relaxed text-ink">
          <code>{toml}</code>
        </pre>
      </div>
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
    <Plate
      title="New devices"
      aside={
        devices.length > 0 && (
          <span className="tabular-nums">{devices.length} waiting</span>
        )
      }
    >
      <p className="mb-4 max-w-prose text-sm text-ink-2">
        Drivers found these devices but your topology doesn't use them yet. Copy
        a snippet into a file under{" "}
        <code className="font-mono text-ink">topology/</code>, commit it, and
        reload.
      </p>
      {discovery.isPending && <Loading rows={2} className="[&>*]:h-28" />}
      {discovery.isError && (
        <ErrorState
          error={discovery.error}
          title="Couldn't load discovered devices"
          onRetry={() => void discovery.refetch()}
        />
      )}
      {discovery.isSuccess && devices.length === 0 && (
        <Empty icon={<Inbox />} title="Nothing waiting">
          Every device your drivers can see is already in your topology.
        </Empty>
      )}
      {devices.length > 0 && (
        <ul className="grid gap-3">
          {devices.map((device) => (
            <DiscoveredCard
              key={`${device.driver}:${device.external_id}`}
              device={device}
              rooms={rooms}
              now={now}
            />
          ))}
        </ul>
      )}
    </Plate>
  );
}

/** How long the Rollback key stays armed waiting for a second press. */
const ROLLBACK_ARM_MS = 4000;

/**
 * Reverts the latest configuration commit. The first press arms the key and
 * the second, within a few seconds, fires it.
 */
function RollbackKey({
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

  const press = () => {
    if (!armed) {
      setArmed(true);
      return;
    }
    setArmed(false);
    rollback.mutate();
  };

  let label = "Rollback";
  if (rollback.isPending) {
    label = "Rolling back";
  } else if (armed) {
    label = "Confirm rollback";
  }

  return (
    <Key
      size="sm"
      tone={armed ? "danger" : "cap"}
      disabled={disabled || rollback.isPending}
      onClick={press}
      onBlur={() => setArmed(false)}
      title={title}
      aria-live="polite"
    >
      <Undo2
        className={cx("size-3.5", rollback.isPending && "animate-converge")}
      />
      {label}
    </Key>
  );
}

function rollbackHint(readonly: boolean, latest: string | undefined): string {
  if (readonly) {
    return "Read-only configuration can't be rolled back";
  }
  return latest === undefined
    ? "Revert the latest configuration commit and reload"
    : `Revert "${latest}" and reload`;
}

function ConfigHistory() {
  const history = useQuery(configHistoryQuery);
  const reload = useReloadConfig();
  const now = useNow(30_000);
  const commits = history.data?.commits ?? [];
  const readonly = history.data?.mode === "readonly";
  const latest = commits[0];
  return (
    <Plate
      title="Configuration"
      aside={
        <>
          <RollbackKey
            disabled={readonly || reload.isPending}
            title={rollbackHint(readonly, latest?.message)}
          />
          <Key
            size="sm"
            disabled={reload.isPending}
            onClick={() => reload.mutate()}
          >
            <RefreshCw
              className={cx("size-3.5", reload.isPending && "animate-spin")}
            />
            {reload.isPending ? "Reloading" : "Reload"}
          </Key>
        </>
      }
    >
      {history.data && (
        <p className="mb-3 text-sm text-ink-2">
          {history.data.mode === "embedded" &&
            "Tracked in a Git repository inside domusd."}
          {history.data.mode === "remote" &&
            "Synced from a remote Git repository."}
          {history.data.mode === "readonly" &&
            "Read from a mounted directory; domusd won't write to it."}
        </p>
      )}
      {history.isPending && <Loading rows={3} className="[&>*]:h-12" />}
      {history.isError && (
        <ErrorState
          error={history.error}
          title="Couldn't load configuration history"
          onRetry={() => void history.refetch()}
        />
      )}
      {history.isSuccess && commits.length === 0 && (
        <Empty icon={<GitCommitHorizontal />} title="No history">
          {history.data.mode === "readonly"
            ? "Read-only configuration has no commit history."
            : "Commit a change to your configuration to see it here."}
        </Empty>
      )}
      {commits.length > 0 && (
        <ol className="grid">
          {commits.map((commit, index) => (
            <li key={commit.hash} className="grid grid-cols-[1rem_1fr] gap-3">
              <span aria-hidden className="flex flex-col items-center">
                <span
                  className={cx(
                    "mt-1.5 size-2.5 rounded-full border-2",
                    index === 0 ? "border-signal bg-signal" : "border-ink-3",
                  )}
                />
                {index < commits.length - 1 && (
                  <span className="w-px flex-1 bg-rule" />
                )}
              </span>
              <div className="min-w-0 pb-4">
                <p className="font-medium break-words">{commit.message}</p>
                <p className="flex flex-wrap gap-x-3 text-sm text-ink-2">
                  <span className="font-mono text-xs leading-5 text-ink-3">
                    {commit.hash.slice(0, 8)}
                  </span>
                  <span>{commit.author}</span>
                  <time
                    dateTime={commit.timestamp}
                    title={formatTimestamp(commit.timestamp)}
                  >
                    {formatRelative(commit.timestamp, now)}
                  </time>
                </p>
              </div>
            </li>
          ))}
        </ol>
      )}
    </Plate>
  );
}

export function SystemRoute() {
  return (
    <>
      <PageTitle title="System">
        Driver health, newly found devices, what the kernel did recently, and
        your configuration's history.
      </PageTitle>
      <div className="grid gap-5">
        <Drivers />
        <Discovery />
        <div className="grid items-start gap-5 xl:grid-cols-[minmax(0,1.4fr)_minmax(0,1fr)]">
          <Plate title="Recent traces">
            <TraceList limit={25} />
          </Plate>
          <ConfigHistory />
        </div>
      </div>
    </>
  );
}
