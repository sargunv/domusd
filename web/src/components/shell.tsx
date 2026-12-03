import { useQuery } from "@tanstack/react-query";
import { Link, Outlet } from "@tanstack/react-router";
import {
  Bot,
  Boxes,
  House,
  LogIn,
  LogOut,
  Settings2,
  type LucideIcon,
} from "lucide-react";

import type { UserRole } from "../lib/api";
import { useLiveStatus, type LiveStatus } from "../lib/live";
import {
  agentSessionsQuery,
  agentStatusQuery,
  authMeQuery,
  authStatusQuery,
  entitiesQuery,
  healthQuery,
} from "../lib/queries";
import { cx } from "../ui/cx";
import { Dot, type DotTone } from "../ui/dot";
import { Toaster } from "../ui/toaster";

type NavItem = {
  to: "/" | "/entities" | "/agent" | "/system";
  label: string;
  icon: LucideIcon;
  exact: boolean;
};

const NAV: readonly NavItem[] = [
  { to: "/", label: "Home", icon: House, exact: true },
  { to: "/entities", label: "Devices", icon: Boxes, exact: false },
  { to: "/agent", label: "Steward", icon: Bot, exact: false },
  { to: "/system", label: "System", icon: Settings2, exact: false },
];

const LIVE: Record<LiveStatus, { tone: DotTone; text: string; hint: string }> =
  {
    open: {
      tone: "ok",
      text: "Live",
      hint: "Receiving changes from the kernel as they happen",
    },
    connecting: {
      tone: "accent",
      text: "Connecting",
      hint: "Connecting to the kernel's event stream",
    },
    closed: {
      tone: "fault",
      text: "Offline, retrying",
      hint: "Not connected to the kernel's event stream; refreshing every 15 seconds",
    },
  };

export const ROLE_LABEL: Record<UserRole, string> = {
  admin: "Admin",
  member: "Member",
  guest: "Guest",
};

/**
 * The brand mark: a graphite switch plate with its lamp lit. It stays
 * graphite in both themes, with a hairline edge on dark backgrounds.
 */
function Mark({ className }: { className?: string }) {
  return (
    <svg
      viewBox="0 0 20 20"
      aria-hidden
      className={cx("size-5 shrink-0", className)}
    >
      <rect
        x="0.5"
        y="0.5"
        width="19"
        height="19"
        rx="4.5"
        className="fill-[#1b1e23] stroke-[#1b1e23] dark:fill-[#20242b] dark:stroke-[#3a414d]"
      />
      <rect
        x="7.5"
        y="4"
        width="5"
        height="12"
        rx="2.5"
        className="fill-[#3d434e] dark:fill-[#3a414d]"
      />
      <circle cx="10" cy="6.75" r="1.75" className="fill-lit" />
    </svg>
  );
}

function HomeName({ className }: { className?: string }) {
  const health = useQuery(healthQuery);
  let name = "domusd";
  if (health.data) {
    name = health.data.home_name;
  } else if (health.isError) {
    name = "Kernel unreachable";
  }
  return (
    <span
      className={cx(
        "truncate text-[14px] font-semibold text-ink",
        health.isError && "text-fault",
        className,
      )}
    >
      {name}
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

function Avatar({ name, className }: { name: string; className?: string }) {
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
  const running =
    sessions.data?.sessions.some((session) => session.running) === true;
  return running
    ? { tone: "accent", pulse: true, label: "The steward is working" }
    : { tone: "ok", pulse: false, label: "The steward is ready" };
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

function LiveLine() {
  const status = useLiveStatus();
  const live = LIVE[status];
  return (
    <p
      className="flex h-7 items-center gap-2 px-2 text-[12px] text-ink-2"
      title={live.hint}
    >
      <Dot tone={live.tone} size="sm" pulse={status !== "open"} />
      {live.text}
    </p>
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
        <Mark />
        <HomeName />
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
            {to === "/entities" && count !== undefined && (
              <span className="text-[12px] text-ink-3 tabular-nums">
                {count}
              </span>
            )}
            {to === "/agent" && steward && (
              <Dot
                tone={steward.tone}
                size="sm"
                pulse={steward.pulse}
                label={steward.label}
              />
            )}
          </Link>
        ))}
      </nav>
      <div className="mt-auto grid gap-1 border-t border-line p-2">
        <LiveLine />
        <Account />
      </div>
    </aside>
  );
}

function MobileHeader() {
  const status = useLiveStatus();
  const live = LIVE[status];
  const me = useQuery(authMeQuery);
  return (
    <header className="flex h-12 shrink-0 items-center gap-2.5 border-b border-line bg-surface px-3 md:hidden">
      <Mark />
      <HomeName className="flex-1" />
      {status !== "open" && (
        <span
          role="status"
          title={live.hint}
          className={cx(
            "inline-flex h-6 shrink-0 items-center gap-1.5 rounded-full border px-2 text-[11.5px] font-medium",
            status === "closed"
              ? "border-fault/35 text-fault"
              : "border-line text-ink-2",
          )}
        >
          <Dot tone={live.tone} size="sm" pulse />
          {status === "closed" ? "Offline" : "Connecting"}
        </span>
      )}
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
          className="flex flex-1 flex-col items-center justify-center gap-0.5 text-[11px] font-medium text-ink-3 data-[status=active]:text-ink"
        >
          <span className="relative">
            <Icon className="size-5" strokeWidth={1.75} />
            {to === "/agent" && steward && (
              <Dot
                tone={steward.tone}
                size="sm"
                pulse={steward.pulse}
                className="absolute -top-0.5 -right-1"
              />
            )}
          </span>
          {label}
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
      <Toaster />
    </div>
  );
}
