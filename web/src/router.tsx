import type { QueryClient } from "@tanstack/react-query";
import {
  createRootRouteWithContext,
  createRoute,
  createRouter,
  lazyRouteComponent,
  redirect,
} from "@tanstack/react-router";

import { Shell } from "./components/shell";
import {
  agentSessionQuery,
  agentSessionsQuery,
  agentStatusQuery,
  automationsQuery,
  configFilesQuery,
  configHistoryQuery,
  dashboardsQuery,
  entitiesQuery,
} from "./lib/queries";
import { validateRootSearch } from "./lib/search";
import { validateAgentSearch } from "./routes/agent-search";
import { AutomationsRoute } from "./routes/automations";
import { validateConfigSearch } from "./routes/config-search";
import { DashboardRoute } from "./routes/dashboard";
import { DevicesRoute, validateDevicesSearch } from "./routes/devices";
import { NotFound } from "./routes/not-found";
import { SystemRoute, validateSystemSearch } from "./routes/system";

type Context = { queryClient: QueryClient };

/**
 * `?device=<id>` works on every page: it opens the device inspector as a
 * sheet over wherever you are.
 */
const rootRoute = createRootRouteWithContext<Context>()({
  validateSearch: validateRootSearch,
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

const devicesRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/devices",
  validateSearch: validateDevicesSearch,
  loader: ({ context }) => {
    void context.queryClient.prefetchQuery(entitiesQuery);
  },
  component: DevicesRoute,
});

/** Old and shared device links open the inspector sheet over Devices. */
const deviceRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/devices/$entityId",
  beforeLoad: ({ params }) => {
    throw redirect({
      to: "/devices",
      search: { device: params.entityId },
      replace: true,
    });
  },
});

const legacyEntitiesRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/entities",
  beforeLoad: () => {
    throw redirect({ to: "/devices", replace: true });
  },
});

const legacyEntityRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/entities/$id",
  beforeLoad: ({ params }) => {
    throw redirect({
      to: "/devices",
      search: { device: params.id },
      replace: true,
    });
  },
});

const automationsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/automations",
  loader: ({ context }) => {
    void context.queryClient.prefetchQuery(automationsQuery);
    void context.queryClient.prefetchQuery(entitiesQuery);
  },
  component: AutomationsRoute,
});

const configRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/config",
  validateSearch: validateConfigSearch,
  loader: ({ context }) => {
    void context.queryClient.prefetchQuery(configFilesQuery);
    void context.queryClient.prefetchQuery(configHistoryQuery);
  },
  // The editor and diff renderer are heavy; load them on first visit.
  component: lazyRouteComponent(() => import("./routes/config"), "ConfigRoute"),
});

const systemRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/system",
  validateSearch: validateSystemSearch,
  component: SystemRoute,
});

const agentRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/agent",
  validateSearch: validateAgentSearch,
  loaderDeps: ({ search }) => ({ session: search.session }),
  loader: ({ context, deps }) => {
    void context.queryClient.prefetchQuery(agentStatusQuery);
    void context.queryClient.prefetchQuery(agentSessionsQuery);
    if (deps.session !== undefined) {
      void context.queryClient.prefetchQuery(agentSessionQuery(deps.session));
    }
  },
  // The agent page carries the Markdown renderer; load it on first visit.
  component: lazyRouteComponent(() => import("./routes/agent"), "AgentRoute"),
});

const routeTree = rootRoute.addChildren([
  dashboardRoute,
  agentRoute,
  automationsRoute,
  devicesRoute,
  deviceRoute,
  configRoute,
  systemRoute,
  legacyEntitiesRoute,
  legacyEntityRoute,
]);

export function makeRouter(queryClient: QueryClient) {
  return createRouter({
    routeTree,
    context: { queryClient },
    defaultPreload: "intent",
    defaultPreloadStaleTime: 0,
    scrollRestoration: true,
    // Views scroll inside the shell's main pane, not the window.
    scrollToTopSelectors: ["#main"],
  });
}

declare module "@tanstack/react-router" {
  interface Register {
    router: ReturnType<typeof makeRouter>;
  }
}
