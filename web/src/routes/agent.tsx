import { useQuery } from "@tanstack/react-query";
import { getRouteApi, Link } from "@tanstack/react-router";
import {
  MessagesSquare,
  PanelLeft,
  Plus,
  SendHorizontal,
  Stethoscope,
} from "lucide-react";
import { useEffect, useRef, useState, type RefObject } from "react";

import { MessageItem, Thinking, UserBubble } from "../components/agent-thread";
import { PageTitle } from "../components/shell";
import type {
  AgentAutonomy,
  AgentSessionSummary,
  AgentStatusResponse,
} from "../lib/api";
import { useRunTriage, useSendAgentMessage } from "../lib/mutations";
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
import { Empty, ErrorState, Loading } from "../ui/state";

export type AgentSearch = { session?: string };

export function validateAgentSearch(
  search: Record<string, unknown>,
): AgentSearch {
  const session = search.session;
  return {
    session:
      typeof session === "string" && session !== "" ? session : undefined,
  };
}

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

const STARTERS = [
  "Triage broken integrations",
  "Why didn't the grow lights turn on?",
  "Draft a 45m auto-off rule for the towel warmer",
] as const;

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

function SessionRail({
  selected,
  open,
  onPick,
}: {
  selected: string | undefined;
  open: boolean;
  onPick: () => void;
}) {
  const sessions = useQuery(agentSessionsQuery);
  const now = useNow(30_000);
  const list = [...(sessions.data?.sessions ?? [])].sort((a, b) =>
    b.updated_at.localeCompare(a.updated_at),
  );
  return (
    <Plate
      as="div"
      title="Sessions"
      aside={
        list.length > 0 && <span className="tabular-nums">{list.length}</span>
      }
      className={cx(open ? "block" : "hidden", "lg:sticky lg:top-6 lg:block")}
      bodyClassName="p-2 sm:p-2 lg:max-h-[calc(100dvh-14rem)] lg:overflow-y-auto"
    >
      {sessions.isPending && <Loading rows={3} className="p-2 [&>*]:h-14" />}
      {sessions.isError && (
        <ErrorState
          error={sessions.error}
          title="Couldn't load sessions"
          onRetry={() => void sessions.refetch()}
          className="m-2"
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
    </Plate>
  );
}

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
        <span
          className={cx(
            "truncate font-medium",
            active ? "text-ink" : "text-ink-2",
          )}
        >
          {session.title.trim() || "Untitled session"}
        </span>
        <span className="flex items-center gap-2 text-xs text-ink-3">
          <span className="tabular-nums">
            {session.message_count === 1
              ? "1 message"
              : `${session.message_count} messages`}
          </span>
          <span aria-hidden>·</span>
          <time
            dateTime={session.updated_at}
            title={`Started ${formatTimestamp(session.created_at)}`}
          >
            {formatRelative(session.updated_at, now)}
          </time>
        </span>
      </Link>
    </li>
  );
}

function Starters({ onPick }: { onPick: (prompt: string) => void }) {
  return (
    <Empty
      icon={<MessagesSquare />}
      title="Ask the steward"
      className="border-none p-2 sm:p-4"
    >
      <p>
        It can read entities, leases, traces and driver health, explain why a
        device is in its state, and draft rules for your configuration.
      </p>
      <ul className="mt-4 flex flex-wrap gap-2" aria-label="Suggestions">
        {STARTERS.map((prompt) => (
          <li key={prompt}>
            <Key size="sm" onClick={() => onPick(prompt)}>
              {prompt}
            </Key>
          </li>
        ))}
      </ul>
    </Empty>
  );
}

function useScrollToEnd(
  end: RefObject<HTMLElement | null>,
  sessionId: string | undefined,
  count: number,
) {
  const lastSession = useRef(sessionId);
  useEffect(() => {
    if (count === 0) {
      return;
    }
    const jump =
      lastSession.current !== sessionId ||
      window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    lastSession.current = sessionId;
    end.current?.scrollIntoView({
      block: "end",
      behavior: jump ? "auto" : "smooth",
    });
  }, [end, sessionId, count]);
}

function Composer({
  draft,
  setDraft,
  onSubmit,
  busy,
  inputRef,
}: {
  draft: string;
  setDraft: (value: string) => void;
  onSubmit: () => void;
  busy: boolean;
  inputRef: RefObject<HTMLTextAreaElement | null>;
}) {
  const empty = draft.trim() === "";
  return (
    <form
      className="plate sticky bottom-[calc(4.75rem+env(safe-area-inset-bottom))] z-10 flex items-end gap-2 rounded-[14px] p-2 md:bottom-4"
      onSubmit={(event) => {
        event.preventDefault();
        onSubmit();
      }}
    >
      <label htmlFor="agent-prompt" className="sr-only">
        Message the agent
      </label>
      <textarea
        id="agent-prompt"
        ref={inputRef}
        value={draft}
        rows={1}
        placeholder="Ask about your home, or describe a rule to draft"
        onChange={(event) => setDraft(event.target.value)}
        onKeyDown={(event) => {
          if (
            event.key === "Enter" &&
            !event.shiftKey &&
            !event.nativeEvent.isComposing
          ) {
            event.preventDefault();
            onSubmit();
          }
        }}
        className="well field-sizing-content max-h-48 min-h-10 flex-1 resize-none rounded-[9px] px-3 py-2 text-[15px] leading-6 text-ink placeholder:text-ink-3 focus:outline-none focus-visible:outline-2 focus-visible:outline-signal"
      />
      <Key type="submit" disabled={busy || empty} aria-label="Send">
        <SendHorizontal className="size-4" />
        <span className="hidden sm:inline">{busy ? "Working" : "Send"}</span>
      </Key>
    </form>
  );
}

function Conversation({
  selected,
  pendingPrompt,
  triaging,
  onStarter,
  onReset,
}: {
  selected: string | undefined;
  pendingPrompt: string | null;
  triaging: boolean;
  onStarter: (prompt: string) => void;
  onReset: () => void;
}) {
  const session = useQuery({
    ...agentSessionQuery(selected ?? ""),
    enabled: selected !== undefined,
  });
  const end = useRef<HTMLLIElement>(null);
  const messages = selected === undefined ? [] : (session.data?.messages ?? []);
  const busy = pendingPrompt !== null || triaging;
  useScrollToEnd(end, selected, messages.length + (busy ? 1 : 0));

  const title =
    selected === undefined
      ? "New session"
      : session.data?.title.trim() || "Untitled session";

  if (selected !== undefined && session.isError) {
    return (
      <div className="grid justify-items-start gap-3">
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
    );
  }

  return (
    <section aria-label={title} className="grid min-w-0 gap-4">
      <h2 className="font-display text-xl leading-tight font-semibold text-ink">
        {title}
      </h2>
      {selected !== undefined && session.isPending ? (
        <Loading rows={3} className="[&>*]:h-20" label="Loading session" />
      ) : (
        messages.length === 0 && !busy && <Starters onPick={onStarter} />
      )}
      {(messages.length > 0 || busy) && (
        <ol className="grid gap-6" aria-live="polite">
          {messages.map((message) => (
            <MessageItem key={message.id} message={message} />
          ))}
          {pendingPrompt !== null && (
            <UserBubble content={pendingPrompt} pending />
          )}
          {busy && (
            <Thinking>
              {triaging
                ? "Checking system health, drivers and stale sensors"
                : "Thinking"}
            </Thinking>
          )}
          <li ref={end} aria-hidden className="h-px" />
        </ol>
      )}
    </section>
  );
}

function Workspace({ status }: { status: AgentStatusResponse }) {
  const search = route.useSearch();
  const navigate = route.useNavigate();
  const selected = search.session;
  const send = useSendAgentMessage();
  const triage = useRunTriage();
  const [draft, setDraft] = useState("");
  const [railOpen, setRailOpen] = useState(false);
  const input = useRef<HTMLTextAreaElement>(null);

  const open = (session: string | undefined) =>
    void navigate({ search: session === undefined ? {} : { session } });

  const submit = (text: string) => {
    const content = text.trim();
    if (content === "" || send.isPending) {
      return;
    }
    setDraft("");
    send.mutate(
      { sessionId: selected ?? null, content },
      {
        onSuccess: (turn) => {
          if (turn.session_id !== selected) {
            open(turn.session_id);
          }
        },
        onError: () => setDraft((current) => current || content),
      },
    );
  };

  const runTriage = () =>
    triage.mutate(undefined, { onSuccess: (turn) => open(turn.session_id) });

  const newSession = () => {
    open(undefined);
    setRailOpen(false);
    requestAnimationFrame(() => input.current?.focus());
  };

  // Show the prompt in flight only in the thread it was sent from.
  const pendingPrompt =
    send.isPending && (send.variables.sessionId ?? undefined) === selected
      ? send.variables.content
      : null;

  return (
    <>
      <PageTitle
        title="Agent"
        actions={
          <>
            <Key onClick={newSession}>
              <Plus className="size-4" />
              New session
            </Key>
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
              {triage.isPending ? "Triaging" : "Run triage"}
            </Key>
          </>
        }
      >
        <StatusLine status={status} />
      </PageTitle>

      <div className="grid items-start gap-5 lg:grid-cols-[18rem_minmax(0,1fr)]">
        <div className="grid gap-3">
          <Key
            tone="quiet"
            size="sm"
            className="justify-self-start lg:hidden"
            aria-expanded={railOpen}
            onClick={() => setRailOpen((value) => !value)}
          >
            <PanelLeft className="size-4" />
            {railOpen ? "Hide sessions" : "Sessions"}
          </Key>
          <SessionRail
            selected={selected}
            open={railOpen}
            onPick={() => setRailOpen(false)}
          />
        </div>
        <Plate as="div" bodyClassName="grid gap-5">
          <Conversation
            selected={selected}
            pendingPrompt={pendingPrompt}
            triaging={triage.isPending}
            onStarter={submit}
            onReset={newSession}
          />
          <Composer
            draft={draft}
            setDraft={setDraft}
            onSubmit={() => submit(draft)}
            busy={send.isPending}
            inputRef={input}
          />
        </Plate>
      </div>
    </>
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
