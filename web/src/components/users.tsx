import { useQuery } from "@tanstack/react-query";
import { UserPlus } from "lucide-react";
import { useEffect, useState, type FormEvent } from "react";

import { ApiError, type UserRecord, type UserRole } from "../lib/api";
import { useCreateUser, useDeleteUser, useUpdateUser } from "../lib/mutations";
import { authMeQuery, authStatusQuery, usersQuery } from "../lib/queries";
import { formatRelative, formatTimestamp, useNow } from "../lib/time";
import { Badge } from "../ui/badge";
import { Button } from "../ui/button";
import { cx } from "../ui/cx";
import { Select } from "../ui/select";
import { Empty, ErrorState, Loading } from "../ui/state";
import { Toggle } from "../ui/toggle";
import { Avatar, ROLE_LABEL } from "./shell";

const ROLES: readonly { value: UserRole; label: string }[] = [
  { value: "admin", label: "Admin" },
  { value: "member", label: "Member" },
  { value: "guest", label: "Guest" },
];

function isRole(value: string): value is UserRole {
  return ROLES.some((role) => role.value === value);
}

const ROLE_HELP: Record<UserRole, string> = {
  admin:
    "Full control: manages people, reloads and rolls back configuration, plus everything members can do.",
  member:
    "Controls devices, talks to Steward, and views drivers, discovery, config history and Matter.",
  guest:
    "Controls devices and views Home and Devices. No Steward, configuration or system access.",
};

const METHOD: Record<string, string> = {
  local: "No sign-in configured; everyone on this network is a local admin",
  oidc: "Signed in with single sign-on",
  proxy: "Signed in through your reverse proxy",
  bearer: "Using an API token",
};

const FIELD_INPUT =
  "h-8 w-full min-w-0 rounded-[5px] border border-line bg-surface px-2.5 text-[13px] text-ink outline-none placeholder:text-ink-3 focus:border-focus pointer-coarse:h-10";

function AddMemberForm({ onDone }: { onDone: () => void }) {
  const create = useCreateUser();
  const [username, setUsername] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [email, setEmail] = useState("");
  const [role, setRole] = useState<UserRole>("member");

  const submit = (event: FormEvent) => {
    event.preventDefault();
    const name = username.trim();
    if (name === "") {
      return;
    }
    create.mutate(
      {
        username: name,
        display_name: displayName.trim() || null,
        email: email.trim() || null,
        role,
      },
      {
        onSuccess: () => {
          setUsername("");
          setDisplayName("");
          setEmail("");
          setRole("member");
          onDone();
        },
      },
    );
  };

  return (
    <div className="px-3 pb-3.5 md:px-4">
      <form
        onSubmit={submit}
        aria-label="Add a household member"
        className="grid max-w-2xl gap-3 rounded-[8px] border border-line bg-bg p-3.5"
      >
        <div className="grid gap-3 sm:grid-cols-2">
          <div className="grid gap-1">
            <label
              htmlFor="member-username"
              className="text-[12px] font-medium text-ink-2"
            >
              Username
            </label>
            <input
              id="member-username"
              required
              autoFocus
              value={username}
              onChange={(event) => setUsername(event.target.value)}
              placeholder="e.g. alex"
              autoComplete="off"
              className={FIELD_INPUT}
            />
          </div>
          <div className="grid gap-1">
            <label
              htmlFor="member-name"
              className="text-[12px] font-medium text-ink-2"
            >
              Display name
            </label>
            <input
              id="member-name"
              value={displayName}
              onChange={(event) => setDisplayName(event.target.value)}
              placeholder="Optional"
              autoComplete="off"
              className={FIELD_INPUT}
            />
          </div>
          <div className="grid gap-1">
            <label
              htmlFor="member-email"
              className="text-[12px] font-medium text-ink-2"
            >
              Email
            </label>
            <input
              id="member-email"
              type="email"
              value={email}
              onChange={(event) => setEmail(event.target.value)}
              placeholder="Optional, to match single sign-on"
              autoComplete="off"
              className={FIELD_INPUT}
            />
          </div>
          <div className="grid gap-1">
            <span className="text-[12px] font-medium text-ink-2">Role</span>
            <Select
              label="Role"
              showLabel={false}
              value={role}
              onValueChange={(next) => {
                if (isRole(next)) {
                  setRole(next);
                }
              }}
              options={ROLES}
              className="h-8 w-full pointer-coarse:h-10"
            />
          </div>
        </div>
        <div className="flex items-center justify-end gap-2 pt-0.5">
          <Button type="button" variant="ghost" onClick={onDone}>
            Cancel
          </Button>
          <Button
            type="submit"
            variant="primary"
            disabled={create.isPending || username.trim() === ""}
          >
            {create.isPending ? "Adding…" : "Add member"}
          </Button>
        </div>
      </form>
    </div>
  );
}

const REMOVE_ARM_MS = 4000;

function RemoveButton({ user }: { user: UserRecord }) {
  const remove = useDeleteUser();
  const [armed, setArmed] = useState(false);
  useEffect(() => {
    if (!armed) {
      return;
    }
    const timer = window.setTimeout(() => setArmed(false), REMOVE_ARM_MS);
    return () => window.clearTimeout(timer);
  }, [armed]);
  return (
    <Button
      size="xs"
      variant={armed ? "danger" : "subtle"}
      disabled={remove.isPending}
      onBlur={() => setArmed(false)}
      onClick={() => {
        if (!armed) {
          setArmed(true);
          return;
        }
        remove.mutate({ id: user.id, label: user.display_name });
      }}
      aria-live="polite"
    >
      {armed ? "Confirm removal" : "Remove"}
    </Button>
  );
}

function MemberRow({
  user,
  self,
  now,
}: {
  user: UserRecord;
  self: boolean;
  now: number;
}) {
  const update = useUpdateUser();
  const label = user.display_name;
  return (
    <li
      className={cx(
        "grid gap-x-4 gap-y-2.5 px-3 py-3 md:grid-cols-[minmax(0,1fr)_auto] md:items-center md:px-4",
        user.disabled && "bg-subtle/35",
      )}
    >
      <div className="flex min-w-0 items-start gap-3">
        <Avatar
          name={label}
          className={cx(
            "mt-0.5 size-8 text-[11.5px]",
            user.disabled && "opacity-55",
          )}
        />
        <div className="grid min-w-0 flex-1 gap-0.5 leading-tight">
          <div className="flex flex-wrap items-center gap-1.5">
            <span
              className={cx(
                "truncate text-[13.5px] font-medium",
                user.disabled ? "text-ink-3 line-through" : "text-ink",
              )}
            >
              {label}
            </span>
            {self && <Badge>You</Badge>}
            {user.disabled && <Badge>Disabled</Badge>}
          </div>
          <div className="flex flex-wrap items-center gap-x-1.5 gap-y-0.5 text-[12px] text-ink-3">
            <span className="font-mono">{user.username}</span>
            {user.email && (
              <>
                <span aria-hidden>·</span>
                <span className="min-w-0 truncate">{user.email}</span>
              </>
            )}
            <span aria-hidden>·</span>
            <span
              title={
                user.last_seen_at
                  ? formatTimestamp(user.last_seen_at)
                  : undefined
              }
            >
              {user.last_seen_at
                ? `Seen ${formatRelative(user.last_seen_at, now)}`
                : "Never signed in"}
            </span>
          </div>
        </div>
      </div>

      <div className="flex flex-wrap items-center gap-x-3 gap-y-2 pl-11 md:pl-0">
        {self ? (
          <>
            <Badge tone={user.role === "admin" ? "focus" : "neutral"}>
              {ROLE_LABEL[user.role]}
            </Badge>
            <span className="text-[12px] text-ink-3">Your account</span>
          </>
        ) : (
          <>
            <Select
              label={`${label}'s role`}
              showLabel={false}
              value={user.role}
              disabled={update.isPending}
              onValueChange={(next) => {
                if (isRole(next) && next !== user.role) {
                  update.mutate({ id: user.id, label, body: { role: next } });
                }
              }}
              options={ROLES}
              className="w-28 pointer-coarse:h-10"
            />
            <span className="inline-flex items-center gap-2">
              <Toggle
                tone="focus"
                label={`${label} can sign in`}
                checked={!user.disabled}
                disabled={update.isPending}
                onCheckedChange={(on) =>
                  update.mutate({
                    id: user.id,
                    label,
                    body: { disabled: !on },
                  })
                }
              />
              <span className="w-14 text-[12.5px] text-ink-2">
                {user.disabled ? "Disabled" : "Active"}
              </span>
            </span>
            <span className="ml-auto md:ml-0">
              <RemoveButton user={user} />
            </span>
          </>
        )}
      </div>
    </li>
  );
}

function Members({ me }: { me: string }) {
  const users = useQuery(usersQuery);
  const now = useNow(60_000);
  const [adding, setAdding] = useState(false);

  if (users.isPending) {
    return (
      <section className="border-b border-line p-3 md:p-4">
        <Loading rows={3} />
      </section>
    );
  }
  if (users.isError) {
    if (users.error instanceof ApiError && users.error.status === 403) {
      return (
        <p className="border-b border-line px-3 py-3 text-[13px] text-ink-2 md:px-4">
          Only admins can see and manage household members.
        </p>
      );
    }
    return (
      <section className="border-b border-line p-3 md:p-4">
        <ErrorState
          error={users.error}
          title="Couldn't load household members"
          onRetry={() => void users.refetch()}
        />
      </section>
    );
  }
  const list = [...users.data.users].sort(
    (a, b) =>
      Number(a.disabled) - Number(b.disabled) ||
      a.display_name.localeCompare(b.display_name),
  );
  return (
    <section aria-labelledby="members-title" className="border-b border-line">
      <div className="flex items-center justify-between gap-3 px-3 py-3 md:px-4">
        <h2
          id="members-title"
          className="flex items-center gap-2 text-[13px] font-semibold text-ink"
        >
          Household members
          {list.length > 0 && (
            <span className="text-[12px] font-normal text-ink-3 tabular-nums">
              {list.length}
            </span>
          )}
        </h2>
        {!adding && (
          <Button variant="default" onClick={() => setAdding(true)}>
            <UserPlus className="size-3.5 text-ink-3" />
            Add member
          </Button>
        )}
      </div>

      {adding && <AddMemberForm onDone={() => setAdding(false)} />}

      {list.length === 0 ? (
        <div className="border-t border-line px-3 md:px-4">
          <Empty title="No household members yet">
            Add the people who live here. With sign-in turned on, the first
            person to sign in becomes an admin; everyone else needs to be added
            here first.
          </Empty>
        </div>
      ) : (
        <ul className="divide-y divide-line border-t border-line">
          {list.map((user) => (
            <MemberRow
              key={user.id}
              user={user}
              self={user.username === me}
              now={now}
            />
          ))}
        </ul>
      )}
    </section>
  );
}

/** Who's signed in, and the household members who may sign in. */
export function UsersPanel() {
  const me = useQuery(authMeQuery);
  const status = useQuery(authStatusQuery);
  const oidc = status.data?.oidc_enabled === true;
  return (
    <>
      <section
        aria-label="Your account"
        className="border-b border-line bg-surface px-3 py-3.5 md:px-4"
      >
        {me.isPending && <div className="skeleton h-11 w-64 rounded-[5px]" />}
        {me.isError && (
          <ErrorState error={me.error} title="Couldn't tell who you are" />
        )}
        {me.data && (
          <div className="flex flex-wrap items-center gap-3">
            <Avatar
              name={me.data.display_name}
              className="size-9 text-[12px]"
            />
            <div className="grid min-w-0 flex-1 gap-0.5 leading-tight">
              <span className="flex flex-wrap items-center gap-2">
                <span className="truncate text-[15px] font-semibold text-ink">
                  {me.data.display_name}
                </span>
                <Badge tone={me.data.role === "admin" ? "focus" : "neutral"}>
                  {ROLE_LABEL[me.data.role]}
                </Badge>
              </span>
              <span className="truncate text-[12.5px] text-ink-3">
                <span className="font-mono">{me.data.username}</span>
                {me.data.email ? ` · ${me.data.email}` : ""}
              </span>
              <span className="text-[12px] text-ink-2">
                {METHOD[me.data.auth_method] ?? me.data.auth_method}
              </span>
            </div>
            {oidc && status.data?.logout_url && (
              <a
                href={status.data.logout_url}
                className="inline-flex h-7 shrink-0 items-center rounded-[5px] border border-line px-2.5 text-[13px] font-medium text-ink hover:border-line-strong pointer-coarse:h-10"
              >
                Sign out
              </a>
            )}
          </div>
        )}
      </section>

      {me.data && <Members me={me.data.username} />}

      <section
        aria-labelledby="roles-title"
        className="grid gap-3 px-3 py-3.5 md:px-4"
      >
        <h2 id="roles-title" className="text-[13px] font-semibold text-ink">
          How roles work
        </h2>
        <div className="grid max-w-4xl gap-2.5 sm:grid-cols-3">
          {ROLES.map((role) => (
            <div
              key={role.value}
              className="grid content-start gap-1.5 rounded-[6px] border border-line bg-bg px-3 py-2.5"
            >
              <div>
                <Badge tone={role.value === "admin" ? "focus" : "neutral"}>
                  {role.label}
                </Badge>
              </div>
              <p className="text-[12.5px] leading-relaxed text-ink-2">
                {ROLE_HELP[role.value]}
              </p>
            </div>
          ))}
        </div>
        <p className="max-w-3xl text-[12.5px] leading-relaxed text-ink-3">
          With Authelia or another OIDC provider, or a proxy that sends a{" "}
          <code className="font-mono text-[11.5px] text-ink-2">
            Remote-User
          </code>{" "}
          header, people sign in with their own account and domusd matches them
          to a member here by username or email. The first person to sign in,
          and anyone listed in{" "}
          <code className="font-mono text-[11.5px] text-ink-2">
            DOMUSD_ADMIN_USERS
          </code>
          , becomes an admin automatically. Disabled members can't sign in.
        </p>
      </section>
    </>
  );
}
