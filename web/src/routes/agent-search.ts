export type AgentSearch = { session?: string; new?: boolean; prompt?: string };

/**
 * Reads `?session=<id>` for the agent page, `?new` for an explicit new
 * chat, which skips reopening the last one, and `?prompt=<text>` for a
 * draft to start a new chat with (from "Ask Steward" elsewhere).
 */
export function validateAgentSearch(
  search: Record<string, unknown>,
): AgentSearch {
  const session = search.session;
  const fresh = search.new;
  const prompt = search.prompt;
  return {
    session:
      typeof session === "string" && session !== "" ? session : undefined,
    new:
      fresh === true || fresh === 1 || fresh === "1" || fresh === "true"
        ? true
        : undefined,
    prompt: typeof prompt === "string" && prompt !== "" ? prompt : undefined,
  };
}
