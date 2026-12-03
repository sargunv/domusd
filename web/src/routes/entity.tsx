import { useQuery } from "@tanstack/react-query";
import { getRouteApi, Link } from "@tanstack/react-router";
import { ArrowLeft, Layers, SlidersHorizontal } from "lucide-react";
import { Tabs } from "radix-ui";
import { useState } from "react";

import {
  BrightnessControl,
  ColorTempControl,
  PowerControl,
  VolumeControl,
  type OverrideOptions,
} from "../components/controls";
import { EventLog } from "../components/events";
import { ExplainStack } from "../components/explain";
import { LeaseRow, ReleaseButton } from "../components/lease";
import { TraceList } from "../components/traces";
import { ApiError, type EntityView, type LeasePriority } from "../lib/api";
import { WEB_OWNER } from "../lib/mutations";
import { entitiesQuery, entityQuery, explainQuery } from "../lib/queries";
import { formatRelative, formatTimestamp, useNow } from "../lib/time";
import { priorityRank, summarizeValue, traitLabel } from "../lib/traits";
import { Lamp } from "../ui/lamp";
import { Plate } from "../ui/plate";
import { Segmented } from "../ui/segmented";
import { Empty, ErrorState, Loading } from "../ui/state";

const route = getRouteApi("/entities/$id");

const QUALITY = {
  ok: { tone: "ok", text: "Fresh" },
  stale: { tone: "warn", text: "Stale" },
  unavailable: { tone: "fault", text: "Unavailable" },
} as const;

function Observed({ entity }: { entity: EntityView }) {
  const now = useNow(15_000);
  const kinds = [
    ...new Set([...entity.declared_traits, ...Object.keys(entity.observed)]),
  ];
  return (
    <Plate title="Reported state">
      <dl className="grid gap-px overflow-hidden rounded-[12px] sm:grid-cols-2">
        {kinds.map((kind) => {
          const obs = entity.observed[kind];
          return (
            <div key={kind} className="well px-4 py-3">
              <dt className="flex items-center justify-between gap-2 text-sm text-ink-2">
                {traitLabel(kind)}
                {obs && (
                  <span className="flex items-center gap-1.5 text-xs">
                    <Lamp tone={QUALITY[obs.quality].tone} size="sm" />
                    {QUALITY[obs.quality].text}
                  </span>
                )}
              </dt>
              <dd>
                <span className="readout block text-xl font-semibold">
                  {obs ? summarizeValue(obs.value) : "No reading yet"}
                </span>
                {obs && (
                  <span
                    className="text-xs text-ink-3"
                    title={`Last reported ${formatTimestamp(obs.last_reported)}`}
                  >
                    Changed {formatRelative(obs.last_changed, now)} via{" "}
                    {obs.source_driver}
                  </span>
                )}
              </dd>
            </div>
          );
        })}
      </dl>
    </Plate>
  );
}

const TTLS = [
  { value: "900", label: "15 min" },
  { value: "3600", label: "1 hour" },
  { value: "14400", label: "4 hours" },
  { value: "none", label: "Until released" },
] as const;

type Ttl = (typeof TTLS)[number]["value"];

function Override({ entity }: { entity: EntityView }) {
  const [priority, setPriority] = useState<"manual" | "safety">("manual");
  const [ttl, setTtl] = useState<Ttl>("3600");
  const options: OverrideOptions = {
    priority,
    ttlSeconds: ttl === "none" ? null : Number(ttl),
    reason:
      priority === "safety"
        ? "Safety hold from the web console"
        : "Manual override from the web console",
  };
  const traits = entity.declared_traits;
  const mine = entity.active_leases.filter(
    (lease) => lease.owner === WEB_OWNER,
  );
  const controllable =
    traits.includes("switchable") ||
    traits.includes("dimmable") ||
    traits.includes("color_temp") ||
    traits.includes("media_player");

  return (
    <Plate
      title="Override"
      aside={<SlidersHorizontal className="size-4 text-ink-3" />}
    >
      {controllable ? (
        <div className="grid gap-5">
          <div className="grid gap-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="text-sm text-ink-2">Hold as</span>
              <Segmented
                label="Override priority"
                value={priority}
                onValueChange={setPriority}
                options={[
                  { value: "manual", label: "Manual" },
                  { value: "safety", label: "Safety" },
                ]}
              />
            </div>
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="text-sm text-ink-2">For</span>
              <Segmented
                label="Override duration"
                value={ttl}
                onValueChange={setTtl}
                options={TTLS}
              />
            </div>
          </div>
          <p className="text-sm text-ink-2">
            {priority === "safety"
              ? "A safety hold outranks every automation, agent and manual lease."
              : "A manual override outranks automations and agents, but not safety holds."}{" "}
            Guardrails may cap how long a hold can last.
          </p>
          <div className="grid gap-4">
            {traits.includes("switchable") && (
              <div className="flex items-center justify-between gap-4">
                <span className="font-medium">Power</span>
                <PowerControl entity={entity} options={options} />
              </div>
            )}
            {traits.includes("dimmable") && (
              <BrightnessControl entity={entity} options={options} />
            )}
            {traits.includes("color_temp") && (
              <ColorTempControl entity={entity} options={options} />
            )}
            {traits.includes("media_player") && (
              <VolumeControl entity={entity} options={options} />
            )}
          </div>
          {mine.length > 0 && (
            <div className="flex flex-wrap items-center justify-between gap-2 border-t border-rule pt-3">
              <span className="text-sm text-ink-2">
                You hold {mine.length}{" "}
                {mine.length === 1 ? "override" : "overrides"} here.
              </span>
              {mine[0] && <ReleaseButton lease={mine[0]} label={entity.name} />}
            </div>
          )}
        </div>
      ) : (
        <p className="text-sm text-ink-2">
          This device only reports state; there's nothing to override.
        </p>
      )}
    </Plate>
  );
}

function Leases({ entity }: { entity: EntityView }) {
  const leases = [...entity.active_leases].sort(
    (a, b) => priorityRank(b.priority) - priorityRank(a.priority),
  );
  return (
    <Plate
      title="Active leases"
      aside={<span className="tabular-nums">{leases.length}</span>}
    >
      {leases.length === 0 ? (
        <p className="text-sm text-ink-2">
          No one holds this device. Automations, agents or you can take it with
          a lease.
        </p>
      ) : (
        <div className="grid gap-2">
          {leases.map((lease) => (
            <LeaseRow key={lease.id} lease={lease} />
          ))}
        </div>
      )}
    </Plate>
  );
}

function Explain({ id }: { id: string }) {
  const explain = useQuery(explainQuery(id));
  return (
    <section aria-labelledby="explain-title" className="grid gap-3">
      <div>
        <h2
          id="explain-title"
          className="flex items-center gap-2 font-display text-2xl font-semibold"
        >
          <Layers className="size-5 text-ink-3" />
          Why it's in this state
        </h2>
        <p className="text-sm text-ink-2">
          Every lease on each trait, highest priority first. The top lease wins;
          the rest wait their turn.
        </p>
      </div>
      {explain.isPending && <Loading rows={2} className="[&>*]:h-40" />}
      {explain.isError && (
        <ErrorState
          error={explain.error}
          title="Couldn't explain this device"
          onRetry={() => void explain.refetch()}
        />
      )}
      {explain.isSuccess && <ExplainStack report={explain.data} />}
    </section>
  );
}

export function EntityRoute() {
  const { id } = route.useParams();
  const entity = useQuery(entityQuery(id));
  const rooms = useQuery({
    ...entitiesQuery,
    select: (data) => data.rooms,
  }).data;

  const back = (
    <Link
      to="/entities"
      className="mb-4 inline-flex items-center gap-1.5 text-sm font-medium text-ink-2 hover:text-ink"
    >
      <ArrowLeft className="size-4" />
      All devices
    </Link>
  );

  if (entity.isPending) {
    return (
      <>
        {back}
        <Loading rows={4} className="[&>*]:h-32" label="Loading device" />
      </>
    );
  }
  if (entity.isError) {
    return (
      <>
        {back}
        {entity.error instanceof ApiError && entity.error.status === 404 ? (
          <Empty title={`No device called ${id}`}>
            It may have been renamed or removed from the topology.
          </Empty>
        ) : (
          <ErrorState
            error={entity.error}
            title="Couldn't load this device"
            onRetry={() => void entity.refetch()}
          />
        )}
      </>
    );
  }

  const e = entity.data;
  const top: LeasePriority | undefined = [...e.active_leases].sort(
    (a, b) => priorityRank(b.priority) - priorityRank(a.priority),
  )[0]?.priority;

  return (
    <>
      {back}
      <div className="mb-6 flex flex-wrap items-end justify-between gap-4">
        <div className="min-w-0">
          <h1 className="font-display text-4xl leading-none font-semibold tracking-tight sm:text-5xl">
            {e.name}
          </h1>
          <p className="mt-2 flex flex-wrap items-center gap-x-4 gap-y-1 text-ink-2">
            <span className="font-mono text-sm">{e.id}</span>
            <Link
              to="/entities"
              search={{ room: e.room }}
              className="hover:text-ink hover:underline"
            >
              {rooms?.[e.room] ?? e.room}
            </Link>
            {e.tags.map((tag) => (
              <Link
                key={tag}
                to="/entities"
                search={{ tag }}
                className="rounded-[6px] border border-rule px-1.5 text-sm hover:border-ink-3 hover:text-ink"
              >
                {tag}
              </Link>
            ))}
            {e.matter_expose && (
              <span className="text-sm">Shared over Matter</span>
            )}
          </p>
        </div>
        {top && <p className="text-sm text-ink-2">Held at {top} priority</p>}
      </div>

      <div className="grid items-start gap-5 lg:grid-cols-[minmax(0,1fr)_minmax(0,1.1fr)]">
        <div className="grid gap-5">
          <Observed entity={e} />
          <Override entity={e} />
          <Leases entity={e} />
        </div>
        <Explain id={id} />
      </div>

      <Tabs.Root defaultValue="events" className="mt-8">
        <Tabs.List
          aria-label="History"
          className="well mb-4 inline-flex gap-1 rounded-[11px] p-1"
        >
          {[
            { value: "events", label: "Recent events" },
            { value: "traces", label: "Traces" },
          ].map((tab) => (
            <Tabs.Trigger
              key={tab.value}
              value={tab.value}
              className="h-9 rounded-[8px] px-3.5 text-[15px] font-medium text-ink-2 hover:text-ink data-[state=active]:cap data-[state=active]:text-ink"
            >
              {tab.label}
            </Tabs.Trigger>
          ))}
        </Tabs.List>
        <Tabs.Content value="events">
          <Plate>
            <EventLog entityId={id} />
          </Plate>
        </Tabs.Content>
        <Tabs.Content value="traces">
          <TraceList entityId={id} />
        </Tabs.Content>
      </Tabs.Root>
    </>
  );
}
