import { CheckCircle2 } from "lucide-react";
import { lazy, Suspense } from "react";

import {
  messageParts,
  runPhase,
  type LivePart,
  type LiveRun,
} from "../lib/agent-stream";
import type { AgentMessage } from "../lib/api";
import { attachmentUrl } from "../lib/attachments";
import { configEditFromToolCall } from "../lib/config-changes";
import { useSmoothedText } from "../lib/smooth-text";
import { useNow } from "../lib/time";
import { Loading } from "../ui/state";
import type { ProposalApplyContext } from "./ai/config-edit-card";
import {
  Message,
  MessageMeta,
  MessageResponse,
  UserBubble,
} from "./ai/message";
import { Reasoning } from "./ai/reasoning";
import { Shimmer } from "./ai/shimmer";
import { Tool, ToolGroup, type ToolCallView } from "./ai/tool";

const ConfigEditCard = lazy(() =>
  import("./ai/config-edit-card").then((module) => ({
    default: module.ConfigEditCard,
  })),
);

const AGENT_NAME = "Steward";

/** A run of parts to draw: one reasoning, one reply, or consecutive tools. */
type Segment =
  | {
      kind: "reasoning";
      key: string;
      part: Extract<LivePart, { type: "reasoning" }>;
      last: boolean;
    }
  | { kind: "text"; key: string; text: string; last: boolean }
  | { kind: "tools"; key: string; calls: ToolCallView[]; last: boolean };

/**
 * Splits ordered parts into segments without reordering anything:
 * reasoning, tools, reasoning, tools, text stays exactly that. Only
 * neighbouring tool calls share a group.
 */
export function segmentParts(parts: readonly LivePart[]): Segment[] {
  const segments: Segment[] = [];
  parts.forEach((part, index) => {
    const last = index === parts.length - 1;
    if (part.type === "tool_call") {
      const call: ToolCallView = {
        id: part.id,
        tool: part.tool,
        arguments: part.arguments,
        status: part.status,
        result: part.result ?? null,
      };
      const previous = segments.at(-1);
      if (previous?.kind === "tools") {
        previous.calls.push(call);
        previous.last = last;
      } else {
        segments.push({
          kind: "tools",
          key: `tools:${index}`,
          calls: [call],
          last,
        });
      }
      return;
    }
    if (part.type === "reasoning") {
      segments.push({
        kind: "reasoning",
        key: `reasoning:${index}`,
        part,
        last,
      });
      return;
    }
    segments.push({
      kind: "text",
      key: `text:${index}`,
      text: part.text,
      last,
    });
  });
  return segments;
}

/** The reply as it streams in, revealed a few words at a time. */
function StreamingText({
  text,
  streaming,
}: {
  text: string;
  streaming: boolean;
}) {
  const shown = useSmoothedText(text, streaming);
  return <MessageResponse streaming={streaming}>{shown}</MessageResponse>;
}

function Segments({
  segments,
  live,
  streamingTail,
  proposalContext,
}: {
  segments: Segment[];
  live: boolean;
  /** Whether the newest part is still growing. */
  streamingTail: boolean;
  proposalContext?: ProposalApplyContext;
}) {
  return segments.map((segment) => {
    const streaming = streamingTail && segment.last;
    switch (segment.kind) {
      case "reasoning": {
        return (
          <Reasoning
            key={segment.key}
            text={segment.part.text}
            streaming={streaming}
            startedAt={segment.part.startedAt ?? null}
            endedAt={segment.part.endedAt ?? null}
          />
        );
      }
      case "tools": {
        const edits = segment.calls.flatMap((call) => {
          const data = configEditFromToolCall(call);
          return data === null ? [] : [{ key: call.id, data }];
        });
        const [only] = segment.calls;
        if (edits.length === 0) {
          if (segment.calls.length === 1 && only !== undefined) {
            return <Tool key={segment.key} call={only} standalone />;
          }
          return (
            <ToolGroup
              key={segment.key}
              calls={segment.calls}
              live={live && segment.last}
            />
          );
        }
        const toolBlock =
          segment.calls.length === 1 && only !== undefined ? (
            <Tool call={only} standalone />
          ) : (
            <ToolGroup calls={segment.calls} live={live && segment.last} />
          );
        return (
          <div key={segment.key} className="grid min-w-0 gap-2.5">
            {toolBlock}
            <Suspense
              fallback={
                <Loading rows={3} className="p-2" label="Loading diff" />
              }
            >
              {edits.map((edit) => (
                <ConfigEditCard
                  key={edit.key}
                  data={edit.data}
                  proposalContext={proposalContext}
                />
              ))}
            </Suspense>
          </div>
        );
      }
      case "text": {
        return (
          <StreamingText
            key={segment.key}
            text={segment.text}
            streaming={streaming}
          />
        );
      }
    }
  });
}

/** A finished message from the session's history. */
export function MessageItem({
  message,
  proposalContext,
}: {
  message: AgentMessage;
  proposalContext?: ProposalApplyContext;
}) {
  if (message.role === "user") {
    return (
      <Message from="user">
        <UserBubble
          at={message.created_at}
          images={(message.attachments ?? []).map((attachment) => ({
            name: attachment.name,
            url: attachmentUrl(attachment),
          }))}
        >
          {message.content}
        </UserBubble>
      </Message>
    );
  }
  if (message.role === "event") {
    return (
      <div
        role="status"
        className="flex items-center gap-2 py-0.5 text-[12px] text-ink-3"
      >
        <CheckCircle2
          className="size-3.5 shrink-0 text-ok"
          strokeWidth={1.75}
        />
        <span>{message.content}</span>
      </div>
    );
  }
  const parts = messageParts(message);
  const replied = parts.some(
    (part) => part.type === "text" && part.text.trim() !== "",
  );
  return (
    <Message from="assistant">
      <MessageMeta
        author={message.role === "assistant" ? AGENT_NAME : message.role}
        at={message.created_at}
      />
      <Segments
        segments={segmentParts(parts)}
        live={false}
        streamingTail={false}
        proposalContext={proposalContext}
      />
      {!replied && <p className="text-[13px] text-ink-3">No written reply.</p>}
    </Message>
  );
}

function Elapsed({ since }: { since: number }) {
  const now = useNow(1000);
  const seconds = Math.max(0, Math.floor((now - since) / 1000));
  if (seconds < 1) {
    return null;
  }
  const text =
    seconds < 60
      ? `${seconds}s`
      : `${Math.floor(seconds / 60)}m ${String(seconds % 60).padStart(2, "0")}s`;
  return <span className="text-[11.5px] text-ink-3 tabular-nums">{text}</span>;
}

/** The turn in flight, drawn from the live stream in the order it happened. */
export function LiveTurn({
  run,
  proposalContext,
}: {
  run: LiveRun | null;
  proposalContext?: ProposalApplyContext;
}) {
  const phase = runPhase(run);
  const segments = segmentParts(run?.parts ?? []);
  const streamingTail = phase === "thinking" || phase === "writing";

  return (
    <Message from="assistant" className="min-h-20">
      <MessageMeta author={AGENT_NAME}>
        <span
          role="status"
          className="inline-flex items-center gap-1.5 text-[11.5px] font-medium"
        >
          <Shimmer>Working</Shimmer>
          {run !== null && <Elapsed since={run.startedAt} />}
        </span>
      </MessageMeta>
      <Segments
        segments={segments}
        live
        streamingTail={streamingTail}
        proposalContext={proposalContext}
      />
      {(phase === "starting" || phase === "between") && (
        <p className="text-[13px] text-ink-3">
          {phase === "starting"
            ? "Getting started…"
            : "Working out the next step…"}
        </p>
      )}
    </Message>
  );
}

/** A prompt on its way to the kernel. */
export function PendingPrompt({
  content,
  images = [],
}: {
  content: string;
  images?: readonly { name?: string | null; url: string }[];
}) {
  return (
    <Message from="user">
      <UserBubble pending images={images}>
        {content}
      </UserBubble>
    </Message>
  );
}
