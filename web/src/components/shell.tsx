import { useQuery } from "@tanstack/react-query";
import { Link, Outlet } from "@tanstack/react-router";
import { Bot, Boxes, Cpu, LayoutGrid } from "lucide-react";
import type { ReactNode } from "react";

import { useLiveStatus, type LiveStatus } from "../lib/live";
import { agentStatusQuery, healthQuery } from "../lib/queries";
import { formatUptime } from "../lib/time";
import { cx } from "../ui/cx";
import { Lamp, type LampTone } from "../ui/lamp";
import { Toaster } from "../ui/toaster";

const NAV = [
  { to: "/", label: "Home", icon: LayoutGrid, exact: true },
  { to: "/entities", label: "Devices", icon: Boxes, exact: false },
  { to: "/agent", label: "Agent", icon: Bot, exact: false },
  { to: "/system", label: "System", icon: Cpu, exact: false },
] as const;

const LIVE: Record<LiveStatus, { tone: LampTone; text: string }> = {
  open: { tone: "ok", text: "Live" },
  connecting: { tone: "warn", text: "Connecting" },
  closed: { tone: "fault", text: "Offline, retrying" },
};

function LiveIndicator({ className }: { className?: string }) {
  const status = useLiveStatus();
  const live = LIVE[status];
  return (
    <span
      className={cx("flex items-center gap-2 text-sm text-ink-2", className)}
      title={
        status === "open"
          ? "Receiving changes from the kernel as they happen"
          : "Not connected to the kernel's event stream; refreshing periodically"
      }
    >
      <Lamp tone={live.tone} pulse={status !== "open"} />
      {live.text}
    </span>
  );
}

function Mark() {
  return (
    <span
      aria-hidden
      className="cap flex size-10 items-center justify-center rounded-[10px]"
    >
      <span className="well flex h-6 w-3.5 items-start justify-center rounded-[4px] pt-1">
        <span className="lamp-lit size-1.5 rounded-full" />
      </span>
    </span>
  );
}

function HouseLine() {
  const health = useQuery(healthQuery);
  if (!health.data) {
    return (
      <p className="font-display text-xl font-semibold text-ink-2">
        {health.isError ? "Kernel unreachable" : "domusd"}
      </p>
    );
  }
  const h = health.data;
  return (
    <div className="flex min-w-0 flex-wrap items-baseline gap-x-5 gap-y-1">
      <p className="truncate font-display text-xl font-semibold">
        {h.home_name}
      </p>
      <dl className="flex flex-wrap gap-x-4 text-sm text-ink-2">
        <div className="flex gap-1">
          <dt className="text-ink-3">Up</dt>
          <dd className="font-medium tabular-nums">
            {formatUptime(h.uptime_seconds)}
          </dd>
        </div>
        <div className="flex gap-1">
          <dt className="text-ink-3">Config</dt>
          <dd className="font-medium capitalize">{h.git_mode}</dd>
        </div>
        <div className="hidden gap-1 sm:flex">
          <dt className="text-ink-3">Kernel</dt>
          <dd className="font-medium">{h.version}</dd>
        </div>
      </dl>
    </div>
  );
}

export function Shell() {
  const agent = useQuery(agentStatusQuery);
  const agentOn = agent.data?.enabled === true;
  return (
    <div className="min-h-dvh md:grid md:grid-cols-[5.5rem_1fr]">
      <a
        href="#main"
        className="sr-only focus:not-sr-only focus:fixed focus:top-2 focus:left-2 focus:z-50 focus:rounded-md focus:bg-cap focus:px-3 focus:py-2"
      >
        Skip to content
      </a>
      <nav
        aria-label="Primary"
        className={cx(
          "plate fixed inset-x-0 bottom-0 z-40 flex justify-around gap-1 rounded-none border-x-0 border-b-0 px-2 pt-2 pb-[max(0.5rem,env(safe-area-inset-bottom))]",
          "md:sticky md:top-0 md:h-dvh md:flex-col md:justify-start md:gap-2 md:border-t-0 md:border-r md:px-3 md:py-4",
        )}
      >
        <div className="mb-4 hidden justify-center md:flex">
          <Mark />
        </div>
        {NAV.map(({ to, label, icon: Icon, exact }) => (
          <Link
            key={to}
            to={to}
            activeOptions={{ exact }}
            className={cx(
              "group flex flex-1 flex-col items-center gap-1 rounded-[11px] px-1 py-2 text-xs font-medium text-ink-2 md:flex-none",
              "hover:text-ink data-[status=active]:cap data-[status=active]:text-ink",
            )}
          >
            <span className="relative">
              <Icon className="size-5" strokeWidth={1.75} />
              {to === "/agent" && agentOn && (
                <Lamp
                  tone="ok"
                  size="sm"
                  label="Agent enabled"
                  className="absolute -top-0.5 -right-1.5"
                />
              )}
            </span>
            {label}
          </Link>
        ))}
        <div className="mt-auto hidden justify-center md:flex">
          <LiveIndicator className="flex-col gap-1 text-xs" />
        </div>
      </nav>

      <div className="min-w-0 pb-24 md:pb-0">
        <header className="flex items-center justify-between gap-4 border-b border-rule px-4 py-3 sm:px-8">
          <HouseLine />
          <LiveIndicator className="md:hidden" />
        </header>
        <main id="main" className="mx-auto max-w-[88rem] px-4 py-6 sm:px-8">
          <Outlet />
        </main>
      </div>
      <Toaster />
    </div>
  );
}

export function PageTitle({
  title,
  children,
  actions,
}: {
  title: string;
  children?: ReactNode;
  actions?: ReactNode;
}) {
  return (
    <div className="mb-6 flex flex-wrap items-end justify-between gap-4">
      <div className="max-w-2xl">
        <h1 className="font-display text-4xl leading-none font-semibold tracking-tight sm:text-5xl">
          {title}
        </h1>
        {children && <div className="mt-2 text-ink-2">{children}</div>}
      </div>
      {actions && <div className="flex items-center gap-2">{actions}</div>}
    </div>
  );
}
