import { queryOptions } from "@tanstack/react-query";

import { api, unwrap } from "./api";
import { getLiveStatus } from "./live";

export const keys = {
  health: ["health"] as const,
  entities: ["entities"] as const,
  entity: (id: string) => ["entities", id] as const,
  explain: (id: string) => ["entities", id, "explain"] as const,
  dashboards: ["dashboards"] as const,
  inputs: ["inputs"] as const,
  discovery: ["discovery"] as const,
  drivers: ["drivers"] as const,
  events: (entityId?: string) => ["events", entityId ?? null] as const,
  traces: (entityId?: string) => ["traces", entityId ?? null] as const,
  metrics: (entityId: string, metric: string) =>
    ["metrics", entityId, metric] as const,
  configHistory: ["config", "history"] as const,
  configFiles: ["config", "files"] as const,
  configFile: (path: string) => ["config", "file", path] as const,
  configDiff: (hash: string) => ["config", "diff", hash] as const,
  automations: ["automations"] as const,
  agent: ["agent"] as const,
  agentStatus: ["agent", "status"] as const,
  agentModels: ["agent", "models"] as const,
  agentSessions: ["agent", "sessions"] as const,
  agentSession: (id: string) => ["agent", "sessions", id] as const,
  agentProposal: (id: string) => ["agent", "proposals", id] as const,
  authMe: ["auth", "me"] as const,
  authStatus: ["auth", "status"] as const,
  users: ["users"] as const,
  apiKeys: ["api-keys"] as const,
  secrets: ["secrets"] as const,
  integrationsStatus: ["integrations", "status"] as const,
  matter: ["matter"] as const,
};

export const healthQuery = queryOptions({
  queryKey: keys.health,
  queryFn: ({ signal }) => unwrap(api.GET("/api/v1/health", { signal })),
});

export const entitiesQuery = queryOptions({
  queryKey: keys.entities,
  queryFn: ({ signal }) => unwrap(api.GET("/api/v1/entities", { signal })),
});

export const entityQuery = (id: string) =>
  queryOptions({
    queryKey: keys.entity(id),
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/entities/{id}", {
          params: { path: { id } },
          signal,
        }),
      ),
  });

export const explainQuery = (id: string) =>
  queryOptions({
    queryKey: keys.explain(id),
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/entities/{id}/explain", {
          params: { path: { id } },
          signal,
        }),
      ),
  });

export const dashboardsQuery = queryOptions({
  queryKey: keys.dashboards,
  queryFn: ({ signal }) => unwrap(api.GET("/api/v1/dashboards", { signal })),
});

export const inputsQuery = queryOptions({
  queryKey: keys.inputs,
  queryFn: ({ signal }) => unwrap(api.GET("/api/v1/inputs", { signal })),
});

export const discoveryQuery = queryOptions({
  queryKey: keys.discovery,
  queryFn: ({ signal }) => unwrap(api.GET("/api/v1/discovery", { signal })),
});

export const driversQuery = queryOptions({
  queryKey: keys.drivers,
  queryFn: ({ signal }) => unwrap(api.GET("/api/v1/drivers", { signal })),
});

export const eventsQuery = (entityId?: string, limit = 50) =>
  queryOptions({
    queryKey: keys.events(entityId),
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/events", {
          params: {
            query:
              entityId === undefined
                ? { limit }
                : { entity_id: entityId, limit },
          },
          signal,
        }),
      ),
  });

export const tracesQuery = (entityId?: string, limit = 200) =>
  queryOptions({
    queryKey: keys.traces(entityId),
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/traces", {
          params: {
            query:
              entityId === undefined
                ? { limit }
                : { entity_id: entityId, limit },
          },
          signal,
        }),
      ),
  });

export const configHistoryQuery = queryOptions({
  queryKey: keys.configHistory,
  queryFn: ({ signal }) =>
    unwrap(api.GET("/api/v1/config/history", { signal })),
});

export const configFilesQuery = queryOptions({
  queryKey: keys.configFiles,
  queryFn: ({ signal }) => unwrap(api.GET("/api/v1/config/files", { signal })),
});

export const configFileQuery = (path: string) =>
  queryOptions({
    queryKey: keys.configFile(path),
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/config/file", {
          params: { query: { path } },
          signal,
        }),
      ),
    // The editor owns the text once it's open; don't swap it underneath.
    refetchInterval: false,
    refetchOnWindowFocus: false,
    staleTime: Number.POSITIVE_INFINITY,
  });

/** A commit never changes, so its diff is fetched once. */
export const configDiffQuery = (hash: string) =>
  queryOptions({
    queryKey: keys.configDiff(hash),
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/config/diff", {
          params: { query: { hash } },
          signal,
        }),
      ),
    refetchInterval: false,
    staleTime: Number.POSITIVE_INFINITY,
  });

export const automationsQuery = queryOptions({
  queryKey: keys.automations,
  queryFn: ({ signal }) => unwrap(api.GET("/api/v1/automations", { signal })),
});

export const agentStatusQuery = queryOptions({
  queryKey: keys.agentStatus,
  queryFn: ({ signal }) => unwrap(api.GET("/api/v1/agent/status", { signal })),
  staleTime: 60_000,
});

export const agentModelsQuery = queryOptions({
  queryKey: keys.agentModels,
  queryFn: ({ signal }) => unwrap(api.GET("/api/v1/agent/models", { signal })),
  staleTime: 5 * 60_000,
});

/** How often to recheck agent sessions while a run is in flight. */
const RUNNING_POLL_MS = 4_000;

/** The app-wide default: poll only while the kernel's event stream is down. */
function idlePoll(): number | false {
  return getLiveStatus() === "open" ? false : 15_000;
}

export const agentSessionsQuery = queryOptions({
  queryKey: keys.agentSessions,
  queryFn: ({ signal }) =>
    unwrap(api.GET("/api/v1/agent/sessions", { signal })),
  // Runs finish server-side, possibly in another tab; watch for that.
  refetchInterval: (query) =>
    query.state.data?.sessions.some((session) => session.running) === true
      ? RUNNING_POLL_MS
      : idlePoll(),
});

export const agentSessionQuery = (id: string) =>
  queryOptions({
    queryKey: keys.agentSession(id),
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/agent/sessions/{id}", {
          params: { path: { id } },
          signal,
        }),
      ),
    // The run streams over SSE; this is the backstop if the stream drops.
    refetchInterval: (query) =>
      query.state.data?.running === true ? RUNNING_POLL_MS : idlePoll(),
  });

export const agentProposalQuery = (id: string) =>
  queryOptions({
    queryKey: keys.agentProposal(id),
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/agent/proposals/{id}", {
          params: { path: { id } },
          signal,
        }),
      ),
  });

export const authMeQuery = queryOptions({
  queryKey: keys.authMe,
  queryFn: ({ signal }) => unwrap(api.GET("/api/v1/auth/me", { signal })),
  staleTime: 60_000,
});

export const authStatusQuery = queryOptions({
  queryKey: keys.authStatus,
  queryFn: ({ signal }) => unwrap(api.GET("/api/v1/auth/status", { signal })),
  staleTime: 60_000,
});

export const usersQuery = queryOptions({
  queryKey: keys.users,
  queryFn: ({ signal }) => unwrap(api.GET("/api/v1/users", { signal })),
});

export const apiKeysQuery = queryOptions({
  queryKey: keys.apiKeys,
  queryFn: ({ signal }) => unwrap(api.GET("/api/v1/api-keys", { signal })),
});

export const secretsQuery = queryOptions({
  queryKey: keys.secrets,
  queryFn: ({ signal }) => unwrap(api.GET("/api/v1/secrets", { signal })),
});

export const integrationsStatusQuery = queryOptions({
  queryKey: keys.integrationsStatus,
  queryFn: ({ signal }) =>
    unwrap(api.GET("/api/v1/integrations/status", { signal })),
});

export const matterQuery = queryOptions({
  queryKey: keys.matter,
  queryFn: ({ signal }) => unwrap(api.GET("/api/v1/matter/status", { signal })),
});
