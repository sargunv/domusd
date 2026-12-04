import { useQuery } from "@tanstack/react-query";
import { useRef } from "react";

import { configHistoryQuery } from "../lib/queries";
import { formatRelative, formatTimestamp, useNow } from "../lib/time";
import { Badge } from "../ui/badge";
import { cx } from "../ui/cx";
import { Empty, ErrorState, Loading } from "../ui/state";
import { RollbackButton } from "./config-actions";
import {
  ConfigDiff,
  DiffLayoutToggle,
  useResponsiveDiffLayout,
} from "./config-diff";

/** Commit history list + syntax-highlighted diff viewer for Config → History. */
export function ConfigHistoryTab({
  commit,
  readOnly,
  onSelectCommit,
}: {
  commit?: string;
  readOnly: string | null;
  onSelectCommit: (hash: string) => void;
}) {
  const history = useQuery(configHistoryQuery);
  const now = useNow(30_000);
  const diffSectionRef = useRef<HTMLElement>(null);
  const { layout, setLayout, canSplit } =
    useResponsiveDiffLayout(diffSectionRef);
  const commits = history.data?.commits ?? [];
  const latest = commits[0];
  const selected = commit ?? latest?.hash;

  if (history.isPending) {
    return <Loading rows={6} className="p-4" label="Loading history" />;
  }
  if (history.isError) {
    return (
      <div className="p-4">
        <ErrorState
          error={history.error}
          title="Couldn't load configuration history"
          onRetry={() => void history.refetch()}
        />
      </div>
    );
  }
  if (commits.length === 0 || selected === undefined) {
    return (
      <Empty title="No history" className="px-4">
        {history.data.mode === "readonly"
          ? "Read-only configuration has no commit history."
          : "Save a change to your configuration to see it here."}
      </Empty>
    );
  }
  const showToolbar = canSplit || readOnly === null;
  return (
    <div className="flex min-h-0 flex-1 flex-col lg:grid lg:grid-cols-[320px_minmax(0,1fr)]">
      <aside className="max-h-56 shrink-0 overflow-y-auto border-b border-line bg-surface lg:max-h-none lg:border-r lg:border-b-0">
        <ol className="grid gap-0.5 px-1.5 py-1.5 md:px-2 md:py-2">
          {commits.map((item, index) => {
            const active = item.hash === selected;
            return (
              <li key={item.hash}>
                <button
                  type="button"
                  aria-current={active ? "true" : undefined}
                  onClick={() => onSelectCommit(item.hash)}
                  className={cx(
                    "grid w-full gap-0.5 rounded-[5px] px-1.5 py-1.5 text-left md:px-2",
                    active ? "bg-subtle" : "hover:bg-subtle/60",
                  )}
                >
                  <span className="flex min-w-0 items-center gap-2">
                    <span
                      className={cx(
                        "min-w-0 flex-1 truncate text-[13px]",
                        active ? "font-medium text-ink" : "text-ink-2",
                      )}
                    >
                      {item.message}
                    </span>
                    {index === 0 && <Badge tone="ok">Running</Badge>}
                  </span>
                  <span className="flex items-center gap-2 text-[11.5px] text-ink-3">
                    <span className="font-mono">{item.hash.slice(0, 7)}</span>
                    <span className="min-w-0 truncate">{item.author}</span>
                    <time
                      dateTime={item.timestamp}
                      title={formatTimestamp(item.timestamp)}
                      className="ml-auto shrink-0"
                    >
                      {formatRelative(item.timestamp, now)}
                    </time>
                  </span>
                </button>
              </li>
            );
          })}
        </ol>
      </aside>
      <section
        ref={diffSectionRef}
        aria-label="Diff"
        className="min-h-0 min-w-0 flex-1 overflow-y-auto bg-bg"
      >
        {showToolbar && (
          <div className="flex min-h-11 flex-wrap items-center gap-2 border-b border-line bg-surface px-3 py-2 md:px-4">
            {canSplit && (
              <DiffLayoutToggle value={layout} onChange={setLayout} />
            )}
            <span className="ml-auto" />
            {readOnly === null && (
              <RollbackButton
                disabled={latest === undefined}
                title={`Revert "${latest?.message ?? "the latest commit"}" and reload`}
              />
            )}
          </div>
        )}
        <ConfigDiff
          hash={selected}
          layout={layout}
          className="px-3 pt-3 pb-6 md:px-4 md:pt-4"
        />
      </section>
    </div>
  );
}
