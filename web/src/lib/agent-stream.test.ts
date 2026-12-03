import { describe, expect, test } from "vite-plus/test";

import { segmentParts } from "../components/agent-thread";
import { argumentGist } from "../components/ai/tool";
import {
  applyStreamEvent,
  runFromActive,
  runPhase,
  withTimings,
  type AgentStreamEvent,
  type LiveRun,
} from "./agent-stream";
import { nextReveal } from "./smooth-text";

function fold(events: AgentStreamEvent[]): LiveRun | null {
  let run: LiveRun | null = null;
  events.forEach((event, index) => {
    run = applyStreamEvent(run, event, 1000 + index * 100);
  });
  return run;
}

describe("applyStreamEvent", () => {
  test("keeps reasoning, tools and text in the order they arrive", () => {
    const run = fold([
      { type: "thinking_delta", text: "Check " },
      { type: "thinking_delta", text: "drivers." },
      {
        type: "tool_call_started",
        id: "a",
        tool: "list_drivers",
        arguments: {},
      },
      {
        type: "tool_call_started",
        id: "b",
        tool: "list_discovery",
        arguments: {},
      },
      {
        type: "tool_call_finished",
        id: "a",
        tool: "list_drivers",
        ok: true,
        result: "[]",
      },
      { type: "thinking_delta", text: "Nothing there." },
      {
        type: "tool_call_started",
        id: "c",
        tool: "list_entities",
        arguments: {},
      },
      {
        type: "tool_call_finished",
        id: "c",
        tool: "list_entities",
        ok: false,
        result: "timeout",
      },
      {
        type: "tool_call_finished",
        id: "b",
        tool: "list_discovery",
        ok: true,
        result: "[]",
      },
      { type: "text_delta", text: "All " },
      { type: "text_delta", text: "clear." },
    ]);
    expect(
      run?.parts.map((part) =>
        part.type === "tool_call"
          ? `${part.tool}:${part.status}`
          : `${part.type}:${part.text}`,
      ),
    ).toEqual([
      "reasoning:Check drivers.",
      "list_drivers:ok",
      "list_discovery:ok",
      "reasoning:Nothing there.",
      "list_entities:error",
      "text:All clear.",
    ]);
    expect(runPhase(run)).toBe("writing");
  });

  test("times each stretch of reasoning until the next part begins", () => {
    const run = fold([
      { type: "thinking_delta", text: "a" },
      { type: "thinking_delta", text: "b" },
      { type: "tool_call_started", id: "a", tool: "x", arguments: {} },
    ]);
    const first = run?.parts[0];
    expect(first?.type).toBe("reasoning");
    expect(first?.startedAt).toBe(1000);
    expect(first?.endedAt).toBe(1200);
    expect(runPhase(run)).toBe("tools");
  });

  test("groups only neighbouring tool calls", () => {
    const run = fold([
      { type: "tool_call_started", id: "a", tool: "x", arguments: {} },
      { type: "tool_call_started", id: "b", tool: "y", arguments: {} },
      { type: "thinking_delta", text: "hm" },
      { type: "tool_call_started", id: "c", tool: "z", arguments: {} },
    ]);
    expect(
      segmentParts(run?.parts ?? []).map((segment) => segment.kind),
    ).toEqual(["tools", "reasoning", "tools"]);
  });
});

describe("nextReveal", () => {
  test("reveals whole words", () => {
    const text = "The steward checked every driver.";
    const end = nextReveal(text, 0, false);
    expect(text.slice(0, end)).toBe("The ");
  });

  test("holds back a word still arriving until the stream stalls", () => {
    expect(nextReveal("Hello wor", 6, false)).toBe(6);
    expect(nextReveal("Hello wor", 6, true)).toBe(9);
  });

  test("takes bigger steps as the backlog grows", () => {
    const text = "word ".repeat(200);
    expect(nextReveal(text, 0, false)).toBeGreaterThan(90);
  });
});

describe("withTimings", () => {
  test("keeps reasoning timings across a snapshot reconnect", () => {
    const live = fold([
      { type: "thinking_delta", text: "Check " },
      { type: "tool_call_started", id: "a", tool: "x", arguments: {} },
      { type: "thinking_delta", text: "More" },
    ]);
    if (live === null) {
      throw new Error("expected a run");
    }
    const snapshot = runFromActive({
      session_id: "s",
      started_at: new Date(500).toISOString(),
      thinking: "",
      text: "",
      tool_calls: [],
      parts: [
        { type: "reasoning", text: "Check " },
        {
          type: "tool_call",
          id: "a",
          tool: "x",
          arguments: {},
          status: "ok",
          result: "[]",
        },
        { type: "reasoning", text: "More thoughts" },
      ],
    });
    const merged = withTimings(live, snapshot, 5000);
    expect(merged.parts[0]?.startedAt).toBe(1000);
    expect(merged.parts[0]?.endedAt).toBe(1100);
    expect(merged.parts[2]?.startedAt).toBe(1200);
    expect(merged.parts[2]?.endedAt).toBeNull();
    expect(merged.parts[2]?.type === "reasoning" && merged.parts[2].text).toBe(
      "More thoughts",
    );
  });
});

describe("argumentGist", () => {
  test("names a lone number or flag but not a lone string", () => {
    expect(argumentGist({ limit: 50 })).toBe("limit=50");
    expect(argumentGist({ dry_run: true })).toBe("dry_run=true");
    expect(argumentGist({ entity_id: "bedroom.lamp" })).toBe("bedroom.lamp");
    expect(argumentGist({ entity_id: "a.b", limit: 5 })).toBe(
      "entity_id=a.b  limit=5",
    );
  });
});
