import { Check, ChevronDown } from "lucide-react";
import { Select as Primitive } from "radix-ui";

import { cx } from "./cx";

export const ALL = "__all__";

/** A labelled dropdown. Pass {@link ALL} as a value for an "any" option. */
export function Select({
  value,
  onValueChange,
  options,
  label,
  className,
}: {
  value: string;
  onValueChange: (value: string) => void;
  options: readonly { value: string; label: string }[];
  label: string;
  className?: string;
}) {
  return (
    <Primitive.Root value={value} onValueChange={onValueChange}>
      <Primitive.Trigger
        aria-label={label}
        className={cx(
          "cap inline-flex h-10 min-w-40 items-center justify-between gap-2 rounded-[9px] px-3 text-[15px]",
          "data-[placeholder]:text-ink-2",
          className,
        )}
      >
        <span className="text-ink-3">{label}</span>
        <span className="flex-1 truncate text-left font-medium">
          <Primitive.Value />
        </span>
        <Primitive.Icon>
          <ChevronDown className="size-4 text-ink-2" />
        </Primitive.Icon>
      </Primitive.Trigger>
      <Primitive.Portal>
        <Primitive.Content
          position="popper"
          sideOffset={6}
          className="plate z-50 max-h-[min(24rem,var(--radix-select-content-available-height))] min-w-[var(--radix-select-trigger-width)] overflow-hidden rounded-[12px]"
        >
          <Primitive.Viewport className="p-1">
            {options.map((option) => (
              <Primitive.Item
                key={option.value}
                value={option.value}
                className={cx(
                  "relative flex h-9 cursor-default items-center rounded-[7px] pr-3 pl-8 text-[15px] outline-none select-none",
                  "data-[highlighted]:bg-cap data-[state=checked]:font-semibold",
                )}
              >
                <Primitive.ItemIndicator className="absolute left-2.5">
                  <Check className="size-4 text-signal" />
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
