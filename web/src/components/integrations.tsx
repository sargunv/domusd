import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import {
  ArrowRight,
  ChevronDown,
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
import { useEffect, useState, type FormEvent } from "react";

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
import { CopyButton } from "../ui/copy";
import { Dot, type DotTone } from "../ui/dot";
import { Field } from "../ui/field";
import { Input } from "../ui/input";
import { Select } from "../ui/select";
import { Empty, ErrorState, Loading } from "../ui/state";

const DELETE_ARM_MS = 4000;

type ActiveFlow =
  | { kind: "smarthq"; region: string; reauth: boolean }
  | { kind: "apple_tv"; targetId: string; host: string; reauth: boolean }
  | { kind: "nest_sdm"; projectId: string; reauth: boolean };

function slugifyId(raw: string): string {
  const s = raw
    .toLowerCase()
    .replaceAll(/[^a-z0-9]+/g, "_")
    .replace(/^_+|_+$/g, "");
  return s === "" ? "apple_tv" : s;
}

function statusMeta(status: string): { tone: DotTone; label: string } {
  switch (status) {
    case "healthy":
      return { tone: "ok", label: "Connected" };
    case "auth_expired":
      return { tone: "fault", label: "Sign-in expired" };
    case "unreachable":
      return { tone: "fault", label: "Unreachable" };
    case "degraded":
      return { tone: "warn", label: "Needs attention" };
    default:
      return { tone: "off", label: "Connecting" };
  }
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

function SmartHqFlow({
  initialRegion,
  reauth,
  onDone,
  onClose,
}: {
  initialRegion: string;
  reauth: boolean;
  onDone: () => void;
  onClose: () => void;
}) {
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
          body: {
            email: email.trim(),
            password,
            region,
            configure_bridge: true,
            read_only: false,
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
          body: "Your appliances will appear in Discovery shortly.",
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
            read_only: false,
          },
        }),
      ),
    onSuccess: () => {
      setPassword("");
      setMfaCode("");
      setMfaSessionId(null);
      toast({
        tone: "ok",
        title: "GE Profile / SmartHQ connected",
        body: "Your appliances will appear in Discovery shortly.",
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

  return (
    <Card tone="bg" className="p-3.5">
      <div className="mb-3 flex items-start justify-between gap-2">
        <div className="flex items-center gap-2">
          <Flame className="size-4 text-ink-2" aria-hidden />
          <div>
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
          size="xs"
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
                value={region}
                onValueChange={setRegion}
                options={[
                  { value: "US", label: "North America (US)" },
                  { value: "EU", label: "Europe (EU)" },
                ]}
              />
            </Field>
          </div>
          <div className="flex items-center gap-2">
            <Button
              type="submit"
              variant="primary"
              size="sm"
              disabled={loginMutation.isPending}
            >
              {loginMutation.isPending ? "Signing in…" : "Sign in"}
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
              {mfaMutation.isPending ? "Verifying…" : "Verify & Connect"}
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
  onDone,
  onClose,
}: {
  initialTargetId: string;
  initialHost: string;
  reauth: boolean;
  onDone: () => void;
  onClose: () => void;
}) {
  const [discovered, setDiscovered] = useState<DiscoveredAppleTv[]>([]);
  const [targetId, setTargetId] = useState(initialTargetId || "living_room");
  const [host, setHost] = useState(initialHost);
  const [protocol, setProtocol] = useState<"companion" | "airplay">(
    "companion",
  );
  const [sessionId, setSessionId] = useState<string | null>(null);
  const [pin, setPin] = useState("");
  const [pairedSteps, setPairedSteps] = useState<string[]>([]);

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
            target_id: targetId.trim(),
            host: host.trim(),
            configure_bridge: true,
            read_only: false,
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
    <Card tone="bg" className="p-3.5">
      <div className="mb-3 flex items-start justify-between gap-2">
        <div className="flex items-center gap-2">
          <Tv className="size-4 text-ink-2" aria-hidden />
          <div>
            <h3 className="text-[13.5px] font-semibold text-ink">
              {reauth ? `Re-pair Apple TV (${targetId})` : "Pair an Apple TV"}
            </h3>
            <p className="text-[12px] text-ink-3">
              Apple TV uses two quick PIN pairings: one for remote & power, and
              one for Now Playing status.
            </p>
          </div>
        </div>
        <div className="flex items-center gap-1.5">
          {!reauth && (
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
          )}
          <Button
            type="button"
            size="xs"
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
          {discovered.map((d) => (
            <button
              key={`${d.host}-${d.ip ?? ""}`}
              type="button"
              onClick={() => {
                setHost(d.ip ?? d.host);
                setTargetId(slugifyId(d.name));
              }}
              className="rounded-[5px] border border-line bg-surface px-2.5 py-1 text-left text-[12px] transition-colors hover:border-focus"
            >
              <span className="font-medium text-ink">{d.name}</span>{" "}
              <span className="font-mono text-ink-3">{d.ip ?? d.host}</span>
            </button>
          ))}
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
            <Field label="Name" htmlFor="atv-id">
              <Input
                id="atv-id"
                required
                placeholder="living_room"
                value={targetId}
                onChange={(e) => setTargetId(e.target.value)}
              />
            </Field>
            <Field label="IP Address" htmlFor="atv-host">
              <Input
                id="atv-host"
                required
                className="font-mono"
                placeholder="192.168.1.50"
                value={host}
                onChange={(e) => setHost(e.target.value)}
              />
            </Field>
            <Field label="Capability to pair">
              <Select
                label="Capability to pair"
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
          <div className="flex items-center gap-2">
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
            {finishMutation.isPending ? "Pairing…" : "Finish Pairing"}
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
  onDone,
  onClose,
}: {
  initialProjectId: string;
  reauth: boolean;
  onDone: () => void;
  onClose: () => void;
}) {
  const [projectId, setProjectId] = useState(initialProjectId);
  const [clientId, setClientId] = useState("");
  const [clientSecret, setClientSecret] = useState("");
  const [redirectUri, setRedirectUri] = useState(
    reauth
      ? "https://my.home-assistant.io/redirect/oauth"
      : "https://www.google.com",
  );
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
            read_only: false,
          },
        }),
      ),
    onSuccess: (res) => {
      setCodeOrUrl("");
      setAuthorizeUrl(null);
      setDevices(res.devices);
      toast({
        tone: "ok",
        title: "Google Nest connected",
        body: `Found ${res.devices.length} thermostat(s) and reloaded.`,
      });
      if (res.devices.length === 0) {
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
    <Card tone="bg" className="p-3.5">
      <div className="mb-3 flex items-start justify-between gap-2">
        <div className="flex items-center gap-2">
          <Thermometer className="size-4 text-ink-2" aria-hidden />
          <div>
            <h3 className="text-[13.5px] font-semibold text-ink">
              {reauth ? "Re-authorize Google Nest" : "Connect Google Nest"}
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
          size="xs"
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
          <Field label="Redirect URI" htmlFor="nest-redirect">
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
            label="Google OAuth Client ID"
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
            label="Google OAuth Client Secret"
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
              : "1. Generate Google Sign-In Link"}
          </Button>
          {authorizeUrl !== null && (
            <a
              href={authorizeUrl}
              target="_blank"
              rel="noreferrer"
              className={buttonStyles({ variant: "primary", size: "sm" })}
            >
              Open Google Sign-In
              <ExternalLink className="size-3.5" aria-hidden />
            </a>
          )}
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
        <div className="mt-3 border-t border-line pt-3">
          <div className="mb-1.5 flex items-center justify-between">
            <p className="text-[12px] font-medium text-ink-2">
              Connected thermostats
            </p>
            <Button size="xs" variant="subtle" onClick={onDone}>
              Done
            </Button>
          </div>
          <ul className="grid gap-1.5">
            {devices.map((d) => (
              <li
                key={d.device_id}
                className="flex items-center justify-between gap-2 rounded-[5px] border border-line bg-surface px-2.5 py-1.5 text-[12px]"
              >
                <span className="min-w-0 truncate font-medium text-ink">
                  {d.display_name}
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
      toast({ tone: "ok", title: `Removed ${secret.name}` });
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

function AdvancedSecretsDrawer({
  secrets,
  onUpdated,
}: {
  secrets: SecretRecord[];
  onUpdated: () => void;
}) {
  const now = useNow(30_000);
  const [open, setOpen] = useState(false);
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
        body: "Drivers reloaded with the updated credential.",
      });
      onUpdated();
    },
    onError: (err) => {
      toast({
        tone: "fault",
        title: "Could not save credential",
        body: errorMessage(err),
      });
    },
  });

  return (
    <div className="border-t border-line pt-4">
      <button
        type="button"
        onClick={() => setOpen((v) => !v)}
        className="flex w-full items-center justify-between text-left text-[12.5px] font-medium text-ink-3 hover:text-ink"
      >
        <span className="flex items-center gap-1.5">
          {open ? (
            <ChevronDown className="size-3.5" aria-hidden />
          ) : (
            <ChevronRight className="size-3.5" aria-hidden />
          )}
          Advanced: Custom credentials ({secrets.length})
        </span>
        <span className="text-[11.5px] font-normal">
          Manual keys for Tuya, ESPHome, MQTT, or Home Assistant
        </span>
      </button>

      {open && (
        <Card tone="bg" className="mt-3 p-3.5">
          <form
            onSubmit={(e: FormEvent) => {
              e.preventDefault();
              saveMutation.mutate();
            }}
            className="mb-3 grid gap-3 border-b border-line pb-3"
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
                {saveMutation.isPending ? "Saving…" : "Save & Reload"}
              </Button>
            </div>
          </form>

          {secrets.length === 0 ? (
            <p className="text-[12px] text-ink-3">
              No credentials stored here yet.
            </p>
          ) : (
            <ul className="divide-y divide-line rounded-[5px] border border-line bg-surface">
              {secrets.map((s) => (
                <li
                  key={s.name}
                  className="flex flex-wrap items-center justify-between gap-2 px-3 py-2 text-[12px]"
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
                      <p className="text-ink-3">{s.description}</p>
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
      )}
    </div>
  );
}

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

  const refreshAll = () => {
    void qc.invalidateQueries({ queryKey: keys.integrationsStatus });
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
          Pairing devices and managing account connections requires an admin
          account.
        </Empty>
      </div>
    );
  }

  if (status.isError) {
    return (
      <div className="px-3 py-3 md:px-4">
        <ErrorState
          error={status.error}
          title="Couldn't load integrations"
          onRetry={() => void status.refetch()}
        />
      </div>
    );
  }

  const configured: ConfiguredIntegration[] = status.data?.configured ?? [];
  const hasNest = configured.some((c) => c.kind === "nest_sdm");
  const hasSmartHq = configured.some((c) => c.kind === "smarthq");

  const openReconnect = (item: ConfiguredIntegration) => {
    if (item.kind === "apple_tv") {
      setActiveFlow({
        kind: "apple_tv",
        targetId: item.target_id ?? "living_room",
        host: item.host ?? "",
        reauth: true,
      });
    } else if (item.kind === "nest_sdm") {
      setActiveFlow({
        kind: "nest_sdm",
        projectId: item.project_id ?? "",
        reauth: true,
      });
    } else if (item.kind === "smarthq") {
      setActiveFlow({
        kind: "smarthq",
        region: item.region ?? "US",
        reauth: true,
      });
    }
  };

  const handleDone = () => {
    setActiveFlow(null);
    setJustConnected(true);
    refreshAll();
  };

  return (
    <div className="mx-auto grid max-w-4xl gap-5 px-3 py-4 md:px-4">
      {justConnected && (
        <Card
          tone="bg"
          className="flex flex-wrap items-center justify-between gap-2 px-3.5 py-2.5"
        >
          <p className="text-[12.5px] text-ink-2">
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
        </Card>
      )}

      {/* 1. Connected integrations */}
      <section className="grid gap-2">
        <div className="flex items-center justify-between">
          <div>
            <h2 className="text-[13px] font-semibold text-ink">Connected</h2>
            <p className="text-[12px] text-ink-3">
              Paired devices and linked cloud accounts managed by domusd.
            </p>
          </div>
        </div>

        {status.isPending && <Loading label="Loading integrations…" />}
        {!status.isPending && configured.length === 0 && (
          <Card tone="bg" className="px-3.5 py-4 text-[12.5px] text-ink-3">
            No paired integrations yet. Choose one below to get started.
          </Card>
        )}
        {!status.isPending && configured.length > 0 && (
          <ul className="divide-y divide-line overflow-hidden rounded-[6px] border border-line bg-bg">
            {configured.map((item) => {
              const meta = statusMeta(item.status);
              const needsAttention =
                item.status === "auth_expired" ||
                item.status === "degraded" ||
                item.status === "unreachable";
              return (
                <li
                  key={item.id}
                  className="flex flex-wrap items-center justify-between gap-3 px-3.5 py-2.5"
                >
                  <div className="flex min-w-0 items-start gap-2.5">
                    <div className="mt-0.5">
                      <IntegrationIcon kind={item.kind} />
                    </div>
                    <div className="min-w-0">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="text-[13.5px] font-medium text-ink">
                          {item.name}
                        </span>
                        <span className="inline-flex items-center gap-1.5 text-[12px] text-ink-2">
                          <Dot tone={meta.tone} />
                          {meta.label}
                        </span>
                        {item.read_only && (
                          <Badge tone="neutral">Read-only</Badge>
                        )}
                      </div>
                      <p className="truncate text-[12px] text-ink-3">
                        {item.message ?? item.summary}
                      </p>
                    </div>
                  </div>
                  <Button
                    size="xs"
                    variant={needsAttention ? "primary" : "subtle"}
                    onClick={() => openReconnect(item)}
                  >
                    {item.kind === "apple_tv" ? "Re-pair" : "Reconnect"}
                  </Button>
                </li>
              );
            })}
          </ul>
        )}
      </section>

      {/* Active setup / re-auth drawer */}
      {activeFlow?.kind === "smarthq" && (
        <SmartHqFlow
          initialRegion={activeFlow.region}
          reauth={activeFlow.reauth}
          onDone={handleDone}
          onClose={() => setActiveFlow(null)}
        />
      )}
      {activeFlow?.kind === "apple_tv" && (
        <AppleTvFlow
          initialTargetId={activeFlow.targetId}
          initialHost={activeFlow.host}
          reauth={activeFlow.reauth}
          onDone={handleDone}
          onClose={() => setActiveFlow(null)}
        />
      )}
      {activeFlow?.kind === "nest_sdm" && (
        <NestSdmFlow
          initialProjectId={activeFlow.projectId}
          reauth={activeFlow.reauth}
          onDone={handleDone}
          onClose={() => setActiveFlow(null)}
        />
      )}

      {/* 2. Add an integration */}
      <section className="grid gap-2">
        <div>
          <h2 className="text-[13px] font-semibold text-ink">
            Add an integration
          </h2>
          <p className="text-[12px] text-ink-3">
            Pair a new device or sign into a cloud service. After connecting,
            adopt discovered devices in Discovery.
          </p>
        </div>

        <div className="grid gap-2.5 sm:grid-cols-3">
          <Card tone="bg" className="flex flex-col justify-between gap-3 p-3">
            <div className="grid gap-1">
              <div className="flex items-center gap-2">
                <Tv className="size-4 text-ink-2" aria-hidden />
                <span className="text-[13px] font-semibold text-ink">
                  Apple TV
                </span>
              </div>
              <p className="text-[12px] text-ink-3">
                Pair an Apple TV on your local network using an on-screen PIN.
              </p>
            </div>
            <div>
              <Button
                size="xs"
                variant="subtle"
                onClick={() =>
                  setActiveFlow({
                    kind: "apple_tv",
                    targetId: "",
                    host: "",
                    reauth: false,
                  })
                }
              >
                <Plus className="size-3.5" aria-hidden />
                Pair Apple TV
              </Button>
            </div>
          </Card>

          {!hasSmartHq && (
            <Card tone="bg" className="flex flex-col justify-between gap-3 p-3">
              <div className="grid gap-1">
                <div className="flex items-center gap-2">
                  <Flame className="size-4 text-ink-2" aria-hidden />
                  <span className="text-[13px] font-semibold text-ink">
                    GE Profile / SmartHQ
                  </span>
                </div>
                <p className="text-[12px] text-ink-3">
                  Connect GE Profile ovens and appliances with your SmartHQ
                  account.
                </p>
              </div>
              <div>
                <Button
                  size="xs"
                  variant="subtle"
                  onClick={() =>
                    setActiveFlow({
                      kind: "smarthq",
                      region: "US",
                      reauth: false,
                    })
                  }
                >
                  <Plus className="size-3.5" aria-hidden />
                  Connect
                </Button>
              </div>
            </Card>
          )}

          {!hasNest && (
            <Card tone="bg" className="flex flex-col justify-between gap-3 p-3">
              <div className="grid gap-1">
                <div className="flex items-center gap-2">
                  <Thermometer className="size-4 text-ink-2" aria-hidden />
                  <span className="text-[13px] font-semibold text-ink">
                    Google Nest
                  </span>
                </div>
                <p className="text-[12px] text-ink-3">
                  Connect Nest thermostats via Google Smart Device Management.
                </p>
              </div>
              <div>
                <Button
                  size="xs"
                  variant="subtle"
                  onClick={() =>
                    setActiveFlow({
                      kind: "nest_sdm",
                      projectId: "",
                      reauth: false,
                    })
                  }
                >
                  <Plus className="size-3.5" aria-hidden />
                  Connect
                </Button>
              </div>
            </Card>
          )}
        </div>
      </section>

      {/* 3. Collapsible advanced credential vault */}
      <AdvancedSecretsDrawer
        secrets={secrets.data?.secrets ?? []}
        onUpdated={refreshAll}
      />
    </div>
  );
}
