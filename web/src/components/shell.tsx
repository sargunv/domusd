import { useQuery } from "@tanstack/react-query";
import { Link, Outlet } from "@tanstack/react-router";
import {
  Bot,
  Boxes,
  FileCode2,
  House,
  LogIn,
  LogOut,
  Settings2,
  Workflow,
  type LucideIcon,
} from "lucide-react";

import type { UserRole } from "../lib/api";
import { getLastEventAt, useLiveStatus, type LiveStatus } from "../lib/live";
import {
  agentSessionsQuery,
  agentStatusQuery,
  authMeQuery,
  authStatusQuery,
  entitiesQuery,
  healthQuery,
} from "../lib/queries";
import { formatRelative, useNow } from "../lib/time";
import { cx } from "../ui/cx";
import { Dot, type DotTone } from "../ui/dot";
import { Toaster } from "../ui/toaster";
import { Tip, TipProvider } from "../ui/tooltip";
import { DeviceSheet } from "./device-sheet";

type NavItem = {
  to: "/" | "/agent" | "/automations" | "/devices" | "/config" | "/system";
  label: string;
  icon: LucideIcon;
  exact: boolean;
};

/** The primary destinations, in the order people reach for them. */
const NAV: readonly NavItem[] = [
  { to: "/", label: "Home", icon: House, exact: true },
  { to: "/agent", label: "Steward", icon: Bot, exact: false },
  { to: "/automations", label: "Automations", icon: Workflow, exact: false },
  { to: "/devices", label: "Devices", icon: Boxes, exact: false },
  { to: "/config", label: "Config", icon: FileCode2, exact: false },
  { to: "/system", label: "System", icon: Settings2, exact: false },
];

/** Only shown while the live connection is down; a healthy one stays quiet. */
const LIVE: Record<
  Exclude<LiveStatus, "open">,
  { tone: DotTone; text: string; short: string; hint: string }
> = {
  connecting: {
    tone: "accent",
    text: "Connecting",
    short: "Connecting",
    hint: "Connecting to the kernel's live updates over WebSocket.",
  },
  closed: {
    tone: "fault",
    text: "Offline, retrying",
    short: "Offline",
    hint: "The kernel's live updates (WebSocket) are disconnected. Retrying, and refreshing every 15 seconds meanwhile.",
  },
};

export const ROLE_LABEL: Record<UserRole, string> = {
  admin: "Admin",
  member: "Member",
  guest: "Guest",
};

/**
 * The brand mark: a roofline over a lintel, drawn as a single hairline
 * house in ink with a small amber light in its window. It reads at 20px
 * and keeps its weight in both themes.
 */
export function BrandMark({ className }: { className?: string }) {
  return (
    <svg
      viewBox="0 0 20 20"
      aria-hidden
      fill="none"
      className={cx("size-5 shrink-0 text-ink", className)}
    >
      <path
        d="M2.75 9.25 10 3l7.25 6.25"
        stroke="currentColor"
        strokeWidth="1.6"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <path
        d="M4.75 8.25v8.25h10.5V8.25"
        stroke="currentColor"
        strokeWidth="1.6"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <rect
        x="8.5"
        y="10.75"
        width="3"
        height="3"
        rx="0.6"
        className="fill-lit"
      />
    </svg>
  );
}

/**
 * The product's name, with the household's own name beneath it when one is
 * set (and isn't just "Home", which would echo the first nav item).
 */
function Brand({ className }: { className?: string }) {
  const health = useQuery(healthQuery);
  const home = health.data?.home_name.trim() ?? "";
  const caption =
    home !== "" && home.toLowerCase() !== "home" && home !== "domusd"
      ? home
      : null;
  return (
    <span className={cx("grid min-w-0 leading-tight", className)}>
      <span className="truncate font-mono text-[14px] font-medium tracking-[-0.01em] text-ink">
        domusd
      </span>
      {health.isError ? (
        <span className="truncate text-[11.5px] text-fault">
          Kernel unreachable
        </span>
      ) : (
        caption !== null && (
          <span className="truncate text-[11.5px] text-ink-3">{caption}</span>
        )
      )}
    </span>
  );
}

function initials(name: string): string {
  const words = name.trim().split(/\s+/).filter(Boolean);
  const letters =
    words.length > 1
      ? `${words[0]?.[0] ?? ""}${words.at(-1)?.[0] ?? ""}`
      : name.slice(0, 2);
  return letters.toUpperCase();
}

export function Avatar({
  name,
  className,
}: {
  name: string;
  className?: string;
}) {
  return (
    <span
      aria-hidden
      className={cx(
        "flex size-7 shrink-0 items-center justify-center rounded-full bg-subtle text-[11px] font-semibold text-ink-2 shadow-[inset_0_0_0_1px_var(--border)]",
        className,
      )}
    >
      {initials(name)}
    </span>
  );
}

/**
 * The Steward's nav dot: a pulsing slate dot while it works, a fault dot
 * when it can't be reached, and nothing at all when it's simply idle.
 */
function useStewardDot(): {
  tone: DotTone;
  pulse: boolean;
  label: string;
} | null {
  const agent = useQuery(agentStatusQuery);
  const enabled = agent.data?.enabled === true;
  const sessions = useQuery({ ...agentSessionsQuery, enabled });
  if (!enabled) {
    return null;
  }
  if (sessions.isError) {
    return {
      tone: "fault",
      pulse: false,
      label: "Steward can't be reached. Open it to see what went wrong.",
    };
  }
  const running =
    sessions.data?.sessions.some((session) => session.running) === true;
  return running
    ? {
        tone: "steel",
        pulse: true,
        label: "Steward is working… It keeps going if you leave this page.",
      }
    : null;
}

function StewardDot({
  dot,
  className,
}: {
  dot: NonNullable<ReturnType<typeof useStewardDot>>;
  className?: string;
}) {
  return (
    <Tip content={dot.label} side="right">
      <span
        role="img"
        aria-label={dot.label}
        className={cx("inline-flex p-1", className)}
      >
        <Dot tone={dot.tone} size="sm" pulse={dot.pulse} />
      </span>
    </Tip>
  );
}

function lastEventText(now: number): string {
  const last = getLastEventAt();
  return last === null
    ? "No updates received yet."
    : `Last update ${formatRelative(new Date(last).toISOString(), now)}.`;
}

function Account() {
  const me = useQuery(authMeQuery);
  const status = useQuery(authStatusQuery);
  const oidc = status.data?.oidc_enabled === true;
  if (me.isError) {
    const login = status.data?.login_url;
    return oidc && login ? (
      <a
        href={login}
        className="flex h-8 items-center gap-2 rounded-[5px] px-2 text-[13px] font-medium text-ink hover:bg-subtle"
      >
        <LogIn className="size-4 text-ink-3" />
        Sign in
      </a>
    ) : (
      <p className="px-2 text-[12px] text-ink-3">Not signed in</p>
    );
  }
  if (me.data === undefined) {
    return <div className="skeleton mx-2 h-8 rounded-[5px]" />;
  }
  const logout = oidc ? status.data?.logout_url : null;
  return (
    <div className="flex items-center gap-2 px-2">
      <Link
        to="/system"
        search={{ tab: "users" }}
        className="flex min-w-0 flex-1 items-center gap-2 rounded-[5px] hover:opacity-80"
      >
        <Avatar name={me.data.display_name} />
        <span className="grid min-w-0 leading-tight">
          <span className="truncate text-[13px] font-medium text-ink">
            {me.data.display_name}
          </span>
          <span className="truncate text-[11.5px] text-ink-3">
            {ROLE_LABEL[me.data.role]}
          </span>
        </span>
      </Link>
      {logout && (
        <a
          href={logout}
          aria-label="Sign out"
          title="Sign out"
          className="flex size-7 shrink-0 items-center justify-center rounded-[5px] text-ink-3 hover:bg-subtle hover:text-ink"
        >
          <LogOut className="size-3.5" />
        </a>
      )}
    </div>
  );
}

/** The connection, only while it's down. Its tip says why and since when. */
function LivePill({ compact = false }: { compact?: boolean }) {
  const status = useLiveStatus();
  const now = useNow(10_000);
  if (status === "open") {
    return null;
  }
  const live = LIVE[status];
  return (
    <Tip
      content={
        <>
          {live.hint} {lastEventText(now)}
        </>
      }
      side={compact ? "bottom" : "right"}
    >
      <span
        role="status"
        tabIndex={0}
        className={cx(
          "inline-flex h-6 shrink-0 items-center gap-1.5 rounded-full border px-2 text-[11.5px] font-medium",
          status === "closed"
            ? "border-fault/35 text-fault"
            : "border-line text-ink-2",
          !compact && "mx-2 justify-self-start",
        )}
      >
        <Dot tone={live.tone} size="sm" pulse />
        {compact ? live.short : live.text}
      </span>
    </Tip>
  );
}

function Sidebar() {
  const count = useQuery({
    ...entitiesQuery,
    select: (data) => data.entities.length,
  }).data;
  const steward = useStewardDot();
  return (
    <aside className="hidden w-[212px] shrink-0 flex-col border-r border-line bg-surface md:flex">
      <div className="flex h-12 shrink-0 items-center gap-2.5 border-b border-line px-4">
        <BrandMark />
        <Brand />
      </div>
      <nav aria-label="Primary" className="grid gap-px p-2">
        {NAV.map(({ to, label, icon: Icon, exact }) => (
          <Link
            key={to}
            to={to}
            activeOptions={{ exact, includeSearch: false }}
            className={cx(
              "flex h-8 items-center gap-2.5 rounded-[5px] px-2 text-[13.5px] font-medium text-ink-2",
              "hover:bg-subtle hover:text-ink data-[status=active]:bg-subtle data-[status=active]:text-ink",
            )}
          >
            <Icon className="size-4 shrink-0" strokeWidth={1.75} />
            <span className="flex-1">{label}</span>
            {to === "/devices" && count !== undefined && (
              <span className="text-[12px] text-ink-3 tabular-nums">
                {count}
              </span>
            )}
            {to === "/agent" && steward && (
              <StewardDot dot={steward} className="-mr-1" />
            )}
          </Link>
        ))}
      </nav>
      <div className="mt-auto grid gap-1 border-t border-line p-2">
        <LivePill />
        <Account />
      </div>
    </aside>
  );
}

function MobileHeader() {
  const me = useQuery(authMeQuery);
  return (
    <header className="flex h-12 shrink-0 items-center gap-2.5 border-b border-line bg-surface px-3 md:hidden">
      <BrandMark />
      <Brand className="flex-1" />
      <LivePill compact />
      {me.data && (
        <Link
          to="/system"
          search={{ tab: "users" }}
          aria-label={`${me.data.display_name}, ${ROLE_LABEL[me.data.role]}`}
          className="touch-hit inline-flex items-center justify-center"
        >
          <Avatar name={me.data.display_name} />
        </Link>
      )}
    </header>
  );
}

function MobileTabs() {
  const steward = useStewardDot();
  return (
    <nav
      aria-label="Primary"
      className="flex h-14 shrink-0 border-t border-line bg-surface pb-[env(safe-area-inset-bottom)] md:hidden"
    >
      {NAV.map(({ to, label, icon: Icon, exact }) => (
        <Link
          key={to}
          to={to}
          activeOptions={{ exact, includeSearch: false }}
          className="flex min-w-0 flex-1 flex-col items-center justify-center gap-0.5 text-[10.5px] font-medium text-ink-3 data-[status=active]:text-ink"
        >
          <span className="relative">
            <Icon className="size-5" strokeWidth={1.75} />
            {to === "/agent" && steward && (
              <Dot
                tone={steward.tone}
                size="sm"
                pulse={steward.pulse}
                label={steward.label}
                className="absolute -top-0.5 -right-1"
              />
            )}
          </span>
          <span className="max-w-full truncate">{label}</span>
        </Link>
      ))}
    </nav>
  );
}

/**
 * The app frame: a slim sidebar on desktop, a 48px header and a tab bar on
 * phones. Everything between is content, and each view fills it edge to edge.
 */
export function Shell() {
  return (
    <TipProvider>
      <div className="flex h-dvh flex-col bg-bg text-ink md:flex-row">
        <a
          href="#main"
          className="sr-only focus:not-sr-only focus:fixed focus:top-2 focus:left-2 focus:z-50 focus:rounded-[5px] focus:bg-surface focus:px-3 focus:py-2"
        >
          Skip to content
        </a>
        <Sidebar />
        <MobileHeader />
        <main
          id="main"
          className="relative min-h-0 min-w-0 flex-1 overflow-y-auto"
        >
          <Outlet />
        </main>
        <MobileTabs />
        <DeviceSheet />
        <Toaster />
      </div>
    </TipProvider>
  );
}
