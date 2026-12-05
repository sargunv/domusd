import { useQuery } from "@tanstack/react-query";
import { useState } from "react";

import type { KernelEvent, TemperatureUnit } from "../lib/api";
import { eventsQuery } from "../lib/queries";
import { formatClock, formatTimestamp } from "../lib/time";
import { bool, str, summarizeValue, traitLabel } from "../lib/traits";
import { useTemperatureUnit } from "../lib/units";
import { cx } from "../ui/cx";
import { Dot, type DotTone } from "../ui/dot";
import { Segmented } from "../ui/segmented";
import { ErrorState, Loading } from "../ui/state";
import { DeviceLink } from "./device-link";

/** What sort of event this is, for filtering the log. */
export type EventCategory =
  | "override"
  | "command"
  | "report"
  | "automation"
  | "problem"
  | "other";

type Described = {
  title: string;
  detail: string;
  tone: DotTone;
  category: EventCategory;
};

function record(value: unknown): Record<string, unknown> | undefined {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return undefined;
  }
  return Object.fromEntries(Object.entries(value));
}

function describeEvent(
  payload: Record<string, unknown>,
  unit: TemperatureUnit,
): Described {
  const type = str(payload, "type") ?? "event";
  const owner = str(payload, "owner") ?? "someone";
  const desired = summarizeValue(record(payload.desired), unit);
  switch (type) {
    case "trait_observed":
      return {
        title: "Reported",
        detail: `${summarizeValue(record(payload.value), unit)} from ${str(payload, "driver") ?? "driver"}`,
        tone: str(payload, "quality") === "ok" ? "off" : "warn",
        category: "report",
      };
    case "button_pressed":
      return {
        title: "Button pressed",
        detail: `${str(payload, "button_id") ?? "button"}: ${str(payload, "press") ?? "press"}`,
        tone: "off",
        category: "report",
      };
    case "lease_acquired":
      return {
        title: "Override set",
        detail:
          `${owner} set ${desired}. ${str(payload, "reason") ?? ""}`.trim(),
        tone: "accent",
        category: "override",
      };
    case "lease_released":
      return {
        title: "Override cleared",
        detail: `${owner} handed ${traitLabel(str(payload, "trait_kind") ?? "it").toLowerCase()} back to auto`,
        tone: "off",
        category: "override",
      };
    case "lease_expired":
      return {
        title: "Override expired",
        detail: `${owner}'s override on ${traitLabel(str(payload, "trait_kind") ?? "it").toLowerCase()} ran out`,
        tone: "off",
        category: "override",
      };
    case "command_emitted":
      return {
        title: "Command sent",
        detail: `${desired} via ${str(payload, "driver") ?? "driver"}`,
        tone: "ok",
        category: "command",
      };
    case "input_changed":
      return {
        title: "Input changed",
        detail: `${str(payload, "key") ?? "input"} = ${JSON.stringify(payload.value)} (${str(payload, "updated_by") ?? "user"})`,
        tone: "ok",
        category: "automation",
      };
    case "automation_toggled":
      return {
        title: bool(payload, "enabled")
          ? "Automation enabled"
          : "Automation disabled",
        detail: `${str(payload, "name") ?? "automation"} (${str(payload, "updated_by") ?? "user"})`,
        tone: bool(payload, "enabled") ? "ok" : "off",
        category: "automation",
      };
    case "guardrail_denied":
      return {
        title: "Guardrail denied",
        detail: `${owner}: ${str(payload, "reason") ?? "denied"}`,
        tone: "fault",
        category: "problem",
      };
    case "driver_health_changed": {
      const health = record(payload.health);
      return {
        title: "Driver health",
        detail: `${str(health, "driver") ?? "driver"} is ${(str(health, "status") ?? "unknown").replaceAll("_", " ")}`,
        tone: str(health, "status") === "healthy" ? "ok" : "warn",
        category: str(health, "status") === "healthy" ? "report" : "problem",
      };
    }
    case "alert_emitted":
      return {
        title: str(payload, "title") ?? "Alert",
        detail: str(payload, "message") ?? "",
        tone: str(payload, "severity") === "info" ? "off" : "fault",
        category: str(payload, "severity") === "info" ? "other" : "problem",
      };
    default:
      return {
        title: type.replaceAll("_", " "),
        detail: "",
        tone: "off",
        category: "other",
      };
  }
}

function EventRow({
  event,
  described,
  showEntity,
}: {
  event: KernelEvent;
  described: Described;
  showEntity: boolean;
}) {
  const entityId = str(event.payload, "entity_id");
  return (
    <li className="grid grid-cols-[auto_0.375rem_minmax(0,1fr)] items-start gap-x-2.5 py-1.5">
      <time
        dateTime={event.timestamp}
        title={formatTimestamp(event.timestamp)}
        className="text-[12px] leading-[18px] whitespace-nowrap text-ink-3 tabular-nums"
      >
        {formatClock(event.timestamp)}
      </time>
      <Dot tone={described.tone} size="sm" className="mt-[6px]" />
      <p className="min-w-0 text-[13px] leading-[18px] [overflow-wrap:anywhere]">
        <span className="font-medium text-ink">{described.title}</span>
        {showEntity && entityId && (
          <>
            {" "}
            <DeviceLink
              id={entityId}
              className="font-mono text-[12px] text-focus hover:underline"
            >
              {entityId}
            </DeviceLink>
          </>
        )}
        {described.detail && (
          <span className="block text-[12.5px] [overflow-wrap:anywhere] text-ink-2">
            {described.detail}
          </span>
        )}
      </p>
    </li>
  );
}

const FILTERS: readonly { value: EventCategory | "all"; label: string }[] = [
  { value: "all", label: "All" },
  { value: "override", label: "Overrides" },
  { value: "command", label: "Commands" },
  { value: "report", label: "Reports" },
  { value: "automation", label: "Automations" },
  { value: "problem", label: "Problems" },
];

/**
 * Recent kernel events, newest first. With `filterable`, a compact bar above
 * narrows them to one kind.
 */
export function EventLog({
  entityId,
  limit = 50,
  filterable = false,
  className,
}: {
  entityId?: string;
  limit?: number;
  filterable?: boolean;
  className?: string;
}) {
  const events = useQuery(eventsQuery(entityId, limit));
  const unit = useTemperatureUnit();
  const [filter, setFilter] = useState<EventCategory | "all">("all");
  if (events.isPending) {
    return <Loading rows={4} label="Loading events" />;
  }
  if (events.isError) {
    return (
      <ErrorState
        error={events.error}
        title="Couldn't load recent events"
        onRetry={() => void events.refetch()}
      />
    );
  }
  const list = [...events.data.events]
    .sort((a, b) => b.timestamp.localeCompare(a.timestamp))
    .map((event) => ({ event, described: describeEvent(event.payload, unit) }));
  if (list.length === 0) {
    return (
      <p className="py-2 text-[12.5px] text-ink-3">
        No events yet. They appear as drivers report state and overrides change.
      </p>
    );
  }
  const count = (category: EventCategory | "all") =>
    category === "all"
      ? list.length
      : list.filter((item) => item.described.category === category).length;
  const shown =
    filter === "all"
      ? list
      : list.filter((item) => item.described.category === filter);
  return (
    <div
      className={cx("grid min-w-0 grid-cols-[minmax(0,1fr)] gap-1", className)}
    >
      {filterable && (
        <div className="no-scrollbar -mx-1 overflow-x-auto px-1 pb-1">
          <Segmented
            label="Event type"
            value={filter}
            onValueChange={setFilter}
            options={FILTERS.filter(
              (option) => option.value === "all" || count(option.value) > 0,
            ).map((option) => ({ ...option, count: count(option.value) }))}
          />
        </div>
      )}
      {shown.length === 0 ? (
        <p className="py-2 text-[12.5px] text-ink-3">
          No events of this kind in the last {list.length}.
        </p>
      ) : (
        <ol className="divide-y divide-line">
          {shown.map(({ event, described }) => (
            <EventRow
              key={event.id}
              event={event}
              described={described}
              showEntity={!entityId}
            />
          ))}
        </ol>
      )}
    </div>
  );
}
