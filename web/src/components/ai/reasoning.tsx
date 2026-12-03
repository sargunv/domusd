import { Brain, ChevronRight } from "lucide-react";
import { Collapsible } from "radix-ui";
import { useStickToBottom } from "use-stick-to-bottom";

import { useSmoothedText } from "../../lib/smooth-text";
import { useNow } from "../../lib/time";
import { cx } from "../../ui/cx";
import { useAutoDisclosure } from "./disclosure";
import { MessageResponse } from "./message";
import { Shimmer } from "./shimmer";

function seconds(ms: number): number {
  return Math.max(1, Math.round(ms / 1000));
}

function ThinkingLabel({ since }: { since: number }) {
  const now = useNow(1000);
  return (
    <>
      <Shimmer>Thinking</Shimmer>
      <span className="text-ink-3 tabular-nums">{seconds(now - since)}s</span>
    </>
  );
}

function settledLabel(
  startedAt: number | null,
  endedAt: number | null,
): string {
  if (startedAt === null || endedAt === null) {
    return "Reasoning";
  }
  const ms = endedAt - startedAt;
  return ms < 1000 ? "Thought for a moment" : `Thought for ${seconds(ms)}s`;
}

/**
 * One stretch of the steward's reasoning. Opens while it streams, revealed
 * at a steady pace, then folds away once the steward acts or answers.
 */
export function Reasoning({
  text,
  streaming = false,
  startedAt = null,
  endedAt = null,
  className,
}: {
  text: string;
  /** Whether this reasoning is arriving right now. */
  streaming?: boolean;
  startedAt?: number | null;
  endedAt?: number | null;
  className?: string;
}) {
  const [open, setOpen] = useAutoDisclosure(streaming);
  const shown = useSmoothedText(text, streaming);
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
      <Collapsible.Trigger className="touch-hit -mx-1.5 inline-flex h-6 items-center gap-1.5 rounded-[4px] px-1.5 text-[12.5px] text-ink-2 hover:bg-subtle hover:text-ink pointer-coarse:min-h-11">
        <Brain
          className={cx(
            "size-3.5 shrink-0",
            streaming ? "text-ink-2" : "text-ink-3",
          )}
          strokeWidth={1.75}
        />
        {streaming && startedAt !== null ? (
          <ThinkingLabel since={startedAt} />
        ) : (
          <span>
            {streaming ? (
              <Shimmer>Thinking</Shimmer>
            ) : (
              settledLabel(startedAt, endedAt)
            )}
          </span>
        )}
        <ChevronRight className="size-3 shrink-0 text-ink-3 transition-transform group-data-[state=open]/reasoning:rotate-90 motion-reduce:transition-none" />
      </Collapsible.Trigger>
      <Collapsible.Content className="disclose">
        <div
          ref={scrollRef}
          className="mt-1.5 max-h-64 overflow-y-auto border-l-2 border-line pr-2 pl-3.5"
        >
          <div ref={contentRef}>
            {shown.trim() === "" ? (
              <p className="text-[13px] text-ink-3">…</p>
            ) : (
              <MessageResponse streaming={streaming} muted>
                {shown}
              </MessageResponse>
            )}
          </div>
        </div>
      </Collapsible.Content>
    </Collapsible.Root>
  );
}
