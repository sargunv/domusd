import type { UseQueryResult } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { Check, Pencil, Plus, Trash2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";

import type { AgentSessionSummary } from "../lib/api";
import { formatRelative, formatTimestamp, useNow } from "../lib/time";
import { Button } from "../ui/button";
import { cx } from "../ui/cx";
import { ErrorState, Loading } from "../ui/state";

/** Environment variables the kernel reads to configure the built-in steward. */
const AGENT_ENV = [
  {
    name: "DOMUSD_AGENT_BASE_URL",
    example: "https://api.openai.com/v1",
    note: "An OpenAI-compatible endpoint: a cloud provider, proxy, or local gateway.",
  },
  {
    name: "DOMUSD_AGENT_API_KEY",
    example: "sk-…",
    note: "The API key for that endpoint.",
  },
  {
    name: "DOMUSD_AGENT_MODEL",
    example: "deepseek-chat",
    note: "The model to use. Setting all three turns the steward on.",
  },
  {
    name: "DOMUSD_AGENT_AUTONOMY",
    example: "propose",
    note: "direct (the default) lets it apply changes; propose only drafts and simulates them.",
  },
] as const;

export function AgentDisabled() {
  return (
    <div className="mx-auto grid max-w-2xl gap-4 px-4 py-8 md:py-12">
      <div className="grid gap-1.5">
        <h1 className="text-[17px] font-semibold text-ink">
          The steward is off
        </h1>
        <p className="text-[14px] leading-relaxed text-ink-2">
          domusd includes a steward that reads your topology, traces and driver
          health, explains why a device is in its state, triages what's broken
          and drafts rules. It runs inside the kernel against the same API as
          this console. Set these on the kernel and restart it to turn it on.
        </p>
      </div>
      <dl className="divide-y divide-line rounded-[6px] border border-line bg-surface">
        {AGENT_ENV.map((variable) => (
          <div
            key={variable.name}
            className="grid gap-x-4 gap-y-0.5 px-3 py-2.5 sm:grid-cols-[14rem_minmax(0,1fr)]"
          >
            <dt className="font-mono text-[12.5px] font-medium break-all text-ink">
              {variable.name}
            </dt>
            <dd className="text-[13px] text-ink-2">
              {variable.note}{" "}
              <span className="font-mono text-[11.5px] text-ink-3">
                {variable.example}
              </span>
            </dd>
          </div>
        ))}
      </dl>
      <p className="text-[12.5px] text-ink-3">
        Sessions are stored in the kernel's database and survive restarts.
      </p>
    </div>
  );
}

function RenameField({
  title,
  onSave,
  onCancel,
}: {
  title: string;
  onSave: (title: string) => void;
  onCancel: () => void;
}) {
  const [text, setText] = useState(title);
  const done = useRef(false);
  const field = useRef<HTMLInputElement>(null);
  useEffect(() => {
    field.current?.focus();
    field.current?.select();
  }, []);
  const finish = (save: boolean) => {
    if (done.current) {
      return;
    }
    done.current = true;
    const next = text.trim();
    if (save && next !== "" && next !== title) {
      onSave(next);
    } else {
      onCancel();
    }
  };
  return (
    <form
      className="flex items-center gap-1 rounded-[5px] bg-subtle px-1 py-1"
      onSubmit={(event) => {
        event.preventDefault();
        finish(true);
      }}
    >
      <input
        ref={field}
        value={text}
        aria-label="Chat name"
        maxLength={120}
        onChange={(event) => setText(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.preventDefault();
            finish(false);
          }
        }}
        onBlur={() => finish(true)}
        className="h-7 min-w-0 flex-1 rounded-[4px] border border-focus bg-surface px-1.5 text-[13px] font-medium text-ink outline-none"
      />
      <Button
        type="submit"
        variant="ghost"
        size="icon"
        aria-label="Save name"
        onMouseDown={(event) => event.preventDefault()}
      >
        <Check className="size-3.5" />
      </Button>
    </form>
  );
}

function SessionItem({
  session,
  active,
  now,
  onPick,
  onRename,
  onDelete,
}: {
  session: AgentSessionSummary;
  active: boolean;
  now: number;
  onPick: () => void;
  onRename: (title: string) => void;
  onDelete: () => void;
}) {
  const [mode, setMode] = useState<"view" | "rename" | "confirm">("view");
  const title = session.title.trim() || "Untitled chat";

  if (mode === "rename") {
    return (
      <li>
        <RenameField
          title={title}
          onSave={(next) => {
            setMode("view");
            onRename(next);
          }}
          onCancel={() => setMode("view")}
        />
      </li>
    );
  }

  if (mode === "confirm") {
    return (
      <li className="grid gap-1.5 rounded-[5px] bg-fault/5 px-2 py-1.5 shadow-[inset_0_0_0_1px_color-mix(in_oklab,var(--fault)_30%,transparent)]">
        <p className="truncate text-[12.5px] text-ink">
          Delete <span className="font-medium">{title}</span>?
        </p>
        <span className="flex gap-1.5">
          <Button
            size="xs"
            variant="danger"
            onClick={() => {
              setMode("view");
              onDelete();
            }}
          >
            Delete
          </Button>
          <Button size="xs" variant="ghost" onClick={() => setMode("view")}>
            Keep
          </Button>
        </span>
      </li>
    );
  }

  return (
    <li className="group/item relative">
      <Link
        to="/agent"
        search={{ session: session.id }}
        onClick={onPick}
        aria-current={active ? "page" : undefined}
        className={cx(
          "grid gap-px rounded-[5px] py-1.5 pr-2 pl-2",
          active ? "bg-subtle" : "hover:bg-subtle/60",
          "group-hover/item:pr-16 group-focus-within/item:pr-16 pointer-coarse:pr-16",
        )}
      >
        <span
          className={cx(
            "min-w-0 truncate text-[13px] font-medium",
            active ? "text-ink" : "text-ink-2",
          )}
        >
          {title}
        </span>
        <span className="text-[11.5px] text-ink-3">
          {session.running ? (
            <span className="font-medium text-accent">Working…</span>
          ) : (
            <time
              dateTime={session.updated_at}
              title={`Started ${formatTimestamp(session.created_at)}`}
            >
              {formatRelative(
                session.updated_at,
                Math.max(now, Date.parse(session.updated_at)),
              )}
            </time>
          )}
        </span>
      </Link>
      <span className="absolute top-1/2 right-1 flex -translate-y-1/2 gap-0.5 opacity-0 group-focus-within/item:opacity-100 group-hover/item:opacity-100 pointer-coarse:opacity-100">
        <Button
          variant="ghost"
          size="icon"
          aria-label={`Rename ${title}`}
          title="Rename"
          onClick={() => setMode("rename")}
        >
          <Pencil className="size-3.5" />
        </Button>
        <Button
          variant="ghost"
          size="icon"
          aria-label={`Delete ${title}`}
          title="Delete"
          disabled={session.running}
          onClick={() => setMode("confirm")}
          className="hover:text-fault"
        >
          <Trash2 className="size-3.5" />
        </Button>
      </span>
    </li>
  );
}

export function SessionRail({
  sessions,
  list,
  selected,
  open,
  desktopOpen,
  onPick,
  onNew,
  onRename,
  onDelete,
}: {
  sessions: UseQueryResult<unknown>;
  list: readonly AgentSessionSummary[];
  selected: string | undefined;
  /** Mobile drawer visibility. */
  open: boolean;
  /** Desktop pinned rail visibility (hidden when collapsed or inspecting Changes). */
  desktopOpen: boolean;
  onPick: () => void;
  onNew: () => void;
  onRename: (id: string, title: string) => void;
  onDelete: (id: string) => void;
}) {
  const now = useNow(30_000);
  return (
    <aside
      aria-label="Chats"
      className={cx(
        "absolute inset-y-0 left-0 z-30 w-[min(17rem,85%)] flex-col border-r border-line bg-surface shadow-[8px_0_24px_-12px_rgb(0_0_0/0.2)] lg:static lg:z-auto lg:w-auto lg:shadow-none",
        open ? "flex" : "hidden",
        desktopOpen ? "lg:flex" : "lg:hidden",
      )}
    >
      <div className="shrink-0 border-b border-line p-2">
        <Button onClick={onNew} className="w-full justify-center">
          <Plus className="size-3.5" />
          New chat
        </Button>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain p-1.5">
        {sessions.isPending && <Loading rows={5} />}
        {sessions.isError && (
          <ErrorState
            error={sessions.error}
            title="Couldn't load chats"
            onRetry={() => void sessions.refetch()}
          />
        )}
        {sessions.isSuccess && list.length === 0 && (
          <p className="p-2 text-[12.5px] text-ink-3">
            No chats yet. Start one with a question.
          </p>
        )}
        {list.length > 0 && (
          <ul className="grid gap-px">
            {list.map((session) => (
              <SessionItem
                key={session.id}
                session={session}
                active={session.id === selected}
                now={now}
                onPick={onPick}
                onRename={(title) => onRename(session.id, title)}
                onDelete={() => onDelete(session.id)}
              />
            ))}
          </ul>
        )}
      </div>
    </aside>
  );
}
