import { Layers } from "lucide-react";

import type { ExplainReport, Lease, TraitExplanation } from "../lib/api";
import { formatRelative, formatTimestamp, useNow } from "../lib/time";
import { PRIORITIES, summarizeValue, traitLabel } from "../lib/traits";
import { cx } from "../ui/cx";
import { Lamp } from "../ui/lamp";
import { priorityTone } from "../ui/priority";
import { Empty } from "../ui/state";
import { LeaseRow } from "./lease";

const QUALITY_TEXT = {
  ok: "Fresh",
  stale: "Stale",
  unavailable: "Unavailable",
} as const;

const QUALITY_TONE = {
  ok: "text-ok",
  stale: "text-warn",
  unavailable: "text-fault",
} as const;

function TraitStack({ trait }: { trait: TraitExplanation }) {
  const now = useNow(15_000);
  const leases: { lease: Lease; state: "winning" | "suppressed" }[] = [
    ...(trait.winning_lease
      ? [{ lease: trait.winning_lease, state: "winning" as const }]
      : []),
    ...trait.suppressed_leases.map((lease) => ({
      lease,
      state: "suppressed" as const,
    })),
  ];
  const strata = [...PRIORITIES].reverse();
  const observed = trait.observed;
  const hasLeases = leases.length > 0;

  return (
    <article className="plate overflow-hidden rounded-[18px]">
      <header className="flex flex-wrap items-center justify-between gap-3 px-5 pt-4">
        <h3 className="font-display text-lg font-semibold">
          {traitLabel(trait.trait_kind)}
        </h3>
        <span className="flex items-center gap-2 text-sm font-medium text-ink-2">
          <Lamp
            tone={trait.converged ? "ok" : "warn"}
            pulse={!trait.converged}
          />
          {trait.converged
            ? "Device matches the winning lease"
            : "Waiting for the device to match"}
        </span>
      </header>

      <div className="grid gap-4 p-4 sm:p-5">
        {hasLeases ? (
          <ol className="grid gap-2" aria-label="Leases by priority">
            {strata.map((priority) => {
              const here = leases.filter(
                (entry) => entry.lease.priority === priority,
              );
              return (
                <li
                  key={priority}
                  className="grid grid-cols-[1.25rem_1fr] items-start gap-2"
                >
                  <span
                    aria-hidden
                    className="flex h-full min-h-6 flex-col items-center pt-2"
                  >
                    <Lamp
                      tone={here.length > 0 ? priorityTone(priority) : "off"}
                      size="sm"
                    />
                    <span className="mt-1 w-px flex-1 bg-rule" />
                  </span>
                  {here.length > 0 ? (
                    <div className="grid gap-2">
                      {here.map(({ lease, state }) => (
                        <LeaseRow
                          key={lease.id}
                          lease={lease}
                          state={state}
                          showTrait={false}
                        />
                      ))}
                    </div>
                  ) : (
                    <p className="pt-0.5 text-sm text-ink-3 capitalize">
                      {priority}
                    </p>
                  )}
                </li>
              );
            })}
          </ol>
        ) : (
          <p className="text-sm text-ink-2">
            Nothing holds this trait, so the device keeps whatever state it
            reports.
          </p>
        )}

        <div className="well grid gap-1 rounded-[12px] px-4 py-3 sm:grid-cols-[1fr_auto] sm:items-center">
          <div>
            <p className="text-sm text-ink-2">Device reports</p>
            <p className="readout text-xl font-semibold">
              {observed ? summarizeValue(observed.value) : "No reading yet"}
            </p>
          </div>
          {observed && (
            <dl className="grid grid-cols-[auto_auto] gap-x-3 text-sm sm:text-right">
              <dt className="text-ink-3">Quality</dt>
              <dd className={cx("font-medium", QUALITY_TONE[observed.quality])}>
                {QUALITY_TEXT[observed.quality]}
              </dd>
              <dt className="text-ink-3">Driver</dt>
              <dd className="font-medium">{observed.source_driver}</dd>
              <dt className="text-ink-3">Changed</dt>
              <dd
                className="font-medium"
                title={formatTimestamp(observed.last_changed)}
              >
                {formatRelative(observed.last_changed, now)}
              </dd>
            </dl>
          )}
        </div>
      </div>
    </article>
  );
}

/** Why an entity is in its current state: every lease, by priority. */
export function ExplainStack({ report }: { report: ExplainReport }) {
  if (report.traits.length === 0) {
    return (
      <Empty icon={<Layers />} title="No traits to explain">
        This entity declares no traits, so nothing arbitrates its state.
      </Empty>
    );
  }
  return (
    <div className="grid gap-4">
      {report.traits.map((trait) => (
        <TraitStack key={trait.trait_kind} trait={trait} />
      ))}
      <p className="text-sm text-ink-3">
        Evaluated {formatTimestamp(report.evaluated_at)}
      </p>
    </div>
  );
}
