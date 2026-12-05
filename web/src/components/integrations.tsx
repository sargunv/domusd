import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import {
  ArrowRight,
  ChevronRight,
  ExternalLink,
  Flame,
  KeyRound,
  Lock,
  Plus,
  Radar,
  Thermometer,
  Tv,
  X,
} from "lucide-react";
import { Collapsible } from "radix-ui";
import { useEffect, useRef, useState, type FormEvent } from "react";

import {
  api,
  errorMessage,
  unwrap,
  type ConfiguredIntegration,
  type DiscoveredAppleTv,
  type NestDiscoveredDevice,
  type SecretRecord,
} from "../lib/api";
import {
  authMeQuery,
  integrationsStatusQuery,
  keys,
  secretsQuery,
} from "../lib/queries";
import { formatRelative, formatTimestamp, useNow } from "../lib/time";
import { toast } from "../lib/toast";
import { Badge } from "../ui/badge";
import { Button, buttonStyles } from "../ui/button";
import { Card } from "../ui/card";
import { cx } from "../ui/cx";
import { Dot, type DotTone } from "../ui/dot";
import { Field } from "../ui/field";
import { Input } from "../ui/input";
import { Select } from "../ui/select";
import { Empty, ErrorState, Loading } from "../ui/state";

const DELETE_ARM_MS = 4000;

type ActiveFlow =
  | {
      kind: "smarthq";
      region: string;
      reauth: boolean;
      hasSavedCredentials: boolean;
      openSeq: number;
    }
  | {
      kind: "apple_tv";
      targetId: string;
      host: string;
      reauth: boolean;
      openSeq: number;
    }
  | { kind: "nest_sdm"; projectId: string; reauth: boolean; openSeq: number };

const STATUS_META: Record<
  string,
  { tone: DotTone; label: string; rank: number; attention: boolean }
> = {
  auth_expired: {
    tone: "fault",
    label: "Sign-in expired",
    rank: 0,
    attention: true,
  },
  unreachable: {
    tone: "fault",
    label: "Unreachable",
    rank: 1,
    attention: true,
  },
  degraded: {
    tone: "warn",
    label: "Degraded",
    rank: 2,
    attention: true,
  },
  healthy: {
    tone: "ok",
    label: "Connected",
    rank: 3,
    attention: false,
  },
};

function statusMeta(status: string) {
  return (
    STATUS_META[status] ?? {
      tone: "off" as DotTone,
      label: "Connecting",
      rank: 4,
      attention: false,
    }
  );
}

function slugifyId(raw: string): string {
  const s = raw
    .toLowerCase()
    .replaceAll(/[^a-z0-9]+/g, "_")
    .replace(/^_+|_+$/g, "");
  return s === "" ? "apple_tv" : s;
}

function humanizeSlug(slug: string): string {
  return slug.replaceAll("_", " ").trim();
}

function IntegrationIcon({ kind }: { kind: string }) {
  switch (kind) {
    case "apple_tv":
      return <Tv className="size-4 shrink-0 text-ink-2" aria-hidden />;
    case "nest_sdm":
      return <Thermometer className="size-4 shrink-0 text-ink-2" aria-hidden />;
    case "smarthq":
      return <Flame className="size-4 shrink-0 text-ink-2" aria-hidden />;
    default:
      return <KeyRound className="size-4 shrink-0 text-ink-2" aria-hidden />;
  }
}

function flowKey(flow: ActiveFlow): string {
  switch (flow.kind) {
    case "apple_tv":
      return `apple_tv:${flow.reauth}:${flow.targetId}:${flow.host}:${flow.openSeq}`;
    case "nest_sdm":
      return `nest_sdm:${flow.reauth}:${flow.projectId}:${flow.openSeq}`;
    case "smarthq":
      return `smarthq:${flow.reauth}:${flow.region}:${flow.openSeq}`;
  }
}

function SmartHqFlow({
  initialRegion,
  reauth,
  hasSavedCredentials,
  onDone,
  onClose,
}: {
  initialRegion: string;
  reauth: boolean;
  hasSavedCredentials: boolean;
  onDone: () => void;
  onClose: () => void;
}) {
  const [useSaved, setUseSaved] = useState(reauth && hasSavedCredentials);
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [region, setRegion] = useState(initialRegion || "US");
  const [mfaSessionId, setMfaSessionId] = useState<string | null>(null);
  const [mfaMethod, setMfaMethod] = useState("email");
  const [mfaCode, setMfaCode] = useState("");

  const loginMutation = useMutation({
    mutationFn: () =>
      unwrap(
        api.POST("/api/v1/integrations/smarthq/login", {
          body: useSaved
            ? {
                use_saved_credentials: true,
                region,
                configure_bridge: true,
              }
            : {
                email: email.trim(),
                password,
                save_credentials: true,
                region,
                configure_bridge: true,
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
          title: "Verification code sent",
          body: `Check your ${res.method ?? "email"} for a SmartHQ code.`,
        });
      } else {
        setPassword("");
        toast({
          tone: "ok",
          title: "GE Profile / SmartHQ connected",
          body: "Credentials saved and drivers reloaded.",
        });
        onDone();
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
            configure_bridge: true,
          },
        }),
      ),
    onSuccess: () => {
      setMfaSessionId(null);
      setMfaCode("");
      setPassword("");
      toast({
        tone: "ok",
        title: "GE Profile / SmartHQ connected",
        body: "Credentials saved and drivers reloaded.",
      });
      onDone();
    },
    onError: (err) => {
      toast({
        tone: "fault",
        title: "Verification failed",
        body: errorMessage(err),
      });
    },
  });

  const submitIdleLabel = useSaved ? "Reconnect" : "Sign in";
  const submitLabel = loginMutation.isPending ? "Signing in…" : submitIdleLabel;

  return (
    <Card tone="bg" className="max-w-2xl p-3.5">
      <div className="mb-3 flex items-start justify-between gap-2">
        <div className="flex min-w-0 flex-1 items-start gap-2">
          <Flame className="mt-0.5 size-4 shrink-0 text-ink-2" aria-hidden />
          <div className="min-w-0">
            <h3 className="text-[13.5px] font-semibold text-ink">
              {reauth
                ? "Reconnect GE Profile / SmartHQ"
                : "Connect GE Profile / SmartHQ"}
            </h3>
            <p className="text-[12px] text-ink-3">
              Sign in with your SmartHQ account to connect GE Profile ovens and
              appliances.
            </p>
          </div>
        </div>
        <Button
          type="button"
          size="icon"
          variant="ghost"
          aria-label="Close"
          onClick={onClose}
        >
          <X className="size-3.5" aria-hidden />
        </Button>
      </div>

      {mfaSessionId === null ? (
        <form
          onSubmit={(e: FormEvent) => {
            e.preventDefault();
            loginMutation.mutate();
          }}
          className="grid gap-3"
        >
          {useSaved ? (
            <div className="flex flex-wrap items-center justify-between gap-2 rounded-[6px] border border-line bg-surface px-3 py-2 text-[12.5px] text-ink-2">
              <span>Using saved SmartHQ email &amp; password ({region}).</span>
              <button
                type="button"
                onClick={() => setUseSaved(false)}
                className="font-medium text-focus hover:underline"
              >
                Use different credentials
              </button>
            </div>
          ) : (
            <div className="grid gap-3 sm:grid-cols-3">
              <Field label="Email" htmlFor="shq-email">
                <Input
                  id="shq-email"
                  type="email"
                  required
                  autoFocus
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
                  showLabel={false}
                  className="h-8 w-full"
                  value={region}
                  onValueChange={setRegion}
                  options={[
                    { value: "US", label: "North America (US)" },
                    { value: "EU", label: "Europe (EU)" },
                  ]}
                />
              </Field>
            </div>
          )}
          <div className="flex flex-wrap items-center gap-2">
            <Button
              type="submit"
              variant="primary"
              size="sm"
              disabled={loginMutation.isPending}
            >
              {submitLabel}
            </Button>
            {!useSaved && hasSavedCredentials && (
              <Button
                type="button"
                variant="ghost"
                size="sm"
                onClick={() => setUseSaved(true)}
              >
                Use saved credentials
              </Button>
            )}
            <Button type="button" variant="subtle" size="sm" onClick={onClose}>
              Cancel
            </Button>
          </div>
        </form>
      ) : (
        <form
          onSubmit={(e: FormEvent) => {
            e.preventDefault();
            mfaMutation.mutate();
          }}
          className="grid gap-3"
        >
          <p className="text-[12.5px] text-ink-2">
            Enter the verification code SmartHQ sent to your{" "}
            <strong className="font-semibold text-ink">{mfaMethod}</strong>.
          </p>
          <div className="flex flex-wrap items-end gap-2">
            <Field label="Verification code" htmlFor="shq-mfa" className="w-44">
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
              {mfaMutation.isPending ? "Verifying…" : "Verify & connect"}
            </Button>
            <Button
              type="button"
              variant="subtle"
              size="sm"
              onClick={() => setMfaSessionId(null)}
            >
              Back
            </Button>
          </div>
        </form>
      )}
    </Card>
  );
}

function AppleTvFlow({
  initialTargetId,
  initialHost,
  reauth,
  onRefresh,
  onDone,
  onClose,
}: {
  initialTargetId: string;
  initialHost: string;
  reauth: boolean;
  onRefresh: () => void;
  onDone: () => void;
  onClose: () => void;
}) {
  const [discovered, setDiscovered] = useState<DiscoveredAppleTv[]>([]);
  const [targetId, setTargetId] = useState(initialTargetId);
  const [host, setHost] = useState(initialHost);
  const [protocol, setProtocol] = useState<"companion" | "airplay">(
    "companion",
  );
  const [sessionId, setSessionId] = useState<string | null>(null);
  const [pin, setPin] = useState("");
  const [pairedSteps, setPairedSteps] = useState<string[]>([]);

  const normalizedId = slugifyId(targetId);
  const secretName = `DOMUSD_ATV_${normalizedId.toUpperCase()}_${protocol.toUpperCase()}_CREDS`;

  const scanMutation = useMutation({
    mutationFn: () => unwrap(api.GET("/api/v1/integrations/apple-tv/discover")),
    onSuccess: (res) => {
      const onlyAtv = res.devices.filter(
        (d) =>
          (d.model ?? "").toLowerCase().includes("appletv") ||
          d.companion_port !== null,
      );
      setDiscovered(onlyAtv.length > 0 ? onlyAtv : res.devices);
    },
    onError: (err) => {
      toast({
        tone: "fault",
        title: "Network scan failed",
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
            port: protocol === "airplay" ? 7000 : null,
          },
        }),
      ),
    onSuccess: (res) => {
      setSessionId(res.session_id);
      setPin("");
      toast({
        tone: "info",
        title: "Check your TV screen",
        body: "Enter the 4-digit PIN displayed on your Apple TV.",
      });
    },
    onError: (err) => {
      toast({
        tone: "fault",
        title: "Couldn't start pairing",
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
            client_name: "domusd",
            target_id: normalizedId,
            host: host.trim(),
            configure_bridge: true,
          },
        }),
      ),
    onSuccess: (res) => {
      setSessionId(null);
      setPin("");
      const nextPaired = [...pairedSteps, res.protocol];
      setPairedSteps(nextPaired);
      toast({
        tone: "ok",
        title:
          res.protocol === "companion"
            ? "Remote & power paired"
            : "Now Playing paired",
        body:
          res.protocol === "companion" && !nextPaired.includes("airplay")
            ? "Next, pair Now Playing (AirPlay 2) so domusd can show what's playing."
            : "Apple TV connected and reloaded.",
      });
      if (res.protocol === "companion" && !nextPaired.includes("airplay")) {
        onRefresh();
        setProtocol("airplay");
      } else {
        onDone();
      }
    },
    onError: (err) => {
      toast({
        tone: "fault",
        title: "PIN verification failed",
        body: errorMessage(err),
      });
    },
  });

  return (
    <Card tone="bg" className="max-w-2xl p-3.5">
      <div className="mb-3 flex items-start justify-between gap-2">
        <div className="flex min-w-0 flex-1 items-start gap-2">
          <Tv className="mt-0.5 size-4 shrink-0 text-ink-2" aria-hidden />
          <div className="min-w-0">
            <h3 className="text-[13.5px] font-semibold text-ink">
              {reauth
                ? `Re-pair Apple TV (${humanizeSlug(targetId)})`
                : "Pair an Apple TV"}
            </h3>
            <p className="text-[12px] text-ink-3">
              Apple TV uses two quick PIN pairings: one for remote & power, and
              one for Now Playing status.
            </p>
          </div>
        </div>
        <div className="flex shrink-0 items-center gap-1.5 pointer-coarse:gap-2.5">
          <Button
            type="button"
            size="xs"
            variant="subtle"
            disabled={scanMutation.isPending}
            onClick={() => scanMutation.mutate()}
          >
            <Radar className="size-3.5" aria-hidden />
            {scanMutation.isPending ? "Scanning…" : "Scan network"}
          </Button>
          <Button
            type="button"
            size="icon"
            variant="ghost"
            aria-label="Close"
            onClick={onClose}
          >
            <X className="size-3.5" aria-hidden />
          </Button>
        </div>
      </div>

      {discovered.length > 0 && (
        <div className="mb-3 flex flex-wrap gap-1.5">
          {discovered.map((d) => {
            const addr = d.ip ?? d.host;
            const selected = host.trim() === addr;
            return (
              <button
                key={`${d.host}-${d.ip ?? ""}`}
                type="button"
                aria-pressed={selected}
                onClick={() => {
                  setHost(addr);
                  if (!reauth) {
                    setTargetId(slugifyId(d.name));
                  }
                }}
                className={cx(
                  "inline-flex min-h-8 items-center gap-1.5 rounded-[5px] border px-2.5 py-1 text-left text-[12px] transition-colors pointer-coarse:min-h-9",
                  selected
                    ? "border-ink/60 bg-subtle text-ink"
                    : "border-line bg-surface text-ink hover:border-line-strong",
                )}
              >
                <span className="font-medium">{d.name}</span>
                <span className="font-mono text-ink-3">{addr}</span>
              </button>
            );
          })}
        </div>
      )}

      {sessionId === null ? (
        <form
          onSubmit={(e: FormEvent) => {
            e.preventDefault();
            startMutation.mutate();
          }}
          className="grid gap-3"
        >
          <div className="grid gap-3 sm:grid-cols-3">
            <Field label="Room or name" htmlFor="atv-id">
              <Input
                id="atv-id"
                required
                autoFocus={!reauth}
                disabled={reauth}
                placeholder="e.g. Living room"
                value={targetId}
                onChange={(e) => setTargetId(e.target.value)}
              />
            </Field>
            <Field label="IP address" htmlFor="atv-host">
              <Input
                id="atv-host"
                required
                autoFocus={reauth}
                className="font-mono"
                placeholder="192.168.1.50"
                value={host}
                onChange={(e) => setHost(e.target.value)}
              />
            </Field>
            <Field label="Capability to pair">
              <Select
                label="Capability to pair"
                showLabel={false}
                className="h-8 w-full"
                value={protocol}
                onValueChange={(val) =>
                  setProtocol(val === "airplay" ? "airplay" : "companion")
                }
                options={[
                  { value: "companion", label: "Remote & power" },
                  { value: "airplay", label: "Now Playing & playback" },
                ]}
              />
            </Field>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <Button
              type="submit"
              variant="primary"
              size="sm"
              disabled={startMutation.isPending}
            >
              {startMutation.isPending ? "Connecting…" : "Show PIN on TV"}
            </Button>
            <Button type="button" variant="subtle" size="sm" onClick={onClose}>
              Cancel
            </Button>
          </div>
        </form>
      ) : (
        <form
          onSubmit={(e: FormEvent) => {
            e.preventDefault();
            finishMutation.mutate();
          }}
          className="flex flex-wrap items-end gap-2"
        >
          <Field label="4-digit PIN on TV" htmlFor="atv-pin" className="w-40">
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
          <Button
            type="submit"
            variant="primary"
            size="sm"
            disabled={finishMutation.isPending}
          >
            {finishMutation.isPending ? "Pairing…" : "Finish pairing"}
          </Button>
          <Button
            type="button"
            variant="subtle"
            size="sm"
            onClick={() => setSessionId(null)}
          >
            Back
          </Button>
        </form>
      )}
    </Card>
  );
}

function NestSdmFlow({
  initialProjectId,
  reauth,
  onRefresh,
  onDone,
  onClose,
}: {
  initialProjectId: string;
  reauth: boolean;
  onRefresh: () => void;
  onDone: () => void;
  onClose: () => void;
}) {
  const [projectId, setProjectId] = useState(initialProjectId);
  const [clientId, setClientId] = useState("");
  const [clientSecret, setClientSecret] = useState("");
  const [redirectUri, setRedirectUri] = useState("https://www.google.com");
  const [authorizeUrl, setAuthorizeUrl] = useState<string | null>(null);
  const [codeOrUrl, setCodeOrUrl] = useState("");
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
    },
    onError: (err) => {
      toast({
        tone: "fault",
        title: "Couldn't generate Google sign-in link",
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
            configure_bridge: true,
          },
        }),
      ),
    onSuccess: (res) => {
      setCodeOrUrl("");
      setAuthorizeUrl(null);
      setDevices(res.devices);
      onRefresh();
      const count = res.devices.length;
      toast({
        tone: "ok",
        title: "Google Nest connected",
        body: `Found ${count} ${count === 1 ? "thermostat" : "thermostats"} and reloaded.`,
      });
      if (count === 0) {
        onDone();
      }
    },
    onError: (err) => {
      toast({
        tone: "fault",
        title: "Google authorization failed",
        body: errorMessage(err),
      });
    },
  });

  return (
    <Card tone="bg" className="max-w-2xl p-3.5">
      <div className="mb-3 flex items-start justify-between gap-2">
        <div className="flex min-w-0 flex-1 items-start gap-2">
          <Thermometer
            className="mt-0.5 size-4 shrink-0 text-ink-2"
            aria-hidden
          />
          <div className="min-w-0">
            <h3 className="text-[13.5px] font-semibold text-ink">
              {reauth ? "Reconnect Google Nest" : "Connect Google Nest"}
            </h3>
            <p className="text-[12px] text-ink-3">
              Uses Google Smart Device Management. Keep your Google Cloud OAuth
              consent screen in <strong>In Production</strong> so sign-in
              doesn't expire every 7 days.
            </p>
          </div>
        </div>
        <Button
          type="button"
          size="icon"
          variant="ghost"
          aria-label="Close"
          onClick={onClose}
        >
          <X className="size-3.5" aria-hidden />
        </Button>
      </div>

      <form
        onSubmit={(e: FormEvent) => {
          e.preventDefault();
          authMutation.mutate();
        }}
        className="grid gap-3"
      >
        <div className="grid gap-3 sm:grid-cols-2">
          <Field label="Device Access project ID" htmlFor="nest-project">
            <Input
              id="nest-project"
              required
              autoFocus={!reauth}
              className="font-mono"
              placeholder="xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx"
              value={projectId}
              onChange={(e) => setProjectId(e.target.value)}
            />
          </Field>
          <Field label="Redirect URI" htmlFor="nest-redirect">
            <Input
              id="nest-redirect"
              required
              autoFocus={reauth}
              className="font-mono"
              value={redirectUri}
              onChange={(e) => setRedirectUri(e.target.value)}
            />
          </Field>
        </div>
        <div className="grid gap-3 sm:grid-cols-2">
          <Field
            label="Google OAuth client ID"
            htmlFor="nest-cid"
            hint={reauth ? "Leave blank to keep existing" : undefined}
          >
            <Input
              id="nest-cid"
              className="font-mono"
              value={clientId}
              onChange={(e) => setClientId(e.target.value)}
            />
          </Field>
          <Field
            label="Google OAuth client secret"
            htmlFor="nest-csec"
            hint={reauth ? "Leave blank to keep existing" : undefined}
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
              : "1. Generate Google sign-in link"}
          </Button>
          {authorizeUrl !== null && (
            <a
              href={authorizeUrl}
              target="_blank"
              rel="noreferrer"
              className={buttonStyles({ variant: "primary", size: "sm" })}
            >
              Open Google sign-in
              <ExternalLink className="size-3.5" aria-hidden />
            </a>
          )}
          <Button type="button" variant="ghost" size="sm" onClick={onClose}>
            Cancel
          </Button>
        </div>
      </form>

      {authorizeUrl !== null && (
        <form
          onSubmit={(e: FormEvent) => {
            e.preventDefault();
            exchangeMutation.mutate();
          }}
          className="mt-3 flex flex-wrap items-end gap-2 border-t border-line pt-3"
        >
          <Field
            label="2. Paste the redirected URL after approving"
            htmlFor="nest-code"
            className="min-w-64 flex-1"
          >
            <Input
              id="nest-code"
              required
              autoFocus
              className="font-mono"
              placeholder="https://www.google.com/?code=..."
              value={codeOrUrl}
              onChange={(e) => setCodeOrUrl(e.target.value)}
            />
          </Field>
          <Button
            type="submit"
            variant="primary"
            size="sm"
            disabled={exchangeMutation.isPending}
          >
            {exchangeMutation.isPending ? "Connecting…" : "Finish"}
          </Button>
        </form>
      )}

      {devices.length > 0 && (
        <div className="mt-3 grid gap-2 border-t border-line pt-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <p className="text-[12.5px] font-medium text-ink">
              Connected {devices.length}{" "}
              {devices.length === 1 ? "thermostat" : "thermostats"}
            </p>
            <div className="flex items-center gap-2">
              <Link
                to="/system"
                search={{ tab: "discovery" }}
                className={buttonStyles({ variant: "primary", size: "xs" })}
              >
                Open Discovery
                <ArrowRight className="size-3.5" aria-hidden />
              </Link>
              <Button size="xs" variant="subtle" onClick={onDone}>
                Done
              </Button>
            </div>
          </div>
          <ul className="flex flex-wrap gap-1.5">
            {devices.map((d) => (
              <li key={d.device_id}>
                <Badge>{d.display_name}</Badge>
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
      toast({ tone: "ok", title: `Removed ${secret.name}` });
      onDeleted();
    },
    onError: (err) => {
      toast({
        tone: "fault",
        title: `Couldn't delete ${secret.name}`,
        body: errorMessage(err),
      });
    },
  });

  return (
    <Button
      size="xs"
      variant={armed ? "danger" : "subtle"}
      aria-live="polite"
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

function managedByIntegration(secretName: string): string | null {
  if (secretName.startsWith("DOMUSD_SMARTHQ_")) {
    return "Managed by SmartHQ";
  }
  if (secretName.startsWith("DOMUSD_NEST_")) {
    return "Managed by Google Nest";
  }
  if (secretName.startsWith("DOMUSD_ATV_")) {
    return "Managed by Apple TV";
  }
  return null;
}

function AdvancedSecretsDrawer({
  secrets,
  isPending,
  isError,
  error,
  onRetry,
  onUpdated,
}: {
  secrets: SecretRecord[];
  isPending: boolean;
  isError: boolean;
  error: unknown;
  onRetry: () => void;
  onUpdated: () => void;
}) {
  const now = useNow(30_000);
  const [open, setOpen] = useState(false);
  const [name, setName] = useState("");
  const [value, setValue] = useState("");
  const [description, setDescription] = useState("");
  const valueInputRef = useRef<HTMLInputElement>(null);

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
        body: "Drivers reloaded with the updated credential.",
      });
      onUpdated();
    },
    onError: (err) => {
      toast({
        tone: "fault",
        title: "Couldn't save credential",
        body: errorMessage(err),
      });
    },
  });

  const countLabel = isPending || isError ? "" : ` (${secrets.length})`;

  return (
    <section aria-labelledby="custom-credentials-title">
      <Collapsible.Root
        open={open}
        onOpenChange={setOpen}
        className="group/secrets"
      >
        <Collapsible.Trigger
          id="custom-credentials-title"
          className="flex min-h-11 w-full flex-col justify-center gap-0.5 px-3 py-2 text-left hover:bg-subtle/60 sm:flex-row sm:items-center sm:justify-between sm:gap-4 md:px-4"
        >
          <span className="inline-flex items-center gap-1.5 text-[13px] font-semibold text-ink-2">
            <ChevronRight
              className="size-3.5 shrink-0 text-ink-3 transition-transform duration-150 group-data-[state=open]/secrets:rotate-90 motion-reduce:transition-none"
              aria-hidden
            />
            Advanced: stored credentials{countLabel}
          </span>
          <span className="pl-5 text-[12px] text-ink-3 sm:pl-0">
            Integration tokens plus manual keys for Tuya, ESPHome, MQTT, or Home
            Assistant
          </span>
        </Collapsible.Trigger>

        <Collapsible.Content className="disclose">
          <div className="border-t border-line px-3 py-3.5 md:px-4">
            <div className="grid max-w-2xl gap-3">
              <Card tone="bg" className="p-3.5">
                <form
                  onSubmit={(e: FormEvent) => {
                    e.preventDefault();
                    saveMutation.mutate();
                  }}
                  className="grid gap-3"
                >
                  <div className="grid gap-3 sm:grid-cols-3">
                    <Field label="Key name" htmlFor="secret-name">
                      <Input
                        id="secret-name"
                        required
                        className="font-mono"
                        placeholder="DOMUSD_TUYA_PLUG_KEY"
                        value={name}
                        onChange={(e) => setName(e.target.value)}
                      />
                    </Field>
                    <Field label="Value" htmlFor="secret-value">
                      <Input
                        ref={valueInputRef}
                        id="secret-value"
                        type="password"
                        required
                        placeholder="Write-only secret"
                        value={value}
                        onChange={(e) => setValue(e.target.value)}
                      />
                    </Field>
                    <Field label="Label (optional)" htmlFor="secret-desc">
                      <Input
                        id="secret-desc"
                        placeholder="e.g. Bathroom towel warmer key"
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
                      {saveMutation.isPending ? "Saving…" : "Save & reload"}
                    </Button>
                  </div>
                </form>
              </Card>

              {isPending && <Loading rows={2} label="Loading credentials" />}
              {isError && (
                <ErrorState
                  error={error}
                  title="Couldn't load stored credentials"
                  onRetry={onRetry}
                />
              )}
              {!isPending && !isError && secrets.length === 0 && (
                <p className="text-[12.5px] text-ink-3">
                  No credentials stored here yet.
                </p>
              )}
              {!isPending && !isError && secrets.length > 0 && (
                <ul className="divide-y divide-line rounded-[6px] border border-line bg-surface">
                  {secrets.map((s) => {
                    const managedBy = managedByIntegration(s.name);
                    return (
                      <li
                        key={s.name}
                        className="flex flex-wrap items-center justify-between gap-2 px-3 py-2 text-[12px]"
                      >
                        <div className="min-w-0">
                          <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5">
                            <code className="font-mono font-medium text-ink">
                              {s.name}
                            </code>
                            {managedBy !== null && (
                              <Badge tone="steel">{managedBy}</Badge>
                            )}
                            <span
                              className="text-[11.5px] text-ink-3"
                              title={formatTimestamp(s.updated_at)}
                            >
                              updated {formatRelative(s.updated_at, now)}
                            </span>
                          </div>
                          {s.description !== "" && (
                            <p className="text-ink-3">{s.description}</p>
                          )}
                        </div>
                        <div className="flex items-center gap-1.5 pointer-coarse:gap-2">
                          <Button
                            size="xs"
                            variant="subtle"
                            onClick={() => {
                              setName(s.name);
                              setDescription(s.description);
                              window.requestAnimationFrame(() => {
                                valueInputRef.current?.scrollIntoView({
                                  behavior: "smooth",
                                  block: "center",
                                });
                                valueInputRef.current?.focus();
                              });
                            }}
                          >
                            Rotate
                          </Button>
                          <DeleteSecretButton
                            secret={s}
                            onDeleted={onUpdated}
                          />
                        </div>
                      </li>
                    );
                  })}
                </ul>
              )}
            </div>
          </div>
        </Collapsible.Content>
      </Collapsible.Root>
    </section>
  );
}

/** Paired integrations, interactive setup wizards, and custom credentials. */
export function IntegrationsPanel() {
  const qc = useQueryClient();
  const me = useQuery(authMeQuery);
  const isAdmin = me.data?.role === "admin";
  const status = useQuery({
    ...integrationsStatusQuery,
    enabled: isAdmin,
  });
  const secrets = useQuery({
    ...secretsQuery,
    enabled: isAdmin,
  });

  const [activeFlow, setActiveFlow] = useState<ActiveFlow | null>(null);
  const [justConnected, setJustConnected] = useState(false);
  const openSeqRef = useRef(0);
  const flowAnchorRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (activeFlow !== null) {
      flowAnchorRef.current?.scrollIntoView({
        behavior: "smooth",
        block: "nearest",
      });
    }
  }, [activeFlow]);

  const refreshAll = () => {
    void qc.invalidateQueries({ queryKey: keys.integrationsStatus });
    void qc.invalidateQueries({ queryKey: keys.secrets });
    void qc.invalidateQueries({ queryKey: keys.drivers });
    void qc.invalidateQueries({ queryKey: keys.discovery });
    void qc.invalidateQueries({ queryKey: keys.health });
  };

  if (me.isPending) {
    return (
      <Loading rows={3} className="p-3 md:p-4" label="Checking permissions…" />
    );
  }

  if (me.isError) {
    return (
      <div className="p-3 md:p-4">
        <ErrorState
          error={me.error}
          title="Couldn't check account permissions"
          onRetry={() => void me.refetch()}
        />
      </div>
    );
  }

  if (!isAdmin) {
    return (
      <div className="px-3 py-6 md:px-4">
        <Empty
          icon={<Lock className="size-5" aria-hidden />}
          title="Admin access required"
        >
          Pairing devices and managing account connections requires an admin
          account.
        </Empty>
      </div>
    );
  }

  if (status.isError) {
    return (
      <div className="p-3 md:p-4">
        <ErrorState
          error={status.error}
          title="Couldn't load integrations"
          onRetry={() => void status.refetch()}
        />
      </div>
    );
  }

  const configured: ConfiguredIntegration[] = [
    ...(status.data?.configured ?? []),
  ].sort(
    (a, b) =>
      statusMeta(a.status).rank - statusMeta(b.status).rank ||
      a.name.localeCompare(b.name),
  );
  const attentionCount = configured.filter(
    (item) => statusMeta(item.status).attention,
  ).length;
  const hasNest = configured.some((c) => c.kind === "nest_sdm");
  const hasSmartHq = configured.some((c) => c.kind === "smarthq");

  const nextSeq = () => ++openSeqRef.current;

  const openReconnect = (item: ConfiguredIntegration) => {
    const openSeq = nextSeq();
    if (item.kind === "apple_tv") {
      setActiveFlow({
        kind: "apple_tv",
        targetId: item.target_id ?? "",
        host: item.host ?? "",
        reauth: true,
        openSeq,
      });
    } else if (item.kind === "nest_sdm") {
      setActiveFlow({
        kind: "nest_sdm",
        projectId: item.project_id ?? "",
        reauth: true,
        openSeq,
      });
    } else if (item.kind === "smarthq") {
      setActiveFlow({
        kind: "smarthq",
        region: item.region ?? "US",
        reauth: true,
        hasSavedCredentials: item.has_saved_credentials === true,
        openSeq,
      });
    }
  };

  const handleDone = () => {
    setActiveFlow(null);
    setJustConnected(true);
    refreshAll();
  };

  return (
    <>
      {justConnected && (
        <div
          role="status"
          className="flex flex-wrap items-center justify-between gap-2 border-b border-line bg-bg px-3 py-2.5 md:px-4"
        >
          <p className="text-[13px] text-ink-2">
            Integration connected. Newly found devices appear in{" "}
            <strong className="font-semibold text-ink">Discovery</strong> so you
            can add them to a room.
          </p>
          <div className="flex items-center gap-2">
            <Link
              to="/system"
              search={{ tab: "discovery" }}
              className={buttonStyles({ variant: "primary", size: "xs" })}
            >
              Open Discovery
              <ArrowRight className="size-3.5" aria-hidden />
            </Link>
            <Button
              size="xs"
              variant="ghost"
              onClick={() => setJustConnected(false)}
            >
              Dismiss
            </Button>
          </div>
        </div>
      )}

      {/* 1. Connected integrations */}
      <section
        aria-labelledby="integrations-connected-title"
        className="border-b border-line"
      >
        <div className="flex h-10 items-center justify-between gap-3 px-3 md:px-4">
          <h2
            id="integrations-connected-title"
            className="text-[13px] font-semibold text-ink"
          >
            Connected
          </h2>
          {status.isSuccess && configured.length > 0 && (
            <span className="flex items-center gap-1.5 text-[12px] text-ink-2">
              <Dot tone={attentionCount > 0 ? "warn" : "ok"} size="sm" />
              {attentionCount > 0
                ? `${attentionCount} ${attentionCount === 1 ? "needs" : "need"} attention`
                : "All connected"}
            </span>
          )}
        </div>

        {status.isPending && (
          <Loading
            rows={3}
            className="px-3 pb-3 md:px-4"
            label="Loading integrations…"
          />
        )}
        {status.isSuccess && configured.length === 0 && (
          <div className="px-3 pb-4 md:px-4">
            <Empty title="No paired integrations yet">
              Pair an Apple TV or connect a cloud account below to get started.
            </Empty>
          </div>
        )}
        {status.isSuccess && configured.length > 0 && (
          <ul className="divide-y divide-line border-t border-line bg-surface">
            {configured.map((item) => {
              const meta = statusMeta(item.status);
              const detail = item.message ?? item.summary;
              return (
                <li
                  key={item.id}
                  className="grid gap-x-4 gap-y-2 px-3 py-2.5 md:grid-cols-[minmax(13rem,17rem)_minmax(0,1fr)_auto] md:items-center md:px-4"
                >
                  <div className="flex min-w-0 items-center gap-2.5">
                    <IntegrationIcon kind={item.kind} />
                    <span className="min-w-0 truncate text-[13.5px] font-medium text-ink">
                      {item.name}
                    </span>
                  </div>
                  <div className="flex min-w-0 flex-wrap items-baseline gap-x-2.5 gap-y-0.5 text-[13px]">
                    <span
                      className={cx(
                        "inline-flex shrink-0 items-center gap-1.5",
                        item.status === "healthy"
                          ? "text-ink-2"
                          : "font-medium text-ink",
                      )}
                    >
                      {item.status === "auth_expired" ? (
                        <KeyRound className="size-3.5 text-fault" aria-hidden />
                      ) : (
                        <Dot
                          tone={meta.tone}
                          size="sm"
                          pulse={meta.attention}
                        />
                      )}
                      {meta.label}
                    </span>
                    {detail !== "" && (
                      <span className="min-w-0 text-[12.5px] break-words text-ink-2">
                        {detail}
                      </span>
                    )}
                  </div>
                  <div className="flex items-center md:justify-end">
                    <Button
                      size="xs"
                      variant={meta.attention ? "primary" : "subtle"}
                      onClick={() => openReconnect(item)}
                    >
                      {item.kind === "apple_tv" ? "Re-pair" : "Reconnect"}
                    </Button>
                  </div>
                </li>
              );
            })}
          </ul>
        )}
      </section>

      {/* Active setup / re-auth wizard */}
      {activeFlow !== null && (
        <div
          ref={flowAnchorRef}
          className="border-b border-line bg-surface px-3 py-3.5 md:px-4"
        >
          {activeFlow.kind === "smarthq" && (
            <SmartHqFlow
              key={flowKey(activeFlow)}
              initialRegion={activeFlow.region}
              reauth={activeFlow.reauth}
              hasSavedCredentials={activeFlow.hasSavedCredentials}
              onDone={handleDone}
              onClose={() => setActiveFlow(null)}
            />
          )}
          {activeFlow.kind === "apple_tv" && (
            <AppleTvFlow
              key={flowKey(activeFlow)}
              initialTargetId={activeFlow.targetId}
              initialHost={activeFlow.host}
              reauth={activeFlow.reauth}
              onRefresh={refreshAll}
              onDone={handleDone}
              onClose={() => setActiveFlow(null)}
            />
          )}
          {activeFlow.kind === "nest_sdm" && (
            <NestSdmFlow
              key={flowKey(activeFlow)}
              initialProjectId={activeFlow.projectId}
              reauth={activeFlow.reauth}
              onRefresh={refreshAll}
              onDone={handleDone}
              onClose={() => setActiveFlow(null)}
            />
          )}
        </div>
      )}

      {/* 2. Add an integration */}
      <section
        aria-labelledby="integrations-add-title"
        className="border-b border-line"
      >
        <div className="flex h-10 items-center justify-between gap-3 px-3 md:px-4">
          <h2
            id="integrations-add-title"
            className="text-[13px] font-semibold text-ink"
          >
            Add an integration
          </h2>
          <Link
            to="/system"
            search={{ tab: "discovery" }}
            className="text-[12px] text-ink-3 hover:text-ink"
          >
            Adopt discovered devices in Discovery
          </Link>
        </div>

        <ul className="divide-y divide-line border-t border-line bg-surface">
          <li className="flex flex-wrap items-center justify-between gap-3 px-3 py-2.5 md:px-4">
            <div className="flex min-w-0 items-start gap-2.5">
              <Tv className="mt-0.5 size-4 shrink-0 text-ink-2" aria-hidden />
              <div className="min-w-0">
                <p className="text-[13.5px] font-medium text-ink">Apple TV</p>
                <p className="text-[12.5px] text-ink-3">
                  Pair an Apple TV on your local network using an on-screen PIN.
                </p>
              </div>
            </div>
            <Button
              size="xs"
              variant="subtle"
              onClick={() =>
                setActiveFlow({
                  kind: "apple_tv",
                  targetId: "",
                  host: "",
                  reauth: false,
                  openSeq: nextSeq(),
                })
              }
            >
              <Plus className="size-3.5" aria-hidden />
              Pair Apple TV
            </Button>
          </li>

          {!hasSmartHq && (
            <li className="flex flex-wrap items-center justify-between gap-3 px-3 py-2.5 md:px-4">
              <div className="flex min-w-0 items-start gap-2.5">
                <Flame
                  className="mt-0.5 size-4 shrink-0 text-ink-2"
                  aria-hidden
                />
                <div className="min-w-0">
                  <p className="text-[13.5px] font-medium text-ink">
                    GE Profile / SmartHQ
                  </p>
                  <p className="text-[12.5px] text-ink-3">
                    Connect GE Profile ovens and appliances with your SmartHQ
                    account.
                  </p>
                </div>
              </div>
              <Button
                size="xs"
                variant="subtle"
                onClick={() =>
                  setActiveFlow({
                    kind: "smarthq",
                    region: "US",
                    reauth: false,
                    hasSavedCredentials: false,
                    openSeq: nextSeq(),
                  })
                }
              >
                <Plus className="size-3.5" aria-hidden />
                Connect
              </Button>
            </li>
          )}

          {!hasNest && (
            <li className="flex flex-wrap items-center justify-between gap-3 px-3 py-2.5 md:px-4">
              <div className="flex min-w-0 items-start gap-2.5">
                <Thermometer
                  className="mt-0.5 size-4 shrink-0 text-ink-2"
                  aria-hidden
                />
                <div className="min-w-0">
                  <p className="text-[13.5px] font-medium text-ink">
                    Google Nest
                  </p>
                  <p className="text-[12.5px] text-ink-3">
                    Connect Nest thermostats via Google Smart Device Management.
                  </p>
                </div>
              </div>
              <Button
                size="xs"
                variant="subtle"
                onClick={() =>
                  setActiveFlow({
                    kind: "nest_sdm",
                    projectId: "",
                    reauth: false,
                    openSeq: nextSeq(),
                  })
                }
              >
                <Plus className="size-3.5" aria-hidden />
                Connect
              </Button>
            </li>
          )}
        </ul>

        <p className="border-t border-line px-3 py-2 text-[12px] text-ink-3 md:px-4">
          Local LAN bridges like LIFX, Sonos, Lutron Caséta, Tuya, ESPHome, and
          Home Assistant are configured in{" "}
          <Link
            to="/config"
            search={{ file: "domusd.toml" }}
            className="font-mono text-ink-2 underline decoration-line-strong underline-offset-2 hover:text-ink"
          >
            domusd.toml
          </Link>
          .
        </p>
      </section>

      {/* 3. Collapsible advanced credential vault */}
      <AdvancedSecretsDrawer
        secrets={secrets.data?.secrets ?? []}
        isPending={secrets.isPending}
        isError={secrets.isError}
        error={secrets.error}
        onRetry={() => void secrets.refetch()}
        onUpdated={refreshAll}
      />
    </>
  );
}
