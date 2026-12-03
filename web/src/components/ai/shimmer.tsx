import type { ReactNode } from "react";

import { cx } from "../../ui/cx";

/** Text with light sweeping across it, for work in progress. */
export function Shimmer({
  children,
  active = true,
  className,
}: {
  children: ReactNode;
  active?: boolean;
  className?: string;
}) {
  return <span className={cx(active && "shimmer", className)}>{children}</span>;
}
