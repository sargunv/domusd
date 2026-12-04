import { useQuery } from "@tanstack/react-query";
import type { ReactNode } from "react";

import type { MatterPairingInfo } from "../lib/api";
import { humanize } from "../lib/devices";
import { useOpenMatterCommissioningWindow } from "../lib/mutations";
import { authMeQuery, entitiesQuery, matterQuery } from "../lib/queries";
import { Button } from "../ui/button";
import { CopyButton } from "../ui/copy";
import { Dot } from "../ui/dot";
import { QrCode } from "../ui/qr-code";
import { Empty, ErrorState, Loading } from "../ui/state";
import { Term } from "../ui/tooltip";
import { DeviceLink } from "./device-link";

/** "34970112332" as "3497-011-2332", the way Home apps print it. */
export function formatManualCode(code: string): string {
  const digits = code.replaceAll(/\D/g, "");
  if (digits.length === 11) {
    return `${digits.slice(0, 4)}-${digits.slice(4, 7)}-${digits.slice(7)}`;
  }
  if (digits.length === 21) {
    return `${digits.slice(0, 4)}-${digits.slice(4, 7)}-${digits.slice(7, 11)}-${digits.slice(11, 16)}-${digits.slice(16)}`;
  }
  return code;
}

/** "on_off_plug_in_unit" as "On/off plug-in unit". */
function deviceTypeLabel(type: string): string {
  const words = type
    .replace("on_off", "on/off")
    .replace("plug_in", "plug-in")
    .replaceAll("_", " ");
  return words.charAt(0).toUpperCase() + words.slice(1);
}

function hex(value: number, width = 4): string {
  return `0x${value.toString(16).toUpperCase().padStart(width, "0")}`;
}

function Fact({
  label,
  tip,
  children,
}: {
  label: string;
  tip?: string;
  children: ReactNode;
}) {
  return (
    <div className="bg-surface px-3 py-2.5 md:px-4">
      <dt className="text-[12px] text-ink-3">
        {tip ? <Term tip={tip}>{label}</Term> : label}
      </dt>
      <dd className="flex items-center gap-1.5 truncate text-[14px] font-semibold text-ink">
        {children}
      </dd>
    </div>
  );
}

function pairingStatusTone(
  listening: boolean,
  commissioningOpen: boolean,
): "ok" | "warn" | "off" {
  if (!listening) {
    return "warn";
  }
  return commissioningOpen ? "ok" : "off";
}

function pairingStatusCopy(
  listening: boolean,
  commissioningOpen: boolean,
  commissionedFabrics: number,
  port: number,
  iface?: string | null,
): string {
  if (!listening) {
    return "Pairing codes and endpoints are ready, but the UDP/mDNS commissioning transport isn't active yet, so Home apps can't pair with the bridge.";
  }
  if (commissioningOpen) {
    const via = iface ? ` via ${iface}` : "";
    return `Pairing window open on UDP port ${port}${via}. In Apple Home, Google Home or Alexa, add a Matter accessory and scan or enter the code.`;
  }
  if (commissionedFabrics > 0) {
    const label =
      commissionedFabrics === 1
        ? "1 Home fabric"
        : `${commissionedFabrics} Home fabrics`;
    return `Bridge is paired with ${label} on UDP port ${port}. Open the pairing window to add another Home app.`;
  }
  return `Listening on UDP port ${port}, but the pairing window is closed. Open it to pair with Apple Home, Google Home or Alexa.`;
}

function bridgeLabel(
  enabled: boolean,
  listening: boolean,
  port: number,
): string {
  if (!enabled) {
    return "Off";
  }
  return listening ? `UDP ${port}` : "Starting";
}

function pairingWindowLabel(
  enabled: boolean,
  listening: boolean,
  commissioningOpen: boolean,
): string {
  if (!enabled || !listening) {
    return "Not listening";
  }
  return commissioningOpen ? "Open" : "Closed";
}

function Pairing({
  pairing,
  listening,
  commissioningOpen,
  commissionedFabrics,
  port,
  iface,
  canOpenWindow,
  opening,
  onOpenWindow,
}: {
  pairing: MatterPairingInfo;
  listening: boolean;
  commissioningOpen: boolean;
  commissionedFabrics: number;
  port: number;
  iface?: string | null;
  canOpenWindow: boolean;
  opening: boolean;
  onOpenWindow: () => void;
}) {
  const manual = formatManualCode(pairing.manual_code);
  const statusTone = pairingStatusTone(listening, commissioningOpen);
  const statusCopy = pairingStatusCopy(
    listening,
    commissioningOpen,
    commissionedFabrics,
    port,
    iface,
  );

  return (
    <section
      aria-labelledby="pairing-title"
      className="grid gap-3 border-b border-line px-3 py-3 md:px-4"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 id="pairing-title" className="text-[13px] font-semibold text-ink">
          Pairing
        </h2>
        {listening && !commissioningOpen && canOpenWindow && (
          <Button
            variant="default"
            size="sm"
            disabled={opening}
            onClick={onOpenWindow}
          >
            {opening ? "Opening…" : "Open pairing window"}
          </Button>
        )}
      </div>
      <div className="grid items-start gap-x-6 gap-y-4 sm:grid-cols-[auto_minmax(0,1fr)]">
        <div className="justify-self-start rounded-[8px] border border-line bg-white p-1.5">
          <QrCode
            value={pairing.qr_payload}
            label={`Matter pairing QR code for ${pairing.qr_payload}`}
            className="size-36"
          />
        </div>
        <div className="grid min-w-0 content-start gap-4">
          <div className="grid gap-1">
            <span className="text-[12px] text-ink-3">Manual pairing code</span>
            <span className="flex items-center gap-3">
              <span className="font-mono text-[24px] leading-none font-medium tracking-wide text-ink tabular-nums">
                {manual}
              </span>
              <CopyButton text={pairing.manual_code} />
            </span>
          </div>
          <div className="grid min-w-0 gap-1">
            <span className="text-[12px] text-ink-3">QR code payload</span>
            <span className="flex min-w-0 items-center gap-3">
              <code className="min-w-0 truncate rounded-[4px] bg-subtle px-2 py-1 font-mono text-[13px] text-ink">
                {pairing.qr_payload}
              </code>
              <CopyButton text={pairing.qr_payload} />
            </span>
          </div>
          <p className="text-[12.5px] leading-relaxed text-ink-2">
            Scan the code with the Home app on your phone, or type the manual
            code when it asks.
          </p>
        </div>
      </div>
      <dl className="flex flex-wrap gap-x-6 gap-y-1 text-[12px]">
        {[
          {
            label: "Discriminator",
            tip: "12-bit pairing number that tells this bridge apart from other Matter devices on your network.",
            value: pairing.discriminator,
          },
          {
            label: "Vendor",
            tip: "Matter Vendor ID. 0xFFF1 is the standard test ID used by local bridges.",
            value: hex(pairing.vendor_id),
          },
          {
            label: "Product",
            tip: "Matter Product ID identifying this bridge model within its vendor namespace.",
            value: hex(pairing.product_id),
          },
          ...(iface
            ? [
                {
                  label: "Network",
                  tip: "Local LAN interface advertised over mDNS for Matter discovery.",
                  value: iface,
                },
              ]
            : []),
        ].map((item) => (
          <div key={item.label} className="flex gap-1.5">
            <dt className="text-ink-3">
              <Term tip={item.tip}>{item.label}</Term>
            </dt>
            <dd className="font-mono text-ink-2">{item.value}</dd>
          </div>
        ))}
      </dl>
      <p className="flex max-w-prose items-start gap-2 text-[12.5px] leading-relaxed text-ink-2">
        <Dot tone={statusTone} size="sm" className="mt-1.5" />
        {statusCopy}
      </p>
    </section>
  );
}

/** The embedded Matter bridge: pairing codes and which entities it shares. */
export function MatterPanel() {
  const matter = useQuery(matterQuery);
  const me = useQuery(authMeQuery);
  const openWindow = useOpenMatterCommissioningWindow();
  const rooms = useQuery({
    ...entitiesQuery,
    select: (data) => data.rooms,
  }).data;
  if (matter.isPending) {
    return <Loading rows={4} className="p-3 md:p-4" />;
  }
  if (matter.isError) {
    return (
      <div className="p-3 md:p-4">
        <ErrorState
          error={matter.error}
          title="Couldn't load the Matter bridge"
          onRetry={() => void matter.refetch()}
        />
      </div>
    );
  }
  const status = matter.data;
  const canOpenWindow = me.data?.role === "admin";
  return (
    <>
      <dl className="hairline-grid grid-cols-2 border-b border-line sm:grid-cols-4">
        <Fact label="Bridge">
          <Dot tone={status.enabled ? "ok" : "off"} size="sm" />
          {bridgeLabel(status.enabled, status.listening, status.port)}
        </Fact>
        <Fact
          label="Pairing window"
          tip="Whether the bridge is currently advertising over LAN mDNS to accept a new Home app commissioning."
        >
          {status.enabled && (
            <Dot
              tone={pairingStatusTone(
                status.listening,
                status.commissioning_open,
              )}
              size="sm"
            />
          )}
          {pairingWindowLabel(
            status.enabled,
            status.listening,
            status.commissioning_open,
          )}
        </Fact>
        <Fact
          label="Paired fabrics"
          tip="Number of Home ecosystems (Apple Home, Google Home, Alexa) currently commissioned to this bridge."
        >
          <span className="tabular-nums">{status.commissioned_fabrics}</span>
        </Fact>
        <Fact label="Shared devices">
          <span className="tabular-nums">{status.endpoints.length}</span>
        </Fact>
      </dl>

      {!status.enabled && (
        <div className="border-b border-line px-3 md:px-4">
          <Empty title="The Matter bridge is off">
            Start the kernel with{" "}
            <code className="font-mono text-[12px] text-ink">
              DOMUSD_MATTER_ENABLED=true
            </code>{" "}
            to share the devices below with Apple Home, Google Home and Alexa
            over your LAN. Pick which devices with{" "}
            <code className="font-mono text-[12px] text-ink">
              matter_expose = true
            </code>{" "}
            in your topology.
          </Empty>
        </div>
      )}
      {status.enabled && status.pairing && (
        <Pairing
          pairing={status.pairing}
          listening={status.listening}
          commissioningOpen={status.commissioning_open}
          commissionedFabrics={status.commissioned_fabrics}
          port={status.port}
          iface={status.interface}
          canOpenWindow={canOpenWindow}
          opening={openWindow.isPending}
          onOpenWindow={() => openWindow.mutate()}
        />
      )}

      <section aria-labelledby="endpoints-title">
        <h2
          id="endpoints-title"
          className="flex h-10 items-center px-3 text-[13px] font-semibold text-ink md:px-4"
        >
          <Term tip="Devices marked matter_expose = true in your topology, each exposed as an individual Matter accessory through this bridge.">
            Bridged endpoints
          </Term>
        </h2>
        {status.endpoints.length === 0 ? (
          <p className="px-3 pb-3 text-[13px] text-ink-2 md:px-4">
            No devices are shared. Add{" "}
            <code className="font-mono text-[12px] text-ink">
              matter_expose = true
            </code>{" "}
            to an entity in your topology and reload.
          </p>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full min-w-[34rem] border-collapse text-[13px]">
              <thead className="border-y border-line bg-bg text-left text-[12px] text-ink-3">
                <tr>
                  <th
                    scope="col"
                    className="h-8 w-20 pr-3 pl-3 font-medium md:pl-4"
                  >
                    Endpoint
                  </th>
                  <th scope="col" className="h-8 px-3 font-medium">
                    Device
                  </th>
                  <th scope="col" className="h-8 px-3 font-medium">
                    Room
                  </th>
                  <th scope="col" className="h-8 px-3 font-medium">
                    Matter type
                  </th>
                </tr>
              </thead>
              <tbody className="divide-y divide-line bg-surface">
                {status.endpoints.map((endpoint) => (
                  <tr key={endpoint.endpoint_id}>
                    <td className="h-10 pr-3 pl-3 font-mono text-[12.5px] text-ink-2 tabular-nums md:pl-4">
                      {endpoint.endpoint_id}
                    </td>
                    <td className="h-10 px-3">
                      <DeviceLink
                        id={endpoint.entity_id}
                        className="grid leading-tight hover:underline"
                      >
                        <span className="font-medium text-ink">
                          {endpoint.name}
                        </span>
                        <span className="font-mono text-[11.5px] text-ink-3">
                          {endpoint.entity_id}
                        </span>
                      </DeviceLink>
                    </td>
                    <td className="h-10 px-3 text-ink-2">
                      {rooms?.[endpoint.room] ?? humanize(endpoint.room)}
                    </td>
                    <td className="h-10 px-3 text-ink-2">
                      {deviceTypeLabel(endpoint.device_type)}{" "}
                      <span className="font-mono text-[11.5px] text-ink-3">
                        {hex(endpoint.device_type_id)}
                      </span>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>
    </>
  );
}
