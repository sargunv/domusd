import type { ExplainReport, TraitExplanation } from "../lib/api";
import { formatTimestamp } from "../lib/time";
import { priorityRank, traitLabel } from "../lib/traits";
import { Badge } from "../ui/badge";
import { LeaseLine } from "./lease";

function TraitArbitration({
  trait,
  auto,
}: {
  trait: TraitExplanation;
  auto: boolean;
}) {
  const leases = [
    ...(trait.winning_lease
      ? [{ lease: trait.winning_lease, state: "winning" as const }]
      : []),
    ...[...trait.suppressed_leases]
      .sort((a, b) => priorityRank(b.priority) - priorityRank(a.priority))
      .map((lease) => ({ lease, state: "suppressed" as const })),
  ];
  return (
    <div className="min-w-0 py-1.5">
      <div className="flex min-h-7 min-w-0 flex-wrap items-center justify-between gap-x-2 gap-y-1">
        <h3 className="min-w-0 text-[12.5px] font-semibold text-ink-2">
          {traitLabel(trait.trait_kind)}
        </h3>
        {leases.length > 0 &&
          (trait.converged ? (
            <Badge tone="ok">Device matches</Badge>
          ) : (
            <Badge tone="accent" title="The device hasn't confirmed this yet">
              Waiting for device
            </Badge>
          ))}
      </div>
      {leases.length === 0 ? (
        <p className="pb-1 text-[12.5px] text-ink-3">
          No overrides; the device keeps what it reports.
        </p>
      ) : (
        <ol
          className="divide-y divide-line"
          aria-label={`${traitLabel(trait.trait_kind)} overrides, the one in effect first`}
        >
          {leases.map(({ lease, state }) => (
            <LeaseLine key={lease.id} lease={lease} state={state} auto={auto} />
          ))}
        </ol>
      )}
    </div>
  );
}

/** Why an entity is in its state: each trait's overrides, the one in effect first. */
export function Arbitration({
  report,
  auto = true,
}: {
  report: ExplainReport;
  /** Whether an automation targets the device, so clearing resumes it. */
  auto?: boolean;
}) {
  if (report.traits.length === 0) {
    return (
      <p className="text-[12.5px] text-ink-3">
        This device has nothing to control, so nothing overrides it.
      </p>
    );
  }
  return (
    <div className="min-w-0">
      <div className="divide-y divide-line">
        {report.traits.map((trait) => (
          <TraitArbitration key={trait.trait_kind} trait={trait} auto={auto} />
        ))}
      </div>
      <p className="pt-2 text-[11.5px] text-ink-3">
        Evaluated {formatTimestamp(report.evaluated_at)}
      </p>
    </div>
  );
}
