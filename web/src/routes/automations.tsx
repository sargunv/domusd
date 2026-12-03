import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { Bot, ChevronDown, FileCode2, Sparkles, Workflow } from "lucide-react";
import { Collapsible } from "radix-ui";
import { useMemo } from "react";

import { DeviceLink } from "../components/device-link";
import { ConflictPill } from "../components/device-row";
import type { AutomationFile, EntityView } from "../lib/api";
import {
  automationTitle,
  entitiesInSource,
  sourceSummary,
} from "../lib/automations";
import { automationConflict } from "../lib/devices";
import { automationsQuery, entitiesQuery } from "../lib/queries";
import { useTemperatureUnit } from "../lib/units";
import { Badge } from "../ui/badge";
import { cx } from "../ui/cx";
import { ErrorState, Loading } from "../ui/state";

const MODE = {
  enforce: {
    tone: "ok",
    label: "Enforce",
    hint: "Commands devices when its rules say so.",
  },
  shadow: {
    tone: "steel",
    label: "Shadow",
    hint: "Computes what it would do and shows it, without commanding anything.",
  },
} as const;

/** The first lines of a file, for a quiet preview. */
function head(source: string, lines: number): string {
  const all = source.replace(/\s+$/, "").split("\n");
  return all.length <= lines
    ? all.join("\n")
    : `${all.slice(0, lines).join("\n")}\n…`;
}

const linkButton =
  "inline-flex h-7 items-center gap-1.5 rounded-[5px] border border-line bg-surface px-2.5 text-[13px] font-medium text-ink hover:border-line-strong hover:bg-subtle pointer-coarse:h-10";

function AutomationCard({
  automation,
  byId,
}: {
  automation: AutomationFile;
  byId: ReadonlyMap<string, EntityView>;
}) {
  const unit = useTemperatureUnit();
  const touched = entitiesInSource(automation.source, new Set(byId.keys()));
  const summary = sourceSummary(automation.source);
  const mode = MODE[automation.mode];
  const title = automationTitle(automation.name);
  return (
    <li className="grid gap-3 rounded-[8px] border border-line bg-surface px-4 py-3.5">
      <div className="flex flex-wrap items-start gap-x-3 gap-y-2">
        <div className="grid min-w-0 flex-1 gap-0.5">
          <div className="flex min-w-0 items-center gap-2">
            <h2 className="truncate text-[15px] font-semibold tracking-[-0.01em] text-ink">
              {title}
            </h2>
            <Badge tone={mode.tone} title={mode.hint}>
              {mode.label}
            </Badge>
          </div>
          <p className="truncate font-mono text-[12px] text-ink-3">
            {automation.path}
          </p>
        </div>
        <div className="flex shrink-0 items-center gap-1.5">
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

      {touched.length > 0 && (
        <div className="grid gap-1.5">
          <span className="text-[12px] text-ink-3">
            Uses {touched.length} {touched.length === 1 ? "device" : "devices"}
          </span>
          <ul className="flex flex-wrap gap-1.5">
            {touched.map((id) => {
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

      <Collapsible.Root className="group/source">
        <Collapsible.Trigger className="-mx-1.5 inline-flex h-7 items-center gap-1.5 rounded-[5px] px-1.5 text-[12.5px] text-ink-2 hover:bg-subtle hover:text-ink">
          Starlark source
          <ChevronDown className="size-3.5 text-ink-3 transition-transform group-data-[state=open]/source:rotate-180 motion-reduce:transition-none" />
        </Collapsible.Trigger>
        <Collapsible.Content className="disclose">
          <pre className="mt-1.5 max-h-72 overflow-auto rounded-[6px] border border-line bg-bg p-3 font-mono text-[12px] leading-relaxed text-ink">
            <code>{head(automation.source, 40)}</code>
          </pre>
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
          that reconcile your devices toward what they should be. New ones start
          in shadow mode, so you can watch what they would do first.
        </p>
      </div>
      <Link
        to="/agent"
        search={{
          new: true,
          prompt:
            "Draft a new Starlark automation for my home in shadow mode. Ask me what it should do first.",
        }}
        className="inline-flex h-8 items-center gap-2 rounded-[5px] bg-ink px-3 text-[13px] font-medium text-surface hover:bg-ink/85 pointer-coarse:h-10"
      >
        <Sparkles className="size-3.5" />
        Draft an automation with Steward
      </Link>
    </div>
  );
}

/** Every Starlark automation, its mode, and the devices it steers. */
export function AutomationsRoute() {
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
  const enforced = list.filter((item) => item.mode === "enforce").length;
  return (
    <div className="flex h-full min-h-0 flex-col">
      <header className="shrink-0 border-b border-line bg-bg">
        <div className="mx-auto flex min-h-14 max-w-[880px] flex-wrap items-center gap-x-3 gap-y-1 px-3 py-2.5 md:px-4">
          <h1 className="text-[19px] leading-none font-semibold tracking-[-0.015em] text-ink">
            Automations
          </h1>
          {list.length > 0 && (
            <span className="text-[12.5px] text-ink-3 tabular-nums">
              {enforced} enforced, {list.length - enforced} in shadow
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
            <ul className="grid gap-3">
              {list.map((automation) => (
                <AutomationCard
                  key={automation.path}
                  automation={automation}
                  byId={byId}
                />
              ))}
            </ul>
          )}
        </div>
      </div>
    </div>
  );
}
