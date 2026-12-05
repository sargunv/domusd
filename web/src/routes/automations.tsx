import { useQuery } from "@tanstack/react-query";
import { getRouteApi, Link, useNavigate } from "@tanstack/react-router";
import {
  Bot,
  ChevronDown,
  Clock,
  FileCode2,
  Sparkles,
  Workflow,
  Zap,
} from "lucide-react";
import { Collapsible } from "radix-ui";
import { useEffect, useMemo, useRef } from "react";

import { CodeViewer } from "../components/code-viewer";
import { DeviceLink } from "../components/device-link";
import { ConflictPill } from "../components/device-row";
import type { AutomationFile, AutomationTrigger, EntityView } from "../lib/api";
import { automationTitle, sourceSummary } from "../lib/automations";
import { requestConfigJump } from "../lib/config-drafts";
import { automationConflict } from "../lib/devices";
import { useSetAutomationEnabled } from "../lib/mutations";
import { automationsQuery, entitiesQuery } from "../lib/queries";
import { describeTransition, formatScheduleTime } from "../lib/schedule";
import { searchText } from "../lib/search";
import { useNow } from "../lib/time";
import { useTemperatureUnit } from "../lib/units";
import { Badge } from "../ui/badge";
import { buttonStyles } from "../ui/button";
import { cx } from "../ui/cx";
import { ErrorState, Loading } from "../ui/state";
import { Toggle } from "../ui/toggle";

export type AutomationsSearch = { automation?: string };

export function validateAutomationsSearch(
  search: Record<string, unknown>,
): AutomationsSearch {
  return { automation: searchText(search, "automation") };
}

const route = getRouteApi("/automations");
const linkButton = buttonStyles({ variant: "default" });

function TriggerChip({
  trigger,
  byId,
}: {
  trigger: AutomationTrigger;
  byId: ReadonlyMap<string, EntityView>;
}) {
  if (trigger.kind === "action") {
    return (
      <span className="inline-flex h-7 items-center gap-1.5 rounded-full border border-line bg-bg px-2.5 text-[12.5px] font-medium text-ink">
        <Zap className="size-3 shrink-0 text-ink-3" strokeWidth={1.75} />
        <span>Action:</span>
        <code className="font-mono text-[12px]">{trigger.name}</code>
      </span>
    );
  }
  const entity = byId.get(trigger.entity_id);
  const label = entity?.name ?? trigger.entity_id;
  if (trigger.kind === "button") {
    return (
      <DeviceLink
        id={trigger.entity_id}
        className="inline-flex h-7 items-center gap-1.5 rounded-full border border-line bg-bg px-2.5 text-[12.5px] font-medium text-ink hover:border-line-strong"
      >
        <Zap className="size-3 shrink-0 text-ink-3" strokeWidth={1.75} />
        {label}
      </DeviceLink>
    );
  }
  return (
    <DeviceLink
      id={trigger.entity_id}
      className="inline-flex h-7 items-center gap-1.5 rounded-full border border-line bg-bg px-2.5 text-[12.5px] font-medium text-ink hover:border-line-strong"
    >
      <Clock className="size-3 shrink-0 text-ink-3" strokeWidth={1.75} />
      <span>{label}</span>
      <span className="text-ink-3">
        {trigger.owner ? `(${trigger.owner} expired)` : "(expired)"}
      </span>
    </DeviceLink>
  );
}

function AutomationCard({
  automation,
  byId,
  focused,
  now,
}: {
  automation: AutomationFile;
  byId: ReadonlyMap<string, EntityView>;
  focused: boolean;
  now: Date;
}) {
  const navigate = useNavigate();
  const unit = useTemperatureUnit();
  const toggleAutomation = useSetAutomationEnabled();
  const itemRef = useRef<HTMLLIElement>(null);
  const summary = sourceSummary(automation.source);
  const title = automationTitle(automation.name);
  const source = automation.source.replace(/\s+$/, "");
  const upcoming = automation.upcoming ?? [];
  const triggers = automation.on ?? [];
  const reads = automation.reads ?? [];
  const writes = automation.writes ?? [];

  useEffect(() => {
    if (focused) {
      itemRef.current?.scrollIntoView({ behavior: "smooth", block: "center" });
    }
  }, [focused]);

  return (
    <li
      ref={itemRef}
      id={`automation-${automation.name}`}
      className={cx(
        "grid min-w-0 gap-3 rounded-[8px] border bg-surface px-4 py-3.5",
        focused ? "border-focus ring-1 ring-focus/30" : "border-line",
        !automation.enabled && "opacity-75",
      )}
    >
      <div className="flex flex-wrap items-start gap-x-3 gap-y-2">
        <div className="grid min-w-[min(12rem,100%)] flex-1 gap-0.5">
          <div className="flex min-w-0 flex-wrap items-center gap-2">
            <h2 className="truncate text-[15px] font-semibold tracking-[-0.01em] text-ink">
              {title}
            </h2>
            {automation.scheduled && (
              <Badge tone="focus">
                <Clock className="size-3" strokeWidth={2} />
                Scheduled
              </Badge>
            )}
            {!automation.enabled && <Badge tone="neutral">Disabled</Badge>}
          </div>
          <p className="truncate font-mono text-[12px] text-ink-3">
            {automation.path}
          </p>
        </div>
        <div className="flex shrink-0 items-center gap-2">
          <Toggle
            checked={automation.enabled}
            tone="focus"
            label={`${automation.enabled ? "Disable" : "Enable"} ${title}`}
            pending={toggleAutomation.isPending}
            onCheckedChange={(enabled) =>
              toggleAutomation.mutate({
                name: automation.name,
                enabled,
                title,
              })
            }
          />
          <Link
            to="/config"
            search={{ file: automation.path }}
            className={linkButton}
          >
            <FileCode2 className="size-3.5 text-ink-3" />
            Edit in Config
          </Link>
          <Link
            to="/agent"
            search={{
              new: true,
              prompt: `Review the "${automation.name}" automation (${automation.path}). Explain what it does, when it acts, and suggest any improvements.`,
            }}
            className={linkButton}
          >
            <Bot className="size-3.5 text-ink-3" />
            Ask Steward
          </Link>
        </div>
      </div>

      {summary !== null && (
        <p className="max-w-prose text-[13.5px] leading-relaxed text-ink-2">
          {summary}
        </p>
      )}

      {automation.enabled && upcoming.length > 0 && (
        <div className="grid gap-1.5 rounded-[6px] border border-line bg-bg px-3 py-2">
          <span className="inline-flex items-center gap-1.5 text-[12px] text-ink-3">
            <Clock className="size-3.5 shrink-0" strokeWidth={1.75} />
            Upcoming schedule
          </span>
          <ul className="grid gap-1">
            {upcoming.map((tr) => (
              <li
                key={tr.at}
                className="flex flex-wrap items-baseline gap-x-2.5 gap-y-0.5 text-[12.5px]"
              >
                <span className="font-medium text-ink tabular-nums">
                  {formatScheduleTime(tr.at, now, { includeToday: true })}
                </span>
                <span className="text-ink-2">
                  {describeTransition(tr, byId, unit)}
                </span>
              </li>
            ))}
          </ul>
        </div>
      )}

      {(triggers.length > 0 || reads.length > 0 || automation.clock) && (
        <div className="grid gap-1.5">
          <span className="text-[12px] text-ink-3">Inputs</span>
          <ul className="flex flex-wrap gap-1.5">
            {triggers.map((trig, index) => (
              <li key={`${trig.kind}:${index}`}>
                <TriggerChip trigger={trig} byId={byId} />
              </li>
            ))}
            {automation.clock && (
              <li>
                <span className="inline-flex h-7 items-center gap-1.5 rounded-full border border-line bg-bg px-2.5 text-[12.5px] font-medium text-ink-2">
                  <Clock
                    className="size-3 shrink-0 text-ink-3"
                    strokeWidth={1.75}
                  />
                  Solar clock
                </span>
              </li>
            )}
            {reads.map((id) => {
              const entity = byId.get(id);
              return (
                <li key={id}>
                  <DeviceLink
                    id={id}
                    className="inline-flex h-7 items-center gap-1.5 rounded-full border border-line bg-bg px-2.5 text-[12.5px] font-medium text-ink hover:border-line-strong"
                  >
                    {entity?.name ?? id}
                  </DeviceLink>
                </li>
              );
            })}
          </ul>
        </div>
      )}

      {writes.length > 0 && (
        <div className="grid gap-1.5">
          <span className="text-[12px] text-ink-3">
            Controls {writes.length}{" "}
            {writes.length === 1 ? "device" : "devices"}
          </span>
          <ul className="flex flex-wrap gap-1.5">
            {writes.map((id) => {
              const entity = byId.get(id);
              const conflict =
                entity === undefined ? null : automationConflict(entity, unit);
              return (
                <li key={id}>
                  <DeviceLink
                    id={id}
                    className={cx(
                      "inline-flex h-7 items-center gap-1.5 rounded-full border border-line bg-bg text-[12.5px] font-medium text-ink hover:border-line-strong",
                      conflict === null ? "px-2.5" : "pr-1 pl-2.5",
                    )}
                  >
                    {entity?.name ?? id}
                    {conflict !== null && <ConflictPill text={conflict} />}
                  </DeviceLink>
                </li>
              );
            })}
          </ul>
        </div>
      )}

      <Collapsible.Root className="group/source min-w-0">
        <Collapsible.Trigger className="-mx-1.5 inline-flex h-7 items-center gap-1.5 rounded-[5px] px-1.5 text-[12.5px] text-ink-2 hover:bg-subtle hover:text-ink">
          Starlark source
          <ChevronDown className="size-3.5 text-ink-3 transition-transform group-data-[state=open]/source:rotate-180 motion-reduce:transition-none" />
        </Collapsible.Trigger>
        <Collapsible.Content className="disclose min-w-0">
          <CodeViewer
            value={source}
            path={automation.path}
            lsp
            maxHeight="20rem"
            label={`${title} Starlark source`}
            onJumpToLocation={(targetPath, line, character) => {
              requestConfigJump(targetPath, line, character);
              void navigate({ to: "/config", search: { file: targetPath } });
            }}
            className="mt-1.5"
          />
        </Collapsible.Content>
      </Collapsible.Root>
    </li>
  );
}

function EmptyAutomations() {
  return (
    <div className="grid justify-items-start gap-3 rounded-[8px] border border-dashed border-line-strong bg-surface px-5 py-6">
      <span className="flex size-9 items-center justify-center rounded-[8px] bg-subtle text-ink-2">
        <Workflow className="size-[18px]" strokeWidth={1.75} />
      </span>
      <div className="grid gap-1">
        <h2 className="text-[15px] font-semibold text-ink">
          No automations yet
        </h2>
        <p className="max-w-prose text-[13.5px] leading-relaxed text-ink-2">
          Automations are small Starlark files under{" "}
          <code className="font-mono text-[12px] text-ink">automations/</code>{" "}
          that reconcile your devices toward what they should be.
        </p>
      </div>
      <Link
        to="/agent"
        search={{
          new: true,
          prompt:
            "Draft a new Starlark automation for my home. Ask me what it should do first.",
        }}
        className={buttonStyles({ variant: "primary", size: "md" })}
      >
        <Sparkles className="size-3.5" />
        Draft an automation with Steward
      </Link>
    </div>
  );
}

/** Every Starlark automation, its live enabled state, and the devices it steers. */
export function AutomationsRoute() {
  const { automation: focusedName } = route.useSearch();
  const now = new Date(useNow(30_000));
  const automations = useQuery(automationsQuery);
  const entities = useQuery(entitiesQuery);
  const byId = useMemo(
    () =>
      new Map(
        (entities.data?.entities ?? []).map((entity) => [entity.id, entity]),
      ),
    [entities.data],
  );
  const list = [...(automations.data?.automations ?? [])].sort((a, b) =>
    a.name.localeCompare(b.name),
  );
  const enabledCount = list.filter((item) => item.enabled).length;
  return (
    <div className="flex h-full min-h-0 flex-col">
      <header className="shrink-0 border-b border-line bg-bg">
        <div className="mx-auto flex min-h-14 max-w-[880px] flex-wrap items-center gap-x-3 gap-y-1 px-3 py-2.5 md:px-4">
          <h1 className="text-[19px] leading-none font-semibold tracking-[-0.015em] text-ink">
            Automations
          </h1>
          {list.length > 0 && (
            <span className="text-[12.5px] text-ink-3 tabular-nums">
              {enabledCount} of {list.length} enabled
            </span>
          )}
        </div>
      </header>
      <div className="min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto grid max-w-[880px] gap-3 p-3 md:p-4">
          {automations.isPending && (
            <Loading rows={3} label="Loading automations" />
          )}
          {automations.isError && (
            <ErrorState
              error={automations.error}
              title="Couldn't load automations"
              onRetry={() => void automations.refetch()}
            />
          )}
          {automations.isSuccess && list.length === 0 && <EmptyAutomations />}
          {list.length > 0 && (
            <ul className="grid min-w-0 gap-3">
              {list.map((automation) => (
                <AutomationCard
                  key={automation.path}
                  automation={automation}
                  byId={byId}
                  focused={automation.name === focusedName}
                  now={now}
                />
              ))}
            </ul>
          )}
        </div>
      </div>
    </div>
  );
}
