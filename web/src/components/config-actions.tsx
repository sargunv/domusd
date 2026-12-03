import { RefreshCw, Undo2 } from "lucide-react";
import { useEffect, useState } from "react";

import { useReloadConfig, useRollbackConfig } from "../lib/mutations";
import { Button } from "../ui/button";
import { cx } from "../ui/cx";

export function ReloadButton({ size = "sm" }: { size?: "xs" | "sm" }) {
  const reload = useReloadConfig();
  return (
    <Button
      size={size}
      disabled={reload.isPending}
      onClick={() => reload.mutate()}
    >
      <RefreshCw
        className={cx("size-3.5", reload.isPending && "animate-spin")}
      />
      {reload.isPending ? "Reloading" : "Reload config"}
    </Button>
  );
}

/** How long Rollback stays armed waiting for a second press. */
const ROLLBACK_ARM_MS = 4000;

/**
 * Reverts the latest config commit and reloads: the first press arms it,
 * the second fires.
 */
export function RollbackButton({
  disabled,
  title,
  label = "Roll back latest",
  size = "sm",
}: {
  disabled: boolean;
  title: string;
  label?: string;
  size?: "xs" | "sm";
}) {
  const rollback = useRollbackConfig();
  const [armed, setArmed] = useState(false);

  useEffect(() => {
    if (!armed) {
      return;
    }
    const timer = window.setTimeout(() => setArmed(false), ROLLBACK_ARM_MS);
    return () => window.clearTimeout(timer);
  }, [armed]);

  let text = label;
  if (rollback.isPending) {
    text = "Rolling back";
  } else if (armed) {
    text = "Confirm rollback";
  }

  return (
    <Button
      size={size}
      variant={armed ? "danger" : "default"}
      disabled={disabled || rollback.isPending}
      onClick={() => {
        if (!armed) {
          setArmed(true);
          return;
        }
        setArmed(false);
        rollback.mutate();
      }}
      onBlur={() => setArmed(false)}
      title={title}
      aria-live="polite"
    >
      <Undo2
        className={cx("size-3.5", rollback.isPending && "animate-pulse-soft")}
      />
      {text}
    </Button>
  );
}
