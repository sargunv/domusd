import { queryOptions } from "@tanstack/react-query";

import { api, unwrap } from "./api";

export const keys = {
  health: ["health"] as const,
  entities: ["entities"] as const,
  entity: (id: string) => ["entities", id] as const,
  explain: (id: string) => ["entities", id, "explain"] as const,
  dashboards: ["dashboards"] as const,
  discovery: ["discovery"] as const,
  drivers: ["drivers"] as const,
  events: (entityId?: string) => ["events", entityId ?? null] as const,
  traces: (entityId?: string) => ["traces", entityId ?? null] as const,
  metrics: (entityId: string, metric: string) =>
    ["metrics", entityId, metric] as const,
  configHistory: ["config", "history"] as const,
  agentStatus: ["agent", "status"] as const,
  agentSessions: ["agent", "sessions"] as const,
  agentSession: (id: string) => ["agent", "sessions", id] as const,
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

export const agentStatusQuery = queryOptions({
  queryKey: keys.agentStatus,
  queryFn: ({ signal }) => unwrap(api.GET("/api/v1/agent/status", { signal })),
  staleTime: 60_000,
});

export const agentSessionsQuery = queryOptions({
  queryKey: keys.agentSessions,
  queryFn: ({ signal }) =>
    unwrap(api.GET("/api/v1/agent/sessions", { signal })),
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
  });
