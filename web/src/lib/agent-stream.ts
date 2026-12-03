import { useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";

import type {
  ActiveAgentRun,
  ActiveToolCall,
  ActiveToolStatus,
  AgentMessage,
  AgentSessionDetail,
  AgentToolCallRecord,
} from "./api";
import { keys } from "./queries";

/* ---------------------------------------------------------------------------
 * Events from `GET /api/v1/agent/sessions/{id}/stream`
 * ------------------------------------------------------------------------- */

export type AgentStreamEvent =
  | {
      type: "snapshot";
      running: boolean;
      active_run: ActiveAgentRun | null;
      last_error: string | null;
    }
  | { type: "run_started"; session_id: string; started_at: string }
  | { type: "thinking_delta"; text: string }
  | {
      type: "tool_call_started";
      id: string;
      tool: string;
      arguments: Record<string, unknown>;
    }
  | {
      type: "tool_call_finished";
      id: string;
      tool: string;
      ok: boolean;
      result: string;
    }
  | { type: "text_delta"; text: string }
  | { type: "run_completed"; message: AgentMessage }
  | { type: "run_failed"; error: string }
  | { type: "run_cancelled" };

type Fields = Record<string, unknown>;

function isFields(value: unknown): value is Fields {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function text(fields: Fields, key: string): string | null {
  const value = fields[key];
  return typeof value === "string" ? value : null;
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

function isAgentMessage(value: unknown): value is AgentMessage {
  return (
    isFields(value) &&
    typeof value.id === "string" &&
    typeof value.role === "string" &&
    typeof value.content === "string" &&
    typeof value.created_at === "string" &&
    Array.isArray(value.tool_calls) &&
    value.tool_calls.every(isToolCallRecord)
  );
}

function isActiveToolCall(value: unknown): value is ActiveToolCall {
  return (
    isFields(value) &&
    typeof value.id === "string" &&
    typeof value.tool === "string" &&
    isFields(value.arguments) &&
    (value.status === "running" ||
      value.status === "ok" ||
      value.status === "error")
  );
}

function isActiveRun(value: unknown): value is ActiveAgentRun {
  return (
    isFields(value) &&
    typeof value.session_id === "string" &&
    typeof value.started_at === "string" &&
    typeof value.thinking === "string" &&
    typeof value.text === "string" &&
    Array.isArray(value.tool_calls) &&
    value.tool_calls.every(isActiveToolCall)
  );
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
        active_run: isActiveRun(parsed.active_run) ? parsed.active_run : null,
        last_error: text(parsed, "last_error"),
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
      return isAgentMessage(parsed.message)
        ? { type: "run_completed", message: parsed.message }
        : null;
    }
    case "run_failed": {
      return {
        type: "run_failed",
        error: text(parsed, "error") ?? "The agent stopped unexpectedly.",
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
 * The run in flight, folded from stream events
 * ------------------------------------------------------------------------- */

/** What the agent is doing right now. */
export type RunPhase = "starting" | "thinking" | "tools" | "writing";

export type LiveRun = {
  startedAt: number;
  thinking: string;
  text: string;
  toolCalls: ActiveToolCall[];
  phase: RunPhase;
  /**
   * Milliseconds spent in finished thinking phases, or null when the run was
   * joined part-way through and the time isn't known.
   */
  thinkingMs: number | null;
  /** When the current thinking phase began, while the agent is thinking. */
  thinkingSince: number | null;
};

function parseTime(iso: string, fallback: number): number {
  const time = Date.parse(iso);
  return Number.isNaN(time) ? fallback : time;
}

function freshRun(startedAt: number): LiveRun {
  return {
    startedAt,
    thinking: "",
    text: "",
    toolCalls: [],
    phase: "starting",
    thinkingMs: 0,
    thinkingSince: null,
  };
}

/** Rebuilds the live view from a server-side snapshot of the run. */
export function runFromActive(active: ActiveAgentRun): LiveRun {
  const startedAt = parseTime(active.started_at, Date.now());
  let phase: RunPhase = "starting";
  if (active.tool_calls.some((call) => call.status === "running")) {
    phase = "tools";
  } else if (active.text !== "") {
    phase = "writing";
  } else if (active.tool_calls.length > 0) {
    phase = "tools";
  } else if (active.thinking !== "") {
    phase = "thinking";
  }
  const thinkingOnly = phase === "thinking";
  return {
    startedAt,
    thinking: active.thinking,
    text: active.text,
    toolCalls: active.tool_calls,
    phase,
    // Only a run that has done nothing but think can be timed from its start.
    thinkingMs: thinkingOnly ? 0 : null,
    thinkingSince: thinkingOnly ? startedAt : null,
  };
}

function stopThinking(run: LiveRun, now: number): LiveRun {
  if (run.thinkingSince === null) {
    return run;
  }
  return {
    ...run,
    thinkingMs:
      run.thinkingMs === null ? null : run.thinkingMs + now - run.thinkingSince,
    thinkingSince: null,
  };
}

function hasRunningTool(calls: ActiveToolCall[]): boolean {
  return calls.some((call) => call.status === "running");
}

/** Folds one incremental event into the run. */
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
      return {
        ...run,
        thinking: run.thinking + event.text,
        phase: "thinking",
        thinkingSince: run.thinkingSince ?? now,
      };
    }
    case "tool_call_started": {
      const run = stopThinking(current ?? freshRun(now), now);
      const call: ActiveToolCall = {
        id: event.id,
        tool: event.tool,
        arguments: event.arguments,
        status: "running",
        result: null,
      };
      const known = run.toolCalls.some((existing) => existing.id === event.id);
      return {
        ...run,
        phase: "tools",
        toolCalls: known
          ? run.toolCalls.map((existing) =>
              existing.id === event.id ? call : existing,
            )
          : [...run.toolCalls, call],
      };
    }
    case "tool_call_finished": {
      const run = stopThinking(current ?? freshRun(now), now);
      const status: ActiveToolStatus = event.ok ? "ok" : "error";
      const known = run.toolCalls.some((existing) => existing.id === event.id);
      const toolCalls = known
        ? run.toolCalls.map((existing) =>
            existing.id === event.id
              ? { ...existing, status, result: event.result }
              : existing,
          )
        : [
            ...run.toolCalls,
            {
              id: event.id,
              tool: event.tool,
              arguments: {},
              status,
              result: event.result,
            },
          ];
      return {
        ...run,
        toolCalls,
        phase:
          hasRunningTool(toolCalls) || run.text === "" ? "tools" : "writing",
      };
    }
    case "text_delta": {
      const run = stopThinking(current ?? freshRun(now), now);
      return { ...run, text: run.text + event.text, phase: "writing" };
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
              last_error: event.last_error,
            }));
            stop();
            void queryClient.invalidateQueries({ queryKey: keys.agent });
            return;
          }
          const active = event.active_run;
          update(() =>
            active === null ? freshRun(Date.now()) : runFromActive(active),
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
      next.addEventListener("message", (message: MessageEvent<unknown>) => {
        if (typeof message.data !== "string") {
          return;
        }
        const event = parseStreamEvent(message.data);
        if (event !== null) {
          handle(event);
        }
      });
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
