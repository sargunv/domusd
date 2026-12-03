import type { LiveRun } from "../lib/agent-stream";
import type { AgentMessage, AgentToolCallRecord } from "../lib/api";
import { useNow } from "../lib/time";
import { Lamp } from "../ui/lamp";
import {
  Message,
  MessageAvatar,
  MessageContent,
  MessageMeta,
  MessageResponse,
  UserBubble,
} from "./ai/message";
import { Reasoning } from "./ai/reasoning";
import { Shimmer } from "./ai/shimmer";
import { ToolGroup, type ToolCallView } from "./ai/tool";

const AGENT_NAME = "Steward";

function recordedTools(
  messageId: string,
  calls: AgentToolCallRecord[],
): ToolCallView[] {
  return calls.map((call, index) => ({
    id: `${messageId}:${index}`,
    tool: call.tool,
    arguments: call.arguments,
    status: call.ok ? "ok" : "error",
    result: call.result,
  }));
}

/** A finished message from the session's history. */
export function MessageItem({ message }: { message: AgentMessage }) {
  if (message.role === "user") {
    return (
      <Message from="user">
        <UserBubble at={message.created_at}>{message.content}</UserBubble>
      </Message>
    );
  }
  const reply = message.content.trim();
  return (
    <Message from="assistant">
      <MessageAvatar />
      <MessageContent>
        <MessageMeta
          author={message.role === "assistant" ? AGENT_NAME : message.role}
          at={message.created_at}
        />
        <Reasoning text={message.thinking} />
        <ToolGroup calls={recordedTools(message.id, message.tool_calls)} />
        {reply === "" ? (
          <p className="text-sm text-ink-3 italic">No written reply.</p>
        ) : (
          <MessageResponse>{message.content}</MessageResponse>
        )}
      </MessageContent>
    </Message>
  );
}

function Elapsed({ since }: { since: number }) {
  const now = useNow(1000);
  const seconds = Math.max(0, Math.floor((now - since) / 1000));
  const text =
    seconds < 60
      ? `${seconds}s`
      : `${Math.floor(seconds / 60)}m ${String(seconds % 60).padStart(2, "0")}s`;
  return <span className="text-xs text-ink-3 tabular-nums">{text}</span>;
}

/** The agent's status line while it works. */
function WorkingBadge({ since }: { since: number | null }) {
  return (
    <span className="inline-flex items-center gap-1.5 text-xs font-medium text-ink-2">
      <Lamp tone="lit" size="sm" pulse />
      Working
      {since !== null && <Elapsed since={since} />}
    </span>
  );
}

/** The turn in flight, drawn from the live stream. */
export function LiveTurn({ run }: { run: LiveRun | null }) {
  const phase = run?.phase ?? "starting";
  const thinking = phase === "thinking";
  const tools: ToolCallView[] = (run?.toolCalls ?? []).map((call) => ({
    id: call.id,
    tool: call.tool,
    arguments: call.arguments,
    status: call.status,
    result: call.result ?? null,
  }));
  const toolRunning = tools.some((call) => call.status === "running");
  const text = run?.text ?? "";
  // Between steps (after a tool returns, before the model says what's next)
  // say so rather than leaving a gap.
  const between = !thinking && !toolRunning && text === "";

  return (
    <Message from="assistant" className="min-h-24">
      <MessageAvatar busy />
      <MessageContent>
        <MessageMeta author={AGENT_NAME}>
          <WorkingBadge since={run?.startedAt ?? null} />
        </MessageMeta>
        {run !== null && (run.thinking !== "" || thinking) && (
          <Reasoning
            text={run.thinking}
            streaming={thinking}
            since={run.thinkingSince}
            durationMs={run.thinkingMs}
          />
        )}
        <ToolGroup calls={tools} live />
        {text !== "" && <MessageResponse streaming>{text}</MessageResponse>}
        {between && (
          <p className="text-sm" role="status">
            <Shimmer>
              {phase === "starting"
                ? "Getting started…"
                : "Working out next step…"}
            </Shimmer>
          </p>
        )}
      </MessageContent>
    </Message>
  );
}

/** A prompt on its way to the kernel. */
export function PendingPrompt({ content }: { content: string }) {
  return (
    <Message from="user">
      <UserBubble pending>{content}</UserBubble>
    </Message>
  );
}
