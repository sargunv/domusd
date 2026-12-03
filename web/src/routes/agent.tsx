import { useQuery, type UseQueryResult } from "@tanstack/react-query";
import { getRouteApi, Link } from "@tanstack/react-router";
import {
  Activity,
  Lightbulb,
  PanelLeft,
  Plus,
  Sparkles,
  Stethoscope,
  Timer,
  X,
  type LucideIcon,
} from "lucide-react";
import { useMemo, useRef, useState } from "react";

import {
  LiveTurn,
  MessageItem,
  PendingPrompt,
} from "../components/agent-thread";
import {
  Conversation,
  ConversationContent,
  ConversationEmptyState,
  ConversationScrollButton,
} from "../components/ai/conversation";
import { MessageError } from "../components/ai/message";
import { PromptInput } from "../components/ai/prompt-input";
import { PageTitle } from "../components/shell";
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
import { cx } from "../ui/cx";
import { Key } from "../ui/key";
import { Lamp, type LampTone } from "../ui/lamp";
import { Plate } from "../ui/plate";
import { ErrorState, Loading } from "../ui/state";

const route = getRouteApi("/agent");

/** Environment variables the kernel reads to configure the built-in agent. */
const AGENT_ENV = [
  {
    name: "DOMUSD_AGENT_BASE_URL",
    example: "https://api.openai.com/v1",
    note: "OpenAI-compatible LLM endpoint (cloud provider, LiteLLM, or local gateway).",
  },
  {
    name: "DOMUSD_AGENT_API_KEY",
    example: "sk-…",
    note: "API key for the model endpoint.",
  },
  {
    name: "DOMUSD_AGENT_MODEL",
    example: "deepseek-chat",
    note: "Model identifier. Setting base URL, key, and model turns the agent on.",
  },
  {
    name: "DOMUSD_AGENT_AUTONOMY",
    example: "direct",
    note: "`direct` (default) applies validated commits and leases; `propose` drafts and simulates only.",
  },
] as const;

const STARTERS: { prompt: string; icon: LucideIcon }[] = [
  { prompt: "Triage broken integrations", icon: Stethoscope },
  { prompt: "Why didn't the grow lights turn on?", icon: Lightbulb },
  { prompt: "Draft a 45m auto-off rule for the towel warmer", icon: Timer },
  { prompt: "What changed around the house in the last hour?", icon: Activity },
];

const AUTONOMY: Record<
  AgentAutonomy,
  { tone: LampTone; text: string; hint: string }
> = {
  direct: {
    tone: "warn",
    text: "Direct",
    hint: "The agent may change device state itself, holding agent-priority leases.",
  },
  propose: {
    tone: "steel",
    text: "Propose",
    hint: "The agent drafts changes and rules for you to review; it won't act on devices.",
  },
};

/*
 * The workspace fills the viewport below the page title so the thread and the
 * session list scroll on their own while the composer stays docked. The
 * offsets cover the shell header, page title and, on phones, the tab bar.
 */
const WORKSPACE_HEIGHT =
  "h-[max(30rem,calc(100dvh-20rem))] md:h-[max(32rem,calc(100dvh-13rem))]";

function AutonomyBadge({ autonomy }: { autonomy: AgentAutonomy }) {
  const mode = AUTONOMY[autonomy];
  return (
    <span
      title={mode.hint}
      className="well inline-flex h-6 items-center gap-1.5 rounded-full px-2.5 text-xs font-semibold tracking-wide text-ink uppercase"
    >
      <Lamp tone={mode.tone} size="sm" />
      {mode.text}
    </span>
  );
}

function StatusLine({ status }: { status: AgentStatusResponse }) {
  return (
    <span className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
      <span className="flex items-center gap-2">
        <Lamp tone="ok" />
        <span className="font-mono text-sm text-ink">
          {status.model ?? "Default model"}
        </span>
      </span>
      <AutonomyBadge autonomy={status.autonomy} />
    </span>
  );
}

function Disabled() {
  return (
    <Plate title="The built-in agent is off" className="max-w-3xl">
      <div className="grid gap-4">
        <p className="max-w-prose text-ink-2">
          domusd ships with a steward agent that can read your topology, traces
          and driver health, triage what's broken, and draft rules. It runs
          inside the kernel against the same typed API as this console. Set
          these environment variables on the kernel and restart it to turn it
          on.
        </p>
        <dl className="well grid gap-3 rounded-[12px] p-4">
          {AGENT_ENV.map((variable) => (
            <div
              key={variable.name}
              className="grid gap-x-4 gap-y-0.5 sm:grid-cols-[15rem_minmax(0,1fr)]"
            >
              <dt className="font-mono text-sm font-medium break-all text-ink">
                {variable.name}
              </dt>
              <dd className="text-sm text-ink-2">
                {variable.note}{" "}
                <span className="font-mono text-xs text-ink-3">
                  e.g. {variable.example}
                </span>
              </dd>
            </div>
          ))}
        </dl>
        <p className="text-sm text-ink-3">
          Sessions are stored in the kernel's database, so they survive
          restarts.
        </p>
      </div>
    </Plate>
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
          "grid gap-0.5 rounded-[10px] border border-transparent px-3 py-2.5",
          active ? "cap" : "hover:bg-cap/50",
        )}
      >
        <span className="flex min-w-0 items-center gap-2">
          <span
            className={cx(
              "min-w-0 flex-1 truncate font-medium",
              active ? "text-ink" : "text-ink-2",
            )}
          >
            {session.title.trim() || "Untitled session"}
          </span>
          {session.running && (
            <Lamp tone="lit" size="sm" pulse label="Agent is working" />
          )}
        </span>
        <span className="flex items-center gap-2 text-xs text-ink-3">
          {session.running ? (
            <span className="font-medium text-ink-2">Working…</span>
          ) : (
            <span className="tabular-nums">
              {session.message_count === 1
                ? "1 message"
                : `${session.message_count} messages`}
            </span>
          )}
          <span aria-hidden>·</span>
          <time
            dateTime={session.updated_at}
            title={`Started ${formatTimestamp(session.created_at)}`}
          >
            {formatRelative(
              session.updated_at,
              // A session updated since the last tick isn't in the future.
              Math.max(now, Date.parse(session.updated_at)),
            )}
          </time>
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
}: {
  selected: string | undefined;
  open: boolean;
  onPick: () => void;
  onNew: () => void;
}) {
  const sessions = useQuery(agentSessionsQuery);
  const now = useNow(30_000);
  const list = [...(sessions.data?.sessions ?? [])].sort((a, b) =>
    b.updated_at.localeCompare(a.updated_at),
  );
  return (
    <aside
      aria-label="Sessions"
      className={cx(
        "absolute inset-y-0 left-0 z-30 w-[min(20rem,88%)] flex-col border-r border-rule bg-plate lg:static lg:z-auto lg:flex lg:w-auto lg:bg-[color-mix(in_oklab,var(--well)_40%,var(--plate))]",
        open ? "flex" : "hidden",
      )}
    >
      <header className="flex h-14 shrink-0 items-center justify-between gap-2 border-b border-rule/70 pr-2 pl-4">
        <h2 className="flex items-baseline gap-2 font-display text-lg font-semibold text-ink">
          Sessions
          {list.length > 0 && (
            <span className="text-sm font-medium text-ink-3 tabular-nums">
              {list.length}
            </span>
          )}
        </h2>
        <Key size="sm" onClick={onNew}>
          <Plus className="size-3.5" />
          New
        </Key>
      </header>
      <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain p-2">
        {sessions.isPending && <Loading rows={4} className="[&>*]:h-14" />}
        {sessions.isError && (
          <ErrorState
            error={sessions.error}
            title="Couldn't load sessions"
            onRetry={() => void sessions.refetch()}
          />
        )}
        {sessions.isSuccess && list.length === 0 && (
          <p className="p-3 text-sm text-ink-2">
            No sessions yet. Ask something or run a triage to start one.
          </p>
        )}
        {list.length > 0 && (
          <ul className="grid gap-1">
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

function Starters({
  onPick,
  onTriage,
  triaging,
}: {
  onPick: (prompt: string) => void;
  onTriage: () => void;
  triaging: boolean;
}) {
  return (
    <div className="flex min-h-0 flex-1 overflow-y-auto">
      <div className="m-auto w-full max-w-2xl px-4 py-8 sm:px-6">
        <ConversationEmptyState icon={<Sparkles />} title="Ask the steward">
          <p className="text-ink-2">
            It reads entities, leases, traces and driver health, explains why a
            device is in its state, and drafts rules for your configuration.
          </p>
        </ConversationEmptyState>
        <ul className="mt-6 grid gap-2 sm:grid-cols-2" aria-label="Suggestions">
          {STARTERS.map(({ prompt, icon: Icon }) => (
            <li key={prompt} className="grid">
              <button
                type="button"
                onClick={() => onPick(prompt)}
                className="cap flex items-start gap-3 rounded-[12px] p-3 text-left text-[15px] leading-snug text-ink active:cap-pressed"
              >
                <Icon
                  className="mt-0.5 size-4 shrink-0 text-ink-3"
                  strokeWidth={1.75}
                />
                {prompt}
              </button>
            </li>
          ))}
        </ul>
        <p className="mt-4 text-center text-sm text-ink-3">
          Or{" "}
          <button
            type="button"
            onClick={onTriage}
            disabled={triaging}
            className="font-medium text-signal underline decoration-1 underline-offset-3 disabled:opacity-50"
          >
            run a full triage
          </button>{" "}
          of drivers, discovery and stale sensors.
        </p>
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

  const runTriage = () =>
    triage.mutate(undefined, {
      onSuccess: (accepted) => open(accepted.session_id),
    });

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
      ? "New session"
      : detail?.title.trim() || (session.isPending ? "" : "Untitled session");

  return (
    <>
      <PageTitle
        title="Agent"
        actions={
          <Key
            onClick={runTriage}
            disabled={triage.isPending}
            className="font-semibold"
          >
            {triage.isPending ? (
              <Lamp tone="lit" size="sm" pulse />
            ) : (
              <Stethoscope className="size-4 text-signal" />
            )}
            {triage.isPending ? "Starting triage" : "Run triage"}
          </Key>
        }
      >
        <StatusLine status={status} />
      </PageTitle>

      <div
        className={cx(
          "plate relative grid grid-cols-[minmax(0,1fr)] grid-rows-[minmax(0,1fr)] overflow-hidden rounded-[18px] lg:grid-cols-[18rem_minmax(0,1fr)]",
          WORKSPACE_HEIGHT,
        )}
      >
        {railOpen && (
          <button
            type="button"
            aria-label="Close sessions"
            onClick={() => setRailOpen(false)}
            className="absolute inset-0 z-20 bg-[color-mix(in_oklab,var(--ink)_18%,transparent)] lg:hidden"
          />
        )}
        <SessionRail
          selected={selected}
          open={railOpen}
          onPick={() => setRailOpen(false)}
          onNew={newSession}
        />

        <section
          aria-label={title || "Session"}
          className="flex min-h-0 min-w-0 flex-col"
        >
          <header className="flex h-14 shrink-0 items-center gap-2 border-b border-rule/70 px-2 sm:px-4">
            <Key
              tone="quiet"
              size="icon"
              className="lg:hidden"
              aria-label={railOpen ? "Hide sessions" : "Show sessions"}
              aria-expanded={railOpen}
              onClick={() => setRailOpen((value) => !value)}
            >
              {railOpen ? (
                <X className="size-4" />
              ) : (
                <PanelLeft className="size-4" />
              )}
            </Key>
            <h2 className="min-w-0 flex-1 truncate font-display text-lg leading-tight font-semibold text-ink">
              {title}
            </h2>
            {running && (
              <span className="well inline-flex h-6 shrink-0 items-center gap-1.5 rounded-full px-2.5 text-xs font-semibold tracking-wide text-ink-2 uppercase">
                <Lamp tone="lit" size="sm" pulse />
                Running
              </span>
            )}
            <Key
              size="sm"
              tone="quiet"
              className="lg:hidden"
              onClick={newSession}
            >
              <Plus className="size-3.5" />
              New
            </Key>
          </header>

          <ThreadPane
            selected={selected}
            session={session}
            pendingPrompt={pendingPrompt}
            onStarter={submit}
            onTriage={runTriage}
            triaging={triage.isPending}
            onReset={newSession}
            retrying={send.isPending}
          />

          <div className="shrink-0 border-t border-rule/70 px-3 py-3 sm:px-6">
            <PromptInput
              className="mx-auto max-w-3xl"
              value={draft}
              onChange={setDraft}
              onSubmit={() => submit(draft)}
              onStop={
                selected === undefined
                  ? undefined
                  : () => cancel.mutate(selected)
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
                running ? (
                  "Keeps running if you leave or refresh this page."
                ) : (
                  <>
                    <kbd className="font-sans font-semibold">Enter</kbd> to send
                    · <kbd className="font-sans font-semibold">Shift+Enter</kbd>{" "}
                    for a new line
                  </>
                )
              }
            />
          </div>
        </section>
      </div>
    </>
  );
}

function ThreadPane({
  selected,
  session,
  pendingPrompt,
  onStarter,
  onTriage,
  triaging,
  onReset,
  retrying,
}: {
  selected: string | undefined;
  session: UseQueryResult<AgentSessionDetail>;
  pendingPrompt: string | null;
  onStarter: (prompt: string) => void;
  onTriage: () => void;
  triaging: boolean;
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
    return (
      <Starters onPick={onStarter} onTriage={onTriage} triaging={triaging} />
    );
  }
  if (session.isError) {
    return (
      <div className="flex min-h-0 flex-1 overflow-y-auto">
        <div className="m-auto grid w-full max-w-xl justify-items-start gap-3 p-6">
          <ErrorState
            error={session.error}
            title="Couldn't open this session"
            onRetry={() => void session.refetch()}
            className="w-full"
          />
          <Key size="sm" onClick={onReset}>
            <Plus className="size-3.5" />
            Start a new session
          </Key>
        </div>
      </div>
    );
  }
  if (session.data === undefined) {
    return (
      <div className="min-h-0 flex-1 overflow-hidden">
        <Loading
          rows={3}
          className="mx-auto max-w-3xl px-4 pt-6 sm:px-6 [&>*]:h-20"
          label="Loading session"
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
    return (
      <Starters onPick={onStarter} onTriage={onTriage} triaging={triaging} />
    );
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

export function AgentRoute() {
  const status = useQuery(agentStatusQuery);

  if (status.data?.enabled === true) {
    return <Workspace status={status.data} />;
  }

  return (
    <>
      <PageTitle title="Agent">
        {status.data?.enabled === false
          ? "A built-in steward that triages your home and drafts rules."
          : "Checking whether the built-in agent is configured."}
      </PageTitle>
      {status.isPending && <Loading rows={2} />}
      {status.isError && (
        <ErrorState
          error={status.error}
          title="Couldn't reach the agent"
          onRetry={() => void status.refetch()}
        />
      )}
      {status.data?.enabled === false && <Disabled />}
    </>
  );
}
