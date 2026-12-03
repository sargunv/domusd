import { cx } from "./cx";

export type LampTone =
  | "lit"
  | "off"
  | "ok"
  | "warn"
  | "fault"
  | "steel"
  | "violet"
  | "signal";

const TONES: Record<LampTone, string> = {
  lit: "lamp-lit",
  off: "well",
  ok: "bg-ok shadow-[0_0_8px_var(--ok)]",
  warn: "bg-warn shadow-[0_0_8px_var(--warn)]",
  fault: "bg-fault shadow-[0_0_8px_var(--fault)]",
  steel: "bg-steel",
  violet: "bg-violet",
  signal: "bg-signal shadow-[0_0_8px_var(--signal)]",
};

const SIZES = {
  sm: "size-1.5",
  md: "size-2.5",
  lg: "size-3.5",
} as const;

/** An indicator lamp. Pulses while a device converges on a new state. */
export function Lamp({
  tone,
  size = "md",
  pulse = false,
  label,
  className,
}: {
  tone: LampTone;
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
        pulse && "animate-converge",
        className,
      )}
    />
  );
}
