import { CircleAlert, RotateCw } from "lucide-react";
import type { ReactNode } from "react";

import { errorMessage } from "../lib/api";
import { cx } from "./cx";
import { Key } from "./key";

/** Placeholder plates shown while the first response is in flight. */
export function Loading({
  rows = 3,
  className,
  label = "Loading",
}: {
  rows?: number;
  className?: string;
  label?: string;
}) {
  return (
    <div
      role="status"
      aria-label={label}
      className={cx("grid gap-3", className)}
    >
      {Array.from({ length: rows }, (_, index) => (
        <div
          key={index}
          className="skeleton h-16 rounded-[14px] border border-plate-edge"
        />
      ))}
    </div>
  );
}

export function ErrorState({
  error,
  title = "Couldn't load this from the kernel",
  onRetry,
  className,
}: {
  error: unknown;
  title?: string;
  onRetry?: () => void;
  className?: string;
}) {
  return (
    <div
      role="alert"
      className={cx(
        "flex flex-col items-start gap-3 rounded-[14px] border border-fault/40 p-4",
        "bg-[color-mix(in_oklab,var(--fault)_8%,transparent)]",
        className,
      )}
    >
      <div className="flex items-start gap-2.5">
        <CircleAlert className="mt-0.5 size-5 shrink-0 text-fault" />
        <div>
          <p className="font-semibold text-ink">{title}</p>
          <p className="mt-0.5 text-sm text-ink-2">{errorMessage(error)}</p>
        </div>
      </div>
      {onRetry && (
        <Key size="sm" onClick={onRetry}>
          <RotateCw className="size-3.5" />
          Try again
        </Key>
      )}
    </div>
  );
}

export function Empty({
  icon,
  title,
  children,
  action,
  className,
}: {
  icon?: ReactNode;
  title: string;
  children?: ReactNode;
  action?: ReactNode;
  className?: string;
}) {
  return (
    <div
      className={cx(
        "flex flex-col items-start gap-2 rounded-[14px] border border-dashed border-rule p-5",
        className,
      )}
    >
      {icon && <div className="text-ink-3 [&_svg]:size-6">{icon}</div>}
      <p className="font-display text-lg font-semibold text-ink">{title}</p>
      {children && (
        <div className="max-w-prose text-sm text-ink-2">{children}</div>
      )}
      {action}
    </div>
  );
}
