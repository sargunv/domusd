import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import {
  AlertTriangle,
  Check,
  ChevronDown,
  ChevronUp,
  ExternalLink,
  FilePen,
  LoaderCircle,
  X,
} from "lucide-react";
import { useState } from "react";

import { errorMessage, type AgentAutonomy } from "../../lib/api";
import type { ConfigEditCardData } from "../../lib/config-changes";
import { setConfigDraft } from "../../lib/config-drafts";
import {
  useApplyAgentProposal,
  useDismissAgentProposal,
} from "../../lib/mutations";
import {
  agentProposalQuery,
  authMeQuery,
  configDiffQuery,
  configFilesQuery,
  configHistoryQuery,
} from "../../lib/queries";
import { Badge } from "../../ui/badge";
import { Button } from "../../ui/button";
import { cx } from "../../ui/cx";
import { ErrorState, Loading } from "../../ui/state";
import { RollbackButton } from "../config-actions";
import { FileChange } from "../config-diff";

function matchesHead(
  hash: string | null | undefined,
  head: string | undefined,
): boolean {
  if (!hash || !head) {
    return false;
  }
  return head.startsWith(hash) || hash.startsWith(head);
}

export type ProposalApplyContext = {
  sessionId: string;
  model?: string | null;
  reasoningEffort?: string | null;
  autonomy?: AgentAutonomy | null;
};

function ProposalEditCard({
  data,
  proposalContext,
}: {
  data: Extract<ConfigEditCardData, { kind: "proposal" }>;
  proposalContext?: ProposalApplyContext;
}) {
  const navigate = useNavigate();
  const [expanded, setExpanded] = useState(false);
  const proposal = useQuery(agentProposalQuery(data.proposalId));
  const files = useQuery(configFilesQuery);
  const history = useQuery(configHistoryQuery);
  const me = useQuery(authMeQuery);
  const apply = useApplyAgentProposal();
  const dismiss = useDismissAgentProposal();

  const isAdmin = me.data?.role === "admin";
  const readonly = history.data?.mode === "readonly";
  const head = history.data?.commits[0]?.hash;

  const rec = proposal.data;
  const status = rec?.status ?? "pending";
  const appliedHash = rec?.commit_hash ?? null;
  const isHead = matchesHead(appliedHash, head);
  const stale = status === "pending" && rec?.current_matches_base === false;
  const busy = apply.isPending || dismiss.isPending;
  const canOpenInEditor =
    rec !== undefined &&
    (files.data?.files.some((f) => f.path === rec.path) ??
      rec.old_content !== "");

  const openInEditor = () => {
    if (rec === undefined || !canOpenInEditor) {
      return;
    }
    const hint = stale
      ? `Stale Steward proposal for ${rec.path} (based on an earlier revision) — review carefully before saving so you don't overwrite newer edits.`
      : `Proposed by Steward: ${rec.commit_message}`;
    setConfigDraft(rec.path, rec.new_content, hint);
    void navigate({
      to: "/config",
      search: { file: rec.path },
    });
  };

  return (
    <section
      aria-label={`Proposed change to ${data.path}`}
      className="overflow-hidden rounded-[8px] border border-line bg-surface"
    >
      <header className="flex flex-wrap items-center gap-x-2 gap-y-1 border-b border-line bg-subtle/40 px-3 py-2">
        <FilePen className="size-3.5 shrink-0 text-ink-3" strokeWidth={1.75} />
        <code className="min-w-0 truncate font-mono text-[12.5px] font-medium text-ink">
          {data.path}
        </code>
        {status === "pending" && <Badge tone="accent">Review edit</Badge>}
        {status === "applied" && (
          <Badge tone="ok">
            Applied{appliedHash ? ` · ${appliedHash.slice(0, 7)}` : ""}
          </Badge>
        )}
        {status === "dismissed" && <Badge tone="neutral">Dismissed</Badge>}
        {data.simulationActions !== null && (
          <span className="ml-auto text-[11.5px] text-ink-3 tabular-nums">
            {data.simulationActions} sim{" "}
            {data.simulationActions === 1 ? "action" : "actions"} · 24h OK
          </span>
        )}
      </header>

      {(rec?.commit_message ?? data.commitMessage) && (
        <p className="border-b border-line/70 px-3 py-1.5 text-[12.5px] text-ink-2">
          {rec?.commit_message ?? data.commitMessage}
        </p>
      )}

      {proposal.isPending && (
        <Loading rows={3} className="p-3" label="Loading diff" />
      )}
      {proposal.isError && (
        <div className="p-3">
          <ErrorState
            error={proposal.error}
            title="Couldn't load proposed diff"
            onRetry={() => void proposal.refetch()}
          />
        </div>
      )}
      {rec !== undefined && (
        <>
          <div
            role="region"
            aria-label={`Diff for ${rec.path}`}
            tabIndex={0}
            className={cx(
              "relative bg-bg p-2.5 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-focus/40 focus-visible:ring-inset",
              !expanded && "max-h-[340px] overflow-auto",
            )}
          >
            <FileChange
              hash={`proposal:${rec.id}`}
              file={{
                path: rec.path,
                old_content: rec.old_content,
                new_content: rec.new_content,
              }}
              layout="unified"
            />
          </div>

          {stale && (
            <div
              role="status"
              className="flex items-start gap-2 border-t border-warn/25 bg-warn/10 px-3 py-2 text-[12.5px] text-ink"
            >
              <AlertTriangle className="mt-0.5 size-3.5 shrink-0 text-warn" />
              <span>
                <code className="font-mono text-[12px]">{rec.path}</code>{" "}
                changed on disk since this proposal was created.
                {canOpenInEditor
                  ? " Open in Config to review carefully, or ask Steward to re-propose."
                  : " Ask Steward to re-propose against the current file."}
              </span>
            </div>
          )}

          {(apply.isError || dismiss.isError) && (
            <div
              role="alert"
              className="border-t border-fault/25 bg-fault/5 px-3 py-2 text-[12.5px] text-fault"
            >
              {errorMessage(apply.error ?? dismiss.error)}
            </div>
          )}

          <footer className="flex flex-wrap items-center gap-2 border-t border-line bg-surface px-3 py-2">
            {status === "pending" && (
              <>
                {isAdmin && !readonly && (
                  <Button
                    variant="primary"
                    size="sm"
                    disabled={busy || stale}
                    onClick={() => {
                      dismiss.reset();
                      apply.mutate({
                        id: rec.id,
                        ...proposalContext,
                      });
                    }}
                  >
                    {apply.isPending ? (
                      <LoaderCircle className="size-3.5 animate-spin motion-reduce:animate-none" />
                    ) : (
                      <Check className="size-3.5" />
                    )}
                    {apply.isPending ? "Applying…" : "Apply change"}
                  </Button>
                )}
                {canOpenInEditor && (
                  <Button
                    variant="subtle"
                    size="sm"
                    disabled={busy}
                    onClick={openInEditor}
                  >
                    <ExternalLink className="size-3.5" />
                    Open in Config
                  </Button>
                )}
                {isAdmin && readonly && (
                  <span className="text-[12px] text-ink-muted">
                    Configuration is mounted read-only.
                  </span>
                )}
                {isAdmin && (
                  <Button
                    variant="ghost"
                    size="sm"
                    disabled={busy}
                    onClick={() => {
                      apply.reset();
                      dismiss.mutate(rec.id);
                    }}
                  >
                    <X className="size-3.5" />
                    Dismiss
                  </Button>
                )}
              </>
            )}

            {status === "applied" && (
              <>
                {appliedHash !== null && (
                  <Link
                    to="/config"
                    search={{ tab: "history", commit: appliedHash }}
                    className="inline-flex h-7 items-center gap-1.5 rounded-[5px] border border-line bg-subtle/60 px-2.5 text-[12.5px] font-medium text-ink hover:border-line-strong hover:bg-subtle pointer-coarse:h-9"
                  >
                    <ExternalLink className="size-3.5" />
                    View commit
                  </Link>
                )}
                {isAdmin && !readonly && appliedHash !== null && (
                  <RollbackButton
                    size="sm"
                    label="Rollback"
                    disabled={!isHead}
                    title={
                      isHead
                        ? "Revert this commit and hot-reload"
                        : "Only the latest commit can be rolled back"
                    }
                  />
                )}
              </>
            )}

            {status === "dismissed" && canOpenInEditor && !stale && (
              <Button variant="ghost" size="sm" onClick={openInEditor}>
                <ExternalLink className="size-3.5" />
                Open draft in Config
              </Button>
            )}

            <Button
              variant="ghost"
              size="xs"
              aria-expanded={expanded}
              className="ml-auto text-ink-3"
              onClick={() => setExpanded((v) => !v)}
            >
              {expanded ? (
                <>
                  <ChevronUp className="size-3.5" />
                  Compact
                </>
              ) : (
                <>
                  <ChevronDown className="size-3.5" />
                  Full height
                </>
              )}
            </Button>
          </footer>
        </>
      )}
    </section>
  );
}

function AppliedEditCard({
  data,
}: {
  data: Extract<ConfigEditCardData, { kind: "applied" }>;
}) {
  const [expanded, setExpanded] = useState(false);
  const diff = useQuery(configDiffQuery(data.commitHash));
  const history = useQuery(configHistoryQuery);
  const me = useQuery(authMeQuery);

  const isAdmin = me.data?.role === "admin";
  const readonly = history.data?.mode === "readonly";
  const head = history.data?.commits[0]?.hash;
  const isHead = matchesHead(data.commitHash, head);
  const hasDiffFiles = diff.data !== undefined && diff.data.files.length > 0;

  return (
    <section
      aria-label={`Applied change to ${data.path}`}
      className="overflow-hidden rounded-[8px] border border-line bg-surface"
    >
      <header className="flex flex-wrap items-center gap-x-2 gap-y-1 border-b border-line bg-subtle/40 px-3 py-2">
        <FilePen className="size-3.5 shrink-0 text-ink-3" strokeWidth={1.75} />
        <code className="min-w-0 truncate font-mono text-[12.5px] font-medium text-ink">
          {data.path}
        </code>
        <Badge tone="ok">Applied · {data.commitHash.slice(0, 7)}</Badge>
        {data.simulationActions !== null && (
          <span className="ml-auto text-[11.5px] text-ink-3 tabular-nums">
            {data.simulationActions} sim{" "}
            {data.simulationActions === 1 ? "action" : "actions"} · 24h OK
          </span>
        )}
      </header>

      {(diff.data?.message ?? data.commitMessage) && (
        <p className="border-b border-line/70 px-3 py-1.5 text-[12.5px] text-ink-2">
          {diff.data?.message ?? data.commitMessage}
        </p>
      )}

      {diff.isPending && (
        <Loading rows={3} className="p-3" label="Loading diff" />
      )}
      {diff.isError && (
        <div className="p-3">
          <ErrorState
            error={diff.error}
            title={`Couldn't load commit ${data.commitHash.slice(0, 7)}`}
            onRetry={() => void diff.refetch()}
          />
        </div>
      )}
      {hasDiffFiles && (
        <div
          role="region"
          aria-label={`Diff for ${data.path}`}
          tabIndex={0}
          className={cx(
            "grid gap-2 bg-bg p-2.5 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-focus/40 focus-visible:ring-inset",
            !expanded && "max-h-[340px] overflow-auto",
          )}
        >
          {diff.data.files.map((file) => (
            <FileChange
              key={`${diff.data.hash}:${file.path}`}
              hash={diff.data.hash}
              file={file}
              layout="unified"
            />
          ))}
        </div>
      )}

      <footer className="flex flex-wrap items-center gap-2 border-t border-line bg-surface px-3 py-2">
        <Link
          to="/config"
          search={{ tab: "history", commit: data.commitHash }}
          className="inline-flex h-7 items-center gap-1.5 rounded-[5px] border border-line bg-subtle/60 px-2.5 text-[12.5px] font-medium text-ink hover:border-line-strong hover:bg-subtle pointer-coarse:h-9"
        >
          <ExternalLink className="size-3.5" />
          Open in Config
        </Link>
        {isAdmin && !readonly && (
          <RollbackButton
            size="sm"
            label="Rollback"
            disabled={!isHead}
            title={
              isHead
                ? "Revert this commit and hot-reload"
                : "Only the latest commit can be rolled back"
            }
          />
        )}
        {hasDiffFiles && (
          <Button
            variant="ghost"
            size="xs"
            aria-expanded={expanded}
            className="ml-auto text-ink-3"
            onClick={() => setExpanded((v) => !v)}
          >
            {expanded ? (
              <>
                <ChevronUp className="size-3.5" />
                Compact
              </>
            ) : (
              <>
                <ChevronDown className="size-3.5" />
                Full height
              </>
            )}
          </Button>
        )}
      </footer>
    </section>
  );
}

/** Inline rich diff & approval card for Steward config edits. */
export function ConfigEditCard({
  data,
  proposalContext,
}: {
  data: ConfigEditCardData;
  proposalContext?: ProposalApplyContext;
}) {
  if (data.kind === "proposal") {
    return <ProposalEditCard data={data} proposalContext={proposalContext} />;
  }
  return <AppliedEditCard data={data} />;
}
