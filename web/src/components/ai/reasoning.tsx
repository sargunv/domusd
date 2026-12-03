import { Brain, ChevronDown } from "lucide-react";
import { Collapsible } from "radix-ui";
import { useStickToBottom } from "use-stick-to-bottom";

import { useNow } from "../../lib/time";
import { cx } from "../../ui/cx";
import { useAutoDisclosure } from "./disclosure";
import { MessageResponse } from "./message";
import { Shimmer } from "./shimmer";

function seconds(ms: number): number {
  return Math.max(1, Math.round(ms / 1000));
}

function ThinkingLabel({ since, priorMs }: { since: number; priorMs: number }) {
  const now = useNow(1000);
  return (
    <>
      <Shimmer>Thinking…</Shimmer>
      <span className="text-ink-3 tabular-nums">
        {seconds(priorMs + now - since)}s
      </span>
    </>
  );
}

function settledLabel(durationMs: number | null | undefined): string {
  if (durationMs === null || durationMs === undefined) {
    return "Reasoning";
  }
  if (durationMs < 1000) {
    return "Thought for a moment";
  }
  return `Thought for ${seconds(durationMs)}s`;
}

/**
 * The agent's reasoning. Opens while the agent is thinking, then folds away
 * once it starts acting or answering.
 */
export function Reasoning({
  text,
  streaming = false,
  since = null,
  durationMs,
  className,
}: {
  text: string;
  /** Whether reasoning is arriving right now. */
  streaming?: boolean;
  /** When the current thinking phase began, while streaming. */
  since?: number | null;
  /** Time already spent thinking; null or omitted when unknown. */
  durationMs?: number | null;
  className?: string;
}) {
  const [open, setOpen] = useAutoDisclosure(streaming);
  // Keep the newest reasoning in view while it streams into a short panel.
  const { scrollRef, contentRef } = useStickToBottom({
    initial: "instant",
    resize: "instant",
  });
  if (text.trim() === "" && !streaming) {
    return null;
  }
  return (
    <Collapsible.Root
      open={open}
      onOpenChange={setOpen}
      className={cx("group/reasoning", className)}
    >
      <Collapsible.Trigger className="-mx-1.5 inline-flex h-7 items-center gap-2 rounded-[7px] px-1.5 text-sm text-ink-2 hover:bg-cap/60 hover:text-ink">
        <Brain
          className={cx(
            "size-4 shrink-0",
            streaming ? "animate-converge text-ink-2" : "text-ink-3",
          )}
          strokeWidth={1.75}
        />
        {streaming && since !== null ? (
          <ThinkingLabel since={since} priorMs={durationMs ?? 0} />
        ) : (
          <span>{streaming ? "Thinking…" : settledLabel(durationMs)}</span>
        )}
        <ChevronDown className="size-3.5 shrink-0 text-ink-3 transition-transform group-data-[state=open]/reasoning:rotate-180" />
      </Collapsible.Trigger>
      <Collapsible.Content className="disclose">
        <div
          ref={scrollRef}
          className="mt-2 max-h-72 overflow-y-auto border-l-2 border-rule pr-2 pl-4"
        >
          <div ref={contentRef}>
            {text.trim() === "" ? (
              <p className="text-sm text-ink-3">…</p>
            ) : (
              <MessageResponse streaming={streaming} muted>
                {text}
              </MessageResponse>
            )}
          </div>
        </div>
      </Collapsible.Content>
    </Collapsible.Root>
  );
}
