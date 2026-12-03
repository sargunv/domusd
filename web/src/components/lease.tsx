import { Link } from "@tanstack/react-router";

import type { Lease } from "../lib/api";
import { useReleaseLease, WEB_OWNER } from "../lib/mutations";
import { formatCountdown, formatRelative, useNow } from "../lib/time";
import { summarizeValue, traitLabel } from "../lib/traits";
import { Button } from "../ui/button";
import { cx } from "../ui/cx";
import { PriorityBadge } from "../ui/priority";

/** Time left on a lease, as a countdown with a thin draining bar. */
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
        Until released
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
      title={`Expires ${formatRelative(lease.expires_at, now)}`}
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

export function ReleaseButton({
  lease,
  label,
}: {
  lease: Lease;
  label?: string;
}) {
  const release = useReleaseLease();
  if (lease.priority === "safety" && lease.owner !== WEB_OWNER) {
    return null;
  }
  return (
    <Button
      size="xs"
      variant="subtle"
      disabled={release.isPending}
      onClick={() =>
        release.mutate({
          entityId: lease.entity_id,
          owner: lease.owner,
          label: label ?? lease.entity_id,
        })
      }
    >
      {release.isPending ? "Releasing" : "Release"}
    </Button>
  );
}

/** One lease on one line: priority, what it asks for, who holds it, time left. */
export function LeaseLine({
  lease,
  state,
  showEntity = false,
  showTrait = false,
}: {
  lease: Lease;
  state?: "winning" | "suppressed";
  showEntity?: boolean;
  showTrait?: boolean;
}) {
  const suppressed = state === "suppressed";
  return (
    <li className={cx("grid gap-0.5 py-2", suppressed && "opacity-60")}>
      <div className="flex min-w-0 items-center gap-2">
        <PriorityBadge priority={lease.priority} />
        <span
          className={cx(
            "min-w-0 truncate text-[13px] font-medium text-ink",
            suppressed && "line-through decoration-ink-3",
          )}
        >
          {showTrait ? `${traitLabel(lease.trait_kind)} ` : ""}
          {summarizeValue(lease.desired)}
        </span>
        <span className="min-w-0 shrink truncate text-[12.5px] text-ink-3">
          {lease.owner}
        </span>
        <span className="ml-auto flex shrink-0 items-center gap-3">
          <TtlMeter lease={lease} />
          {!suppressed && <ReleaseButton lease={lease} />}
        </span>
      </div>
      {(showEntity || lease.reason || suppressed) && (
        <p className="truncate pl-0.5 text-[12px] text-ink-3">
          {suppressed && "Outranked. "}
          {showEntity && (
            <Link
              to="/entities/$id"
              params={{ id: lease.entity_id }}
              className="font-medium text-focus hover:underline"
            >
              {lease.entity_id}
            </Link>
          )}
          {showEntity && lease.reason ? ": " : ""}
          {lease.reason}
        </p>
      )}
    </li>
  );
}
