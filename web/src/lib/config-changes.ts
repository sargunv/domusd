import { messageParts, type LiveRun } from "./agent-stream";
import type {
  AgentConfigProposal,
  AgentMessage,
  AgentMessagePart,
} from "./api";

export type ConfigEditTool = "edit_file" | "write_file" | "write_config_file";

/** A config commit the steward made in a chat, for the Changes panel. */
export type ConfigChange = {
  hash: string;
  tool: ConfigEditTool | "rollback_config";
  /** The file written, for file-editing tools. */
  path: string | null;
  summary: string | null;
};

/** A proposed or applied config edit extracted from a tool call, for inline diff cards. */
export type ConfigEditCardData =
  | {
      kind: "proposal";
      tool: ConfigEditTool;
      proposalId: string;
      path: string;
      commitMessage: string | null;
      simulationActions: number | null;
      summary: string | null;
    }
  | {
      kind: "applied";
      tool: ConfigEditTool;
      commitHash: string;
      path: string;
      commitMessage: string | null;
      simulationActions: number | null;
      summary: string | null;
    };

type Fields = Record<string, unknown>;

function isFields(value: unknown): value is Fields {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isConfigEditTool(tool: string): tool is ConfigEditTool {
  return (
    tool === "edit_file" ||
    tool === "write_file" ||
    tool === "write_config_file"
  );
}

function text(fields: Fields, key: string): string | null {
  const value = fields[key];
  return typeof value === "string" && value.trim() !== "" ? value.trim() : null;
}

function numberOrNull(fields: Fields, key: string): number | null {
  const value = fields[key];
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

function parseResult(result: string | null | undefined): Fields | null {
  if (result === null || result === undefined || result.trim() === "") {
    return null;
  }
  try {
    const parsed: unknown = JSON.parse(result);
    return isFields(parsed) ? parsed : null;
  } catch {
    return null;
  }
}

/**
 * Extracts structured diff-card metadata for a finished `edit_file`,
 * `write_file`, or legacy `write_config_file` call (either a pending proposal
 * with `proposal_id` or an applied commit with `commit_hash`).
 */
export function configEditFromToolCall(call: {
  tool: string;
  arguments: Record<string, unknown>;
  status: string;
  result: string | null;
}): ConfigEditCardData | null {
  if (call.status !== "ok" || !isConfigEditTool(call.tool)) {
    return null;
  }
  const result = parseResult(call.result);
  if (result === null) {
    return null;
  }
  const path = text(result, "path") ?? text(call.arguments, "path");
  if (path === null) {
    return null;
  }
  const commitMessage =
    text(result, "commit_message") ?? text(call.arguments, "commit_message");
  const simulationActions = numberOrNull(result, "simulation_actions");
  const summary = text(result, "summary");

  const proposalId = text(result, "proposal_id");
  if (result.applied === false && proposalId !== null) {
    return {
      kind: "proposal",
      tool: call.tool,
      proposalId,
      path,
      commitMessage,
      simulationActions,
      summary,
    };
  }
  const commitHash = text(result, "commit_hash");
  if (result.applied !== false && commitHash !== null) {
    return {
      kind: "applied",
      tool: call.tool,
      commitHash,
      path,
      commitMessage,
      simulationActions,
      summary,
    };
  }
  return null;
}

/**
 * The commit a finished tool call made, read from its JSON result: a
 * `commit_hash` from `edit_file`/`write_file`/`write_config_file` or a
 * `head_commit` from `rollback_config`. Null for failed calls, proposals that
 * weren't written, other tools, and results that aren't JSON.
 */
export function commitFromToolCall(
  part: AgentMessagePart,
): ConfigChange | null {
  if (part.type !== "tool_call" || part.status !== "ok") {
    return null;
  }
  const tool = part.tool;
  if (!isConfigEditTool(tool) && tool !== "rollback_config") {
    return null;
  }
  const result = parseResult(part.result);
  if (result === null) {
    return null;
  }
  if (isConfigEditTool(tool)) {
    const hash = text(result, "commit_hash");
    if (hash === null || result.applied === false) {
      return null;
    }
    const path = text(result, "path") ?? text(part.arguments, "path");
    return { hash, tool, path, summary: text(result, "summary") };
  }
  const hash = text(result, "head_commit");
  if (hash === null || result.reverted === false) {
    return null;
  }
  return { hash, tool, path: null, summary: text(result, "message") };
}

/**
 * Every config proposal ID created in a chat, oldest first and each ID once.
 */
export function proposalIdsFromChat(
  messages: readonly AgentMessage[],
  run: LiveRun | null = null,
): string[] {
  const parts: AgentMessagePart[] = [
    ...messages.flatMap((message) => messageParts(message)),
    ...(run?.parts ?? []),
  ];
  const seen = new Set<string>();
  const ids: string[] = [];
  for (const part of parts) {
    if (part.type !== "tool_call") {
      continue;
    }
    const edit = configEditFromToolCall({
      tool: part.tool,
      arguments: part.arguments,
      status: part.status,
      result: part.result ?? null,
    });
    if (edit?.kind === "proposal" && !seen.has(edit.proposalId)) {
      seen.add(edit.proposalId);
      ids.push(edit.proposalId);
    }
  }
  return ids;
}

/**
 * Every config commit made in a chat, oldest first and each hash once:
 * finished messages (including proposals later applied by the user), then the
 * run still in flight.
 */
export function configChanges(
  messages: readonly AgentMessage[],
  run: LiveRun | null = null,
  resolvedProposals?: ReadonlyMap<string, AgentConfigProposal>,
): ConfigChange[] {
  const parts: AgentMessagePart[] = [
    ...messages.flatMap((message) => messageParts(message)),
    ...(run?.parts ?? []),
  ];
  const seen = new Set<string>();
  const changes: ConfigChange[] = [];
  for (const part of parts) {
    let change = commitFromToolCall(part);
    if (
      change === null &&
      resolvedProposals !== undefined &&
      part.type === "tool_call"
    ) {
      const edit = configEditFromToolCall({
        tool: part.tool,
        arguments: part.arguments,
        status: part.status,
        result: part.result ?? null,
      });
      if (edit?.kind === "proposal") {
        const resolved = resolvedProposals.get(edit.proposalId);
        const hash = resolved?.commit_hash?.trim() ?? "";
        if (resolved?.status === "applied" && hash !== "") {
          change = {
            hash,
            tool: edit.tool,
            path: resolved.path,
            summary: resolved.commit_message,
          };
        }
      }
    }
    if (change !== null && !seen.has(change.hash)) {
      seen.add(change.hash);
      changes.push(change);
    }
  }
  return changes;
}
