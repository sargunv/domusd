import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import { Bot, FilePlus2 } from "lucide-react";
import { useState } from "react";

import type { DiscoveredDevice } from "../lib/api";
import {
  entityTableLine,
  getConfigDrafts,
  requestConfigJump,
  setConfigDraft,
} from "../lib/config-drafts";
import { adoptPrompt } from "../lib/discovery";
import { useDraftDiscoveredDevice } from "../lib/mutations";
import {
  agentStatusQuery,
  authMeQuery,
  discoveryQuery,
  entitiesQuery,
  healthQuery,
} from "../lib/queries";
import { formatRelative, formatTimestamp, useNow } from "../lib/time";
import { traitLabel } from "../lib/traits";
import { Badge } from "../ui/badge";
import { Button, buttonStyles } from "../ui/button";
import { Select } from "../ui/select";
import { Empty, ErrorState, Loading } from "../ui/state";

function useDraftBlocker(): string | null {
  const me = useQuery(authMeQuery);
  const health = useQuery(healthQuery);
  if (health.data?.git_mode === "readonly") {
    return "The configuration is mounted read-only.";
  }
  if (me.data !== undefined && me.data.role !== "admin") {
    return "Only admins can change the configuration.";
  }
  return null;
}

function DiscoveredRow({
  device,
  rooms,
  now,
  draftBlocker,
  agentEnabled,
}: {
  device: DiscoveredDevice;
  rooms: readonly { value: string; label: string }[];
  now: number;
  draftBlocker: string | null;
  agentEnabled: boolean;
}) {
  const navigate = useNavigate();
  const draft = useDraftDiscoveredDevice();
  const [picked, setPicked] = useState<string | undefined>(undefined);
  const room = picked ?? rooms[0]?.value;
  const roomLabel = rooms.find((item) => item.value === room)?.label;
  const maker = [device.manufacturer, device.model].filter(Boolean).join(" ");

  const draftInConfig = () => {
    draft.mutate(
      {
        driver: device.driver,
        external_id: device.external_id,
        room: room ?? null,
      },
      {
        onSuccess: (result) => {
          const existing = getConfigDrafts()[result.path];
          if (
            existing !== undefined &&
            existing !== result.content &&
            !window.confirm(
              `Replace your unsaved edits to ${result.path} with this draft?`,
            )
          ) {
            return;
          }
          setConfigDraft(result.path, result.content);
          requestConfigJump(
            result.path,
            entityTableLine(result.content, result.entity_id) ?? 0,
          );
          void navigate({ to: "/config", search: { file: result.path } });
        },
      },
    );
  };

  return (
    <li className="grid gap-x-4 gap-y-2 border-b border-line bg-surface px-3 py-2.5 md:px-4 xl:grid-cols-[minmax(0,1fr)_auto] xl:items-center">
      <div className="grid min-w-0 gap-1">
        <div className="flex min-w-0 flex-wrap items-baseline gap-x-2 gap-y-0.5">
          <span className="min-w-0 truncate text-[13.5px] font-medium text-ink">
            {device.name}
          </span>
          <span className="truncate text-[12px] text-ink-3">
            {maker || "Unknown maker"}
          </span>
          <span
            className="ml-auto shrink-0 text-[12px] text-ink-3 xl:hidden"
            title={`First seen ${formatTimestamp(device.first_seen)}`}
          >
            {formatRelative(device.last_seen, now)}
          </span>
        </div>
        <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
          <span
            className="min-w-0 font-mono text-[11.5px] break-all text-ink-3"
            title={`${device.driver}: ${device.external_id}`}
          >
            {device.driver}: {device.external_id}
          </span>
          {device.suggested_traits.map((trait) => (
            <Badge key={trait}>{traitLabel(trait)}</Badge>
          ))}
        </div>
      </div>
      <div className="flex flex-wrap items-center gap-1.5">
        <span
          className="mr-1 hidden text-[12px] text-ink-3 xl:inline"
          title={`First seen ${formatTimestamp(device.first_seen)}`}
        >
          {formatRelative(device.last_seen, now)}
        </span>
        {rooms.length > 0 && (
          <Select
            label="Room"
            value={room ?? ""}
            onValueChange={setPicked}
            options={rooms}
            className="w-44"
          />
        )}
        {draftBlocker === null && (
          <Button
            variant="default"
            onClick={draftInConfig}
            disabled={draft.isPending}
            title="Add this device to your topology as an unsaved draft, and open it in Config to review and save"
          >
            <FilePlus2 className="size-3.5 text-ink-3" />
            {draft.isPending ? "Drafting" : "Draft in Config"}
          </Button>
        )}
        {agentEnabled && (
          <Link
            to="/agent"
            search={{ new: true, prompt: adoptPrompt(device, roomLabel) }}
            className={buttonStyles({ variant: "ghost" })}
          >
            <Bot className="size-3.5 text-ink-3" strokeWidth={1.75} />
            Adopt with Steward
          </Link>
        )}
      </div>
    </li>
  );
}

function discoveryHint(draftBlocker: string | null, agentEnabled: boolean) {
  if (draftBlocker !== null) {
    return agentEnabled
      ? `${draftBlocker} Steward can still help adopt one.`
      : draftBlocker;
  }
  return agentEnabled
    ? "Draft one into Config to review and save, or let Steward adopt it."
    : "Draft one into Config to review and save.";
}

/** Devices discovered by drivers that aren't in the topology yet. */
export function DiscoveryPanel() {
  const discovery = useQuery(discoveryQuery);
  const entities = useQuery(entitiesQuery);
  const agent = useQuery(agentStatusQuery);
  const draftBlocker = useDraftBlocker();
  const agentEnabled = agent.data?.enabled === true;
  const now = useNow(30_000);
  const rooms = Object.entries(entities.data?.rooms ?? {}).map(
    ([value, label]) => ({ value, label }),
  );
  const devices = discovery.data?.devices ?? [];
  return (
    <>
      <p className="border-b border-line px-3 py-2.5 text-[13px] text-ink-2 md:px-4">
        {devices.length > 0
          ? `${devices.length} ${devices.length === 1 ? "device" : "devices"} found by your drivers but not in your topology yet. ${discoveryHint(draftBlocker, agentEnabled)}`
          : "Devices your drivers find but your topology doesn't use yet show up here."}
      </p>
      {discovery.isPending && <Loading rows={3} className="p-3 md:p-4" />}
      {discovery.isError && (
        <div className="px-3 py-3 md:px-4">
          <ErrorState
            error={discovery.error}
            title="Couldn't load discovered devices"
            onRetry={() => void discovery.refetch()}
          />
        </div>
      )}
      {discovery.isSuccess && devices.length === 0 && (
        <div className="px-3 py-3 md:px-4">
          <Empty title="Nothing waiting">
            Every device your drivers can see is already in your topology.
          </Empty>
        </div>
      )}
      {devices.length > 0 && (
        <ul>
          {devices.map((device) => (
            <DiscoveredRow
              key={`${device.driver}:${device.external_id}`}
              device={device}
              rooms={rooms}
              now={now}
              draftBlocker={draftBlocker}
              agentEnabled={agentEnabled}
            />
          ))}
        </ul>
      )}
    </>
  );
}
