import { CircleAlert, RotateCw } from "lucide-react";
import type { ReactNode } from "react";

import { errorMessage } from "../lib/api";
import { Button } from "./button";
import { cx } from "./cx";

/** Placeholder rows shown while the first response is in flight. */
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
      className={cx("grid gap-2", className)}
    >
      {Array.from({ length: rows }, (_, index) => (
        <div key={index} className="skeleton h-9 rounded-[5px]" />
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
        "flex items-start gap-2.5 rounded-[6px] border border-fault/30 bg-fault/5 p-3",
        className,
      )}
    >
      <CircleAlert className="mt-0.5 size-4 shrink-0 text-fault" />
      <div className="min-w-0 flex-1">
        <p className="text-[13px] font-semibold text-ink">{title}</p>
        <p className="mt-0.5 text-[13px] break-words text-ink-2">
          {errorMessage(error)}
        </p>
      </div>
      {onRetry && (
        <Button size="xs" onClick={onRetry}>
          <RotateCw className="size-3" />
          Try again
        </Button>
      )}
    </div>
  );
}

/** What to show when there's nothing here yet, and what to do about it. */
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
    <div className={cx("flex items-start gap-3 py-4", className)}>
      {icon && (
        <div className="mt-0.5 shrink-0 text-ink-3 [&_svg]:size-4">{icon}</div>
      )}
      <div className="grid min-w-0 justify-items-start gap-1">
        <p className="text-[13.5px] font-semibold text-ink">{title}</p>
        {children && (
          <div className="max-w-prose text-[13px] leading-relaxed text-ink-2">
            {children}
          </div>
        )}
        {action && <div className="mt-1.5">{action}</div>}
      </div>
    </div>
  );
}
