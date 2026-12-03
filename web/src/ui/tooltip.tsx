import { Tooltip } from "radix-ui";
import type { ReactNode } from "react";

import { cx } from "./cx";

/** Shares hover timing across every tip in the app. Mount once, at the root. */
export function TipProvider({ children }: { children: ReactNode }) {
  return (
    <Tooltip.Provider delayDuration={300} skipDelayDuration={200}>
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
            "z-50 max-w-64 rounded-[5px] bg-ink px-2 py-1.5 text-[12px] leading-snug text-surface shadow-[0_4px_16px_-4px_rgb(0_0_0/0.3)]",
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
