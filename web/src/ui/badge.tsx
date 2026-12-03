import type { ReactNode } from "react";

import { cx } from "./cx";

const TONES = {
  neutral: "border-line text-ink-2",
  ok: "border-ok/30 text-ok",
  warn: "border-warn/35 text-warn",
  fault: "border-fault/35 text-fault",
  focus: "border-focus/35 text-focus",
  violet: "border-violet/35 text-violet",
  steel: "border-steel/35 text-steel",
  accent: "border-accent/40 text-accent",
} as const;

export type BadgeTone = keyof typeof TONES;

/** A small outlined label for a status or category. */
export function Badge({
  tone = "neutral",
  children,
  title,
  className,
}: {
  tone?: BadgeTone;
  children: ReactNode;
  title?: string;
  className?: string;
}) {
  return (
    <span
      title={title}
      className={cx(
        "inline-flex h-5 shrink-0 items-center gap-1 rounded-[4px] border px-1.5 text-[11.5px] leading-none font-medium whitespace-nowrap",
        TONES[tone],
        className,
      )}
    >
      {children}
    </span>
  );
}
