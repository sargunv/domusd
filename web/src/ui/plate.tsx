import type { ReactNode } from "react";

import { cx } from "./cx";

/** A mounting plate: a titled surface that groups related controls. */
export function Plate({
  title,
  aside,
  children,
  className,
  bodyClassName,
  as: As = "section",
}: {
  title?: ReactNode;
  aside?: ReactNode;
  children: ReactNode;
  className?: string;
  bodyClassName?: string;
  as?: "section" | "div" | "article";
}) {
  return (
    <As className={cx("plate rounded-[18px]", className)}>
      {title !== undefined || aside !== undefined ? (
        <header className="flex min-h-12 items-center justify-between gap-3 px-5 pt-4">
          {title !== undefined && (
            <h2 className="font-display text-lg leading-tight font-semibold text-ink">
              {title}
            </h2>
          )}
          {aside !== undefined && (
            <div className="flex shrink-0 items-center gap-2 text-sm text-ink-2">
              {aside}
            </div>
          )}
        </header>
      ) : null}
      <div className={cx("p-4 sm:p-5", bodyClassName)}>{children}</div>
    </As>
  );
}
