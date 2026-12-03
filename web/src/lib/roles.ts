import type { UserRole } from "./api";

export const ROLE_LABEL: Record<UserRole, string> = {
  admin: "Admin",
  member: "Member",
  guest: "Guest",
};

export const ROLE_DESCRIPTION: Record<UserRole, string> = {
  admin:
    "Manages people, API keys, configuration, and everything members can do.",
  member:
    "Controls devices, talks to Steward, and views System and Config history.",
  guest:
    "Controls devices on Home and Devices. No Steward, Config, or System access.",
};

export const ROLE_OPTIONS: readonly {
  value: UserRole;
  label: string;
  description: string;
}[] = [
  {
    value: "admin",
    label: ROLE_LABEL.admin,
    description: ROLE_DESCRIPTION.admin,
  },
  {
    value: "member",
    label: ROLE_LABEL.member,
    description: ROLE_DESCRIPTION.member,
  },
  {
    value: "guest",
    label: ROLE_LABEL.guest,
    description: ROLE_DESCRIPTION.guest,
  },
];

export function isUserRole(value: string): value is UserRole {
  return value === "admin" || value === "member" || value === "guest";
}
