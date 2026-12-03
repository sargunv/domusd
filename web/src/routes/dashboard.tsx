import { useQuery } from "@tanstack/react-query";
import { LayoutDashboard } from "lucide-react";
import { Tabs } from "radix-ui";
import { useMemo } from "react";

import { PageTitle } from "../components/shell";
import { Widget, widgetSpan } from "../components/widgets";
import type { DashboardPage, EntityView } from "../lib/api";
import { DASHBOARD_TTL_SECONDS } from "../lib/mutations";
import { dashboardsQuery, entitiesQuery } from "../lib/queries";
import { cx } from "../ui/cx";
import { Plate } from "../ui/plate";
import { Empty, ErrorState, Loading } from "../ui/state";

function Page({
  page,
  entities,
}: {
  page: DashboardPage;
  entities: ReadonlyMap<string, EntityView>;
}) {
  if (page.sections.length === 0) {
    return (
      <Empty icon={<LayoutDashboard />} title={`${page.title} has no sections`}>
        Return a <code className="font-mono text-ink">section(...)</code> from
        this dashboard's Starlark file, then reload the configuration.
      </Empty>
    );
  }
  return (
    <div className="grid gap-5">
      {page.sections.map((section, index) => (
        <Plate
          key={`${section.title}-${index}`}
          title={section.title}
          aside={
            <span className="tabular-nums">
              {section.widgets.length}{" "}
              {section.widgets.length === 1 ? "control" : "controls"}
            </span>
          }
        >
          {section.widgets.length === 0 ? (
            <p className="text-sm text-ink-2">This section is empty.</p>
          ) : (
            <div className="grid grid-cols-2 gap-3 sm:grid-cols-4 xl:grid-cols-6">
              {section.widgets.map((widget, widgetIndex) => (
                <div
                  key={`${widget.type}-${widget.entity_id ?? widget.scene ?? widget.room_id ?? ""}-${widgetIndex}`}
                  className={cx(widgetSpan(widget.type))}
                >
                  <Widget widget={widget} entities={entities} />
                </div>
              ))}
            </div>
          )}
        </Plate>
      ))}
    </div>
  );
}

export function DashboardRoute() {
  const dashboards = useQuery(dashboardsQuery);
  const entities = useQuery(entitiesQuery);
  const byId = useMemo(
    () =>
      new Map(
        (entities.data?.entities ?? []).map((entity) => [entity.id, entity]),
      ),
    [entities.data],
  );

  const hint = `Switches and dimmers here hold a manual override for ${DASHBOARD_TTL_SECONDS / 60} minutes, then hand control back to your automations.`;

  if (dashboards.isPending || entities.isPending) {
    return (
      <>
        <PageTitle title="Home" />
        <Loading rows={3} className="[&>*]:h-48" label="Loading dashboards" />
      </>
    );
  }
  if (dashboards.isError || entities.isError) {
    return (
      <>
        <PageTitle title="Home" />
        <ErrorState
          error={dashboards.error ?? entities.error}
          title="Couldn't load your dashboards"
          onRetry={() => {
            void dashboards.refetch();
            void entities.refetch();
          }}
        />
      </>
    );
  }

  const pages = dashboards.data.dashboards;
  const first = pages[0];
  if (!first) {
    return (
      <>
        <PageTitle title="Home" />
        <Empty icon={<LayoutDashboard />} title="No dashboards yet">
          Add a Starlark file under{" "}
          <code className="font-mono text-ink">dashboards/</code> in your config
          repository that defines{" "}
          <code className="font-mono text-ink">dashboard(world)</code>, then
          reload the configuration from System.
        </Empty>
      </>
    );
  }

  if (pages.length === 1) {
    return (
      <>
        <PageTitle title={first.title}>{hint}</PageTitle>
        <Page page={first} entities={byId} />
      </>
    );
  }

  return (
    <Tabs.Root defaultValue={first.id}>
      <PageTitle
        title="Home"
        actions={
          <Tabs.List
            aria-label="Dashboards"
            className="well flex flex-wrap gap-1 rounded-[11px] p-1"
          >
            {pages.map((page) => (
              <Tabs.Trigger
                key={page.id}
                value={page.id}
                className="h-9 rounded-[8px] px-3.5 text-[15px] font-medium text-ink-2 hover:text-ink data-[state=active]:cap data-[state=active]:text-ink"
              >
                {page.title}
              </Tabs.Trigger>
            ))}
          </Tabs.List>
        }
      >
        {hint}
      </PageTitle>
      {pages.map((page) => (
        <Tabs.Content key={page.id} value={page.id}>
          <Page page={page} entities={byId} />
        </Tabs.Content>
      ))}
    </Tabs.Root>
  );
}
