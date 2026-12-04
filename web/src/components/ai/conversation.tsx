import { ArrowDown } from "lucide-react";
import type { ComponentProps, ReactNode } from "react";
import { StickToBottom, useStickToBottomContext } from "use-stick-to-bottom";

import { useReducedMotion } from "../../lib/motion";
import { cx } from "../../ui/cx";

/**
 * A scrolling message viewport that follows new content while the reader is
 * at the bottom and stays put once they scroll up to read.
 */
export function Conversation({
  className,
  children,
  ...props
}: Omit<ComponentProps<typeof StickToBottom>, "initial" | "resize">) {
  const reduced = useReducedMotion();
  return (
    <StickToBottom
      className={cx("relative min-h-0 flex-1 overflow-y-hidden", className)}
      initial="instant"
      resize={reduced ? "instant" : "smooth"}
      role="log"
      {...props}
    >
      {children}
    </StickToBottom>
  );
}

/** The scrolling column inside a {@link Conversation}. */
export function ConversationContent({
  className,
  children,
}: {
  className?: string;
  children: ReactNode;
}) {
  return (
    <StickToBottom.Content
      className={cx(
        "mx-auto flex w-full max-w-[720px] flex-col gap-7 px-4 pt-6 pb-10 sm:px-0",
        className,
      )}
      scrollClassName="fade-under-header overscroll-contain [scrollbar-gutter:stable] sm:px-6"
    >
      {children}
    </StickToBottom.Content>
  );
}

/** A floating key that jumps back to the newest message. */
export function ConversationScrollButton({
  className,
}: {
  className?: string;
}) {
  const { isAtBottom, scrollToBottom } = useStickToBottomContext();
  if (isAtBottom) {
    return null;
  }
  return (
    <button
      type="button"
      onClick={() => void scrollToBottom()}
      className={cx(
        "absolute bottom-3 left-1/2 z-10 inline-flex h-7 -translate-x-1/2 items-center gap-1.5 rounded-full border border-line bg-surface px-3 text-[12.5px] font-medium text-ink shadow-[0_4px_14px_-6px_rgb(0_0_0/0.25)] hover:border-line-strong",
        className,
      )}
    >
      <ArrowDown className="size-3" />
      Latest
    </button>
  );
}
