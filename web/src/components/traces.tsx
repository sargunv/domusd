import { useQuery } from "@tanstack/react-query";
import { ChevronRight } from "lucide-react";
import { useMemo } from "react";

import type { TraceSpan } from "../lib/api";
import { tracesQuery } from "../lib/queries";
import {
  formatDuration,
  formatRelative,
  formatTimestamp,
  useNow,
} from "../lib/time";
import { cx } from "../ui/cx";
import { Dot } from "../ui/dot";
import { ErrorState, Loading } from "../ui/state";
import { DeviceLink } from "./device-link";

type Trace = {
  id: string;
  root: TraceSpan;
  spans: { span: TraceSpan; depth: number }[];
  start: number;
  end: number;
  failed: boolean;
};

function isFailure(status: string): boolean {
  return /err|fail|denied/i.test(status);
}

/** Groups spans into traces and orders each trace depth-first. */
function buildTraces(spans: readonly TraceSpan[], limit: number): Trace[] {
  const byTrace = new Map<string, TraceSpan[]>();
  for (const span of spans) {
    const group = byTrace.get(span.trace_id);
    if (group) {
      group.push(span);
    } else {
      byTrace.set(span.trace_id, [span]);
    }
  }

  const traces: Trace[] = [];
  for (const [id, group] of byTrace) {
    const ids = new Set(group.map((span) => span.span_id));
    const children = new Map<string, TraceSpan[]>();
    const roots: TraceSpan[] = [];
    for (const span of group) {
      const parent = span.parent_span_id;
      if (parent && ids.has(parent)) {
        children.set(parent, [...(children.get(parent) ?? []), span]);
      } else {
        roots.push(span);
      }
    }
    const byStart = (a: TraceSpan, b: TraceSpan) =>
      a.started_at.localeCompare(b.started_at);
    roots.sort(byStart);
    const ordered: Trace["spans"] = [];
    const visit = (span: TraceSpan, depth: number) => {
      ordered.push({ span, depth });
      for (const child of (children.get(span.span_id) ?? []).sort(byStart)) {
        visit(child, depth + 1);
      }
    };
    for (const root of roots) {
      visit(root, 0);
    }
    const root = roots[0];
    if (!root) {
      continue;
    }
    let start = Number.POSITIVE_INFINITY;
    let end = Number.NEGATIVE_INFINITY;
    for (const span of group) {
      const s = Date.parse(span.started_at);
      start = Math.min(start, s);
      end = Math.max(end, s + span.duration_us / 1000);
    }
    traces.push({
      id,
      root,
      spans: ordered,
      start,
      end,
      failed: group.some((span) => isFailure(span.status)),
    });
  }
  return traces.sort((a, b) => b.start - a.start).slice(0, limit);
}

function TraceView({ trace, now }: { trace: Trace; now: number }) {
  const total = Math.max(0.001, trace.end - trace.start);
  const entity = trace.spans.find(({ span }) => span.entity_id)?.span.entity_id;
  return (
    <details className="group min-w-0 border-b border-line last:border-b-0">
      <summary className="flex h-9 min-w-0 cursor-pointer list-none items-center gap-2.5 text-[13px] hover:bg-subtle/60 [&::-webkit-details-marker]:hidden">
        <ChevronRight className="size-3.5 shrink-0 text-ink-3 transition-transform group-open:rotate-90 motion-reduce:transition-none" />
        <Dot tone={trace.failed ? "fault" : "ok"} size="sm" />
        <span className="min-w-0 flex-1 truncate font-medium text-ink">
          {trace.root.name}
        </span>
        {entity && (
          <span className="hidden max-w-[40%] truncate font-mono text-[11.5px] text-ink-3 sm:inline">
            {entity}
          </span>
        )}
        <span className="w-16 shrink-0 text-right text-[12px] text-ink-2 tabular-nums">
          {formatDuration(Math.round(total * 1000))}
        </span>
        <time
          className="hidden w-24 shrink-0 text-right text-[12px] text-ink-3 sm:block"
          dateTime={trace.root.started_at}
          title={formatTimestamp(trace.root.started_at)}
        >
          {formatRelative(trace.root.started_at, now)}
        </time>
      </summary>
      <ol className="grid min-w-0 grid-cols-[minmax(0,1fr)] gap-1 pt-0.5 pb-2.5 pl-6">
        {trace.spans.map(({ span, depth }) => {
          const offset = (Date.parse(span.started_at) - trace.start) / total;
          const width = Math.max(0.01, span.duration_us / 1000 / total);
          return (
            <li
              key={span.span_id}
              className="grid grid-cols-[minmax(0,1fr)_minmax(5rem,42%)] items-center gap-3 text-[12.5px]"
            >
              <div
                className="flex min-w-0 items-center gap-2"
                style={{ paddingLeft: `${Math.min(depth, 6) * 12}px` }}
              >
                <span className="truncate text-ink-2">{span.name}</span>
                {span.entity_id && (
                  <DeviceLink
                    id={span.entity_id}
                    className="truncate font-mono text-[11.5px] text-focus hover:underline"
                  >
                    {span.entity_id}
                  </DeviceLink>
                )}
              </div>
              <div
                className="relative h-2.5 rounded-[2px] bg-subtle"
                title={`${span.status}, ${formatDuration(span.duration_us)}`}
              >
                <div
                  className={cx(
                    "absolute inset-y-0 rounded-[2px]",
                    isFailure(span.status) ? "bg-fault" : "bg-steel",
                  )}
                  style={{
                    left: `${Math.min(99, offset * 100)}%`,
                    width: `${Math.min(100 - offset * 100, width * 100)}%`,
                  }}
                />
              </div>
            </li>
          );
        })}
      </ol>
    </details>
  );
}

/** Recent causal traces: what triggered what, and how long it took. */
export function TraceList({
  entityId,
  limit = 20,
}: {
  entityId?: string;
  limit?: number;
}) {
  const traces = useQuery(tracesQuery(entityId));
  const now = useNow(30_000);
  const grouped = useMemo(
    () => (traces.data ? buildTraces(traces.data.spans, limit) : []),
    [traces.data, limit],
  );
  if (traces.isPending) {
    return <Loading rows={3} label="Loading traces" />;
  }
  if (traces.isError) {
    return (
      <ErrorState
        error={traces.error}
        title="Couldn't load traces"
        onRetry={() => void traces.refetch()}
      />
    );
  }
  if (grouped.length === 0) {
    return (
      <p className="py-2 text-[12.5px] text-ink-3">
        No traces yet. Each command, override and automation run leaves one.
      </p>
    );
  }
  return (
    <div className="min-w-0">
      {grouped.map((trace) => (
        <TraceView key={trace.id} trace={trace} now={now} />
      ))}
    </div>
  );
}
