import { Switch } from "radix-ui";

import { cx } from "./cx";

/**
 * An on/off switch. Lights and switches use `lit`, which turns amber when
 * on; settings use `focus`.
 */
export function Toggle({
  checked,
  onCheckedChange,
  disabled,
  label,
  tone = "lit",
  pending = false,
  className,
}: {
  checked: boolean;
  onCheckedChange: (checked: boolean) => void;
  disabled?: boolean;
  label: string;
  tone?: "lit" | "focus";
  pending?: boolean;
  className?: string;
}) {
  return (
    <Switch.Root
      checked={checked}
      onCheckedChange={onCheckedChange}
      disabled={disabled}
      aria-label={label}
      className={cx(
        "touch-hit relative inline-flex h-[18px] w-8 shrink-0 items-center rounded-full p-0.5",
        "bg-line-strong transition-colors duration-150 motion-reduce:transition-none",
        tone === "lit"
          ? "data-[state=checked]:bg-lit"
          : "data-[state=checked]:bg-focus",
        "disabled:cursor-not-allowed disabled:opacity-50",
        pending && "animate-pulse-soft",
        className,
      )}
    >
      <Switch.Thumb
        className={cx(
          "block size-3.5 rounded-full bg-white shadow-[0_1px_2px_rgb(0_0_0/0.25)]",
          "transition-transform duration-150 data-[state=checked]:translate-x-3.5 motion-reduce:transition-none",
        )}
      />
    </Switch.Root>
  );
}
