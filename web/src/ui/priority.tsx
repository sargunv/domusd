import type { LeasePriority } from "../lib/api";
import { cx } from "./cx";
import { Lamp, type LampTone } from "./lamp";

const STYLE: Record<
  LeasePriority,
  { label: string; tone: LampTone; text: string }
> = {
  safety: { label: "Safety", tone: "fault", text: "text-fault" },
  manual: { label: "Manual", tone: "warn", text: "text-warn" },
  agent: { label: "Agent", tone: "violet", text: "text-violet" },
  automation: { label: "Automation", tone: "steel", text: "text-steel" },
};

export function priorityTone(priority: LeasePriority): LampTone {
  return STYLE[priority].tone;
}

export function PriorityBadge({
  priority,
  className,
}: {
  priority: LeasePriority;
  className?: string;
}) {
  const style = STYLE[priority];
  return (
    <span
      className={cx(
        "inline-flex h-6 items-center gap-1.5 rounded-[6px] border border-current/25 px-2",
        "text-[13px] font-semibold",
        style.text,
        className,
      )}
    >
      <Lamp tone={style.tone} size="sm" />
      {style.label}
    </span>
  );
}
