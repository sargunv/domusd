import type { ComponentProps } from "react";

import { cx } from "./cx";

const SIZES = {
  sm: "h-7 px-2 text-[12.5px] pointer-coarse:h-10",
  md: "h-8 px-2.5 text-[13px] pointer-coarse:h-10",
} as const;

export type InputSize = keyof typeof SIZES;

/** A single-line text input with consistent focus ring and touch sizing. */
export function Input({
  size = "md",
  surface = "surface",
  className,
  ...props
}: Omit<ComponentProps<"input">, "size"> & {
  size?: InputSize;
  surface?: "surface" | "bg";
}) {
  return (
    <input
      className={cx(
        "w-full min-w-0 rounded-[5px] border border-line text-ink outline-none placeholder:text-ink-3 focus:border-focus disabled:cursor-not-allowed disabled:opacity-50",
        surface === "bg" ? "bg-bg" : "bg-surface",
        SIZES[size],
        className,
      )}
      {...props}
    />
  );
}
