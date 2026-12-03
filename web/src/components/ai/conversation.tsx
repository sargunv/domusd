import { ArrowDown } from "lucide-react";
import {
  useSyncExternalStore,
  type ComponentProps,
  type ReactNode,
} from "react";
import { StickToBottom, useStickToBottomContext } from "use-stick-to-bottom";

import { cx } from "../../ui/cx";

const REDUCED_MOTION = "(prefers-reduced-motion: reduce)";

function subscribeMotion(listener: () => void) {
  const query = window.matchMedia(REDUCED_MOTION);
  query.addEventListener("change", listener);
  return () => query.removeEventListener("change", listener);
}

function prefersReducedMotion(): boolean {
  return window.matchMedia(REDUCED_MOTION).matches;
}

/**
 * A scrolling message viewport that follows new content while the reader is
 * at the bottom and stays put once they scroll up to read.
 */
export function Conversation({
  className,
  children,
  ...props
}: Omit<ComponentProps<typeof StickToBottom>, "initial" | "resize">) {
  const reduced = useSyncExternalStore(subscribeMotion, prefersReducedMotion);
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
        "mx-auto flex w-full max-w-3xl flex-col gap-8 px-4 pt-6 pb-10 sm:px-6",
        className,
      )}
      scrollClassName="overscroll-contain [scrollbar-gutter:stable]"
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
        "cap absolute bottom-4 left-1/2 z-10 inline-flex h-8 -translate-x-1/2 items-center gap-1.5 rounded-full px-3.5 text-sm font-medium text-ink active:cap-pressed",
        className,
      )}
    >
      <ArrowDown className="size-3.5" />
      Latest
    </button>
  );
}

/** Shown in place of messages before a conversation has any. */
export function ConversationEmptyState({
  icon,
  title,
  children,
  className,
}: {
  icon?: ReactNode;
  title: string;
  children?: ReactNode;
  className?: string;
}) {
  return (
    <div
      className={cx(
        "flex min-h-full flex-1 flex-col items-center justify-center gap-4 py-10 text-center",
        className,
      )}
    >
      {icon !== undefined && (
        <span
          aria-hidden
          className="cap flex size-12 items-center justify-center rounded-[13px] text-ink-2 [&_svg]:size-5"
        >
          {icon}
        </span>
      )}
      <div className="grid max-w-md gap-1.5">
        <h3 className="font-display text-2xl leading-tight font-semibold text-ink">
          {title}
        </h3>
        {children}
      </div>
    </div>
  );
}
