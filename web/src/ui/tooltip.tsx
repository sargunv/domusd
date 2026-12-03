import { CircleHelp } from "lucide-react";
import { Tooltip } from "radix-ui";
import type { ReactNode } from "react";

import { cx } from "./cx";

/** Shares hover timing across every tip in the app. Mount once, at the root. */
export function TipProvider({ children }: { children: ReactNode }) {
  return (
    <Tooltip.Provider delayDuration={250} skipDelayDuration={150}>
      {children}
    </Tooltip.Provider>
  );
}

/**
 * A small hover and focus tip. The child must accept a ref and pointer
 * events; wrap disabled controls in a `<span>` so the tip still opens.
 */
export function Tip({
  content,
  children,
  side = "top",
  className,
}: {
  content: ReactNode;
  children: ReactNode;
  side?: "top" | "right" | "bottom" | "left";
  className?: string;
}) {
  return (
    <Tooltip.Root>
      <Tooltip.Trigger asChild>{children}</Tooltip.Trigger>
      <Tooltip.Portal>
        <Tooltip.Content
          side={side}
          sideOffset={6}
          collisionPadding={8}
          className={cx(
            "z-50 max-w-64 rounded-[5px] bg-ink px-2.5 py-1.5 text-[12px] leading-snug font-normal text-surface shadow-[0_4px_16px_-4px_rgb(0_0_0/0.3)]",
            className,
          )}
        >
          {content}
          <Tooltip.Arrow className="fill-ink" width={8} height={4} />
        </Tooltip.Content>
      </Tooltip.Portal>
    </Tooltip.Root>
  );
}

/**
 * A domain term with a quiet dotted underline and hover/focus explanation.
 * Keeps copy scannable while explaining jargon right where it appears.
 */
export function Term({
  tip,
  children,
  side = "top",
  className,
}: {
  tip: ReactNode;
  children: ReactNode;
  side?: "top" | "right" | "bottom" | "left";
  className?: string;
}) {
  return (
    <Tip content={tip} side={side}>
      <span
        tabIndex={0}
        className={cx(
          "cursor-help underline decoration-line-strong decoration-dotted underline-offset-[3px] outline-none focus-visible:rounded-[2px] focus-visible:ring-1 focus-visible:ring-focus",
          className,
        )}
      >
        {children}
      </span>
    </Tip>
  );
}

/** A quiet inline help icon for contextual notes next to headings or fields. */
export function InfoTip({
  label,
  tip,
  side = "top",
  className,
}: {
  label: string;
  tip: ReactNode;
  side?: "top" | "right" | "bottom" | "left";
  className?: string;
}) {
  return (
    <Tip content={tip} side={side}>
      <button
        type="button"
        aria-label={label}
        className={cx(
          "inline-flex size-4 shrink-0 items-center justify-center rounded-full text-ink-3 transition-colors hover:text-ink focus-visible:ring-1 focus-visible:ring-focus focus-visible:outline-none",
          className,
        )}
      >
        <CircleHelp className="size-3.5" aria-hidden />
      </button>
    </Tip>
  );
}
