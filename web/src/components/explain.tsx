import type { ExplainReport, TraitExplanation } from "../lib/api";
import { formatTimestamp } from "../lib/time";
import { priorityRank, traitLabel } from "../lib/traits";
import { Badge } from "../ui/badge";
import { LeaseLine } from "./lease";

function TraitArbitration({ trait }: { trait: TraitExplanation }) {
  const leases = [
    ...(trait.winning_lease
      ? [{ lease: trait.winning_lease, state: "winning" as const }]
      : []),
    ...[...trait.suppressed_leases]
      .sort((a, b) => priorityRank(b.priority) - priorityRank(a.priority))
      .map((lease) => ({ lease, state: "suppressed" as const })),
  ];
  return (
    <div className="py-1.5">
      <div className="flex h-7 items-center justify-between gap-2">
        <h3 className="text-[12.5px] font-semibold text-ink-2">
          {traitLabel(trait.trait_kind)}
        </h3>
        {leases.length > 0 &&
          (trait.converged ? (
            <Badge tone="ok">Device matches</Badge>
          ) : (
            <Badge
              tone="accent"
              title="The device hasn't reported the winning value yet"
            >
              Converging
            </Badge>
          ))}
      </div>
      {leases.length === 0 ? (
        <p className="pb-1 text-[12.5px] text-ink-3">
          Nobody holds this; the device keeps what it reports.
        </p>
      ) : (
        <ol
          className="divide-y divide-line"
          aria-label={`${traitLabel(trait.trait_kind)} leases, highest priority first`}
        >
          {leases.map(({ lease, state }) => (
            <LeaseLine key={lease.id} lease={lease} state={state} />
          ))}
        </ol>
      )}
    </div>
  );
}

/** Why an entity is in its state: each trait's leases, the winner first. */
export function Arbitration({ report }: { report: ExplainReport }) {
  if (report.traits.length === 0) {
    return (
      <p className="text-[12.5px] text-ink-3">
        This device declares no traits, so nothing arbitrates it.
      </p>
    );
  }
  return (
    <div>
      <div className="divide-y divide-line">
        {report.traits.map((trait) => (
          <TraitArbitration key={trait.trait_kind} trait={trait} />
        ))}
      </div>
      <p className="pt-2 text-[11.5px] text-ink-3">
        Evaluated {formatTimestamp(report.evaluated_at)}
      </p>
    </div>
  );
}
