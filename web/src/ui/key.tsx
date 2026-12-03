import type { ComponentProps } from "react";

import { cx } from "./cx";

const TONES = {
  cap: "cap text-ink active:cap-pressed",
  quiet: "text-ink-2 hover:text-ink hover:bg-cap/60 active:bg-well rounded-md",
  danger: "cap text-fault active:cap-pressed",
} as const;

const SIZES = {
  sm: "h-8 gap-1.5 px-2.5 text-sm rounded-[7px]",
  md: "h-10 gap-2 px-3.5 text-[15px] rounded-[9px]",
  icon: "size-9 justify-center rounded-[8px]",
} as const;

/** A pressable key. Use `tone="quiet"` for secondary actions. */
export function Key({
  tone = "cap",
  size = "md",
  className,
  type = "button",
  ...props
}: ComponentProps<"button"> & {
  tone?: keyof typeof TONES;
  size?: keyof typeof SIZES;
}) {
  return (
    <button
      type={type}
      className={cx(
        "inline-flex select-none items-center font-medium whitespace-nowrap",
        "disabled:pointer-events-none disabled:opacity-50",
        TONES[tone],
        SIZES[size],
        className,
      )}
      {...props}
    />
  );
}
