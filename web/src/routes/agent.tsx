import { useQuery, type UseQueryResult } from "@tanstack/react-query";
import { getRouteApi, Link } from "@tanstack/react-router";
import {
  Check,
  GitCompareArrows,
  PanelLeft,
  Pencil,
  Plus,
  Trash2,
  X,
} from "lucide-react";
import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";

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
import { ModelPicker, useStewardModel } from "../components/ai/model-picker";
import { PromptInput } from "../components/ai/prompt-input";
import {
  runFromActive,
  useAgentRunStream,
  type LiveRun,
} from "../lib/agent-stream";
import {
  ApiError,
  type AgentSessionDetail,
  type AgentSessionSummary,
} from "../lib/api";
import {
  admitFiles,
  readAttachment,
  toWire,
  type DraftAttachment,
} from "../lib/attachments";
import { configChanges } from "../lib/config-changes";
import {
  useCancelAgentRun,
  useDeleteAgentSession,
  useRenameAgentSession,
  useSendAgentMessage,
} from "../lib/mutations";
import {
  agentSessionQuery,
  agentSessionsQuery,
  agentStatusQuery,
} from "../lib/queries";
import {
  readString,
  readStringMap,
  writeString,
  writeStringMap,
} from "../lib/storage";
import { formatRelative, formatTimestamp, useNow } from "../lib/time";
import { toast } from "../lib/toast";
import { Button } from "../ui/button";
import { cx } from "../ui/cx";
import { ErrorState, Loading } from "../ui/state";

const route = getRouteApi("/agent");

/** The Changes panel carries the diff renderer; load it when first opened. */
const ChangesPanel = lazy(() =>
  import("../components/changes-panel").then((module) => ({
    default: module.ChangesPanel,
  })),
);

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
  "Triage broken integrations and offline devices",
  "Summarize my current automations and any conflicts",
  "Draft an auto-off rule for a switch or light",
  "What changed around the house in the last hour?",
] as const;

/** The chat this browser last had open, reopened when you come back. */
const LAST_SESSION_KEY = "domusd:steward:lastSession";
/** Unsent text per chat, so switching chats or pages never loses a draft. */
const DRAFTS_KEY = "domusd:steward:drafts";
/** The draft slot for a chat that doesn't exist yet. */
const NEW_DRAFT = "__new__";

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

function SessionRail({
  sessions,
  list,
  selected,
  open,
  onPick,
  onNew,
  onRename,
  onDelete,
}: {
  sessions: UseQueryResult<unknown>;
  list: readonly AgentSessionSummary[];
  selected: string | undefined;
  open: boolean;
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
        "absolute inset-y-0 left-0 z-30 w-[min(17rem,85%)] flex-col border-r border-line bg-surface shadow-[8px_0_24px_-12px_rgb(0_0_0/0.2)] lg:static lg:z-auto lg:flex lg:w-auto lg:shadow-none",
        open ? "flex" : "hidden",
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
          It reads devices, overrides, traces and driver health, explains why
          something is in its state, and drafts rules for your configuration.
          Attach a screenshot if it helps.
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

type Pending = {
  sessionId: string | null;
  content: string;
  attachments: DraftAttachment[];
};

/**
 * Follows a session's run while it's going. Before the stream connects it
 * draws what the server already reported.
 */
function useLiveRun(session: AgentSessionDetail | undefined): LiveRun | null {
  const stream = useAgentRunStream(session?.id, session?.running === true);
  const active = session?.active_run;
  const fallback = useMemo(
    () =>
      active === null || active === undefined ? null : runFromActive(active),
    [active],
  );
  return session?.running === true ? (stream.run ?? fallback) : null;
}

function Thread({
  session,
  run,
  pending,
  onRetry,
  retrying,
}: {
  session: AgentSessionDetail;
  run: LiveRun | null;
  pending: Pending | null;
  onRetry: (prompt: string) => void;
  retrying: boolean;
}) {
  const showLive = session.running || pending !== null;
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
        {pending !== null && <PendingTurn pending={pending} />}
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

function PendingTurn({ pending }: { pending: Pending }) {
  return (
    <PendingPrompt
      content={pending.content}
      images={pending.attachments.map((item) => ({
        name: item.name,
        url: item.url,
      }))}
    />
  );
}

function ThreadPane({
  selected,
  session,
  run,
  pending,
  restoring,
  onStarter,
  onReset,
  retrying,
}: {
  selected: string | undefined;
  session: UseQueryResult<AgentSessionDetail>;
  run: LiveRun | null;
  pending: Pending | null;
  restoring: boolean;
  onStarter: (prompt: string) => void;
  onReset: () => void;
  retrying: boolean;
}) {
  const loading = (
    <div className="min-h-0 flex-1 overflow-hidden">
      <Loading
        rows={4}
        className="mx-auto max-w-[640px] px-4 pt-6 sm:px-0 [&>*]:h-14"
        label="Loading chat"
      />
    </div>
  );
  if (selected === undefined) {
    if (pending !== null) {
      // Creating the session; the thread takes over once it exists.
      return (
        <Conversation>
          <ConversationContent>
            <PendingTurn pending={pending} />
            <LiveTurn run={null} />
          </ConversationContent>
        </Conversation>
      );
    }
    return restoring ? loading : <Starters onPick={onStarter} />;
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
    return loading;
  }
  const detail = session.data;
  if (
    detail.messages.length === 0 &&
    !detail.running &&
    pending === null &&
    (detail.last_error ?? null) === null
  ) {
    return <Starters onPick={onStarter} />;
  }
  return (
    <Thread
      key={detail.id}
      session={detail}
      run={run}
      pending={pending}
      onRetry={onStarter}
      retrying={retrying}
    />
  );
}

/** Unsent text per chat, kept in this browser until it's sent. */
function useDrafts() {
  const [drafts, setDrafts] = useState(() => readStringMap(DRAFTS_KEY));
  useEffect(() => writeStringMap(DRAFTS_KEY, drafts), [drafts]);
  const set = useCallback(
    (key: string, text: string | ((current: string) => string)) =>
      setDrafts((current) => {
        const value =
          typeof text === "function" ? text(current[key] ?? "") : text;
        if ((current[key] ?? "") === value) {
          return current;
        }
        const next = { ...current };
        if (value === "") {
          delete next[key];
        } else {
          next[key] = value;
        }
        return next;
      }),
    [],
  );
  return { get: (key: string) => drafts[key] ?? "", set };
}

/** Images waiting in the composer, per chat, for this page visit only. */
function useAttachments() {
  const [byKey, setByKey] = useState<Record<string, DraftAttachment[]>>({});
  const set = (
    key: string,
    update: (current: DraftAttachment[]) => DraftAttachment[],
  ) =>
    setByKey((current) => ({ ...current, [key]: update(current[key] ?? []) }));
  const add = (key: string, files: File[], existing: number) => {
    const { accepted, rejected } = admitFiles(files, existing);
    if (rejected.length > 0) {
      toast({
        tone: "fault",
        title:
          rejected.length === 1
            ? "One image wasn't attached"
            : `${rejected.length} images weren't attached`,
        body: rejected.join(" "),
      });
    }
    const picked = accepted.flatMap((index) => {
      const file = files[index];
      return file === undefined ? [] : [file];
    });
    void Promise.allSettled(picked.map(readAttachment)).then((results) => {
      const read = results.flatMap((result) =>
        result.status === "fulfilled" ? [result.value] : [],
      );
      if (read.length < results.length) {
        toast({ tone: "fault", title: "Couldn't read an image" });
      }
      if (read.length > 0) {
        set(key, (current) => [...current, ...read].slice(0, 4));
      }
    });
  };
  return {
    get: (key: string) => byKey[key] ?? [],
    add,
    remove: (key: string, id: string) =>
      set(key, (current) => current.filter((item) => item.id !== id)),
    replace: (key: string, items: DraftAttachment[]) => set(key, () => items),
  };
}

function Workspace() {
  const search = route.useSearch();
  const navigate = route.useNavigate();
  const selected = search.session;
  const send = useSendAgentMessage();
  const cancel = useCancelAgentRun();
  const rename = useRenameAgentSession();
  const remove = useDeleteAgentSession();
  const steward = useStewardModel();
  const drafts = useDrafts();
  const attachments = useAttachments();
  const [railOpen, setRailOpen] = useState(false);
  const [pending, setPending] = useState<Pending | null>(null);
  const [changesOpen, setChangesOpen] = useState(false);
  const input = useRef<HTMLTextAreaElement>(null);

  const sessions = useQuery(agentSessionsQuery);
  const list = useMemo(
    () =>
      [...(sessions.data?.sessions ?? [])].sort((a, b) =>
        b.updated_at.localeCompare(a.updated_at),
      ),
    [sessions.data],
  );

  const session = useQuery({
    ...agentSessionQuery(selected ?? ""),
    enabled: selected !== undefined,
  });
  const detail = selected === undefined ? undefined : session.data;
  const running = detail?.running === true;
  const run = useLiveRun(detail);
  const changes = useMemo(
    () => (detail === undefined ? [] : configChanges(detail.messages, run)),
    [detail, run],
  );

  const open = (id: string | undefined) =>
    void navigate({
      search: id === undefined ? { new: true } : { session: id },
    });
  const focusInput = () => requestAnimationFrame(() => input.current?.focus());

  // Remember the open chat, and forget one the kernel no longer has.
  useEffect(() => {
    if (selected !== undefined) {
      writeString(LAST_SESSION_KEY, selected);
    }
  }, [selected]);
  const missing =
    session.error instanceof ApiError && session.error.status === 404;
  useEffect(() => {
    if (missing && readString(LAST_SESSION_KEY) === selected) {
      writeString(LAST_SESSION_KEY, null);
    }
  }, [missing, selected]);

  // Coming back to the steward reopens the last chat, unless asked for a
  // new one.
  const last =
    selected === undefined && search.new !== true
      ? readString(LAST_SESSION_KEY)
      : null;
  const lastExists = last !== null && list.some((item) => item.id === last);
  const restoring = last !== null && (sessions.isPending || lastExists);
  useEffect(() => {
    if (last === null || !sessions.isSuccess) {
      return;
    }
    if (lastExists) {
      void navigate({ search: { session: last }, replace: true });
    } else {
      writeString(LAST_SESSION_KEY, null);
    }
  }, [last, lastExists, sessions.isSuccess, navigate]);

  // "Ask Steward" elsewhere lands here with a draft for a new chat.
  const setDraft = drafts.set;
  useEffect(() => {
    if (search.prompt === undefined) {
      return;
    }
    setDraft(NEW_DRAFT, search.prompt);
    void navigate({ search: { new: true }, replace: true });
    requestAnimationFrame(() => input.current?.focus());
  }, [search.prompt, setDraft, navigate]);

  const draftKey = selected ?? NEW_DRAFT;
  const draft = drafts.get(draftKey);
  const attached = attachments.get(draftKey);

  const submit = (text: string, files: DraftAttachment[] = []) => {
    const content = text.trim();
    if ((content === "" && files.length === 0) || send.isPending || running) {
      return;
    }
    const origin = selected ?? null;
    const key = draftKey;
    drafts.set(key, "");
    if (files.length > 0) {
      attachments.replace(key, []);
    }
    setPending({ sessionId: origin, content, attachments: files });
    send.mutate(
      {
        sessionId: origin,
        content,
        model: steward.model,
        reasoningEffort: steward.reasoningEffort,
        attachments: files.map(toWire),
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
        onError: () => {
          drafts.set(key, (current) => current || content);
          if (files.length > 0) {
            attachments.replace(key, files);
          }
        },
      },
    );
  };

  const newSession = () => {
    open(undefined);
    setRailOpen(false);
    focusInput();
  };

  const deleteSession = (id: string) => {
    remove.mutate(id, {
      onSuccess: () => {
        if (readString(LAST_SESSION_KEY) === id) {
          writeString(LAST_SESSION_KEY, null);
        }
        drafts.set(id, "");
        attachments.replace(id, []);
        if (id === selected) {
          const next = list.find((item) => item.id !== id);
          void navigate({
            search: next === undefined ? { new: true } : { session: next.id },
            replace: true,
          });
        }
      },
    });
  };

  // Show a prompt in flight only in the thread it was sent to.
  const pendingHere =
    pending !== null && (pending.sessionId ?? undefined) === selected
      ? pending
      : null;

  const title =
    selected === undefined
      ? "New chat"
      : detail?.title.trim() || (session.isPending ? "" : "Untitled chat");

  return (
    <div
      className={cx(
        "relative grid h-full grid-cols-[minmax(0,1fr)] grid-rows-[minmax(0,1fr)] overflow-hidden lg:grid-cols-[240px_minmax(0,1fr)]",
        changesOpen && "xl:grid-cols-[220px_minmax(380px,1fr)_minmax(0,1.3fr)]",
      )}
    >
      {railOpen && (
        <button
          type="button"
          aria-label="Close chats"
          onClick={() => setRailOpen(false)}
          className="absolute inset-0 z-20 bg-ink/15 lg:hidden"
        />
      )}
      <SessionRail
        sessions={sessions}
        list={list}
        selected={selected}
        open={railOpen}
        onPick={() => setRailOpen(false)}
        onNew={newSession}
        onRename={(sessionId, next) =>
          rename.mutate({ sessionId, title: next })
        }
        onDelete={deleteSession}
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
          <Button
            variant={changesOpen ? "default" : "ghost"}
            size={changes.length > 0 ? "sm" : "icon"}
            aria-label={
              changes.length > 0
                ? `Changes, ${changes.length} config ${changes.length === 1 ? "commit" : "commits"}`
                : "Changes"
            }
            aria-expanded={changesOpen}
            title="Config changes made in this chat"
            onClick={() => setChangesOpen((value) => !value)}
          >
            <GitCompareArrows className="size-3.5" />
            {changes.length > 0 && (
              <>
                Changes
                <span className="text-ink-3 tabular-nums">
                  {changes.length}
                </span>
              </>
            )}
          </Button>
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
          run={run}
          pending={pendingHere}
          restoring={restoring}
          onStarter={(prompt) => submit(prompt)}
          onReset={newSession}
          retrying={send.isPending}
        />

        <div className="shrink-0 px-3 pt-1 pb-3 sm:px-6">
          <PromptInput
            className="mx-auto max-w-[640px]"
            value={draft}
            onChange={(text) => drafts.set(draftKey, text)}
            onSubmit={() => submit(draft, attached)}
            onStop={
              selected === undefined ? undefined : () => cancel.mutate(selected)
            }
            attachments={attached}
            onAddFiles={(files) =>
              attachments.add(draftKey, files, attached.length)
            }
            onRemoveAttachment={(id) => attachments.remove(draftKey, id)}
            toolbar={<ModelPicker value={steward} disabled={running} />}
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

      {changesOpen && (
        <Suspense
          fallback={
            <aside className="absolute inset-y-0 right-0 z-30 w-full border-l border-line bg-surface sm:w-[min(40rem,100%)] xl:static xl:w-auto">
              <Loading rows={4} className="p-4" label="Loading changes" />
            </aside>
          }
        >
          <ChangesPanel
            key={selected ?? NEW_DRAFT}
            changes={changes}
            onClose={() => setChangesOpen(false)}
          />
        </Suspense>
      )}
    </div>
  );
}

export function AgentRoute() {
  const status = useQuery(agentStatusQuery);
  if (status.data?.enabled === true) {
    return <Workspace />;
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
