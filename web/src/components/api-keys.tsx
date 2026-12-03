import { useQuery } from "@tanstack/react-query";
import { KeyRound, X } from "lucide-react";
import { useEffect, useState, type FormEvent } from "react";

import {
  ApiError,
  type ApiKeyRecord,
  type CreatedApiKey,
  type UserRole,
} from "../lib/api";
import { useCreateApiKey, useRevokeApiKey } from "../lib/mutations";
import { apiKeysQuery } from "../lib/queries";
import {
  isUserRole,
  ROLE_DESCRIPTION,
  ROLE_LABEL,
  ROLE_OPTIONS,
} from "../lib/roles";
import { formatRelative, formatTimestamp, useNow } from "../lib/time";
import { Badge } from "../ui/badge";
import { Button } from "../ui/button";
import { Card } from "../ui/card";
import { CopyButton } from "../ui/copy";
import { Field } from "../ui/field";
import { Input } from "../ui/input";
import { Select } from "../ui/select";
import { Empty, ErrorState, Loading } from "../ui/state";
import { InfoTip, Tip } from "../ui/tooltip";

const EXPIRATIONS: readonly { value: string; label: string }[] = [
  { value: "never", label: "Never expires" },
  { value: "30", label: "30 days" },
  { value: "90", label: "90 days" },
  { value: "365", label: "1 year" },
];

const REVOKE_ARM_MS = 4000;

function RevokeButton({ record }: { record: ApiKeyRecord }) {
  const revoke = useRevokeApiKey();
  const [armed, setArmed] = useState(false);
  useEffect(() => {
    if (!armed) {
      return;
    }
    const timer = window.setTimeout(() => setArmed(false), REVOKE_ARM_MS);
    return () => window.clearTimeout(timer);
  }, [armed]);
  return (
    <Button
      size="xs"
      variant={armed ? "danger" : "subtle"}
      disabled={revoke.isPending}
      onBlur={() => setArmed(false)}
      onClick={() => {
        if (!armed) {
          setArmed(true);
          return;
        }
        revoke.mutate({ id: record.id, label: record.name });
      }}
      aria-live="polite"
    >
      {armed ? "Confirm revoke" : "Revoke"}
    </Button>
  );
}

function CreateKeyForm({
  onCreated,
  onCancel,
}: {
  onCreated: (created: CreatedApiKey) => void;
  onCancel: () => void;
}) {
  const create = useCreateApiKey();
  const [name, setName] = useState("");
  const [role, setRole] = useState<UserRole>("member");
  const [expiry, setExpiry] = useState("never");

  const submit = (event: FormEvent) => {
    event.preventDefault();
    const trimmed = name.trim();
    if (trimmed === "") {
      return;
    }
    const expires_in_days =
      expiry === "never" ? null : Number.parseInt(expiry, 10);
    create.mutate(
      { name: trimmed, role, expires_in_days },
      {
        onSuccess: (created) => {
          setName("");
          setRole("member");
          setExpiry("never");
          onCreated(created);
        },
      },
    );
  };

  return (
    <div className="px-3 pb-3.5 md:px-4">
      <Card tone="bg" className="max-w-2xl p-3.5">
        <form
          onSubmit={submit}
          aria-label="Create an API key"
          className="grid gap-3"
        >
          <div className="grid gap-3 sm:grid-cols-3">
            <Field
              label="Name"
              htmlFor="api-key-name"
              className="sm:col-span-1"
            >
              <Input
                id="api-key-name"
                required
                autoFocus
                value={name}
                onChange={(event) => setName(event.target.value)}
                placeholder="e.g. External agent"
                autoComplete="off"
              />
            </Field>
            <Field label="Role">
              <Select
                label="Role"
                showLabel={false}
                value={role}
                onValueChange={(next) => {
                  if (isUserRole(next)) {
                    setRole(next);
                  }
                }}
                options={ROLE_OPTIONS}
                className="h-8 w-full"
              />
            </Field>
            <Field label="Expiration">
              <Select
                label="Expiration"
                showLabel={false}
                value={expiry}
                onValueChange={setExpiry}
                options={EXPIRATIONS}
                className="h-8 w-full"
              />
            </Field>
          </div>
          <div className="flex items-center justify-end gap-2 pt-0.5">
            <Button type="button" variant="ghost" onClick={onCancel}>
              Cancel
            </Button>
            <Button
              type="submit"
              variant="primary"
              disabled={create.isPending || name.trim() === ""}
            >
              {create.isPending ? "Creating…" : "Create key"}
            </Button>
          </div>
        </form>
      </Card>
    </div>
  );
}

function TokenReveal({
  created,
  onDismiss,
}: {
  created: CreatedApiKey;
  onDismiss: () => void;
}) {
  const origin =
    typeof window !== "undefined" ? window.location.origin : "https://domusd";
  const curl = `curl -H "Authorization: Bearer ${created.token}" ${origin}/api/v1/entities`;
  return (
    <div className="px-3 pb-3.5 md:px-4">
      <Card
        tone="bg"
        role="status"
        className="grid max-w-2xl gap-2.5 border-focus/40 p-3.5"
      >
        <div className="flex items-start justify-between gap-2">
          <div className="grid gap-0.5">
            <span className="text-[13px] font-semibold text-ink">
              Copy your new API key for “{created.key.name}”
            </span>
            <span className="text-[12px] text-ink-2">
              This token is shown only once. Send it as an{" "}
              <code className="font-mono text-[11.5px] text-ink">
                Authorization: Bearer
              </code>{" "}
              header.
            </span>
          </div>
          <Button
            variant="ghost"
            size="icon"
            aria-label="Dismiss new key"
            onClick={onDismiss}
          >
            <X className="size-3.5" />
          </Button>
        </div>
        <div className="flex min-w-0 items-center gap-2 rounded-[5px] border border-line bg-surface px-2.5 py-1.5">
          <code className="min-w-0 flex-1 overflow-x-auto font-mono text-[12px] text-ink select-all">
            {created.token}
          </code>
          <CopyButton text={created.token} label="Copy key" />
        </div>
        <div className="flex min-w-0 items-center gap-2 text-[11.5px] text-ink-3">
          <code className="min-w-0 flex-1 truncate font-mono">{curl}</code>
          <CopyButton text={curl} label="Copy curl" />
        </div>
      </Card>
    </div>
  );
}

function ApiKeyRow({ record, now }: { record: ApiKeyRecord; now: number }) {
  const expired =
    record.expires_at != null && Date.parse(record.expires_at) <= now;
  return (
    <li className="grid gap-x-4 gap-y-2 px-3 py-3 md:grid-cols-[minmax(0,1fr)_auto] md:items-center md:px-4">
      <div className="flex min-w-0 items-start gap-3">
        <span
          aria-hidden
          className="mt-0.5 flex size-8 shrink-0 items-center justify-center rounded-full bg-subtle text-ink-2 shadow-[inset_0_0_0_1px_var(--border)]"
        >
          <KeyRound className="size-3.5" strokeWidth={1.75} />
        </span>
        <div className="grid min-w-0 flex-1 gap-0.5 leading-tight">
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="truncate text-[13.5px] font-medium text-ink">
              {record.name}
            </span>
            <Tip content={ROLE_DESCRIPTION[record.role]}>
              <Badge tone={record.role === "admin" ? "focus" : "neutral"}>
                {ROLE_LABEL[record.role]}
              </Badge>
            </Tip>
            {expired && <Badge tone="warn">Expired</Badge>}
          </div>
          <div className="flex flex-wrap items-center gap-x-1.5 gap-y-0.5 text-[12px] text-ink-3">
            <span className="font-mono">{record.key_prefix}…</span>
            <span aria-hidden>·</span>
            <span title={formatTimestamp(record.created_at)}>
              Created {formatRelative(record.created_at, now)}
            </span>
            <span aria-hidden>·</span>
            <span
              title={
                record.last_used_at
                  ? formatTimestamp(record.last_used_at)
                  : undefined
              }
            >
              {record.last_used_at
                ? `Used ${formatRelative(record.last_used_at, now)}`
                : "Never used"}
            </span>
            {record.expires_at && (
              <>
                <span aria-hidden>·</span>
                <span title={formatTimestamp(record.expires_at)}>
                  {expired
                    ? `Expired ${formatRelative(record.expires_at, now)}`
                    : `Expires ${formatRelative(record.expires_at, now, { allowFuture: true })}`}
                </span>
              </>
            )}
          </div>
        </div>
      </div>

      <div className="flex items-center justify-end pl-11 md:pl-0">
        <RevokeButton record={record} />
      </div>
    </li>
  );
}

/** Revocable role-scoped Bearer API keys for external agents and scripts. */
export function ApiKeysSection() {
  const keys = useQuery(apiKeysQuery);
  const now = useNow(60_000);
  const [creating, setCreating] = useState(false);
  const [revealed, setRevealed] = useState<CreatedApiKey | null>(null);

  if (keys.isPending) {
    return (
      <section className="border-b border-line p-3 md:p-4">
        <Loading rows={2} />
      </section>
    );
  }
  if (keys.isError) {
    if (keys.error instanceof ApiError && keys.error.status === 403) {
      return null;
    }
    return (
      <section className="border-b border-line p-3 md:p-4">
        <ErrorState
          error={keys.error}
          title="Couldn't load API keys"
          onRetry={() => void keys.refetch()}
        />
      </section>
    );
  }

  const list = keys.data.api_keys;
  return (
    <section aria-labelledby="api-keys-title" className="border-b border-line">
      <div className="flex items-center justify-between gap-3 px-3 py-3 md:px-4">
        <h2
          id="api-keys-title"
          className="flex items-center gap-1.5 text-[13px] font-semibold text-ink"
        >
          API keys
          {list.length > 0 && (
            <span className="text-[12px] font-normal text-ink-3 tabular-nums">
              {list.length}
            </span>
          )}
          <InfoTip
            label="How API keys work"
            tip="Revocable Bearer tokens for external agents, scripts, and CLIs. Each key is scoped to its role and shown only once when created."
          />
        </h2>
        {!creating && (
          <Button variant="default" onClick={() => setCreating(true)}>
            <KeyRound className="size-3.5 text-ink-3" />
            New API key
          </Button>
        )}
      </div>

      {creating && (
        <CreateKeyForm
          onCreated={(created) => {
            setCreating(false);
            setRevealed(created);
          }}
          onCancel={() => setCreating(false)}
        />
      )}

      {revealed !== null && (
        <TokenReveal created={revealed} onDismiss={() => setRevealed(null)} />
      )}

      {list.length === 0 ? (
        <div className="border-t border-line px-3 md:px-4">
          <Empty title="No API keys yet">
            Mint a revocable Bearer key with a specific role to connect an
            external agent, script, or CLI without sharing your sign-in session.
          </Empty>
        </div>
      ) : (
        <ul className="divide-y divide-line border-t border-line">
          {list.map((record) => (
            <ApiKeyRow key={record.id} record={record} now={now} />
          ))}
        </ul>
      )}
    </section>
  );
}
