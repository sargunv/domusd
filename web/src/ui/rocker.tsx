import { Switch } from "radix-ui";

import { cx } from "./cx";

/**
 * A rocker paddle. Up is on. The paddle shows the commanded position; pair
 * it with a {@link Lamp} for what the device reports.
 */
export function Rocker({
  checked,
  onCheckedChange,
  disabled,
  label,
  size = "md",
}: {
  checked: boolean;
  onCheckedChange: (checked: boolean) => void;
  disabled?: boolean;
  label: string;
  size?: "sm" | "md";
}) {
  return (
    <Switch.Root
      checked={checked}
      onCheckedChange={onCheckedChange}
      disabled={disabled}
      aria-label={label}
      className={cx(
        "well group relative flex shrink-0 flex-col justify-start rounded-[11px] p-[3px]",
        "disabled:opacity-50",
        size === "md" ? "h-[74px] w-12" : "h-[46px] w-8 rounded-[8px]",
      )}
    >
      <Switch.Thumb
        className={cx(
          "cap flex w-full flex-col items-center justify-center",
          "transition-transform duration-150 ease-out motion-reduce:transition-none",
          size === "md"
            ? "h-[38px] rounded-[8px] data-[state=unchecked]:translate-y-[30px]"
            : "h-[22px] rounded-[6px] data-[state=unchecked]:translate-y-[18px]",
        )}
      >
        <span
          aria-hidden
          className={cx(
            "rounded-full bg-ink-3 transition-colors",
            "group-data-[state=checked]:bg-ink",
            size === "md" ? "h-[3px] w-4" : "h-[2px] w-2.5",
          )}
        />
      </Switch.Thumb>
    </Switch.Root>
  );
}
