import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { ChevronRight, Waypoints } from "lucide-react";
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
import { Lamp } from "../ui/lamp";
import { Empty, ErrorState, Loading } from "../ui/state";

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
    <details className="group rounded-[12px] border border-rule open:bg-plate/60">
      <summary className="flex cursor-pointer list-none items-center gap-3 rounded-[12px] px-3 py-2.5 hover:bg-cap/50 [&::-webkit-details-marker]:hidden">
        <ChevronRight className="size-4 shrink-0 text-ink-3 transition-transform group-open:rotate-90 motion-reduce:transition-none" />
        <Lamp tone={trace.failed ? "fault" : "ok"} size="sm" />
        <span className="min-w-0 flex-1 truncate font-semibold">
          {trace.root.name}
        </span>
        {entity && (
          <span className="hidden truncate text-sm text-ink-2 sm:inline">
            {entity}
          </span>
        )}
        <span className="readout text-sm text-ink-2">
          {formatDuration(Math.round(total * 1000))}
        </span>
        <time
          className="w-24 text-right text-sm text-ink-3"
          dateTime={trace.root.started_at}
          title={formatTimestamp(trace.root.started_at)}
        >
          {formatRelative(trace.root.started_at, now)}
        </time>
      </summary>
      <ol className="grid gap-1 px-3 pt-1 pb-3">
        {trace.spans.map(({ span, depth }) => {
          const offset = (Date.parse(span.started_at) - trace.start) / total;
          const width = Math.max(0.01, span.duration_us / 1000 / total);
          return (
            <li
              key={span.span_id}
              className="grid grid-cols-[minmax(0,1fr)_minmax(6rem,40%)] items-center gap-3 text-sm"
            >
              <div
                className="flex min-w-0 items-center gap-2"
                style={{ paddingLeft: `${depth * 14}px` }}
              >
                <span className="truncate">{span.name}</span>
                {span.entity_id && (
                  <Link
                    to="/entities/$id"
                    params={{ id: span.entity_id }}
                    className="truncate text-signal hover:underline"
                  >
                    {span.entity_id}
                  </Link>
                )}
              </div>
              <div
                className="well relative h-4 rounded-[4px]"
                title={`${span.status}, ${formatDuration(span.duration_us)}`}
              >
                <div
                  className={cx(
                    "absolute inset-y-0.5 rounded-[3px]",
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
      <Empty icon={<Waypoints />} title="No traces recorded">
        Each command, lease and automation run leaves a trace here.
      </Empty>
    );
  }
  return (
    <div className="grid gap-2">
      {grouped.map((trace) => (
        <TraceView key={trace.id} trace={trace} now={now} />
      ))}
    </div>
  );
}
