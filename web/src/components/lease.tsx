import type { EntityView, Lease } from "../lib/api";
import { hasAutomationIntent } from "../lib/devices";
import { useReleaseLease } from "../lib/mutations";
import {
  formatCountdown,
  formatRelative,
  formatRemaining,
  useNow,
} from "../lib/time";
import { priorityRank, summarizeValue, traitLabel } from "../lib/traits";
import { useTemperatureUnit } from "../lib/units";
import { Button } from "../ui/button";
import { cx } from "../ui/cx";
import { PriorityBadge, priorityLabel } from "../ui/priority";
import { DeviceLink } from "./device-link";

/** Time left on an override, as a countdown with a thin draining bar. */
export function TtlMeter({
  lease,
  className,
}: {
  lease: Lease;
  className?: string;
}) {
  const now = useNow();
  if (!lease.expires_at) {
    return (
      <span className={cx("text-[12px] text-ink-3", className)}>
        Until cleared
      </span>
    );
  }
  const start = Date.parse(lease.acquired_at);
  const end = Date.parse(lease.expires_at);
  const remaining = end - now;
  const fraction = Math.min(
    1,
    Math.max(0, remaining / Math.max(1, end - start)),
  );
  const ending = remaining < 60_000;
  return (
    <span
      className={cx("inline-flex items-center gap-2", className)}
      title={`Expires ${formatRelative(lease.expires_at, now, { allowFuture: true })}`}
    >
      <span className="h-1 w-16 overflow-hidden rounded-full bg-subtle shadow-[inset_0_0_0_1px_var(--border)]">
        <span
          className={cx(
            "block h-full rounded-full",
            ending ? "bg-warn" : "bg-ink-3",
          )}
          style={{ width: `${fraction * 100}%` }}
        />
      </span>
      <span
        className={cx(
          "min-w-[4.5ch] text-right text-[12.5px] font-medium tabular-nums",
          ending ? "text-warn" : "text-ink-2",
        )}
      >
        {remaining > 0 ? formatCountdown(remaining) : "Expiring"}
      </span>
    </span>
  );
}

/**
 * Clears an override. With an automation targeting the device it reads
 * "Resume auto", since the automation takes the device back; without one
 * there is nothing to resume, so it says "Clear override".
 */
export function ReleaseButton({
  lease,
  label,
  auto = true,
  variant = "subtle",
}: {
  lease: Lease;
  label?: string;
  auto?: boolean;
  variant?: "subtle" | "primary";
}) {
  const release = useReleaseLease();
  let text = auto ? "Resume auto" : "Clear override";
  if (release.isPending) {
    text = auto ? "Resuming" : "Clearing";
  }
  return (
    <Button
      size="xs"
      variant={variant}
      disabled={release.isPending}
      onClick={() =>
        release.mutate({
          entityId: lease.entity_id,
          owner: lease.owner,
          label: label ?? lease.entity_id,
          auto,
        })
      }
    >
      {text}
    </Button>
  );
}

/**
 * The strongest person-set override on an entity: manual first, then the
 * steward's. Automations steering a device are normal and aren't shown.
 */
export function activeOverride(entity: EntityView): Lease | undefined {
  let best: Lease | undefined;
  for (const lease of entity.active_leases) {
    if (lease.priority === "automation") {
      continue;
    }
    if (
      best === undefined ||
      priorityRank(lease.priority) > priorityRank(best.priority) ||
      (lease.priority === best.priority && lease.acquired_at > best.acquired_at)
    ) {
      best = lease;
    }
  }
  return best;
}

/** "Manual override · auto resumes in 48m", or just "Manual override". */
export function overrideSummary(lease: Lease, now: number): string {
  const who = `${priorityLabel(lease.priority)} override`;
  if (!lease.expires_at) {
    return who;
  }
  const remaining = Date.parse(lease.expires_at) - now;
  return remaining > 0
    ? `${who} · auto resumes in ${formatRemaining(remaining)}`
    : `${who} · auto resuming`;
}

/**
 * A quiet line shown only while someone has overridden a device that an
 * automation targets, with a way to hand it back. Nothing renders for
 * devices no automation manages, since "auto" means nothing there.
 */
export function OverrideNote({
  entity,
  className,
}: {
  entity: EntityView;
  className?: string;
}) {
  const now = useNow(15_000);
  const lease = activeOverride(entity);
  if (lease === undefined || !hasAutomationIntent(entity)) {
    return null;
  }
  return (
    <div
      className={cx(
        "flex min-h-8 items-center gap-3 rounded-[6px] bg-bg px-2.5 py-1",
        className,
      )}
    >
      <p
        className="min-w-0 flex-1 truncate text-[12.5px] text-ink-2"
        title={lease.reason || undefined}
      >
        {overrideSummary(lease, now)}
      </p>
      <ReleaseButton lease={lease} label={entity.name} />
    </div>
  );
}

/** One override on one line: who set it, what it asks for, time left. */
export function LeaseLine({
  lease,
  state,
  showEntity = false,
  showTrait = false,
  auto = true,
}: {
  lease: Lease;
  state?: "winning" | "suppressed";
  showEntity?: boolean;
  showTrait?: boolean;
  /** Whether an automation targets the device, so clearing resumes it. */
  auto?: boolean;
}) {
  const suppressed = state === "suppressed";
  const unit = useTemperatureUnit();
  return (
    <li
      className={cx(
        "grid min-w-0 grid-cols-[minmax(0,1fr)] gap-0.5 py-2",
        suppressed && "opacity-60",
      )}
    >
      <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
        <PriorityBadge priority={lease.priority} />
        <span
          className={cx(
            "min-w-0 truncate text-[13px] font-medium text-ink",
            suppressed && "line-through decoration-ink-3",
          )}
        >
          {showTrait ? `${traitLabel(lease.trait_kind)} ` : ""}
          {summarizeValue(lease.desired, unit)}
        </span>
        <span
          className="min-w-0 shrink truncate text-[12.5px] text-ink-3"
          title={lease.owner}
        >
          {lease.owner}
        </span>
        <span className="ml-auto flex shrink-0 items-center gap-3">
          <TtlMeter lease={lease} />
          {!suppressed && lease.priority !== "automation" && (
            <ReleaseButton lease={lease} auto={auto} />
          )}
        </span>
      </div>
      {(showEntity || lease.reason || suppressed) && (
        <p className="pl-0.5 text-[12px] [overflow-wrap:anywhere] text-ink-3">
          {suppressed && "Waiting behind a stronger override. "}
          {showEntity && (
            <DeviceLink
              id={lease.entity_id}
              className="font-medium text-focus hover:underline"
            >
              {lease.entity_id}
            </DeviceLink>
          )}
          {showEntity && lease.reason ? ": " : ""}
          {lease.reason}
        </p>
      )}
    </li>
  );
}
