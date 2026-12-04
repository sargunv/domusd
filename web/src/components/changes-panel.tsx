import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import {
  ExternalLink,
  FilePen,
  GitCompareArrows,
  Undo2,
  X,
} from "lucide-react";
import { useRef, useState } from "react";

import type { ConfigChange } from "../lib/config-changes";
import { authMeQuery, configHistoryQuery } from "../lib/queries";
import { Button } from "../ui/button";
import { cx } from "../ui/cx";
import { RollbackButton } from "./config-actions";
import {
  ConfigDiff,
  DiffLayoutToggle,
  useResponsiveDiffLayout,
} from "./config-diff";

function changeLabel(change: ConfigChange): string {
  if (change.tool === "rollback_config") {
    return "Rolled back";
  }
  return change.path ?? "Config edit";
}

/**
 * The config commits the steward made in this chat, beside the
 * conversation: pick one (the latest by default) to read its diff, open it
 * in Config, or roll it back while it's still the running commit.
 */
export function ChangesPanel({
  changes,
  onClose,
}: {
  changes: readonly ConfigChange[];
  onClose: () => void;
}) {
  const [picked, setPicked] = useState<string | null>(null);
  const diffContainerRef = useRef<HTMLDivElement>(null);
  const { layout, setLayout, canSplit } = useResponsiveDiffLayout(
    diffContainerRef,
    "domusd:steward:diff:layout",
  );
  const history = useQuery(configHistoryQuery);
  const me = useQuery(authMeQuery);
  const selected =
    changes.find((change) => change.hash === picked) ?? changes.at(-1);
  const head = history.data?.commits[0]?.hash;
  const isHead =
    selected !== undefined &&
    head !== undefined &&
    (head.startsWith(selected.hash) || selected.hash.startsWith(head));
  const canRollback =
    me.data?.role === "admin" && history.data?.mode !== "readonly";

  return (
    <aside
      aria-label="Changes"
      className="absolute inset-y-0 right-0 z-30 flex w-full flex-col border-l border-line bg-surface shadow-[-12px_0_32px_-18px_rgb(0_0_0/0.3)] sm:w-[min(40rem,100%)] xl:static xl:w-auto xl:shadow-none"
    >
      <header className="flex h-11 shrink-0 items-center gap-2 border-b border-line px-3">
        <GitCompareArrows className="size-4 text-ink-3" strokeWidth={1.75} />
        <h2 className="text-[14px] font-semibold text-ink">Changes</h2>
        <span className="text-[12.5px] text-ink-3 tabular-nums">
          {changes.length} {changes.length === 1 ? "commit" : "commits"}
        </span>
        <span className="ml-auto" />
        <Button
          variant="ghost"
          size="icon"
          aria-label="Close changes"
          onClick={onClose}
        >
          <X className="size-4" />
        </Button>
      </header>

      {selected === undefined ? (
        <div className="grid gap-1 p-4">
          <p className="text-[13.5px] font-semibold text-ink">
            No config changes in this chat yet
          </p>
          <p className="max-w-prose text-[13px] leading-relaxed text-ink-2">
            When the steward writes or rolls back a config file, each commit
            shows up here as a diff you can review and undo.
          </p>
        </div>
      ) : (
        <>
          <ol className="no-scrollbar flex shrink-0 gap-1.5 overflow-x-auto border-b border-line px-3 py-2">
            {[...changes].reverse().map((change) => {
              const active = change.hash === selected.hash;
              return (
                <li key={change.hash} className="shrink-0">
                  <button
                    type="button"
                    aria-pressed={active}
                    onClick={() => setPicked(change.hash)}
                    title={change.summary ?? undefined}
                    className={cx(
                      "inline-flex h-7 max-w-64 items-center gap-1.5 rounded-[5px] border px-2 text-[12.5px] pointer-coarse:h-10",
                      active
                        ? "border-ink/70 bg-subtle text-ink"
                        : "border-line text-ink-2 hover:border-line-strong hover:text-ink",
                    )}
                  >
                    {change.tool === "rollback_config" ? (
                      <Undo2 className="size-3.5 shrink-0 text-ink-3" />
                    ) : (
                      <FilePen className="size-3.5 shrink-0 text-ink-3" />
                    )}
                    <span className="min-w-0 truncate font-mono text-[12px]">
                      {changeLabel(change)}
                    </span>
                    <span className="shrink-0 font-mono text-[11px] text-ink-3">
                      {change.hash.slice(0, 7)}
                    </span>
                  </button>
                </li>
              );
            })}
          </ol>
          <div className="flex shrink-0 flex-wrap items-center gap-1.5 border-b border-line px-3 py-2">
            {canSplit && (
              <DiffLayoutToggle value={layout} onChange={setLayout} />
            )}
            <span className="ml-auto" />
            <Link
              to="/config"
              search={{ tab: "history", commit: selected.hash }}
              className="touch-hit inline-flex h-7 items-center gap-1.5 rounded-[5px] px-2 text-[13px] font-medium text-ink-2 hover:bg-subtle hover:text-ink pointer-coarse:h-8"
            >
              <ExternalLink className="size-3.5" />
              Open in Config
            </Link>
            {canRollback && (
              <RollbackButton
                size="sm"
                label="Rollback"
                disabled={!isHead}
                title={
                  isHead
                    ? "Revert this commit and reload"
                    : "Only the running (latest) commit can be rolled back"
                }
              />
            )}
          </div>
          <div
            ref={diffContainerRef}
            className="min-h-0 flex-1 overflow-y-auto bg-bg"
          >
            <ConfigDiff
              hash={selected.hash}
              layout={layout}
              className="px-3 pt-3 pb-6"
            />
          </div>
        </>
      )}
    </aside>
  );
}
