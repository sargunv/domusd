import { useQuery } from "@tanstack/react-query";
import { getRouteApi, Link } from "@tanstack/react-router";
import { ChevronDown, ChevronLeft } from "lucide-react";
import { Collapsible } from "radix-ui";
import { useState, type ReactNode } from "react";

import {
  BrightnessSlider,
  ColorTempSlider,
  PowerToggle,
  VolumeSlider,
  type OverrideOptions,
} from "../components/controls";
import { EventLog } from "../components/events";
import { Arbitration } from "../components/explain";
import { ReleaseButton } from "../components/lease";
import { TraceList } from "../components/traces";
import { ApiError, type EntityView } from "../lib/api";
import { entityQuality, humanize } from "../lib/devices";
import { WEB_OWNER } from "../lib/mutations";
import { entitiesQuery, entityQuery, explainQuery } from "../lib/queries";
import { formatRelative, formatTimestamp, useNow } from "../lib/time";
import { summarizeValue, traitLabel } from "../lib/traits";
import { Badge } from "../ui/badge";
import { Dot } from "../ui/dot";
import { Section } from "../ui/section";
import { Segmented } from "../ui/segmented";
import { Empty, ErrorState, Loading } from "../ui/state";

const route = getRouteApi("/entities/$id");

const QUALITY = {
  ok: { tone: "ok", text: "Fresh" },
  stale: { tone: "warn", text: "Stale" },
  unavailable: { tone: "fault", text: "Unavailable" },
} as const;

function BackLink() {
  return (
    <Link
      to="/entities"
      search={(prev) => prev}
      className="-ml-1 inline-flex h-7 items-center gap-0.5 rounded-[5px] pr-2 text-[13px] font-medium text-ink-2 hover:text-ink lg:hidden"
    >
      <ChevronLeft className="size-4" />
      Devices
    </Link>
  );
}

function Reported({ entity }: { entity: EntityView }) {
  const now = useNow(15_000);
  const kinds = [
    ...new Set([...entity.declared_traits, ...Object.keys(entity.observed)]),
  ];
  return (
    <Section title="Reported state">
      <dl className="divide-y divide-line">
        {kinds.map((kind) => {
          const obs = entity.observed[kind];
          return (
            <div
              key={kind}
              className="grid grid-cols-[7.5rem_minmax(0,1fr)_auto] items-baseline gap-x-3 py-1.5"
            >
              <dt className="text-[12.5px] text-ink-3">{traitLabel(kind)}</dt>
              <dd className="min-w-0 truncate text-[13px] font-medium text-ink tabular-nums">
                {obs ? summarizeValue(obs.value) : "No reading yet"}
              </dd>
              {obs ? (
                <dd
                  className="flex items-center gap-1.5 text-[11.5px] text-ink-3"
                  title={`${QUALITY[obs.quality].text}. Last reported ${formatTimestamp(obs.last_reported)} by ${obs.source_driver}.`}
                >
                  <Dot tone={QUALITY[obs.quality].tone} size="sm" />
                  {formatRelative(obs.last_changed, now)}
                </dd>
              ) : (
                <dd />
              )}
            </div>
          );
        })}
      </dl>
    </Section>
  );
}

const TTLS = [
  { value: "900", label: "15m" },
  { value: "3600", label: "1h" },
  { value: "14400", label: "4h" },
  { value: "none", label: "Until released" },
] as const;

type Ttl = (typeof TTLS)[number]["value"];

function Field({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="grid min-h-8 grid-cols-[6.5rem_minmax(0,1fr)] items-center gap-x-3">
      <span className="text-[12.5px] text-ink-3">{label}</span>
      <div className="min-w-0">{children}</div>
    </div>
  );
}

function Controls({ entity }: { entity: EntityView }) {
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
  if (!controllable) {
    return null;
  }
  return (
    <Section
      title="Controls"
      aside={mine[0] && <ReleaseButton lease={mine[0]} label={entity.name} />}
    >
      <div className="grid gap-0.5">
        {traits.includes("switchable") && (
          <Field label="Power">
            <PowerToggle entity={entity} options={options} />
          </Field>
        )}
        {traits.includes("dimmable") && (
          <Field label="Brightness">
            <BrightnessSlider entity={entity} options={options} />
          </Field>
        )}
        {traits.includes("color_temp") && (
          <Field label="Color temp">
            <ColorTempSlider entity={entity} options={options} />
          </Field>
        )}
        {traits.includes("media_player") && (
          <Field label="Volume">
            <VolumeSlider entity={entity} options={options} />
          </Field>
        )}
      </div>
      <Collapsible.Root className="group/hold mt-2">
        <Collapsible.Trigger className="-mx-1.5 inline-flex h-7 items-center gap-1.5 rounded-[5px] px-1.5 text-[12.5px] text-ink-2 hover:bg-subtle hover:text-ink">
          <span className="text-ink-3">Hold as</span>
          <span className="font-medium text-ink">
            {priority === "safety" ? "Safety" : "Manual"}
            {" · "}
            {TTLS.find((item) => item.value === ttl)?.label}
          </span>
          <ChevronDown className="size-3.5 text-ink-3 transition-transform group-data-[state=open]/hold:rotate-180 motion-reduce:transition-none" />
        </Collapsible.Trigger>
        <Collapsible.Content className="disclose">
          <div className="mt-1.5 grid gap-1.5 rounded-[6px] bg-bg p-2.5">
            <Field label="Priority">
              <Segmented
                label="Override priority"
                value={priority}
                onValueChange={setPriority}
                options={[
                  { value: "manual", label: "Manual" },
                  { value: "safety", label: "Safety" },
                ]}
              />
            </Field>
            <Field label="For">
              <Segmented
                label="Override duration"
                value={ttl}
                onValueChange={setTtl}
                options={TTLS}
              />
            </Field>
            <p className="text-[12px] leading-relaxed text-ink-3">
              {priority === "safety"
                ? "A safety hold outranks every automation, steward and manual lease."
                : "A manual override outranks automations and the steward, but not safety holds."}{" "}
              Guardrails may shorten it.
            </p>
          </div>
        </Collapsible.Content>
      </Collapsible.Root>
    </Section>
  );
}

function Leases({ id, count }: { id: string; count: number }) {
  const explain = useQuery(explainQuery(id));
  return (
    <Section
      title="Leases and arbitration"
      aside={
        <span className="tabular-nums">
          {count === 1 ? "1 active" : `${count} active`}
        </span>
      }
    >
      {explain.isPending && <Loading rows={2} />}
      {explain.isError && (
        <ErrorState
          error={explain.error}
          title="Couldn't explain this device"
          onRetry={() => void explain.refetch()}
        />
      )}
      {explain.isSuccess && <Arbitration report={explain.data} />}
    </Section>
  );
}

export function EntityRoute() {
  const { id } = route.useParams();
  const entity = useQuery(entityQuery(id));
  const rooms = useQuery({
    ...entitiesQuery,
    select: (data) => data.rooms,
  }).data;

  if (entity.isPending) {
    return (
      <div className="grid gap-3 p-4">
        <BackLink />
        <Loading rows={6} label="Loading device" />
      </div>
    );
  }
  if (entity.isError) {
    return (
      <div className="grid gap-2 p-4">
        <BackLink />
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
      </div>
    );
  }

  const e = entity.data;
  const quality = entityQuality(e);

  return (
    <article aria-label={e.name}>
      <header className="sticky top-0 z-10 border-b border-line bg-surface px-4 pt-2 pb-3 lg:pt-3">
        <BackLink />
        <h1 className="text-[18px] leading-snug font-semibold tracking-[-0.015em] text-ink">
          {e.name}
        </h1>
        <p className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1 whitespace-nowrap">
          <span className="font-mono text-[12px] text-ink-3">{e.id}</span>
          <Link
            to="/entities"
            search={{ room: e.room }}
            className="text-[12.5px] text-ink-2 hover:text-ink hover:underline"
          >
            {rooms?.[e.room] ?? humanize(e.room)}
          </Link>
          {e.tags.map((tag) => (
            <Link
              key={tag}
              to="/entities"
              search={{ tag }}
              className="inline-flex hover:opacity-80"
            >
              <Badge>{tag}</Badge>
            </Link>
          ))}
          {e.matter_expose && (
            <Badge
              tone="focus"
              title="Shared with Apple Home, Google Home and Alexa over Matter"
            >
              Matter
            </Badge>
          )}
          {quality === "stale" && <Badge tone="warn">Stale</Badge>}
          {quality === "unavailable" && <Badge tone="fault">Unavailable</Badge>}
        </p>
      </header>
      <Controls entity={e} />
      <Reported entity={e} />
      <Leases id={id} count={e.active_leases.length} />
      <Section title="Recent events">
        <EventLog entityId={id} limit={20} />
      </Section>
      <Section title="Traces" className="border-b-0">
        <TraceList entityId={id} limit={8} />
      </Section>
    </article>
  );
}
