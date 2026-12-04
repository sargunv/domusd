import type { ComponentProps } from "react";

import { cx } from "./cx";

const VARIANTS = {
  default:
    "border border-line bg-surface text-ink hover:border-line-strong hover:bg-subtle",
  primary: "bg-ink text-surface hover:bg-ink/85",
  ghost: "text-ink-2 hover:bg-subtle hover:text-ink",
  danger:
    "border border-fault/40 bg-surface text-fault hover:border-fault hover:bg-fault/5",
  /** A quiet secondary action that still reads as a button. */
  subtle:
    "border border-line text-ink-2 hover:border-line-strong hover:bg-subtle hover:text-ink",
} as const;

const SIZES = {
  xs: "touch-hit h-6 gap-1 px-2 text-xs pointer-coarse:h-8 pointer-coarse:px-2.5",
  sm: "touch-hit h-7 gap-1.5 px-2.5 text-[13px] pointer-coarse:h-9 pointer-coarse:px-3",
  md: "touch-hit h-8 gap-2 px-3 text-sm pointer-coarse:h-9",
  icon: "touch-hit size-7 justify-center pointer-coarse:size-9",
} as const;

export type ButtonVariant = keyof typeof VARIANTS;
export type ButtonSize = keyof typeof SIZES;

/** Shared class recipe for both `<Button>` and button-styled `<Link>`s. */
export function buttonStyles({
  variant = "default",
  size = "sm",
  className,
}: {
  variant?: ButtonVariant;
  size?: ButtonSize;
  className?: string;
} = {}): string {
  return cx(
    "inline-flex shrink-0 items-center rounded-[5px] font-medium whitespace-nowrap select-none",
    "transition-colors duration-100 disabled:pointer-events-none disabled:cursor-not-allowed",
    variant === "primary"
      ? "disabled:bg-subtle disabled:text-ink-3 disabled:shadow-[inset_0_0_0_1px_var(--border-strong)]"
      : "disabled:opacity-50",
    VARIANTS[variant],
    SIZES[size],
    className,
  );
}

/** A button. `primary` is for the one main action in a view. */
export function Button({
  variant = "default",
  size = "sm",
  className,
  type = "button",
  ...props
}: ComponentProps<"button"> & {
  variant?: ButtonVariant;
  size?: ButtonSize;
}) {
  return (
    <button
      type={type}
      className={buttonStyles({ variant, size, className })}
      {...props}
    />
  );
}
