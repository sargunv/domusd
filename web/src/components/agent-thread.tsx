import { Bot, ChevronRight, Wrench } from "lucide-react";
import { useState, type ReactNode } from "react";

import type { AgentMessage, AgentToolCallRecord } from "../lib/api";
import { formatClock, formatTimestamp } from "../lib/time";
import { CopyButton } from "../ui/copy";
import { cx } from "../ui/cx";
import { Key } from "../ui/key";
import { Lamp } from "../ui/lamp";

/* ---------------------------------------------------------------------------
 * Markdown-ish text: fenced code blocks, paragraphs, bullet and numbered
 * lists, headings, inline code and bold. Anything else renders as plain text
 * with its line breaks kept.
 * ------------------------------------------------------------------------- */

type Block =
  | { kind: "code"; lang: string; text: string }
  | { kind: "heading"; text: string }
  | { kind: "list"; ordered: boolean; items: string[] }
  | { kind: "text"; text: string };

const BULLET = /^\s*[-*•]\s+/;
const NUMBERED = /^\s*\d+[.)]\s+/;
const HEADING = /^#{1,6}\s+/;

function proseBlocks(text: string): Block[] {
  const blocks: Block[] = [];
  for (const chunk of text.split(/\n{2,}/)) {
    const lines = chunk.split("\n").filter((line) => line.trim() !== "");
    let prose: string[] = [];
    const flush = () => {
      if (prose.length > 0) {
        blocks.push({ kind: "text", text: prose.join("\n") });
        prose = [];
      }
    };
    for (const line of lines) {
      const ordered = NUMBERED.test(line);
      if (ordered || BULLET.test(line)) {
        flush();
        const item = line.replace(ordered ? NUMBERED : BULLET, "");
        const last = blocks.at(-1);
        if (last?.kind === "list" && last.ordered === ordered) {
          last.items.push(item);
        } else {
          blocks.push({ kind: "list", ordered, items: [item] });
        }
      } else if (HEADING.test(line)) {
        flush();
        blocks.push({ kind: "heading", text: line.replace(HEADING, "") });
      } else {
        const last = blocks.at(-1);
        // An indented line continues the previous list item.
        if (prose.length === 0 && last?.kind === "list" && /^\s+/.test(line)) {
          const items = last.items;
          items[items.length - 1] = `${items.at(-1) ?? ""}\n${line.trim()}`;
        } else {
          prose.push(line);
        }
      }
    }
    flush();
  }
  return blocks;
}

function parseBlocks(text: string): Block[] {
  const blocks: Block[] = [];
  const fence = /```([\w+-]*)[^\n]*\n([\s\S]*?)(?:```|$)/g;
  let cursor = 0;
  for (const match of text.matchAll(fence)) {
    blocks.push(...proseBlocks(text.slice(cursor, match.index)));
    blocks.push({
      kind: "code",
      lang: match[1] ?? "",
      text: (match[2] ?? "").replace(/\n$/, ""),
    });
    cursor = match.index + match[0].length;
  }
  blocks.push(...proseBlocks(text.slice(cursor)));
  return blocks;
}

function Inline({ text }: { text: string }) {
  const parts = text.split(/(`[^`\n]+`|\*\*[^*\n]+\*\*)/g);
  return (
    <>
      {parts.map((part, index) => {
        if (part.length > 2 && part.startsWith("`") && part.endsWith("`")) {
          return (
            <code
              key={index}
              className="well rounded-[5px] px-1 py-px font-mono text-[0.88em] text-ink"
            >
              {part.slice(1, -1)}
            </code>
          );
        }
        if (part.length > 4 && part.startsWith("**") && part.endsWith("**")) {
          return (
            <strong key={index} className="font-semibold text-ink">
              {part.slice(2, -2)}
            </strong>
          );
        }
        return part;
      })}
    </>
  );
}

function CodeBlock({ lang, text }: { lang: string; text: string }) {
  return (
    <figure className="well overflow-hidden rounded-[10px]">
      <figcaption className="flex items-center justify-between gap-2 border-b border-rule/70 py-1 pr-1.5 pl-3">
        <span className="font-mono text-xs tracking-wide text-ink-3 uppercase">
          {lang || "text"}
        </span>
        <CopyButton text={text} />
      </figcaption>
      <pre className="overflow-x-auto p-3 font-mono text-[13px] leading-relaxed text-ink">
        <code>{text}</code>
      </pre>
    </figure>
  );
}

export function Prose({ text }: { text: string }) {
  return (
    <div className="grid min-w-0 gap-3 leading-relaxed">
      {parseBlocks(text).map((block, index) => {
        switch (block.kind) {
          case "code": {
            return (
              <CodeBlock key={index} lang={block.lang} text={block.text} />
            );
          }
          case "heading": {
            return (
              <p
                key={index}
                className="font-display text-lg leading-tight font-semibold text-ink"
              >
                <Inline text={block.text} />
              </p>
            );
          }
          case "list": {
            const List = block.ordered ? "ol" : "ul";
            return (
              <List
                key={index}
                className={cx(
                  "grid gap-1 pl-5 marker:text-ink-3",
                  block.ordered ? "list-decimal" : "list-disc",
                )}
              >
                {block.items.map((item, itemIndex) => (
                  <li key={itemIndex} className="pl-1 whitespace-pre-line">
                    <Inline text={item} />
                  </li>
                ))}
              </List>
            );
          }
          case "text": {
            return (
              <p key={index} className="break-words whitespace-pre-line">
                <Inline text={block.text} />
              </p>
            );
          }
        }
      })}
    </div>
  );
}

/* ---------------------------------------------------------------------------
 * Tool call drawers
 * ------------------------------------------------------------------------- */

const RESULT_PREVIEW_CHARS = 480;
const RESULT_PREVIEW_LINES = 10;

function preview(text: string): string | null {
  const lines = text.split("\n");
  if (
    text.length <= RESULT_PREVIEW_CHARS &&
    lines.length <= RESULT_PREVIEW_LINES
  ) {
    return null;
  }
  const head = lines.slice(0, RESULT_PREVIEW_LINES).join("\n");
  return `${head.slice(0, RESULT_PREVIEW_CHARS).trimEnd()}\n…`;
}

function argumentSummary(args: Record<string, unknown>): string {
  const entries = Object.entries(args);
  if (entries.length === 0) {
    return "no arguments";
  }
  const text = entries
    .map(([key, value]) => `${key}=${JSON.stringify(value)}`)
    .join(" ");
  return text.length > 72 ? `${text.slice(0, 71)}…` : text;
}

function ToolCall({ call }: { call: AgentToolCallRecord }) {
  const [full, setFull] = useState(false);
  const short = preview(call.result);
  const args = JSON.stringify(call.arguments, null, 2);
  return (
    <details className="group well rounded-[10px]">
      <summary className="flex cursor-pointer list-none items-center gap-2.5 rounded-[10px] px-3 py-2 text-sm select-none hover:text-ink [&::-webkit-details-marker]:hidden">
        <ChevronRight className="size-3.5 shrink-0 text-ink-3 transition-transform group-open:rotate-90" />
        <Lamp
          tone={call.ok ? "ok" : "fault"}
          size="sm"
          label={call.ok ? "Succeeded" : "Failed"}
        />
        <span className="font-mono font-medium text-ink">{call.tool}</span>
        <span className="min-w-0 truncate font-mono text-xs text-ink-3">
          {argumentSummary(call.arguments)}
        </span>
        {!call.ok && (
          <span className="ml-auto shrink-0 text-xs font-medium text-fault">
            Failed
          </span>
        )}
      </summary>
      <div className="grid gap-3 border-t border-rule/70 px-3 pt-2.5 pb-3">
        <section className="grid gap-1">
          <h4 className="text-xs font-medium tracking-wide text-ink-3 uppercase">
            Arguments
          </h4>
          <pre className="overflow-x-auto font-mono text-xs leading-relaxed text-ink-2">
            <code>{args}</code>
          </pre>
        </section>
        <section className="grid gap-1">
          <h4 className="text-xs font-medium tracking-wide text-ink-3 uppercase">
            Result
          </h4>
          <pre
            className={cx(
              "overflow-x-auto font-mono text-xs leading-relaxed whitespace-pre-wrap",
              call.ok ? "text-ink-2" : "text-fault",
            )}
          >
            <code>{full || short === null ? call.result : short}</code>
          </pre>
          {short !== null && (
            <Key
              tone="quiet"
              size="sm"
              className="justify-self-start"
              onClick={() => setFull((value) => !value)}
            >
              {full
                ? "Show less"
                : `Show full result (${call.result.length.toLocaleString()} characters)`}
            </Key>
          )}
        </section>
      </div>
    </details>
  );
}

export function ToolCalls({ calls }: { calls: AgentToolCallRecord[] }) {
  if (calls.length === 0) {
    return null;
  }
  const failed = calls.filter((call) => !call.ok).length;
  return (
    <div className="grid gap-1.5">
      <p className="flex items-center gap-1.5 text-xs font-medium text-ink-3">
        <Wrench className="size-3.5" />
        {calls.length === 1 ? "1 tool call" : `${calls.length} tool calls`}
        {failed > 0 && <span className="text-fault">, {failed} failed</span>}
      </p>
      {calls.map((call, index) => (
        <ToolCall key={index} call={call} />
      ))}
    </div>
  );
}

/* ---------------------------------------------------------------------------
 * Messages
 * ------------------------------------------------------------------------- */

function Stamp({ iso }: { iso: string }) {
  return (
    <time
      dateTime={iso}
      title={formatTimestamp(iso)}
      className="text-xs text-ink-3 tabular-nums"
    >
      {formatClock(iso)}
    </time>
  );
}

function AgentMark({ busy = false }: { busy?: boolean }) {
  return (
    <span
      aria-hidden
      className="cap flex size-8 shrink-0 items-center justify-center rounded-[9px]"
    >
      <Bot
        className={cx("size-4 text-ink-2", busy && "animate-converge")}
        strokeWidth={1.75}
      />
    </span>
  );
}

export function UserBubble({
  content,
  at,
  pending = false,
}: {
  content: string;
  at?: string;
  pending?: boolean;
}) {
  return (
    <li className="flex flex-col items-end gap-1">
      <div
        className={cx(
          "cap max-w-[min(42rem,90%)] rounded-[14px] rounded-br-[5px] px-4 py-2.5 break-words whitespace-pre-wrap",
          pending && "opacity-70",
        )}
      >
        {content}
      </div>
      {at !== undefined && <Stamp iso={at} />}
    </li>
  );
}

export function AssistantTurn({
  message,
  label,
}: {
  message: AgentMessage;
  label?: string;
}) {
  return (
    <li className="grid grid-cols-[2rem_minmax(0,1fr)] gap-3">
      <AgentMark />
      <div className="grid min-w-0 gap-3">
        <p className="flex items-baseline gap-2">
          <span className="text-sm font-semibold text-ink-2">
            {label ?? "Steward"}
          </span>
          <Stamp iso={message.created_at} />
        </p>
        <ToolCalls calls={message.tool_calls} />
        {message.content.trim() !== "" && <Prose text={message.content} />}
      </div>
    </li>
  );
}

export function Thinking({ children }: { children: ReactNode }) {
  return (
    <li
      className="grid grid-cols-[2rem_minmax(0,1fr)] items-center gap-3"
      role="status"
    >
      <AgentMark busy />
      <p className="flex items-center gap-2 text-sm text-ink-2">
        <Lamp tone="lit" size="sm" pulse />
        {children}
      </p>
    </li>
  );
}

export function MessageItem({ message }: { message: AgentMessage }) {
  if (message.role === "user") {
    return <UserBubble content={message.content} at={message.created_at} />;
  }
  return (
    <AssistantTurn
      message={message}
      label={message.role === "assistant" ? undefined : message.role}
    />
  );
}
