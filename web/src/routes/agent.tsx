import { useQuery, type UseQueryResult } from "@tanstack/react-query";
import { getRouteApi, Link } from "@tanstack/react-router";
import { PanelLeft, Plus, Stethoscope, X } from "lucide-react";
import { useMemo, useRef, useState } from "react";

import {
  LiveTurn,
  MessageItem,
  PendingPrompt,
} from "../components/agent-thread";
import {
  Conversation,
  ConversationContent,
  ConversationScrollButton,
} from "../components/ai/conversation";
import { MessageError } from "../components/ai/message";
import { PromptInput } from "../components/ai/prompt-input";
import { runFromActive, useAgentRunStream } from "../lib/agent-stream";
import type {
  AgentAutonomy,
  AgentSessionDetail,
  AgentSessionSummary,
  AgentStatusResponse,
} from "../lib/api";
import {
  useCancelAgentRun,
  useRunTriage,
  useSendAgentMessage,
} from "../lib/mutations";
import {
  agentSessionQuery,
  agentSessionsQuery,
  agentStatusQuery,
} from "../lib/queries";
import { formatRelative, formatTimestamp, useNow } from "../lib/time";
import { Badge } from "../ui/badge";
import { Button } from "../ui/button";
import { cx } from "../ui/cx";
import { Dot } from "../ui/dot";
import { ErrorState, Loading } from "../ui/state";

const route = getRouteApi("/agent");

/** Environment variables the kernel reads to configure the built-in steward. */
const AGENT_ENV = [
  {
    name: "DOMUSD_AGENT_BASE_URL",
    example: "https://api.openai.com/v1",
    note: "An OpenAI-compatible endpoint: a cloud provider, LiteLLM, or a local gateway.",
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

const STARTERS = [
  "Triage broken integrations",
  "Why didn't the grow lights turn on?",
  "Draft a 45 minute auto-off rule for the towel warmer",
  "What changed around the house in the last hour?",
] as const;

const AUTONOMY: Record<AgentAutonomy, { text: string; hint: string }> = {
  direct: {
    text: "Acts directly",
    hint: "The steward may change device state and configuration itself, holding steward-priority leases.",
  },
  propose: {
    text: "Drafts only",
    hint: "The steward drafts changes and rules for you to review; it won't act on devices.",
  },
};

function Disabled() {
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

/* ---------------------------------------------------------------------------
 * Session rail
 * ------------------------------------------------------------------------- */

function SessionItem({
  session,
  active,
  now,
  onPick,
}: {
  session: AgentSessionSummary;
  active: boolean;
  now: number;
  onPick: () => void;
}) {
  return (
    <li>
      <Link
        to="/agent"
        search={{ session: session.id }}
        onClick={onPick}
        aria-current={active ? "page" : undefined}
        className={cx(
          "grid gap-px rounded-[5px] px-2 py-1.5",
          active ? "bg-subtle" : "hover:bg-subtle/60",
        )}
      >
        <span className="flex min-w-0 items-center gap-2">
          <span
            className={cx(
              "min-w-0 flex-1 truncate text-[13px] font-medium",
              active ? "text-ink" : "text-ink-2",
            )}
          >
            {session.title.trim() || "Untitled chat"}
          </span>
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
    </li>
  );
}

function SessionRail({
  selected,
  open,
  onPick,
  onNew,
  onTriage,
  triaging,
}: {
  selected: string | undefined;
  open: boolean;
  onPick: () => void;
  onNew: () => void;
  onTriage: () => void;
  triaging: boolean;
}) {
  const sessions = useQuery(agentSessionsQuery);
  const now = useNow(30_000);
  const list = [...(sessions.data?.sessions ?? [])].sort((a, b) =>
    b.updated_at.localeCompare(a.updated_at),
  );
  return (
    <aside
      aria-label="Chats"
      className={cx(
        "absolute inset-y-0 left-0 z-30 w-[min(17rem,85%)] flex-col border-r border-line bg-surface shadow-[8px_0_24px_-12px_rgb(0_0_0/0.2)] lg:static lg:z-auto lg:flex lg:w-auto lg:shadow-none",
        open ? "flex" : "hidden",
      )}
    >
      <div className="grid shrink-0 grid-cols-2 gap-1.5 border-b border-line p-2">
        <Button onClick={onNew} className="justify-center">
          <Plus className="size-3.5" />
          New chat
        </Button>
        <Button
          onClick={onTriage}
          disabled={triaging}
          className="justify-center"
        >
          {triaging ? (
            <Dot tone="accent" size="sm" pulse />
          ) : (
            <Stethoscope className="size-3.5" />
          )}
          Run triage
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
            No chats yet. Ask something or run a triage.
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
              />
            ))}
          </ul>
        )}
      </div>
    </aside>
  );
}

/* ---------------------------------------------------------------------------
 * Thread
 * ------------------------------------------------------------------------- */

function Starters({ onPick }: { onPick: (prompt: string) => void }) {
  return (
    <div className="flex min-h-0 flex-1 overflow-y-auto">
      <div className="mx-auto mt-auto w-full max-w-[640px] px-4 pb-4 sm:px-0 md:mb-auto md:pb-0">
        <h2 className="text-[19px] font-semibold tracking-[-0.015em] text-ink">
          Ask the steward
        </h2>
        <p className="mt-1 max-w-prose text-[14px] leading-relaxed text-ink-2">
          It reads devices, leases, traces and driver health, explains why
          something is in its state, and drafts rules for your configuration.
        </p>
        <ul
          className="mt-4 grid gap-1.5 sm:grid-cols-2"
          aria-label="Suggestions"
        >
          {STARTERS.map((prompt) => (
            <li key={prompt} className="grid">
              <button
                type="button"
                onClick={() => onPick(prompt)}
                className="rounded-[6px] border border-line bg-surface px-3 py-2 text-left text-[13.5px] leading-snug text-ink hover:border-line-strong hover:bg-subtle"
              >
                {prompt}
              </button>
            </li>
          ))}
        </ul>
      </div>
    </div>
  );
}

function lastUserPrompt(session: AgentSessionDetail): string | null {
  for (let index = session.messages.length - 1; index >= 0; index -= 1) {
    const message = session.messages[index];
    if (message?.role === "user") {
      return message.content;
    }
  }
  return null;
}

function Thread({
  session,
  pendingPrompt,
  onRetry,
  retrying,
}: {
  session: AgentSessionDetail;
  pendingPrompt: string | null;
  onRetry: (prompt: string) => void;
  retrying: boolean;
}) {
  const stream = useAgentRunStream(session.id, session.running);
  const active = session.active_run;
  // Before the stream connects, draw what the server already reported.
  const fallback = useMemo(
    () =>
      active === null || active === undefined ? null : runFromActive(active),
    [active],
  );
  const run = stream.run ?? fallback;
  const showLive = session.running || pendingPrompt !== null;
  const retryPrompt = lastUserPrompt(session);
  const error =
    !showLive && session.last_error !== null && session.last_error !== undefined
      ? session.last_error
      : null;

  return (
    <Conversation aria-busy={showLive}>
      <ConversationContent>
        {session.messages.map((message) => (
          <MessageItem key={message.id} message={message} />
        ))}
        {pendingPrompt !== null && <PendingPrompt content={pendingPrompt} />}
        {showLive && <LiveTurn run={session.running ? run : null} />}
        {error !== null && (
          <MessageError
            message={error}
            retrying={retrying}
            onRetry={
              retryPrompt === null ? undefined : () => onRetry(retryPrompt)
            }
          />
        )}
      </ConversationContent>
      <ConversationScrollButton />
    </Conversation>
  );
}

function ThreadPane({
  selected,
  session,
  pendingPrompt,
  onStarter,
  onReset,
  retrying,
}: {
  selected: string | undefined;
  session: UseQueryResult<AgentSessionDetail>;
  pendingPrompt: string | null;
  onStarter: (prompt: string) => void;
  onReset: () => void;
  retrying: boolean;
}) {
  if (selected === undefined) {
    if (pendingPrompt !== null) {
      // Creating the session; the thread takes over once it exists.
      return (
        <Conversation>
          <ConversationContent>
            <PendingPrompt content={pendingPrompt} />
            <LiveTurn run={null} />
          </ConversationContent>
        </Conversation>
      );
    }
    return <Starters onPick={onStarter} />;
  }
  if (session.isError) {
    return (
      <div className="flex min-h-0 flex-1 overflow-y-auto">
        <div className="m-auto grid w-full max-w-xl justify-items-start gap-3 p-6">
          <ErrorState
            error={session.error}
            title="Couldn't open this chat"
            onRetry={() => void session.refetch()}
            className="w-full"
          />
          <Button onClick={onReset}>
            <Plus className="size-3.5" />
            Start a new chat
          </Button>
        </div>
      </div>
    );
  }
  if (session.data === undefined) {
    return (
      <div className="min-h-0 flex-1 overflow-hidden">
        <Loading
          rows={4}
          className="mx-auto max-w-[640px] px-4 pt-6 sm:px-0 [&>*]:h-14"
          label="Loading chat"
        />
      </div>
    );
  }
  const detail = session.data;
  if (
    detail.messages.length === 0 &&
    !detail.running &&
    pendingPrompt === null &&
    (detail.last_error ?? null) === null
  ) {
    return <Starters onPick={onStarter} />;
  }
  return (
    <Thread
      key={detail.id}
      session={detail}
      pendingPrompt={pendingPrompt}
      onRetry={onStarter}
      retrying={retrying}
    />
  );
}

type Pending = { sessionId: string | null; content: string };

function Workspace({ status }: { status: AgentStatusResponse }) {
  const search = route.useSearch();
  const navigate = route.useNavigate();
  const selected = search.session;
  const send = useSendAgentMessage();
  const triage = useRunTriage();
  const cancel = useCancelAgentRun();
  const [draft, setDraft] = useState("");
  const [railOpen, setRailOpen] = useState(false);
  const [pending, setPending] = useState<Pending | null>(null);
  const input = useRef<HTMLTextAreaElement>(null);

  const session = useQuery({
    ...agentSessionQuery(selected ?? ""),
    enabled: selected !== undefined,
  });
  const detail = selected === undefined ? undefined : session.data;
  const running = detail?.running === true;

  const open = (id: string | undefined) =>
    void navigate({ search: id === undefined ? {} : { session: id } });
  const focusInput = () => requestAnimationFrame(() => input.current?.focus());

  const submit = (text: string) => {
    const content = text.trim();
    if (content === "" || send.isPending || running) {
      return;
    }
    const origin = selected ?? null;
    setDraft("");
    setPending({ sessionId: origin, content });
    send.mutate(
      {
        sessionId: origin,
        content,
        // Show the new session straight away; the run follows over SSE.
        onSession: (id) => {
          setPending((current) =>
            current === null ? null : { ...current, sessionId: id },
          );
          open(id);
        },
      },
      {
        onSettled: () => setPending(null),
        onError: () => setDraft((current) => current || content),
      },
    );
  };

  const runTriage = () => {
    setRailOpen(false);
    triage.mutate(undefined, {
      onSuccess: (accepted) => open(accepted.session_id),
    });
  };

  const newSession = () => {
    open(undefined);
    setRailOpen(false);
    focusInput();
  };

  // Show a prompt in flight only in the thread it was sent to.
  const pendingPrompt =
    pending !== null && (pending.sessionId ?? undefined) === selected
      ? pending.content
      : null;

  const title =
    selected === undefined
      ? "New chat"
      : detail?.title.trim() || (session.isPending ? "" : "Untitled chat");
  const autonomy = AUTONOMY[status.autonomy];

  return (
    <div className="relative grid h-full grid-cols-[minmax(0,1fr)] grid-rows-[minmax(0,1fr)] overflow-hidden lg:grid-cols-[240px_minmax(0,1fr)]">
      {railOpen && (
        <button
          type="button"
          aria-label="Close chats"
          onClick={() => setRailOpen(false)}
          className="absolute inset-0 z-20 bg-ink/15 lg:hidden"
        />
      )}
      <SessionRail
        selected={selected}
        open={railOpen}
        onPick={() => setRailOpen(false)}
        onNew={newSession}
        onTriage={runTriage}
        triaging={triage.isPending}
      />

      <section
        aria-label={title || "Chat"}
        className="flex min-h-0 min-w-0 flex-col bg-bg"
      >
        <header className="flex h-11 shrink-0 items-center gap-2 border-b border-line bg-surface px-2 sm:px-4">
          <Button
            variant="ghost"
            size="icon"
            className="lg:hidden"
            aria-label={railOpen ? "Hide chats" : "Show chats"}
            aria-expanded={railOpen}
            onClick={() => setRailOpen((value) => !value)}
          >
            {railOpen ? (
              <X className="size-4" />
            ) : (
              <PanelLeft className="size-4" />
            )}
          </Button>
          <h1 className="min-w-0 flex-1 truncate text-[14px] font-semibold text-ink">
            {title}
          </h1>
          <span
            className="hidden max-w-48 truncate text-[12px] text-ink-3 md:block"
            title="Model"
          >
            {status.model ?? "Default model"}
          </span>
          <Badge title={autonomy.hint}>{autonomy.text}</Badge>
          <Button
            variant="ghost"
            size="icon"
            className="lg:hidden"
            aria-label="New chat"
            onClick={newSession}
          >
            <Plus className="size-4" />
          </Button>
        </header>

        <ThreadPane
          selected={selected}
          session={session}
          pendingPrompt={pendingPrompt}
          onStarter={submit}
          onReset={newSession}
          retrying={send.isPending}
        />

        <div className="shrink-0 px-3 pt-1 pb-3 sm:px-6">
          <PromptInput
            className="mx-auto max-w-[640px]"
            value={draft}
            onChange={setDraft}
            onSubmit={() => submit(draft)}
            onStop={
              selected === undefined ? undefined : () => cancel.mutate(selected)
            }
            running={running}
            sending={send.isPending}
            stopping={cancel.isPending}
            inputRef={input}
            placeholder={
              running
                ? "The steward is working…"
                : "Ask about your home or draft a rule"
            }
            hint={
              running
                ? "Working. It keeps going if you leave or refresh this page."
                : "Enter to send, Shift+Enter for a new line"
            }
          />
        </div>
      </section>
    </div>
  );
}

export function AgentRoute() {
  const status = useQuery(agentStatusQuery);
  if (status.data?.enabled === true) {
    return <Workspace status={status.data} />;
  }
  if (status.isError) {
    return (
      <div className="p-3 md:p-4">
        <ErrorState
          error={status.error}
          title="Couldn't reach the steward"
          onRetry={() => void status.refetch()}
        />
      </div>
    );
  }
  if (status.isPending) {
    return (
      <Loading
        rows={3}
        className="mx-auto max-w-2xl p-4"
        label="Checking the steward"
      />
    );
  }
  return <Disabled />;
}
