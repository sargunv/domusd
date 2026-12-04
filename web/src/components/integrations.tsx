import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  ExternalLink,
  Flame,
  KeyRound,
  Lock,
  Radar,
  Thermometer,
  Tv,
} from "lucide-react";
import { useEffect, useState, type FormEvent } from "react";

import {
  api,
  errorMessage,
  unwrap,
  type DiscoveredAppleTv,
  type NestDiscoveredDevice,
  type SecretRecord,
} from "../lib/api";
import { authMeQuery, keys, secretsQuery } from "../lib/queries";
import { formatRelative, formatTimestamp, useNow } from "../lib/time";
import { toast } from "../lib/toast";
import { Badge } from "../ui/badge";
import { Button } from "../ui/button";
import { Card } from "../ui/card";
import { CopyButton } from "../ui/copy";
import { Field } from "../ui/field";
import { Input } from "../ui/input";
import { Select } from "../ui/select";
import { Empty, ErrorState, Loading } from "../ui/state";

const DELETE_ARM_MS = 4000;

function slugifyId(raw: string): string {
  const s = raw
    .toLowerCase()
    .replaceAll(/[^a-z0-9]+/g, "_")
    .replace(/^_+|_+$/g, "");
  return s === "" ? "apple_tv" : s;
}

function SmartHqSection({ onUpdated }: { onUpdated: () => void }) {
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [region, setRegion] = useState("US");
  const [secretName, setSecretName] = useState("DOMUSD_SMARTHQ_REFRESH_TOKEN");
  const [configureBridge, setConfigureBridge] = useState(true);
  const [readOnly, setReadOnly] = useState(false);

  const [mfaSessionId, setMfaSessionId] = useState<string | null>(null);
  const [mfaMethod, setMfaMethod] = useState<string>("email");
  const [mfaCode, setMfaCode] = useState("");

  const loginMutation = useMutation({
    mutationFn: () =>
      unwrap(
        api.POST("/api/v1/integrations/smarthq/login", {
          body: {
            email: email.trim(),
            password,
            region,
            secret_name: secretName.trim(),
            configure_bridge: configureBridge,
            read_only: readOnly,
          },
        }),
      ),
    onSuccess: (res) => {
      if (res.status === "mfa_required" && res.session_id) {
        setMfaSessionId(res.session_id);
        setMfaMethod(res.method ?? "email");
        setMfaCode("");
        toast({
          tone: "info",
          title: "SmartHQ verification code sent",
          body: `Check your ${res.method ?? "email"} for a verification code.`,
        });
      } else {
        setPassword("");
        setMfaSessionId(null);
        toast({
          tone: "ok",
          title: "GE SmartHQ connected",
          body: res.configured
            ? "Refresh token saved and [bridges.smarthq] reloaded."
            : "Refresh token saved to secret store and drivers reloaded.",
        });
        onUpdated();
      }
    },
    onError: (err) => {
      toast({
        tone: "fault",
        title: "SmartHQ sign-in failed",
        body: errorMessage(err),
      });
    },
  });

  const mfaMutation = useMutation({
    mutationFn: () =>
      unwrap(
        api.POST("/api/v1/integrations/smarthq/mfa", {
          body: {
            session_id: mfaSessionId ?? "",
            code: mfaCode.trim(),
            region,
            secret_name: secretName.trim(),
            configure_bridge: configureBridge,
            read_only: readOnly,
          },
        }),
      ),
    onSuccess: (res) => {
      setPassword("");
      setMfaCode("");
      setMfaSessionId(null);
      toast({
        tone: "ok",
        title: "GE SmartHQ connected",
        body: res.configured
          ? "Refresh token saved and [bridges.smarthq] reloaded."
          : "Refresh token saved to secret store and drivers reloaded.",
      });
      onUpdated();
    },
    onError: (err) => {
      toast({
        tone: "fault",
        title: "SmartHQ MFA verification failed",
        body: errorMessage(err),
      });
    },
  });

  const submitLogin = (e: FormEvent) => {
    e.preventDefault();
    loginMutation.mutate();
  };

  const submitMfa = (e: FormEvent) => {
    e.preventDefault();
    mfaMutation.mutate();
  };

  return (
    <Card tone="bg" className="p-3.5">
      <div className="mb-3 flex items-start justify-between gap-2">
        <div className="flex items-center gap-2">
          <Flame className="size-4 text-ink-2" aria-hidden />
          <div>
            <h3 className="text-[13.5px] font-semibold text-ink">
              GE Profile / SmartHQ
            </h3>
            <p className="text-[12px] text-ink-3">
              Sign in once (with MFA if enabled) to save a durable OAuth refresh
              token for live oven & appliance WebSocket telemetry.
            </p>
          </div>
        </div>
        <Badge tone="neutral">OAuth2 + WS</Badge>
      </div>

      {mfaSessionId === null ? (
        <form onSubmit={submitLogin} className="grid gap-3">
          <div className="grid gap-3 sm:grid-cols-3">
            <Field label="SmartHQ Email" htmlFor="shq-email">
              <Input
                id="shq-email"
                type="email"
                required
                autoComplete="username"
                placeholder="you@example.com"
                value={email}
                onChange={(e) => setEmail(e.target.value)}
              />
            </Field>
            <Field label="Password" htmlFor="shq-password">
              <Input
                id="shq-password"
                type="password"
                required
                autoComplete="current-password"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
              />
            </Field>
            <Field label="Region">
              <Select
                label="Region"
                value={region}
                onValueChange={setRegion}
                options={[
                  { value: "US", label: "US (North America)" },
                  { value: "EU", label: "EU (Europe)" },
                ]}
              />
            </Field>
          </div>
          <div className="grid gap-3 sm:grid-cols-2">
            <Field
              label="Secret Name"
              htmlFor="shq-secret"
              hint="Referenced by refresh_token_env in domusd.toml"
            >
              <Input
                id="shq-secret"
                required
                className="font-mono"
                value={secretName}
                onChange={(e) => setSecretName(e.target.value)}
              />
            </Field>
            <div className="flex flex-col justify-center gap-2 pt-4 text-[12.5px] text-ink-2">
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={configureBridge}
                  onChange={(e) => setConfigureBridge(e.target.checked)}
                />
                Configure <code className="font-mono">[bridges.smarthq]</code>{" "}
                in <code className="font-mono">domusd.toml</code>
              </label>
              {configureBridge && (
                <label className="flex items-center gap-2">
                  <input
                    type="checkbox"
                    checked={readOnly}
                    onChange={(e) => setReadOnly(e.target.checked)}
                  />
                  Read-only shadow mode (observe only)
                </label>
              )}
            </div>
          </div>
          <div className="flex items-center gap-2">
            <Button
              type="submit"
              variant="primary"
              size="sm"
              disabled={loginMutation.isPending}
            >
              {loginMutation.isPending ? "Signing in…" : "Sign in to SmartHQ"}
            </Button>
          </div>
        </form>
      ) : (
        <form onSubmit={submitMfa} className="grid gap-3">
          <p className="text-[12.5px] text-ink-2">
            SmartHQ sent a verification code via{" "}
            <strong className="font-semibold text-ink">{mfaMethod}</strong>.
            Enter it below to finish connecting.
          </p>
          <div className="flex flex-wrap items-end gap-2">
            <Field label="Verification Code" htmlFor="shq-mfa" className="w-48">
              <Input
                id="shq-mfa"
                required
                autoFocus
                inputMode="numeric"
                className="font-mono tracking-widest"
                placeholder="123456"
                value={mfaCode}
                onChange={(e) => setMfaCode(e.target.value)}
              />
            </Field>
            <Button
              type="submit"
              variant="primary"
              size="sm"
              disabled={mfaMutation.isPending}
            >
              {mfaMutation.isPending ? "Verifying…" : "Verify & Connect"}
            </Button>
            <Button
              type="button"
              variant="subtle"
              size="sm"
              onClick={() => setMfaSessionId(null)}
            >
              Cancel
            </Button>
          </div>
        </form>
      )}
    </Card>
  );
}

function AppleTvSection({ onUpdated }: { onUpdated: () => void }) {
  const [discovered, setDiscovered] = useState<DiscoveredAppleTv[]>([]);
  const [host, setHost] = useState("");
  const [targetId, setTargetId] = useState("living_room");
  const [protocol, setProtocol] = useState<"companion" | "airplay">(
    "companion",
  );
  const [port, setPort] = useState("");
  const [clientName, setClientName] = useState("domusd");
  const [configureBridge, setConfigureBridge] = useState(true);
  const [readOnly, setReadOnly] = useState(false);

  const [sessionId, setSessionId] = useState<string | null>(null);
  const [pin, setPin] = useState("");

  const secretName = `DOMUSD_ATV_${
    targetId
      .trim()
      .toUpperCase()
      .replaceAll(/[^A-Z0-9]+/g, "_") || "APPLE_TV"
  }_${protocol.toUpperCase()}_CREDS`;

  const scanMutation = useMutation({
    mutationFn: () => unwrap(api.GET("/api/v1/integrations/apple-tv/discover")),
    onSuccess: (res) => {
      const onlyAtv = res.devices.filter(
        (d) =>
          (d.model ?? "").toLowerCase().includes("appletv") ||
          d.companion_port !== null,
      );
      setDiscovered(onlyAtv.length > 0 ? onlyAtv : res.devices);
      toast({
        tone: "info",
        title: `Found ${res.devices.length} AirPlay/Companion host(s)`,
      });
    },
    onError: (err) => {
      toast({
        tone: "fault",
        title: "LAN mDNS scan failed",
        body: errorMessage(err),
      });
    },
  });

  const startMutation = useMutation({
    mutationFn: () =>
      unwrap(
        api.POST("/api/v1/integrations/apple-tv/pair/start", {
          body: {
            host: host.trim(),
            protocol,
            port: port.trim() === "" ? null : Number.parseInt(port.trim(), 10),
          },
        }),
      ),
    onSuccess: (res) => {
      setSessionId(res.session_id);
      setPin("");
      toast({
        tone: "info",
        title: "PIN shown on Apple TV",
        body: `Enter the 4-digit ${res.protocol} PIN displayed on screen (port ${res.port}).`,
      });
    },
    onError: (err) => {
      toast({
        tone: "fault",
        title: "Could not start Apple TV pairing",
        body: errorMessage(err),
      });
    },
  });

  const finishMutation = useMutation({
    mutationFn: () =>
      unwrap(
        api.POST("/api/v1/integrations/apple-tv/pair/finish", {
          body: {
            session_id: sessionId ?? "",
            pin: pin.trim(),
            secret_name: secretName,
            client_name: clientName.trim() || "domusd",
            target_id: targetId.trim(),
            host: host.trim(),
            configure_bridge: configureBridge,
            read_only: readOnly,
          },
        }),
      ),
    onSuccess: (res) => {
      setSessionId(null);
      setPin("");
      toast({
        tone: "ok",
        title: `Apple TV ${res.protocol} paired`,
        body: `Saved to ${res.secret_name}${res.configured ? " and updated domusd.toml" : ""}.`,
      });
      onUpdated();
    },
    onError: (err) => {
      toast({
        tone: "fault",
        title: "Apple TV PIN verification failed",
        body: errorMessage(err),
      });
    },
  });

  const pickDevice = (dev: DiscoveredAppleTv) => {
    setHost(dev.ip ?? dev.host);
    setTargetId(slugifyId(dev.name));
    if (protocol === "companion" && dev.companion_port != null) {
      setPort(String(dev.companion_port));
    } else if (protocol === "airplay" && dev.airplay_port != null) {
      setPort(String(dev.airplay_port));
    } else {
      setPort("");
    }
  };

  return (
    <Card tone="bg" className="p-3.5">
      <div className="mb-3 flex flex-wrap items-start justify-between gap-2">
        <div className="flex items-center gap-2">
          <Tv className="size-4 text-ink-2" aria-hidden />
          <div>
            <h3 className="text-[13.5px] font-semibold text-ink">
              Apple TV (Companion Link & AirPlay 2 / MRP)
            </h3>
            <p className="text-[12px] text-ink-3">
              Discover Apple TVs on your LAN via mDNS and pair both Companion
              (power, buttons, apps) and AirPlay 2 (Now Playing, playback) via
              on-screen PIN.
            </p>
          </div>
        </div>
        <Button
          type="button"
          size="xs"
          variant="subtle"
          disabled={scanMutation.isPending}
          onClick={() => scanMutation.mutate()}
        >
          <Radar className="size-3.5" aria-hidden />
          {scanMutation.isPending ? "Scanning…" : "Scan LAN"}
        </Button>
      </div>

      {discovered.length > 0 && (
        <div className="mb-3 flex flex-wrap gap-1.5">
          {discovered.map((d) => (
            <button
              key={`${d.host}-${d.ip ?? ""}`}
              type="button"
              onClick={() => pickDevice(d)}
              className="rounded-[5px] border border-line bg-surface px-2.5 py-1 text-left text-[12px] transition-colors hover:border-focus"
            >
              <span className="font-medium text-ink">{d.name}</span>{" "}
              <span className="font-mono text-ink-3">
                {d.ip ?? d.host}
                {d.model ? ` · ${d.model}` : ""}
              </span>
            </button>
          ))}
        </div>
      )}

      {sessionId === null ? (
        <form
          onSubmit={(e) => {
            e.preventDefault();
            startMutation.mutate();
          }}
          className="grid gap-3"
        >
          <div className="grid gap-3 sm:grid-cols-4">
            <Field label="Target ID" htmlFor="atv-id">
              <Input
                id="atv-id"
                required
                className="font-mono"
                value={targetId}
                onChange={(e) => setTargetId(e.target.value)}
              />
            </Field>
            <Field label="IPv4 Address" htmlFor="atv-host">
              <Input
                id="atv-host"
                required
                className="font-mono"
                placeholder="192.168.1.50"
                value={host}
                onChange={(e) => setHost(e.target.value)}
              />
            </Field>
            <Field label="Protocol">
              <Select
                label="Protocol"
                value={protocol}
                onValueChange={(val) => {
                  const next = val === "airplay" ? "airplay" : "companion";
                  setProtocol(next);
                  setPort(next === "airplay" ? "7000" : "");
                }}
                options={[
                  {
                    value: "companion",
                    label: "Companion Link (remote/power)",
                  },
                  { value: "airplay", label: "AirPlay 2 / MRP (Now Playing)" },
                ]}
              />
            </Field>
            <Field
              label="Port (optional)"
              htmlFor="atv-port"
              hint="Blank = mDNS / 7000"
            >
              <Input
                id="atv-port"
                inputMode="numeric"
                className="font-mono"
                placeholder={protocol === "airplay" ? "7000" : "auto"}
                value={port}
                onChange={(e) => setPort(e.target.value)}
              />
            </Field>
          </div>
          <div className="flex flex-wrap items-center justify-between gap-2 text-[12px] text-ink-3">
            <div className="flex flex-wrap items-center gap-4 text-ink-2">
              <label className="flex items-center gap-1.5">
                <input
                  type="checkbox"
                  checked={configureBridge}
                  onChange={(e) => setConfigureBridge(e.target.checked)}
                />
                Upsert <code className="font-mono">[[bridges.apple_tv]]</code>
              </label>
              {configureBridge && (
                <label className="flex items-center gap-1.5">
                  <input
                    type="checkbox"
                    checked={readOnly}
                    onChange={(e) => setReadOnly(e.target.checked)}
                  />
                  Read-only
                </label>
              )}
              <span className="font-mono text-[11.5px] text-ink-3">
                → {secretName}
              </span>
            </div>
            <Button
              type="submit"
              variant="primary"
              size="sm"
              disabled={startMutation.isPending}
            >
              {startMutation.isPending ? "Starting…" : "Show PIN on TV"}
            </Button>
          </div>
        </form>
      ) : (
        <form
          onSubmit={(e) => {
            e.preventDefault();
            finishMutation.mutate();
          }}
          className="grid gap-3"
        >
          <div className="flex flex-wrap items-end gap-2">
            <Field label="4-Digit TV PIN" htmlFor="atv-pin" className="w-36">
              <Input
                id="atv-pin"
                required
                autoFocus
                inputMode="numeric"
                className="font-mono tracking-widest"
                placeholder="1234"
                value={pin}
                onChange={(e) => setPin(e.target.value)}
              />
            </Field>
            <Field
              label="Client Name"
              htmlFor="atv-client-name"
              className="w-40"
            >
              <Input
                id="atv-client-name"
                value={clientName}
                onChange={(e) => setClientName(e.target.value)}
              />
            </Field>
            <Button
              type="submit"
              variant="primary"
              size="sm"
              disabled={finishMutation.isPending}
            >
              {finishMutation.isPending ? "Pairing…" : "Finish Pairing"}
            </Button>
            <Button
              type="button"
              variant="subtle"
              size="sm"
              onClick={() => setSessionId(null)}
            >
              Cancel
            </Button>
          </div>
        </form>
      )}
    </Card>
  );
}

function NestSdmSection({ onUpdated }: { onUpdated: () => void }) {
  const [projectId, setProjectId] = useState("");
  const [clientId, setClientId] = useState("");
  const [clientSecret, setClientSecret] = useState("");
  const [redirectUri, setRedirectUri] = useState("https://www.google.com");
  const [authorizeUrl, setAuthorizeUrl] = useState<string | null>(null);
  const [codeOrUrl, setCodeOrUrl] = useState("");
  const [configureBridge, setConfigureBridge] = useState(true);
  const [readOnly, setReadOnly] = useState(false);
  const [devices, setDevices] = useState<NestDiscoveredDevice[]>([]);

  const authMutation = useMutation({
    mutationFn: () =>
      unwrap(
        api.POST("/api/v1/integrations/nest/authorize", {
          body: {
            project_id: projectId.trim(),
            client_id: clientId.trim() === "" ? null : clientId.trim(),
            client_secret:
              clientSecret.trim() === "" ? null : clientSecret.trim(),
            redirect_uri: redirectUri.trim(),
          },
        }),
      ),
    onSuccess: (res) => {
      setAuthorizeUrl(res.authorize_url);
      setClientSecret("");
      toast({
        tone: "info",
        title: "Google authorization link ready",
        body: "Approve access in Google, then paste the redirected URL below.",
      });
      onUpdated();
    },
    onError: (err) => {
      toast({
        tone: "fault",
        title: "Could not start Nest OAuth",
        body: errorMessage(err),
      });
    },
  });

  const exchangeMutation = useMutation({
    mutationFn: () =>
      unwrap(
        api.POST("/api/v1/integrations/nest/exchange", {
          body: {
            project_id: projectId.trim(),
            redirect_uri: redirectUri.trim(),
            code_or_url: codeOrUrl.trim(),
            configure_bridge: configureBridge,
            read_only: readOnly,
          },
        }),
      ),
    onSuccess: (res) => {
      setCodeOrUrl("");
      setAuthorizeUrl(null);
      setDevices(res.devices);
      toast({
        tone: "ok",
        title: "Google Nest SDM connected",
        body: `Found ${res.devices.length} device(s)${res.configured ? " and updated domusd.toml" : ""}.`,
      });
      onUpdated();
    },
    onError: (err) => {
      toast({
        tone: "fault",
        title: "Nest OAuth exchange failed",
        body: errorMessage(err),
      });
    },
  });

  return (
    <Card tone="bg" className="p-3.5">
      <div className="mb-3 flex items-start justify-between gap-2">
        <div className="flex items-center gap-2">
          <Thermometer className="size-4 text-ink-2" aria-hidden />
          <div>
            <h3 className="text-[13.5px] font-semibold text-ink">
              Google Nest SDM
            </h3>
            <p className="text-[12px] text-ink-3">
              Keep your GCP OAuth app in <strong>In Production</strong> status
              (no review needed for personal accounts) for non-expiring refresh
              tokens.
            </p>
          </div>
        </div>
        <Badge tone="neutral">OAuth2 REST</Badge>
      </div>

      <form
        onSubmit={(e) => {
          e.preventDefault();
          authMutation.mutate();
        }}
        className="grid gap-3"
      >
        <div className="grid gap-3 sm:grid-cols-2">
          <Field label="Device Access Project ID" htmlFor="nest-project">
            <Input
              id="nest-project"
              required
              className="font-mono"
              placeholder="xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx"
              value={projectId}
              onChange={(e) => setProjectId(e.target.value)}
            />
          </Field>
          <Field
            label="Redirect URI"
            htmlFor="nest-redirect"
            hint="Must match an authorized redirect URI on your GCP OAuth client"
          >
            <Input
              id="nest-redirect"
              required
              className="font-mono"
              value={redirectUri}
              onChange={(e) => setRedirectUri(e.target.value)}
            />
          </Field>
        </div>
        <div className="grid gap-3 sm:grid-cols-2">
          <Field
            label="OAuth Client ID"
            htmlFor="nest-cid"
            hint="Leave blank to reuse already-stored DOMUSD_NEST_CLIENT_ID"
          >
            <Input
              id="nest-cid"
              className="font-mono"
              value={clientId}
              onChange={(e) => setClientId(e.target.value)}
            />
          </Field>
          <Field
            label="OAuth Client Secret"
            htmlFor="nest-csec"
            hint="Leave blank to reuse already-stored DOMUSD_NEST_CLIENT_SECRET"
          >
            <Input
              id="nest-csec"
              type="password"
              value={clientSecret}
              onChange={(e) => setClientSecret(e.target.value)}
            />
          </Field>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Button
            type="submit"
            variant="subtle"
            size="sm"
            disabled={authMutation.isPending}
          >
            {authMutation.isPending
              ? "Preparing…"
              : "1. Generate Google Sign-In Link"}
          </Button>
          {authorizeUrl !== null && (
            <a
              href={authorizeUrl}
              target="_blank"
              rel="noreferrer"
              className="inline-flex h-7 items-center gap-1 rounded-[5px] bg-focus px-2.5 text-[12.5px] font-medium text-white hover:opacity-90"
            >
              Open Google Sign-In
              <ExternalLink className="size-3.5" aria-hidden />
            </a>
          )}
        </div>
      </form>

      {authorizeUrl !== null && (
        <form
          onSubmit={(e) => {
            e.preventDefault();
            exchangeMutation.mutate();
          }}
          className="mt-3 grid gap-3 border-t border-line pt-3"
        >
          <Field
            label="2. Paste Redirected URL (or authorization code)"
            htmlFor="nest-code"
          >
            <Input
              id="nest-code"
              required
              className="font-mono"
              placeholder="https://www.google.com/?code=4/0A..."
              value={codeOrUrl}
              onChange={(e) => setCodeOrUrl(e.target.value)}
            />
          </Field>
          <div className="flex flex-wrap items-center justify-between gap-2 text-[12.5px]">
            <div className="flex flex-wrap items-center gap-4 text-ink-2">
              <label className="flex items-center gap-1.5">
                <input
                  type="checkbox"
                  checked={configureBridge}
                  onChange={(e) => setConfigureBridge(e.target.checked)}
                />
                Configure <code className="font-mono">[bridges.nest_sdm]</code>
              </label>
              {configureBridge && (
                <label className="flex items-center gap-1.5">
                  <input
                    type="checkbox"
                    checked={readOnly}
                    onChange={(e) => setReadOnly(e.target.checked)}
                  />
                  Read-only
                </label>
              )}
            </div>
            <Button
              type="submit"
              variant="primary"
              size="sm"
              disabled={exchangeMutation.isPending}
            >
              {exchangeMutation.isPending
                ? "Exchanging…"
                : "Exchange & Save Token"}
            </Button>
          </div>
        </form>
      )}

      {devices.length > 0 && (
        <div className="mt-3 border-t border-line pt-3">
          <p className="mb-1.5 text-[12px] font-medium text-ink-2">
            Discovered Nest SDM devices
          </p>
          <ul className="grid gap-1.5">
            {devices.map((d) => (
              <li
                key={d.device_id}
                className="flex items-center justify-between gap-2 rounded-[5px] border border-line bg-surface px-2.5 py-1.5 text-[12px]"
              >
                <span className="min-w-0 truncate">
                  <strong className="text-ink">{d.display_name}</strong>{" "}
                  <code className="font-mono text-ink-3">{d.device_id}</code>
                </span>
                <CopyButton text={d.device_id} label="Copy ID" />
              </li>
            ))}
          </ul>
        </div>
      )}
    </Card>
  );
}

function DeleteSecretButton({
  secret,
  onDeleted,
}: {
  secret: SecretRecord;
  onDeleted: () => void;
}) {
  const [armed, setArmed] = useState(false);
  useEffect(() => {
    if (!armed) {
      return;
    }
    const timer = window.setTimeout(() => setArmed(false), DELETE_ARM_MS);
    return () => window.clearTimeout(timer);
  }, [armed]);

  const delMutation = useMutation({
    mutationFn: () =>
      unwrap(
        api.DELETE("/api/v1/secrets/{name}", {
          params: { path: { name: secret.name } },
        }),
      ),
    onSuccess: () => {
      toast({ tone: "ok", title: `Removed secret ${secret.name}` });
      onDeleted();
    },
    onError: (err) => {
      toast({
        tone: "fault",
        title: `Could not delete ${secret.name}`,
        body: errorMessage(err),
      });
    },
  });

  return (
    <Button
      size="xs"
      variant={armed ? "danger" : "subtle"}
      disabled={delMutation.isPending}
      onBlur={() => setArmed(false)}
      onClick={() => {
        if (!armed) {
          setArmed(true);
          return;
        }
        delMutation.mutate();
      }}
    >
      {armed ? "Confirm delete" : "Delete"}
    </Button>
  );
}

function SecretsVaultSection({
  secrets,
  onUpdated,
}: {
  secrets: SecretRecord[];
  onUpdated: () => void;
}) {
  const now = useNow(30_000);
  const [name, setName] = useState("");
  const [value, setValue] = useState("");
  const [description, setDescription] = useState("");

  const saveMutation = useMutation({
    mutationFn: () =>
      unwrap(
        api.PUT("/api/v1/secrets/{name}", {
          params: { path: { name: name.trim() } },
          body: {
            value,
            description: description.trim() === "" ? null : description.trim(),
            reload: true,
          },
        }),
      ),
    onSuccess: (res) => {
      setName("");
      setValue("");
      setDescription("");
      toast({
        tone: "ok",
        title: `Saved ${res.secret.name}`,
        body: "Stored in domusd.db and hot-reloaded drivers.",
      });
      onUpdated();
    },
    onError: (err) => {
      toast({
        tone: "fault",
        title: "Could not save secret",
        body: errorMessage(err),
      });
    },
  });

  return (
    <Card tone="bg" className="p-3.5">
      <div className="mb-3 flex items-start justify-between gap-2">
        <div className="flex items-center gap-2">
          <KeyRound className="size-4 text-ink-2" aria-hidden />
          <div>
            <h3 className="text-[13.5px] font-semibold text-ink">
              Driver Secrets Store
            </h3>
            <p className="text-[12px] text-ink-3">
              Write-only credentials stored in SQLite (
              <code className="font-mono">domusd.db</code>) so{" "}
              <code className="font-mono">domusd.toml</code> stays secret-free
              and Git-safe. Any <code className="font-mono">*_env</code> field
              resolves here first with instant hot-reload (e.g. Tuya local keys,
              ESPHome Noise PSKs, Home Assistant tokens).
            </p>
          </div>
        </div>
        <Badge tone="neutral">{secrets.length} stored</Badge>
      </div>

      <form
        onSubmit={(e) => {
          e.preventDefault();
          saveMutation.mutate();
        }}
        className="mb-3 grid gap-3 border-b border-line pb-3"
      >
        <div className="grid gap-3 sm:grid-cols-3">
          <Field label="Secret Key Name" htmlFor="secret-name">
            <Input
              id="secret-name"
              required
              className="font-mono"
              placeholder="DOMUSD_TUYA_PLUG_KEY"
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          </Field>
          <Field label="Secret Value" htmlFor="secret-value">
            <Input
              id="secret-value"
              type="password"
              required
              placeholder="Write-only value"
              value={value}
              onChange={(e) => setValue(e.target.value)}
            />
          </Field>
          <Field label="Note (optional)" htmlFor="secret-desc">
            <Input
              id="secret-desc"
              placeholder="e.g. Bathroom towel warmer local key"
              value={description}
              onChange={(e) => setDescription(e.target.value)}
            />
          </Field>
        </div>
        <div>
          <Button
            type="submit"
            variant="primary"
            size="sm"
            disabled={saveMutation.isPending}
          >
            {saveMutation.isPending ? "Saving…" : "Save Secret & Reload"}
          </Button>
        </div>
      </form>

      {secrets.length === 0 ? (
        <p className="text-[12.5px] text-ink-3">
          No secrets stored in SQLite yet (environment variables and mounted
          secret files continue to work automatically).
        </p>
      ) : (
        <ul className="divide-y divide-line rounded-[5px] border border-line bg-surface">
          {secrets.map((s) => (
            <li
              key={s.name}
              className="flex flex-wrap items-center justify-between gap-2 px-3 py-2 text-[12.5px]"
            >
              <div className="min-w-0">
                <div className="flex items-center gap-2">
                  <code className="font-mono font-medium text-ink">
                    {s.name}
                  </code>
                  <span
                    className="text-[11.5px] text-ink-3"
                    title={formatTimestamp(s.updated_at)}
                  >
                    updated {formatRelative(s.updated_at, now)}
                  </span>
                </div>
                {s.description !== "" && (
                  <p className="text-[12px] text-ink-3">{s.description}</p>
                )}
              </div>
              <div className="flex items-center gap-1.5">
                <Button
                  size="xs"
                  variant="subtle"
                  onClick={() => {
                    setName(s.name);
                    setDescription(s.description);
                  }}
                >
                  Rotate
                </Button>
                <DeleteSecretButton secret={s} onDeleted={onUpdated} />
              </div>
            </li>
          ))}
        </ul>
      )}
    </Card>
  );
}

export function IntegrationsPanel() {
  const qc = useQueryClient();
  const me = useQuery(authMeQuery);
  const isAdmin = me.data?.role === "admin";
  const secrets = useQuery({
    ...secretsQuery,
    enabled: isAdmin,
  });

  const refreshAll = () => {
    void qc.invalidateQueries({ queryKey: keys.secrets });
    void qc.invalidateQueries({ queryKey: keys.drivers });
    void qc.invalidateQueries({ queryKey: keys.discovery });
    void qc.invalidateQueries({ queryKey: keys.health });
  };

  if (me.isPending) {
    return <Loading label="Checking permissions…" />;
  }

  if (!isAdmin) {
    return (
      <div className="px-3 py-6 md:px-4">
        <Empty
          icon={<Lock className="size-5" aria-hidden />}
          title="Admin access required"
        >
          Pairing devices and managing driver credentials requires an admin
          account.
        </Empty>
      </div>
    );
  }

  if (secrets.isError) {
    return (
      <div className="px-3 py-3 md:px-4">
        <ErrorState
          error={secrets.error}
          title="Couldn't load driver secrets"
          onRetry={() => void secrets.refetch()}
        />
      </div>
    );
  }

  return (
    <div className="mx-auto grid max-w-4xl gap-4 px-3 py-4 md:px-4">
      <SmartHqSection onUpdated={refreshAll} />
      <AppleTvSection onUpdated={refreshAll} />
      <NestSdmSection onUpdated={refreshAll} />
      <SecretsVaultSection
        secrets={secrets.data?.secrets ?? []}
        onUpdated={refreshAll}
      />
    </div>
  );
}
