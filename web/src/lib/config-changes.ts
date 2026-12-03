import { messageParts, type LiveRun } from "./agent-stream";
import type { AgentMessage, AgentMessagePart } from "./api";

/** A config commit the steward made in a chat, for the Changes panel. */
export type ConfigChange = {
  hash: string;
  tool: "write_config_file" | "rollback_config";
  /** The file written, for `write_config_file`. */
  path: string | null;
  summary: string | null;
};

type Fields = Record<string, unknown>;

function isFields(value: unknown): value is Fields {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function text(fields: Fields, key: string): string | null {
  const value = fields[key];
  return typeof value === "string" && value.trim() !== "" ? value.trim() : null;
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
 * The commit a finished tool call made, read from its JSON result: a
 * `commit_hash` from `write_config_file` or a `head_commit` from
 * `rollback_config`. Null for failed calls, other tools, proposals that
 * weren't written, and results that aren't JSON.
 */
export function commitFromToolCall(
  part: AgentMessagePart,
): ConfigChange | null {
  if (part.type !== "tool_call" || part.status !== "ok") {
    return null;
  }
  const tool = part.tool;
  if (tool !== "write_config_file" && tool !== "rollback_config") {
    return null;
  }
  const result = parseResult(part.result);
  if (result === null) {
    return null;
  }
  if (tool === "write_config_file") {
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
 * Every config commit made in a chat, oldest first and each hash once:
 * finished messages, then the run still in flight.
 */
export function configChanges(
  messages: readonly AgentMessage[],
  run: LiveRun | null = null,
): ConfigChange[] {
  const parts: AgentMessagePart[] = [
    ...messages.flatMap((message) => messageParts(message)),
    ...(run?.parts ?? []),
  ];
  const seen = new Set<string>();
  const changes: ConfigChange[] = [];
  for (const part of parts) {
    const change = commitFromToolCall(part);
    if (change !== null && !seen.has(change.hash)) {
      seen.add(change.hash);
      changes.push(change);
    }
  }
  return changes;
}
