import { cx } from "./cx";

export type DotTone =
  | "lit"
  | "accent"
  | "off"
  | "ok"
  | "warn"
  | "fault"
  | "focus"
  | "violet"
  | "steel";

const TONES: Record<DotTone, string> = {
  lit: "bg-lit",
  accent: "bg-accent",
  off: "bg-line-strong",
  ok: "bg-ok",
  warn: "bg-warn",
  fault: "bg-fault",
  focus: "bg-focus",
  violet: "bg-violet",
  steel: "bg-steel",
};

const SIZES = {
  sm: "size-1.5",
  md: "size-2",
} as const;

/** A status dot. Pulses while something is in progress. */
export function Dot({
  tone,
  size = "md",
  pulse = false,
  label,
  className,
}: {
  tone: DotTone;
  size?: keyof typeof SIZES;
  pulse?: boolean;
  label?: string;
  className?: string;
}) {
  return (
    <span
      role={label ? "img" : undefined}
      aria-label={label}
      aria-hidden={label ? undefined : true}
      title={label}
      className={cx(
        "inline-block shrink-0 rounded-full",
        SIZES[size],
        TONES[tone],
        pulse && "animate-pulse-soft",
        className,
      )}
    />
  );
}
