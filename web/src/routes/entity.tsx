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
import { Readout } from "../components/device-row";
import { EventLog } from "../components/events";
import { Arbitration } from "../components/explain";
import { OverrideNote } from "../components/lease";
import { TraceList } from "../components/traces";
import { ApiError, type EntityView, type TemperatureUnit } from "../lib/api";
import {
  deviceKind,
  entityQuality,
  humanize,
  isLit,
  pendingTarget,
  readout,
} from "../lib/devices";
import { entitiesQuery, entityQuery, explainQuery } from "../lib/queries";
import { formatRelative, formatTimestamp, useNow } from "../lib/time";
import { summarizeValue, traitLabel } from "../lib/traits";
import { useTemperatureUnit } from "../lib/units";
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

function Reported({
  entity,
  unit,
}: {
  entity: EntityView;
  unit: TemperatureUnit;
}) {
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
                {obs ? summarizeValue(obs.value, unit) : "No reading yet"}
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
  { value: "1800", label: "30m" },
  { value: "3600", label: "1h" },
  { value: "7200", label: "2h" },
  { value: "none", label: "Indefinite" },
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

/** The device's own reading, with where it's heading while a change lands. */
function Now({ entity, unit }: { entity: EntityView; unit: TemperatureUnit }) {
  const kind = deviceKind(entity);
  if (
    (kind !== "light" && kind !== "switch") ||
    pendingTarget(entity) === null
  ) {
    return null;
  }
  return (
    <Field label="Device says">
      <Readout
        entity={entity}
        text={readout(entity, unit)}
        empty="No reading"
        lit={isLit(entity)}
        className="text-[13px]"
      />
    </Field>
  );
}

function Controls({
  entity,
  unit,
}: {
  entity: EntityView;
  unit: TemperatureUnit;
}) {
  const [ttl, setTtl] = useState<Ttl>("3600");
  const options: OverrideOptions = {
    ttlSeconds: ttl === "none" ? null : Number(ttl),
    reason: "Changed from the web console",
  };
  const traits = entity.declared_traits;
  const controllable =
    traits.includes("switchable") ||
    traits.includes("dimmable") ||
    traits.includes("color_temp") ||
    traits.includes("media_player");
  if (!controllable) {
    return null;
  }
  return (
    <Section title="Controls">
      <div className="grid gap-0.5">
        {traits.includes("switchable") && (
          <Field label="Power">
            <PowerToggle entity={entity} options={options} />
          </Field>
        )}
        <Now entity={entity} unit={unit} />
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
      <OverrideNote entity={entity} className="mt-2" />
      {entity.read_only ? (
        <p className="mt-2 text-[12px] leading-relaxed text-ink-3">
          This device is in read-only shadow mode. domusd shows what it reports,
          but won't switch it until its driver's{" "}
          <code className="font-mono text-[11.5px] text-ink-2">read_only</code>{" "}
          setting is turned off.
        </p>
      ) : (
        <Collapsible.Root className="group/duration mt-2">
          <Collapsible.Trigger className="-mx-1.5 inline-flex h-7 items-center gap-1.5 rounded-[5px] px-1.5 text-[12.5px] text-ink-2 hover:bg-subtle hover:text-ink">
            <span className="text-ink-3">Override duration</span>
            <span className="font-medium text-ink">
              {TTLS.find((item) => item.value === ttl)?.label}
            </span>
            <ChevronDown className="size-3.5 text-ink-3 transition-transform group-data-[state=open]/duration:rotate-180 motion-reduce:transition-none" />
          </Collapsible.Trigger>
          <Collapsible.Content className="disclose">
            <div className="mt-1.5 grid gap-1.5 rounded-[6px] bg-bg p-2.5">
              <Segmented
                label="Override duration"
                value={ttl}
                onValueChange={setTtl}
                options={TTLS}
              />
              <p className="text-[12px] leading-relaxed text-ink-3">
                Changes you make here stay put for this long, then your
                automations take over again.
              </p>
            </div>
          </Collapsible.Content>
        </Collapsible.Root>
      )}
    </Section>
  );
}

function WhyThisState({ id, count }: { id: string; count: number }) {
  const explain = useQuery(explainQuery(id));
  return (
    <Section
      title="Who's in control"
      aside={
        <span className="tabular-nums">
          {count === 1 ? "1 override" : `${count} overrides`}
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
  const unit = useTemperatureUnit();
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
          {e.read_only && (
            <Badge
              tone="steel"
              title="domusd watches this device but won't switch it"
            >
              Shadow (read-only)
            </Badge>
          )}
          {quality === "stale" && <Badge tone="warn">Stale</Badge>}
          {quality === "unavailable" && <Badge tone="fault">Unavailable</Badge>}
        </p>
      </header>
      <Controls entity={e} unit={unit} />
      <Reported entity={e} unit={unit} />
      <WhyThisState id={id} count={e.active_leases.length} />
      <Section title="Recent events">
        <EventLog entityId={id} limit={20} />
      </Section>
      <Section title="Traces" className="border-b-0">
        <TraceList entityId={id} limit={8} />
      </Section>
    </article>
  );
}
