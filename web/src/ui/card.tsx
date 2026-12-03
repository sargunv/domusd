import type { ComponentProps } from "react";

import { cx } from "./cx";

/** A bordered surface container matching the console's card chrome. */
export function Card({
  tone = "surface",
  className,
  ...props
}: ComponentProps<"div"> & { tone?: "surface" | "bg" }) {
  return (
    <div
      className={cx(
        "min-w-0 rounded-[8px] border border-line",
        tone === "bg" ? "bg-bg" : "bg-surface",
        className,
      )}
      {...props}
    />
  );
}
