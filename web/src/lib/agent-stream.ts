import { useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";

import type {
  ActiveAgentRun,
  ActiveToolCall,
  ActiveToolStatus,
  AgentMessage,
  AgentMessagePart,
  AgentSessionDetail,
  AgentStreamEvent,
  AgentToolCallRecord,
} from "./api";
import { keys } from "./queries";

export type { AgentStreamEvent } from "./api";

/* ---------------------------------------------------------------------------
 * Events from `GET /api/v1/agent/sessions/{id}/stream`
 *
 * Each SSE frame is named after its event (`event: text_delta`) and carries
 * the same event as JSON in `data:`, typed by the generated
 * `AgentStreamEvent` schema.
 * ------------------------------------------------------------------------- */

/** Every SSE event name, checked against the schema in both directions. */
const STREAM_EVENT_TYPES: Record<AgentStreamEvent["type"], true> = {
  snapshot: true,
  run_started: true,
  thinking_delta: true,
  tool_call_started: true,
  tool_call_finished: true,
  text_delta: true,
  run_completed: true,
  run_failed: true,
  run_cancelled: true,
};

type Fields = Record<string, unknown>;

function isFields(value: unknown): value is Fields {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function text(fields: Fields, key: string): string | null {
  const value = fields[key];
  return typeof value === "string" ? value : null;
}

function isToolStatus(value: unknown): value is ActiveToolStatus {
  return value === "running" || value === "ok" || value === "error";
}

function isToolCallRecord(value: unknown): value is AgentToolCallRecord {
  return (
    isFields(value) &&
    typeof value.tool === "string" &&
    isFields(value.arguments) &&
    typeof value.result === "string" &&
    typeof value.ok === "boolean"
  );
}

function isActiveToolCall(value: unknown): value is ActiveToolCall {
  return (
    isFields(value) &&
    typeof value.id === "string" &&
    typeof value.tool === "string" &&
    isFields(value.arguments) &&
    isToolStatus(value.status)
  );
}

/** Reads one ordered part, or returns null for anything unrecognised. */
function parsePart(value: unknown): AgentMessagePart | null {
  if (!isFields(value)) {
    return null;
  }
  switch (value.type) {
    case "reasoning":
    case "text": {
      const body = text(value, "text");
      return body === null ? null : { type: value.type, text: body };
    }
    case "tool_call": {
      const id = text(value, "id");
      const tool = text(value, "tool");
      if (id === null || tool === null || !isToolStatus(value.status)) {
        return null;
      }
      return {
        type: "tool_call",
        id,
        tool,
        arguments: isFields(value.arguments) ? value.arguments : {},
        status: value.status,
        result: text(value, "result"),
      };
    }
    default: {
      return null;
    }
  }
}

function parseParts(value: unknown): AgentMessagePart[] {
  if (!Array.isArray(value)) {
    return [];
  }
  return value
    .map(parsePart)
    .filter((part): part is AgentMessagePart => part !== null);
}

function parseMessage(value: unknown): AgentMessage | null {
  if (
    !isFields(value) ||
    typeof value.id !== "string" ||
    typeof value.role !== "string" ||
    typeof value.content !== "string" ||
    typeof value.created_at !== "string" ||
    !Array.isArray(value.tool_calls) ||
    !value.tool_calls.every(isToolCallRecord)
  ) {
    return null;
  }
  return {
    id: value.id,
    role: value.role,
    content: value.content,
    thinking: text(value, "thinking") ?? "",
    tool_calls: value.tool_calls,
    parts: parseParts(value.parts),
    created_at: value.created_at,
  };
}

function parseActiveRun(value: unknown): ActiveAgentRun | null {
  if (
    !isFields(value) ||
    typeof value.session_id !== "string" ||
    typeof value.started_at !== "string" ||
    !Array.isArray(value.tool_calls) ||
    !value.tool_calls.every(isActiveToolCall)
  ) {
    return null;
  }
  return {
    session_id: value.session_id,
    started_at: value.started_at,
    thinking: text(value, "thinking") ?? "",
    text: text(value, "text") ?? "",
    tool_calls: value.tool_calls,
    parts: parseParts(value.parts),
  };
}

/** Parses one `data:` payload, or returns null for anything unrecognised. */
export function parseStreamEvent(data: string): AgentStreamEvent | null {
  let parsed: unknown;
  try {
    parsed = JSON.parse(data);
  } catch {
    return null;
  }
  if (!isFields(parsed)) {
    return null;
  }
  switch (parsed.type) {
    case "snapshot": {
      return {
        type: "snapshot",
        running: parsed.running === true,
        active_run: parseActiveRun(parsed.active_run) ?? undefined,
        last_error: text(parsed, "last_error") ?? undefined,
      };
    }
    case "run_started": {
      return {
        type: "run_started",
        session_id: text(parsed, "session_id") ?? "",
        started_at: text(parsed, "started_at") ?? new Date().toISOString(),
      };
    }
    case "thinking_delta":
    case "text_delta": {
      const delta = text(parsed, "text");
      return delta === null ? null : { type: parsed.type, text: delta };
    }
    case "tool_call_started": {
      const id = text(parsed, "id");
      const tool = text(parsed, "tool");
      if (id === null || tool === null) {
        return null;
      }
      const args = parsed.arguments;
      return {
        type: "tool_call_started",
        id,
        tool,
        arguments: isFields(args) ? args : {},
      };
    }
    case "tool_call_finished": {
      const id = text(parsed, "id");
      const tool = text(parsed, "tool");
      if (id === null || tool === null) {
        return null;
      }
      return {
        type: "tool_call_finished",
        id,
        tool,
        ok: parsed.ok === true,
        result: text(parsed, "result") ?? "",
      };
    }
    case "run_completed": {
      const message = parseMessage(parsed.message);
      return message === null ? null : { type: "run_completed", message };
    }
    case "run_failed": {
      return {
        type: "run_failed",
        error: text(parsed, "error") ?? "The steward stopped unexpectedly.",
      };
    }
    case "run_cancelled": {
      return { type: "run_cancelled" };
    }
    default: {
      return null;
    }
  }
}

/* ---------------------------------------------------------------------------
 * The run in flight, folded from stream events into ordered parts
 * ------------------------------------------------------------------------- */

/** When a reasoning part began and ended, where the stream saw it happen. */
export type PartTiming = { startedAt?: number | null; endedAt?: number | null };

/** One ordered part of a turn, with timing for reasoning seen live. */
export type LivePart = AgentMessagePart & PartTiming;

/** What the steward is doing right now. */
export type RunPhase =
  | "starting"
  | "thinking"
  | "tools"
  | "between"
  | "writing";

export type LiveRun = {
  startedAt: number;
  /** Reasoning, tool calls and text in the exact order they happened. */
  parts: LivePart[];
};

function parseTime(iso: string, fallback: number): number {
  const time = Date.parse(iso);
  return Number.isNaN(time) ? fallback : time;
}

function freshRun(startedAt: number): LiveRun {
  return { startedAt, parts: [] };
}

/**
 * Orders a turn recorded before the kernel kept parts: reasoning, then tool
 * calls, then the reply. Only used when `parts` is empty.
 */
export function legacyParts(
  thinking: string,
  calls: readonly {
    id: string;
    tool: string;
    arguments: Record<string, unknown>;
    status: ActiveToolStatus;
    result?: string | null;
  }[],
  reply: string,
): AgentMessagePart[] {
  const parts: AgentMessagePart[] = [];
  if (thinking.trim() !== "") {
    parts.push({ type: "reasoning", text: thinking });
  }
  for (const call of calls) {
    parts.push({ type: "tool_call", ...call, result: call.result ?? null });
  }
  if (reply !== "") {
    parts.push({ type: "text", text: reply });
  }
  return parts;
}

/** A finished message's parts in order, rebuilt for older messages. */
export function messageParts(message: AgentMessage): AgentMessagePart[] {
  if (message.parts.length > 0) {
    return message.parts;
  }
  return legacyParts(
    message.thinking,
    message.tool_calls.map((call, index) => ({
      id: `${message.id}:${index}`,
      tool: call.tool,
      arguments: call.arguments,
      status: call.ok ? "ok" : "error",
      result: call.result,
    })),
    message.content,
  );
}

/** Rebuilds the live view from a server-side snapshot of the run. */
export function runFromActive(active: ActiveAgentRun): LiveRun {
  const startedAt = parseTime(active.started_at, Date.now());
  const parts: LivePart[] =
    active.parts.length > 0
      ? active.parts
      : legacyParts(active.thinking, active.tool_calls, active.text);
  // A run that has only thought so far can be timed from its start.
  const only = parts[0];
  if (parts.length === 1 && only?.type === "reasoning") {
    return { startedAt, parts: [{ ...only, startedAt, endedAt: null }] };
  }
  return { startedAt, parts };
}

/**
 * Carries reasoning timings seen live over to a fresh snapshot of the same
 * run, so a reconnect doesn't reset "Thinking 12s" or "Thought for 8s".
 * Parts are matched by position, since a run only ever appends. Reasoning
 * that something has since followed is closed at `now` if it was still open.
 */
export function withTimings(
  previous: LiveRun | null,
  next: LiveRun,
  now: number,
): LiveRun {
  if (previous === null) {
    return next;
  }
  const parts = next.parts.map((part, index): LivePart => {
    const before = previous.parts[index];
    if (part.type !== "reasoning" || before?.type !== "reasoning") {
      return part;
    }
    const followed = index < next.parts.length - 1;
    const startedAt = before.startedAt ?? part.startedAt ?? null;
    const endedAt = before.endedAt ?? part.endedAt ?? (followed ? now : null);
    return { ...part, startedAt, endedAt };
  });
  return { ...next, parts };
}

/** What the run is doing, read from its newest part. */
export function runPhase(run: LiveRun | null): RunPhase {
  const parts = run?.parts ?? [];
  const last = parts.at(-1);
  if (last === undefined) {
    return "starting";
  }
  if (
    parts.some((part) => part.type === "tool_call" && part.status === "running")
  ) {
    return "tools";
  }
  switch (last.type) {
    case "reasoning": {
      return "thinking";
    }
    case "text": {
      return "writing";
    }
    case "tool_call": {
      return "between";
    }
  }
}

/** Marks a trailing reasoning part finished once something else begins. */
function closeReasoning(parts: LivePart[], now: number): LivePart[] {
  const last = parts.at(-1);
  if (last?.type !== "reasoning" || (last.endedAt ?? null) !== null) {
    return parts;
  }
  return [...parts.slice(0, -1), { ...last, endedAt: now }];
}

function replaceAt(
  parts: LivePart[],
  index: number,
  part: LivePart,
): LivePart[] {
  return parts.map((existing, at) => (at === index ? part : existing));
}

/** Folds one incremental event into the run, keeping parts in order. */
export function applyStreamEvent(
  current: LiveRun | null,
  event: AgentStreamEvent,
  now: number,
): LiveRun | null {
  switch (event.type) {
    case "run_started": {
      return freshRun(parseTime(event.started_at, now));
    }
    case "thinking_delta": {
      const run = current ?? freshRun(now);
      const last = run.parts.at(-1);
      if (last?.type === "reasoning") {
        return {
          ...run,
          parts: replaceAt(run.parts, run.parts.length - 1, {
            ...last,
            text: last.text + event.text,
          }),
        };
      }
      return {
        ...run,
        parts: [
          ...run.parts,
          {
            type: "reasoning",
            text: event.text,
            startedAt: now,
            endedAt: null,
          },
        ],
      };
    }
    case "tool_call_started": {
      const run = current ?? freshRun(now);
      const parts = closeReasoning(run.parts, now);
      const call: LivePart = {
        type: "tool_call",
        id: event.id,
        tool: event.tool,
        arguments: event.arguments,
        status: "running",
        result: null,
      };
      const index = parts.findIndex(
        (part) => part.type === "tool_call" && part.id === event.id,
      );
      return {
        ...run,
        parts: index === -1 ? [...parts, call] : replaceAt(parts, index, call),
      };
    }
    case "tool_call_finished": {
      const run = current ?? freshRun(now);
      const parts = closeReasoning(run.parts, now);
      const status: ActiveToolStatus = event.ok ? "ok" : "error";
      const index = parts.findIndex(
        (part) => part.type === "tool_call" && part.id === event.id,
      );
      const existing = parts[index];
      if (existing?.type === "tool_call") {
        return {
          ...run,
          parts: replaceAt(parts, index, {
            ...existing,
            status,
            result: event.result,
          }),
        };
      }
      return {
        ...run,
        parts: [
          ...parts,
          {
            type: "tool_call",
            id: event.id,
            tool: event.tool,
            arguments: {},
            status,
            result: event.result,
          },
        ],
      };
    }
    case "text_delta": {
      const run = current ?? freshRun(now);
      const parts = closeReasoning(run.parts, now);
      const last = parts.at(-1);
      if (last?.type === "text") {
        return {
          ...run,
          parts: replaceAt(parts, parts.length - 1, {
            ...last,
            text: last.text + event.text,
          }),
        };
      }
      return { ...run, parts: [...parts, { type: "text", text: event.text }] };
    }
    default: {
      return current;
    }
  }
}

/* ---------------------------------------------------------------------------
 * Settling the session cache when a run ends
 * ------------------------------------------------------------------------- */

function patchSession(
  queryClient: QueryClient,
  sessionId: string,
  patch: (session: AgentSessionDetail) => AgentSessionDetail,
) {
  queryClient.setQueryData<AgentSessionDetail>(
    keys.agentSession(sessionId),
    (session) => (session === undefined ? session : patch(session)),
  );
}

/** Appends a message to a cached session unless it's already there. */
export function withMessage(
  session: AgentSessionDetail,
  message: AgentMessage,
): AgentSessionDetail {
  return session.messages.some((existing) => existing.id === message.id)
    ? session
    : { ...session, messages: [...session.messages, message] };
}

function settle(
  queryClient: QueryClient,
  sessionId: string,
  event: Extract<
    AgentStreamEvent,
    { type: "run_completed" | "run_failed" | "run_cancelled" }
  >,
) {
  patchSession(queryClient, sessionId, (session) => {
    const stopped = { ...session, running: false, active_run: null };
    switch (event.type) {
      case "run_completed": {
        return { ...withMessage(stopped, event.message), last_error: null };
      }
      case "run_failed": {
        return { ...stopped, last_error: event.error };
      }
      case "run_cancelled": {
        return stopped;
      }
    }
  });
  // The agent may have acted on devices or config, so refresh everything.
  void queryClient.invalidateQueries();
}

/* ---------------------------------------------------------------------------
 * The hook
 * ------------------------------------------------------------------------- */

export type StreamStatus = "idle" | "connecting" | "open" | "retrying";

const MAX_RETRY_MS = 10_000;

function streamUrl(sessionId: string): string {
  return `/api/v1/agent/sessions/${encodeURIComponent(sessionId)}/stream`;
}

/**
 * Follows a session's run over Server-Sent Events while `running` is true.
 *
 * The server opens every connection with a snapshot of the run so far, so a
 * page refresh or a dropped connection picks up exactly where it left off.
 * When the run ends the session cache is settled in place and every query is
 * refetched.
 */
export function useAgentRunStream(
  sessionId: string | undefined,
  running: boolean,
): { run: LiveRun | null; status: StreamStatus } {
  const queryClient = useQueryClient();
  const [state, setState] = useState<{
    sessionId: string | undefined;
    run: LiveRun | null;
    status: StreamStatus;
  }>({ sessionId, run: null, status: "idle" });

  useEffect(() => {
    if (sessionId === undefined || !running) {
      return;
    }
    let source: EventSource | null = null;
    let retryTimer: number | undefined;
    let attempt = 0;
    let done = false;

    const update = (
      next: (current: LiveRun | null) => LiveRun | null,
      status?: StreamStatus,
    ) =>
      setState((current) => {
        const run = current.sessionId === sessionId ? current.run : null;
        return {
          sessionId,
          run: next(run),
          status: status ?? current.status,
        };
      });

    const stop = () => {
      done = true;
      source?.close();
      window.clearTimeout(retryTimer);
      update(() => null, "idle");
    };

    const handle = (event: AgentStreamEvent) => {
      switch (event.type) {
        case "snapshot": {
          if (!event.running) {
            // The run ended before we attached; fetch how it finished.
            patchSession(queryClient, sessionId, (session) => ({
              ...session,
              running: false,
              active_run: null,
              last_error: event.last_error ?? null,
            }));
            stop();
            void queryClient.invalidateQueries({ queryKey: keys.agent });
            return;
          }
          const active = event.active_run;
          const now = Date.now();
          update((current) =>
            active === undefined
              ? (current ?? freshRun(now))
              : withTimings(current, runFromActive(active), now),
          );
          return;
        }
        case "run_completed":
        case "run_failed":
        case "run_cancelled": {
          stop();
          settle(queryClient, sessionId, event);
          return;
        }
        default: {
          const now = Date.now();
          update((run) => applyStreamEvent(run, event, now));
        }
      }
    };

    const connect = () => {
      update((run) => run, attempt === 0 ? "connecting" : "retrying");
      const next = new EventSource(streamUrl(sessionId));
      source = next;
      next.addEventListener("open", () => {
        attempt = 0;
        update((run) => run, "open");
      });
      const onEvent = (message: MessageEvent<unknown>) => {
        if (typeof message.data !== "string") {
          return;
        }
        const event = parseStreamEvent(message.data);
        if (event !== null) {
          handle(event);
        }
      };
      for (const type of Object.keys(STREAM_EVENT_TYPES)) {
        next.addEventListener(type, onEvent);
      }
      next.addEventListener("error", () => {
        if (done) {
          return;
        }
        if (next.readyState !== EventSource.CLOSED) {
          // The browser reconnects on its own; the server resends a snapshot.
          update((run) => run, "retrying");
          return;
        }
        // The server refused the stream. Back off, check whether the run is
        // still going, and try again.
        next.close();
        attempt += 1;
        update((run) => run, "retrying");
        void queryClient.invalidateQueries({
          queryKey: keys.agentSession(sessionId),
        });
        retryTimer = window.setTimeout(
          connect,
          Math.min(MAX_RETRY_MS, 500 * 2 ** attempt),
        );
      });
    };

    connect();
    return () => {
      done = true;
      source?.close();
      window.clearTimeout(retryTimer);
    };
  }, [queryClient, sessionId, running]);

  const current = state.sessionId === sessionId && running;
  return {
    run: current ? state.run : null,
    status: current ? state.status : "idle",
  };
}
