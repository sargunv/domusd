import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { History, KeyRound, Unplug } from "lucide-react";
import type { ReactNode } from "react";

import type { DriverStatus } from "../lib/api";
import { driversQuery, healthQuery } from "../lib/queries";
import {
  formatRelative,
  formatTimestamp,
  formatUptime,
  useNow,
} from "../lib/time";
import { Badge } from "../ui/badge";
import { buttonStyles } from "../ui/button";
import { Card } from "../ui/card";
import { CopyButton } from "../ui/copy";
import { cx } from "../ui/cx";
import { Dot, type DotTone } from "../ui/dot";
import { ErrorState, Loading } from "../ui/state";
import { Term } from "../ui/tooltip";
import { CodeViewer } from "./code-viewer";
import { ReloadButton } from "./config-actions";

const GIT_MODE = {
  embedded: {
    label: "Embedded Git",
    tip: "Config edits are versioned in a local Git repository managed by domusd, with rollback support.",
  },
  remote: {
    label: "Remote Git",
    tip: "Config is synced from a remote Git repository.",
  },
  readonly: {
    label: "Read-only",
    tip: "Config files are mounted read-only; edit them outside domusd and reload.",
  },
} as const;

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
  "Tuya",
  "Apple TV",
  "Nest SDM",
  "GE SmartHQ",
] as const;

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

function KernelFacts() {
  const health = useQuery(healthQuery);
  if (health.isError) {
    return (
      <div className="px-3 py-3 md:px-4">
        <ErrorState
          error={health.error}
          title="Couldn't reach the kernel"
          onRetry={() => void health.refetch()}
        />
      </div>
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
    {
      label: "Config",
      value: h ? (
        <Term tip={GIT_MODE[h.git_mode].tip}>{GIT_MODE[h.git_mode].label}</Term>
      ) : (
        "…"
      ),
    },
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
          className={buttonStyles({ variant: "ghost" })}
        >
          <History className="size-3.5" />
          Config history
        </Link>
        <ReloadButton />
      </div>
    </div>
  );
}

function ConnectDriver() {
  return (
    <Card className="grid gap-x-8 gap-y-4 p-4 lg:grid-cols-[minmax(0,1fr)_minmax(0,1.1fr)]">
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
          <Link to="/config" className={buttonStyles({ variant: "ghost" })}>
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
    </Card>
  );
}

/** Kernel overview facts and responsive driver health list. */
export function DriversPanel() {
  const drivers = useQuery(driversQuery);
  const now = useNow(15_000);
  const list = [...(drivers.data?.drivers ?? [])].sort(
    (a, b) =>
      DRIVER[a.status].rank - DRIVER[b.status].rank ||
      a.driver.localeCompare(b.driver),
  );
  const attention = list.filter((driver) => driver.status !== "healthy").length;
  return (
    <>
      <KernelFacts />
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
          <div className="px-3 py-3 md:px-4">
            <ErrorState
              error={drivers.error}
              title="Couldn't load driver health"
              onRetry={() => void drivers.refetch()}
            />
          </div>
        )}
        {drivers.isSuccess && list.length === 0 && (
          <div className="px-3 pb-3 md:px-4">
            <ConnectDriver />
          </div>
        )}
        {list.length > 0 && (
          <ul className="divide-y divide-line border-y border-line bg-surface">
            {list.map((driver) => {
              const status = DRIVER[driver.status];
              const detail = driver.message ?? status.hint ?? "";
              return (
                <li
                  key={driver.driver}
                  className="grid gap-x-4 gap-y-1 px-3 py-2.5 md:grid-cols-[minmax(12rem,16rem)_minmax(0,1fr)_auto] md:items-center md:px-4"
                >
                  <div className="flex min-w-0 flex-wrap items-center gap-2">
                    <span className="font-medium text-ink">
                      {driver.driver}
                    </span>
                    {driver.read_only && (
                      <Badge
                        tone="steel"
                        title="Shadow mode: this driver reports state but won't switch devices. Turn off read_only in its configuration to let it act."
                      >
                        Read-only
                      </Badge>
                    )}
                  </div>
                  <div className="flex min-w-0 flex-wrap items-center gap-x-2.5 gap-y-0.5 text-[13px]">
                    <span
                      className={cx(
                        "inline-flex shrink-0 items-center gap-1.5",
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
                    {detail !== "" && (
                      <span className="min-w-0 text-[12.5px] text-ink-2">
                        {detail}
                      </span>
                    )}
                    {driver.status === "auth_expired" &&
                      (driver.driver === "smarthq" ||
                        driver.driver === "nest_sdm" ||
                        driver.driver.startsWith("apple_tv:")) && (
                        <Link
                          to="/system"
                          search={{ tab: "integrations" }}
                          className="text-[12.5px] font-medium text-accent hover:underline"
                        >
                          Reconnect in Integrations
                        </Link>
                      )}
                  </div>
                  <span
                    className="text-[12px] text-ink-3 tabular-nums md:text-right"
                    title={formatTimestamp(driver.last_seen)}
                  >
                    {formatRelative(driver.last_seen, now)}
                  </span>
                </li>
              );
            })}
          </ul>
        )}
      </section>
    </>
  );
}
