import type { ReactNode } from "react";

import { cx } from "./cx";

/** A titled block inside a pane, divided from the next by a hairline. */
export function Section({
  title,
  aside,
  children,
  className,
  bodyClassName,
}: {
  title: ReactNode;
  aside?: ReactNode;
  children: ReactNode;
  className?: string;
  bodyClassName?: string;
}) {
  return (
    <section className={cx("border-b border-line", className)}>
      <header className="flex min-h-10 items-center justify-between gap-3 px-4 pt-2.5">
        <h2 className="text-[13px] font-semibold text-ink">{title}</h2>
        {aside !== undefined && (
          <div className="flex shrink-0 items-center gap-2 text-xs text-ink-3">
            {aside}
          </div>
        )}
      </header>
      <div className={cx("px-4 pt-1 pb-4", bodyClassName)}>{children}</div>
    </section>
  );
}

/** A thin bar at the top of a pane holding its title and actions. */
export function Bar({
  children,
  className,
}: {
  children: ReactNode;
  className?: string;
}) {
  return (
    <div
      className={cx(
        "flex h-11 shrink-0 items-center gap-2 border-b border-line bg-surface px-3 md:px-4",
        className,
      )}
    >
      {children}
    </div>
  );
}
