import type { QueryClient } from "@tanstack/react-query";
import {
  createRootRouteWithContext,
  createRoute,
  createRouter,
} from "@tanstack/react-router";

import { Shell } from "./components/shell";
import {
  dashboardsQuery,
  entitiesQuery,
  entityQuery,
  explainQuery,
} from "./lib/queries";
import { DashboardRoute } from "./routes/dashboard";
import { EntitiesRoute, validateEntitiesSearch } from "./routes/entities";
import { EntityRoute } from "./routes/entity";
import { NotFound } from "./routes/not-found";
import { SystemRoute } from "./routes/system";

type Context = { queryClient: QueryClient };

const rootRoute = createRootRouteWithContext<Context>()({
  component: Shell,
  notFoundComponent: NotFound,
});

const dashboardRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/",
  loader: ({ context }) => {
    void context.queryClient.prefetchQuery(dashboardsQuery);
    void context.queryClient.prefetchQuery(entitiesQuery);
  },
  component: DashboardRoute,
});

const entitiesRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/entities",
  validateSearch: validateEntitiesSearch,
  loader: ({ context }) => {
    void context.queryClient.prefetchQuery(entitiesQuery);
  },
  component: EntitiesRoute,
});

const entityRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/entities/$id",
  loader: ({ context, params }) => {
    void context.queryClient.prefetchQuery(entityQuery(params.id));
    void context.queryClient.prefetchQuery(explainQuery(params.id));
  },
  component: EntityRoute,
});

const systemRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/system",
  component: SystemRoute,
});

const routeTree = rootRoute.addChildren([
  dashboardRoute,
  entitiesRoute,
  entityRoute,
  systemRoute,
]);

export function makeRouter(queryClient: QueryClient) {
  return createRouter({
    routeTree,
    context: { queryClient },
    defaultPreload: "intent",
    defaultPreloadStaleTime: 0,
    scrollRestoration: true,
  });
}

declare module "@tanstack/react-router" {
  interface Register {
    router: ReturnType<typeof makeRouter>;
  }
}
