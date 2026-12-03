export type AgentSearch = { session?: string };

/** Reads `?session=<id>` for the agent page. */
export function validateAgentSearch(
  search: Record<string, unknown>,
): AgentSearch {
  const session = search.session;
  return {
    session:
      typeof session === "string" && session !== "" ? session : undefined,
  };
}
