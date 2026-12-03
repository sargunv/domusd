import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { ScrollText } from "lucide-react";

import type { KernelEvent } from "../lib/api";
import { eventsQuery } from "../lib/queries";
import { formatClock, formatTimestamp } from "../lib/time";
import { bool, str, summarizeValue } from "../lib/traits";
import { cx } from "../ui/cx";
import { Lamp, type LampTone } from "../ui/lamp";
import { Empty, ErrorState, Loading } from "../ui/state";

type Described = { title: string; detail: string; tone: LampTone };

function record(value: unknown): Record<string, unknown> | undefined {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return undefined;
  }
  return Object.fromEntries(Object.entries(value));
}

function describeEvent(payload: Record<string, unknown>): Described {
  const type = str(payload, "type") ?? "event";
  const owner = str(payload, "owner") ?? "someone";
  const desired = summarizeValue(record(payload.desired));
  switch (type) {
    case "trait_observed":
      return {
        title: "Reported",
        detail: `${summarizeValue(record(payload.value))} from ${str(payload, "driver") ?? "driver"}`,
        tone: str(payload, "quality") === "ok" ? "steel" : "warn",
      };
    case "button_pressed":
      return {
        title: "Button pressed",
        detail: `${str(payload, "button_id") ?? "button"}: ${str(payload, "press") ?? "press"}`,
        tone: "signal",
      };
    case "lease_acquired":
      return {
        title: "Lease acquired",
        detail:
          `${owner} (${str(payload, "priority") ?? "?"}) wants ${desired}. ${str(payload, "reason") ?? ""}`.trim(),
        tone: "lit",
      };
    case "lease_released":
      return {
        title: "Lease released",
        detail: `${owner} released ${str(payload, "trait_kind") ?? "a trait"}`,
        tone: "off",
      };
    case "lease_expired":
      return {
        title: "Lease expired",
        detail: `${owner}'s hold on ${str(payload, "trait_kind") ?? "a trait"} ran out`,
        tone: "off",
      };
    case "command_emitted":
      return {
        title: bool(payload, "dry_run") ? "Command (dry run)" : "Command sent",
        detail: `${desired} via ${str(payload, "driver") ?? "driver"}`,
        tone: "ok",
      };
    case "shadow_intent":
      return {
        title: "Shadow intent",
        detail:
          `${str(payload, "automation") ?? "An automation"} would set ${desired}. ${str(payload, "reason") ?? ""}`.trim(),
        tone: "violet",
      };
    case "guardrail_denied":
      return {
        title: "Guardrail denied",
        detail: `${owner}: ${str(payload, "reason") ?? "denied"}`,
        tone: "fault",
      };
    case "driver_health_changed": {
      const health = record(payload.health);
      return {
        title: "Driver health",
        detail: `${str(health, "driver") ?? "driver"} is ${(str(health, "status") ?? "unknown").replaceAll("_", " ")}`,
        tone: str(health, "status") === "healthy" ? "ok" : "warn",
      };
    }
    case "alert_emitted":
      return {
        title: str(payload, "title") ?? "Alert",
        detail: str(payload, "message") ?? "",
        tone: str(payload, "severity") === "info" ? "signal" : "fault",
      };
    default:
      return {
        title: type.replaceAll("_", " "),
        detail: "",
        tone: "off",
      };
  }
}

function EventRow({
  event,
  showEntity,
}: {
  event: KernelEvent;
  showEntity: boolean;
}) {
  const described = describeEvent(event.payload);
  const entityId = str(event.payload, "entity_id");
  return (
    <li className="grid grid-cols-[4.75rem_1rem_1fr] items-baseline gap-2 py-2">
      <time
        dateTime={event.timestamp}
        title={formatTimestamp(event.timestamp)}
        className="readout text-sm text-ink-2"
      >
        {formatClock(event.timestamp)}
      </time>
      <Lamp tone={described.tone} size="sm" className="self-center" />
      <div className="min-w-0">
        <p className="text-[15px]">
          <span className="font-semibold">{described.title}</span>
          {showEntity && entityId && (
            <>
              {" on "}
              <Link
                to="/entities/$id"
                params={{ id: entityId }}
                className="font-medium text-signal hover:underline"
              >
                {entityId}
              </Link>
            </>
          )}
        </p>
        {described.detail && (
          <p className="text-sm break-words text-ink-2">{described.detail}</p>
        )}
      </div>
    </li>
  );
}

/** Recent kernel events, newest first. */
export function EventLog({
  entityId,
  limit = 50,
  className,
}: {
  entityId?: string;
  limit?: number;
  className?: string;
}) {
  const events = useQuery(eventsQuery(entityId, limit));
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
  const list = [...events.data.events].sort((a, b) =>
    b.timestamp.localeCompare(a.timestamp),
  );
  if (list.length === 0) {
    return (
      <Empty icon={<ScrollText />} title="No events yet">
        Events appear here as drivers report state and leases change.
      </Empty>
    );
  }
  return (
    <ol className={cx("divide-y divide-rule", className)}>
      {list.map((event) => (
        <EventRow key={event.id} event={event} showEntity={!entityId} />
      ))}
    </ol>
  );
}
