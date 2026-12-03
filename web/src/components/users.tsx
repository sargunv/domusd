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
import { ROLE_LABEL } from "./shell";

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
    "Everything members can do, plus managing people, reloading and rolling back configuration.",
  member:
    "Controls devices, talks to the steward, and sees drivers, discovery, config history and Matter.",
  guest:
    "Controls devices and sees Home and Devices. No steward, configuration or system views.",
};

const METHOD: Record<string, string> = {
  local: "No sign-in configured; everyone on this network is a local admin",
  oidc: "Signed in with single sign-on",
  proxy: "Signed in through your reverse proxy",
  bearer: "Using an API token",
};

function inputClass(extra?: string) {
  return cx(
    "h-7 min-w-0 rounded-[5px] border border-line bg-bg px-2 text-[13px] text-ink outline-none placeholder:text-ink-3 focus:border-focus",
    extra,
  );
}

function AddMember() {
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
        },
      },
    );
  };

  return (
    <form
      onSubmit={submit}
      aria-label="Add a household member"
      className="flex flex-wrap items-center gap-2 border-b border-line bg-surface px-3 py-2.5 md:px-4"
    >
      <UserPlus className="size-4 shrink-0 text-ink-3" aria-hidden />
      <label className="sr-only" htmlFor="member-username">
        Username
      </label>
      <input
        id="member-username"
        required
        value={username}
        onChange={(event) => setUsername(event.target.value)}
        placeholder="Username"
        autoComplete="off"
        className={inputClass("w-32 flex-1 sm:flex-none")}
      />
      <label className="sr-only" htmlFor="member-name">
        Display name
      </label>
      <input
        id="member-name"
        value={displayName}
        onChange={(event) => setDisplayName(event.target.value)}
        placeholder="Display name"
        autoComplete="off"
        className={inputClass("w-36 flex-1 sm:flex-none")}
      />
      <label className="sr-only" htmlFor="member-email">
        Email
      </label>
      <input
        id="member-email"
        type="email"
        value={email}
        onChange={(event) => setEmail(event.target.value)}
        placeholder="Email, to match single sign-on"
        autoComplete="off"
        className={inputClass("w-56 flex-1")}
      />
      <Select
        label="Role"
        value={role}
        onValueChange={(next) => {
          if (isRole(next)) {
            setRole(next);
          }
        }}
        options={ROLES}
        className="w-36"
      />
      <Button
        type="submit"
        variant="primary"
        disabled={create.isPending || username.trim() === ""}
      >
        {create.isPending ? "Adding" : "Add member"}
      </Button>
    </form>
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
    <tr className={cx(user.disabled && "text-ink-3")}>
      <td className="h-11 pr-3 pl-3 md:pl-4">
        <span className="grid leading-tight">
          <span className="flex items-center gap-1.5">
            <span
              className={cx(
                "font-medium",
                user.disabled ? "text-ink-3" : "text-ink",
              )}
            >
              {label}
            </span>
            {self && <Badge>You</Badge>}
          </span>
          <span className="font-mono text-[11.5px] text-ink-3">
            {user.username}
          </span>
        </span>
      </td>
      <td className="hidden h-11 px-3 text-ink-2 md:table-cell">
        {user.email ?? <span className="text-ink-3">None</span>}
      </td>
      <td className="h-11 px-3">
        <Select
          label={`${label}'s role`}
          showLabel={false}
          value={user.role}
          disabled={self || update.isPending}
          onValueChange={(next) => {
            if (isRole(next) && next !== user.role) {
              update.mutate({ id: user.id, label, body: { role: next } });
            }
          }}
          options={ROLES}
          className="w-28"
        />
      </td>
      <td className="h-11 px-3">
        <span className="flex items-center gap-2">
          <Toggle
            tone="focus"
            label={`${label} can sign in`}
            checked={!user.disabled}
            disabled={self || update.isPending}
            onCheckedChange={(on) =>
              update.mutate({ id: user.id, label, body: { disabled: !on } })
            }
          />
          <span className="text-[12.5px] text-ink-2">
            {user.disabled ? "Disabled" : "Active"}
          </span>
        </span>
      </td>
      <td className="hidden h-11 px-3 text-[12.5px] text-ink-3 sm:table-cell">
        {user.last_seen_at ? (
          <span title={formatTimestamp(user.last_seen_at)}>
            {formatRelative(user.last_seen_at, now)}
          </span>
        ) : (
          "Never"
        )}
      </td>
      <td className="h-11 pr-3 pl-3 text-right md:pr-4">
        {!self && <RemoveButton user={user} />}
      </td>
    </tr>
  );
}

function Members({ me }: { me: string }) {
  const users = useQuery(usersQuery);
  const now = useNow(60_000);
  if (users.isPending) {
    return <Loading rows={3} className="p-3 md:p-4" />;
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
      <div className="p-3 md:p-4">
        <ErrorState
          error={users.error}
          title="Couldn't load household members"
          onRetry={() => void users.refetch()}
        />
      </div>
    );
  }
  const list = [...users.data.users].sort(
    (a, b) =>
      Number(a.disabled) - Number(b.disabled) ||
      a.display_name.localeCompare(b.display_name),
  );
  return (
    <>
      <AddMember />
      {list.length === 0 ? (
        <div className="border-b border-line px-3 md:px-4">
          <Empty title="No household members yet">
            Add the people who live here. With sign-in turned on, the first
            person to sign in becomes an admin; everyone else needs to be added
            here first.
          </Empty>
        </div>
      ) : (
        <div className="overflow-x-auto border-b border-line">
          <table className="w-full min-w-[30rem] border-collapse text-[13px]">
            <thead className="border-b border-line bg-bg text-left text-[12px] text-ink-3">
              <tr>
                <th scope="col" className="h-8 pr-3 pl-3 font-medium md:pl-4">
                  Member
                </th>
                <th
                  scope="col"
                  className="hidden h-8 px-3 font-medium md:table-cell"
                >
                  Email
                </th>
                <th scope="col" className="h-8 w-32 px-3 font-medium">
                  Role
                </th>
                <th scope="col" className="h-8 w-32 px-3 font-medium">
                  Sign-in
                </th>
                <th
                  scope="col"
                  className="hidden h-8 w-28 px-3 font-medium sm:table-cell"
                >
                  Last seen
                </th>
                <th scope="col" className="h-8 w-32 pr-3 md:pr-4">
                  <span className="sr-only">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody className="divide-y divide-line bg-surface">
              {list.map((user) => (
                <MemberRow
                  key={user.id}
                  user={user}
                  self={user.username === me}
                  now={now}
                />
              ))}
            </tbody>
          </table>
        </div>
      )}
    </>
  );
}

/** Who's signed in, and the household members who may sign in. */
export function UsersPanel() {
  const me = useQuery(authMeQuery);
  const status = useQuery(authStatusQuery);
  const oidc = status.data?.oidc_enabled === true;
  return (
    <>
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2 border-b border-line bg-surface px-3 py-3 md:px-4">
        {me.isPending && <div className="skeleton h-9 w-60 rounded-[5px]" />}
        {me.isError && (
          <ErrorState
            error={me.error}
            title="Couldn't tell who you are"
            className="flex-1"
          />
        )}
        {me.data && (
          <>
            <div className="grid min-w-0 leading-tight">
              <span className="flex items-center gap-2">
                <span className="text-[15px] font-semibold text-ink">
                  {me.data.display_name}
                </span>
                <Badge tone={me.data.role === "admin" ? "focus" : "neutral"}>
                  {ROLE_LABEL[me.data.role]}
                </Badge>
              </span>
              <span className="text-[12.5px] text-ink-3">
                {me.data.username}
                {me.data.email ? `, ${me.data.email}` : ""}
              </span>
            </div>
            <span className="text-[12.5px] text-ink-2">
              {METHOD[me.data.auth_method] ?? me.data.auth_method}
            </span>
            {oidc && status.data?.logout_url && (
              <a
                href={status.data.logout_url}
                className="ml-auto inline-flex h-7 items-center rounded-[5px] border border-line px-2.5 text-[13px] font-medium text-ink hover:border-line-strong"
              >
                Sign out
              </a>
            )}
          </>
        )}
      </div>

      {me.data && <Members me={me.data.username} />}

      <section
        aria-labelledby="roles-title"
        className="grid gap-3 px-3 py-3 md:px-4"
      >
        <h2 id="roles-title" className="text-[13px] font-semibold text-ink">
          How roles work
        </h2>
        <dl className="grid max-w-3xl gap-1.5 text-[13px]">
          {ROLES.map((role) => (
            <div
              key={role.value}
              className="grid grid-cols-[5rem_minmax(0,1fr)] gap-3"
            >
              <dt className="font-medium text-ink">{role.label}</dt>
              <dd className="text-ink-2">{ROLE_HELP[role.value]}</dd>
            </div>
          ))}
        </dl>
        <p className="max-w-3xl text-[12.5px] leading-relaxed text-ink-3">
          With Authelia or another OIDC provider, or a proxy that sends a
          Remote-User header, people sign in with their own account and domusd
          matches them to a member here by username or email. The first person
          to sign in, and anyone listed in{" "}
          <code className="font-mono text-[11.5px] text-ink-2">
            DOMUSD_ADMIN_USERS
          </code>
          , becomes an admin automatically. Disabled members can't sign in.
        </p>
      </section>
    </>
  );
}
