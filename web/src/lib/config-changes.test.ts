import { describe, expect, test } from "vite-plus/test";

import type { LiveRun } from "./agent-stream";
import type {
  AgentConfigProposal,
  AgentMessage,
  AgentMessagePart,
} from "./api";
import {
  commitFromToolCall,
  configChanges,
  configEditFromToolCall,
  proposalIdsFromChat,
} from "./config-changes";

function call(
  tool: string,
  result: unknown,
  status: "ok" | "error" | "running" = "ok",
  args: Record<string, unknown> = {},
): AgentMessagePart {
  return {
    type: "tool_call",
    id: `${tool}-${Math.random()}`,
    tool,
    arguments: args,
    status,
    result: typeof result === "string" ? result : JSON.stringify(result),
  };
}

function message(parts: AgentMessagePart[], id = "m1"): AgentMessage {
  return {
    id,
    role: "assistant",
    content: "",
    thinking: "",
    tool_calls: [],
    parts,
    created_at: "2026-12-01T10:00:00Z",
  };
}

const written = (hash: string, path = "automations/porch.star") => ({
  applied: true,
  path,
  commit_hash: hash,
  simulation_actions: 3,
  simulation_errors: [],
  summary: "Validated, simulated, committed, and hot-reloaded.",
});

describe("config commits from steward tool calls", () => {
  test("a write names its commit and file", () => {
    expect(
      commitFromToolCall(call("write_config_file", written("abc123"))),
    ).toEqual({
      hash: "abc123",
      tool: "write_config_file",
      path: "automations/porch.star",
      summary: "Validated, simulated, committed, and hot-reloaded.",
    });
  });

  test("a rollback names the new head", () => {
    const change = commitFromToolCall(
      call("rollback_config", {
        reverted: true,
        message: "Reverted porch",
        head_commit: "def456",
      }),
    );
    expect(change).toMatchObject({ hash: "def456", tool: "rollback_config" });
  });

  test("failures, proposals, other tools and non-JSON are skipped", () => {
    expect(
      commitFromToolCall(call("write_config_file", written("abc"), "error")),
    ).toBeNull();
    expect(
      commitFromToolCall(
        call("write_config_file", { ...written("abc"), commit_hash: null }),
      ),
    ).toBeNull();
    expect(
      commitFromToolCall(
        call("write_config_file", { ...written("abc"), applied: false }),
      ),
    ).toBeNull();
    expect(
      commitFromToolCall(call("list_entities", written("abc"))),
    ).toBeNull();
    expect(
      commitFromToolCall(call("write_config_file", "simulation failed: boom")),
    ).toBeNull();
    expect(
      commitFromToolCall(
        call("rollback_config", { reverted: false, message: "Nothing" }),
      ),
    ).toBeNull();
  });

  test("commits come oldest first, each once, live run last", () => {
    const messages = [
      message([call("write_config_file", written("aaa"))], "m1"),
      message(
        [
          call("write_config_file", written("bbb", "domusd.toml")),
          call("write_config_file", written("aaa")),
        ],
        "m2",
      ),
    ];
    const run: LiveRun = {
      startedAt: 0,
      parts: [
        call("rollback_config", {
          reverted: true,
          message: "Reverted",
          head_commit: "ccc",
        }),
        call("write_config_file", written("ddd"), "running"),
      ],
    };
    expect(configChanges(messages, run).map((change) => change.hash)).toEqual([
      "aaa",
      "bbb",
      "ccc",
    ]);
  });

  test("older messages without parts are read from their tool calls", () => {
    const legacy: AgentMessage = {
      ...message([]),
      tool_calls: [
        {
          tool: "write_config_file",
          arguments: { path: "topology/home.toml" },
          result: JSON.stringify(written("eee", "topology/home.toml")),
          ok: true,
        },
      ],
    };
    expect(configChanges([legacy])).toMatchObject([
      { hash: "eee", path: "topology/home.toml" },
    ]);
  });

  test("extracts edit_file and write_file commits and proposals for inline diff cards", () => {
    const proposalCall = call("edit_file", {
      applied: false,
      proposal_id: "prop-1",
      path: "topology/home.toml",
      commit_message: "feat(topology): add oven light",
      commit_hash: null,
      simulation_actions: 50,
      simulation_errors: [],
      summary: "Validated & simulated cleanly.",
    });
    expect(commitFromToolCall(proposalCall)).toBeNull();
    expect(
      configEditFromToolCall({
        tool: "edit_file",
        arguments: {},
        status: "ok",
        result:
          proposalCall.type === "tool_call"
            ? (proposalCall.result ?? null)
            : null,
      }),
    ).toEqual({
      kind: "proposal",
      tool: "edit_file",
      proposalId: "prop-1",
      path: "topology/home.toml",
      commitMessage: "feat(topology): add oven light",
      simulationActions: 50,
      summary: "Validated & simulated cleanly.",
    });

    const appliedCall = call("edit_file", {
      applied: true,
      path: "topology/home.toml",
      commit_message: "feat(topology): add oven light",
      commit_hash: "8093d27",
      simulation_actions: 50,
      simulation_errors: [],
      summary: "Committed.",
    });
    expect(commitFromToolCall(appliedCall)).toMatchObject({
      hash: "8093d27",
      tool: "edit_file",
      path: "topology/home.toml",
    });
    expect(
      configEditFromToolCall({
        tool: "edit_file",
        arguments: {},
        status: "ok",
        result:
          appliedCall.type === "tool_call"
            ? (appliedCall.result ?? null)
            : null,
      }),
    ).toMatchObject({
      kind: "applied",
      tool: "edit_file",
      commitHash: "8093d27",
      path: "topology/home.toml",
    });

    const msgWithProposal = message([proposalCall], "m-prop");
    expect(proposalIdsFromChat([msgWithProposal])).toEqual(["prop-1"]);
    const resolved = new Map<string, AgentConfigProposal>([
      [
        "prop-1",
        {
          id: "prop-1",
          path: "topology/home.toml",
          commit_message: "feat(topology): add oven light",
          old_content: "a",
          new_content: "b",
          simulation_actions: 50,
          status: "applied",
          commit_hash: "feed123",
          created_at: "2026-12-01T10:00:00Z",
          resolved_at: "2026-12-01T10:01:00Z",
          current_matches_base: false,
        },
      ],
    ]);
    expect(configChanges([msgWithProposal], null, resolved)).toEqual([
      {
        hash: "feed123",
        tool: "edit_file",
        path: "topology/home.toml",
        summary: "feat(topology): add oven light",
      },
    ]);
  });
});
