import type { LeasePriority } from "../lib/api";
import { Badge, type BadgeTone } from "./badge";
import type { DotTone } from "./dot";

/** Who is steering a device, in household words. */
const STYLE: Record<
  LeasePriority,
  { label: string; tone: BadgeTone & DotTone }
> = {
  manual: { label: "Manual", tone: "focus" },
  agent: { label: "Steward", tone: "violet" },
  automation: { label: "Automation", tone: "steel" },
};

export function priorityTone(priority: LeasePriority): DotTone {
  return STYLE[priority].tone;
}

export function priorityLabel(priority: LeasePriority): string {
  return STYLE[priority].label;
}

/** A small badge naming who set an override: Manual, Steward or Automation. */
export function PriorityBadge({
  priority,
  className,
}: {
  priority: LeasePriority;
  className?: string;
}) {
  const style = STYLE[priority];
  return (
    <Badge tone={style.tone} className={className}>
      {style.label}
    </Badge>
  );
}
