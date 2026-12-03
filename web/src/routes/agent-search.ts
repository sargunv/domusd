export type AgentSearch = { session?: string; new?: boolean };

/**
 * Reads `?session=<id>` for the agent page, and `?new` for an explicit new
 * chat, which skips reopening the last one.
 */
export function validateAgentSearch(
  search: Record<string, unknown>,
): AgentSearch {
  const session = search.session;
  const fresh = search.new;
  return {
    session:
      typeof session === "string" && session !== "" ? session : undefined,
    new:
      fresh === true || fresh === 1 || fresh === "1" || fresh === "true"
        ? true
        : undefined,
  };
}
