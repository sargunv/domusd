import { Check, ChevronDown } from "lucide-react";
import { Select as Primitive } from "radix-ui";

import { cx } from "./cx";

export const ALL = "__all__";

/** A compact dropdown. Pass {@link ALL} as a value for an "any" option. */
export function Select({
  value,
  onValueChange,
  options,
  label,
  showLabel = true,
  disabled,
  className,
}: {
  value: string;
  onValueChange: (value: string) => void;
  options: readonly { value: string; label: string }[];
  label: string;
  showLabel?: boolean;
  disabled?: boolean;
  className?: string;
}) {
  return (
    <Primitive.Root
      value={value}
      onValueChange={onValueChange}
      disabled={disabled}
    >
      <Primitive.Trigger
        aria-label={label}
        className={cx(
          "inline-flex h-7 min-w-0 items-center justify-between gap-1.5 rounded-[5px] border border-line bg-surface px-2 text-[13px]",
          "hover:border-line-strong disabled:opacity-50",
          className,
        )}
      >
        {showLabel && <span className="text-ink-3">{label}</span>}
        <span className="flex-1 truncate text-left font-medium text-ink">
          <Primitive.Value />
        </span>
        <Primitive.Icon>
          <ChevronDown className="size-3.5 text-ink-3" />
        </Primitive.Icon>
      </Primitive.Trigger>
      <Primitive.Portal>
        <Primitive.Content
          position="popper"
          sideOffset={4}
          className="z-50 max-h-[min(22rem,var(--radix-select-content-available-height))] min-w-[var(--radix-select-trigger-width)] overflow-hidden rounded-[6px] border border-line bg-surface shadow-[0_8px_24px_-8px_rgb(0_0_0/0.2)]"
        >
          <Primitive.Viewport className="p-1">
            {options.map((option) => (
              <Primitive.Item
                key={option.value}
                value={option.value}
                className={cx(
                  "relative flex h-7 cursor-default items-center rounded-[4px] pr-3 pl-7 text-[13px] text-ink outline-none select-none",
                  "data-[highlighted]:bg-subtle data-[state=checked]:font-medium",
                )}
              >
                <Primitive.ItemIndicator className="absolute left-2">
                  <Check className="size-3.5 text-focus" />
                </Primitive.ItemIndicator>
                <Primitive.ItemText>{option.label}</Primitive.ItemText>
              </Primitive.Item>
            ))}
          </Primitive.Viewport>
        </Primitive.Content>
      </Primitive.Portal>
    </Primitive.Root>
  );
}
