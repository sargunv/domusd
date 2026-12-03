import { Link } from "@tanstack/react-router";
import { Unlock } from "lucide-react";

import type { Lease } from "../lib/api";
import { useReleaseLease, WEB_OWNER } from "../lib/mutations";
import { formatCountdown, formatRelative, useNow } from "../lib/time";
import { summarizeValue, traitLabel } from "../lib/traits";
import { cx } from "../ui/cx";
import { Key } from "../ui/key";
import { PriorityBadge } from "../ui/priority";

/** Time left on a lease, as a draining bar and a countdown. */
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
      <span className={cx("text-sm text-ink-2", className)}>
        Holds until released
      </span>
    );
  }
  const start = Date.parse(lease.acquired_at);
  const end = Date.parse(lease.expires_at);
  const remaining = end - now;
  const span = Math.max(1, end - start);
  const fraction = Math.min(1, Math.max(0, remaining / span));
  const ending = remaining < 60_000;
  return (
    <div
      className={cx("flex items-center gap-2.5", className)}
      title={`Expires ${formatRelative(lease.expires_at, now)}`}
    >
      <div className="well h-1.5 w-20 overflow-hidden rounded-full">
        <div
          className={cx(
            "h-full rounded-full transition-[width] duration-1000 ease-linear motion-reduce:transition-none",
            ending ? "bg-warn" : "bg-ink-2",
          )}
          style={{ width: `${fraction * 100}%` }}
        />
      </div>
      <span
        className={cx(
          "readout min-w-[4.5ch] text-[15px] font-semibold",
          ending ? "text-warn" : "text-ink",
        )}
      >
        {remaining > 0 ? formatCountdown(remaining) : "Expiring"}
      </span>
    </div>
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
    <Key
      size="sm"
      tone="quiet"
      disabled={release.isPending}
      onClick={() =>
        release.mutate({
          entityId: lease.entity_id,
          owner: lease.owner,
          label: label ?? lease.entity_id,
        })
      }
    >
      <Unlock className="size-3.5" />
      {lease.owner === WEB_OWNER ? "Release my override" : "Release"}
    </Key>
  );
}

/** One lease: who holds it, what it asks for, and how long it lasts. */
export function LeaseRow({
  lease,
  state,
  showEntity = false,
  showTrait = true,
}: {
  lease: Lease;
  state?: "winning" | "suppressed";
  showEntity?: boolean;
  showTrait?: boolean;
}) {
  const suppressed = state === "suppressed";
  return (
    <div
      className={cx(
        "grid gap-2 rounded-[12px] border p-3",
        state === "winning" ? "cap border-cap-edge" : "border-rule",
        suppressed && "opacity-70",
      )}
    >
      <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2">
        <div className="flex items-center gap-2">
          <PriorityBadge priority={lease.priority} />
          {state && (
            <span
              className={cx(
                "text-[13px] font-medium",
                state === "winning" ? "text-ink" : "text-ink-3 line-through",
              )}
            >
              {state === "winning" ? "Winning" : "Suppressed"}
            </span>
          )}
        </div>
        <TtlMeter lease={lease} />
      </div>
      <div className="flex flex-wrap items-end justify-between gap-x-3 gap-y-1">
        <div className="min-w-0">
          <p className="text-[15px] text-ink">
            <span className="font-semibold">
              {showTrait ? `${traitLabel(lease.trait_kind)}: ` : ""}
              {summarizeValue(lease.desired)}
            </span>
            <span className="text-ink-2"> held by {lease.owner}</span>
          </p>
          {(showEntity || lease.reason) && (
            <p className="text-sm text-ink-2">
              {showEntity && (
                <Link
                  to="/entities/$id"
                  params={{ id: lease.entity_id }}
                  className="font-medium text-signal hover:underline"
                >
                  {lease.entity_id}
                </Link>
              )}
              {showEntity && lease.reason ? ": " : ""}
              {lease.reason}
            </p>
          )}
        </div>
        {!suppressed && <ReleaseButton lease={lease} />}
      </div>
    </div>
  );
}
