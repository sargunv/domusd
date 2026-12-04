import {
  useQueries,
  useQuery,
  type UseQueryResult,
} from "@tanstack/react-query";
import { getRouteApi } from "@tanstack/react-router";
import { GitCompareArrows, PanelLeft, Plus, X } from "lucide-react";
import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";

import { AgentDisabled, SessionRail } from "../components/agent-rail";
import {
  LiveTurn,
  MessageItem,
  PendingPrompt,
} from "../components/agent-thread";
import type { ProposalApplyContext } from "../components/ai/config-edit-card";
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
  type AgentConfigProposal,
  type AgentSessionDetail,
} from "../lib/api";
import {
  admitFiles,
  readAttachment,
  toWire,
  type DraftAttachment,
} from "../lib/attachments";
import { configChanges, proposalIdsFromChat } from "../lib/config-changes";
import {
  useCancelAgentRun,
  useDeleteAgentSession,
  useRenameAgentSession,
  useSendAgentMessage,
} from "../lib/mutations";
import {
  agentProposalQuery,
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
/** Desktop chat-list sidebar preference. */
const RAIL_OPEN_KEY = "domusd:steward:railOpen";
/** The draft slot for a chat that doesn't exist yet. */
const NEW_DRAFT = "__new__";

/* ---------------------------------------------------------------------------
 * Thread
 * ------------------------------------------------------------------------- */

function Starters({ onPick }: { onPick: (prompt: string) => void }) {
  return (
    <div className="flex min-h-0 flex-1 overflow-y-auto">
      <div className="mx-auto mt-auto w-full max-w-[720px] px-4 pb-4 sm:px-0 md:mb-auto md:pb-0">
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
  proposalContext,
}: {
  session: AgentSessionDetail;
  run: LiveRun | null;
  pending: Pending | null;
  onRetry: (prompt: string) => void;
  retrying: boolean;
  proposalContext?: ProposalApplyContext;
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
          <MessageItem
            key={message.id}
            message={message}
            proposalContext={proposalContext}
          />
        ))}
        {pending !== null && <PendingTurn pending={pending} />}
        {showLive && (
          <LiveTurn
            run={session.running ? run : null}
            proposalContext={proposalContext}
          />
        )}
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
  proposalContext,
}: {
  selected: string | undefined;
  session: UseQueryResult<AgentSessionDetail>;
  run: LiveRun | null;
  pending: Pending | null;
  restoring: boolean;
  onStarter: (prompt: string) => void;
  onReset: () => void;
  retrying: boolean;
  proposalContext?: ProposalApplyContext;
}) {
  const loading = (
    <div className="min-h-0 flex-1 overflow-hidden">
      <Loading
        rows={4}
        className="mx-auto max-w-[720px] px-4 pt-6 sm:px-0 [&>*]:h-14"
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
      proposalContext={proposalContext}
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
  const [desktopRailPref, setDesktopRailPref] = useState(
    () => readString(RAIL_OPEN_KEY) !== "false",
  );
  const [pending, setPending] = useState<Pending | null>(null);
  const [changesOpen, setChangesOpen] = useState(false);
  const input = useRef<HTMLTextAreaElement>(null);

  useEffect(
    () => writeString(RAIL_OPEN_KEY, desktopRailPref ? "true" : "false"),
    [desktopRailPref],
  );
  // Never pin both SessionRail and ChangesPanel simultaneously on desktop —
  // letting Changes take the side-rail slot keeps Chat and Diff roomy (~50/50).
  const desktopRailOpen = desktopRailPref && !changesOpen;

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
  const proposalIds = useMemo(
    () =>
      detail === undefined ? [] : proposalIdsFromChat(detail.messages, run),
    [detail, run],
  );
  const resolvedProposals = useQueries({
    queries: proposalIds.map((id) => agentProposalQuery(id)),
    combine: (results) => {
      const map = new Map<string, AgentConfigProposal>();
      for (const q of results) {
        if (q.data !== undefined) {
          map.set(q.data.id, q.data);
        }
      }
      return map;
    },
  });
  const changes = useMemo(
    () =>
      detail === undefined
        ? []
        : configChanges(detail.messages, run, resolvedProposals),
    [detail, run, resolvedProposals],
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
        autonomy: steward.autonomy,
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
        "relative grid h-full grid-cols-[minmax(0,1fr)] grid-rows-[minmax(0,1fr)] overflow-hidden",
        desktopRailOpen && "lg:grid-cols-[232px_minmax(0,1fr)]",
        changesOpen && "xl:grid-cols-[minmax(440px,1fr)_minmax(440px,1.15fr)]",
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
        desktopOpen={desktopRailOpen}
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
          <Button
            variant="ghost"
            size="icon"
            className="hidden lg:inline-flex"
            aria-label={desktopRailOpen ? "Hide chats" : "Show chats"}
            aria-expanded={desktopRailOpen}
            title={desktopRailOpen ? "Hide chats" : "Show chats"}
            onClick={() => {
              if (changesOpen) {
                setChangesOpen(false);
                setDesktopRailPref(true);
              } else {
                setDesktopRailPref((value) => !value);
              }
            }}
          >
            <PanelLeft className="size-4" />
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
            className={cx(desktopRailOpen && "lg:hidden")}
            aria-label="New chat"
            title="New chat"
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
          proposalContext={
            selected === undefined
              ? undefined
              : {
                  sessionId: selected,
                  model: steward.model,
                  reasoningEffort: steward.reasoningEffort,
                  autonomy: steward.autonomy,
                }
          }
        />

        <div className="shrink-0 px-3 pt-1 pb-3 sm:px-6">
          <PromptInput
            className="mx-auto max-w-[720px]"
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
  return <AgentDisabled />;
}
