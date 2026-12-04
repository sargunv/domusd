import { getRouteApi } from "@tanstack/react-router";
import { Tabs } from "radix-ui";

import { DiscoveryPanel } from "../components/discovery";
import { DriversPanel } from "../components/drivers";
import { EventLog } from "../components/events";
import { IntegrationsPanel } from "../components/integrations";
import { MatterPanel } from "../components/matter";
import { TraceList } from "../components/traces";
import { UsersPanel } from "../components/users";
import { TabBar, TabBarItem } from "../ui/tabs";

const TABS = [
  { value: "drivers", label: "Drivers" },
  { value: "integrations", label: "Integrations" },
  { value: "discovery", label: "Discovery" },
  { value: "events", label: "Events" },
  { value: "traces", label: "Traces" },
  { value: "matter", label: "Matter" },
  { value: "users", label: "Users" },
] as const;

export type SystemTab = (typeof TABS)[number]["value"];
export type SystemSearch = { tab?: SystemTab };

function isTab(value: unknown): value is SystemTab {
  return TABS.some((tab) => tab.value === value);
}

export function validateSystemSearch(
  search: Record<string, unknown>,
): SystemSearch {
  return { tab: isTab(search.tab) ? search.tab : undefined };
}

const route = getRouteApi("/system");

const TAB_PANEL_CLASS =
  "min-h-0 flex-1 overflow-y-auto bg-surface outline-none data-[state=inactive]:hidden";

export function SystemRoute() {
  const search = route.useSearch();
  const navigate = route.useNavigate();
  const tab = search.tab ?? "drivers";
  return (
    <Tabs.Root
      value={tab}
      onValueChange={(next) => {
        if (isTab(next)) {
          void navigate({
            search: { tab: next === "drivers" ? undefined : next },
            replace: true,
          });
        }
      }}
      className="flex h-full min-h-0 flex-col"
    >
      <TabBar label="System">
        {TABS.map((item) => (
          <TabBarItem key={item.value} value={item.value}>
            {item.label}
          </TabBarItem>
        ))}
      </TabBar>
      <Tabs.Content value="drivers" className={TAB_PANEL_CLASS}>
        <DriversPanel />
      </Tabs.Content>
      <Tabs.Content value="integrations" className={TAB_PANEL_CLASS}>
        <IntegrationsPanel />
      </Tabs.Content>
      <Tabs.Content value="discovery" className={TAB_PANEL_CLASS}>
        <DiscoveryPanel />
      </Tabs.Content>
      <Tabs.Content value="matter" className={TAB_PANEL_CLASS}>
        <MatterPanel />
      </Tabs.Content>
      <Tabs.Content value="users" className={TAB_PANEL_CLASS}>
        <UsersPanel />
      </Tabs.Content>
      <Tabs.Content value="events" className={TAB_PANEL_CLASS}>
        <div className="px-3 py-3 md:px-4">
          <EventLog limit={120} filterable />
        </div>
      </Tabs.Content>
      <Tabs.Content value="traces" className={TAB_PANEL_CLASS}>
        <div className="px-3 py-3 md:px-4">
          <TraceList limit={60} />
        </div>
      </Tabs.Content>
    </Tabs.Root>
  );
}
