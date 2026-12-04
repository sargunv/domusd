import { Check, ChevronDown } from "lucide-react";
import { Select as Primitive } from "radix-ui";

import { cx } from "./cx";

export const ALL = "__all__";

export type SelectOption = {
  value: string;
  label: string;
  description?: string;
};

/** A compact dropdown. Pass {@link ALL} as a value for an "any" option. */
export function Select({
  value,
  onValueChange,
  options,
  label,
  showLabel = true,
  muted = false,
  disabled,
  variant = "default",
  className,
}: {
  value: string;
  onValueChange: (value: string) => void;
  options: readonly SelectOption[];
  label: string;
  showLabel?: boolean;
  /** Renders the selected value in muted text, e.g. for an unset placeholder option. */
  muted?: boolean;
  disabled?: boolean;
  /** `quiet` drops the border, for toolbars such as a composer's footer. */
  variant?: "default" | "quiet";
  className?: string;
}) {
  const hasDescriptions = options.some(
    (option) => option.description !== undefined,
  );
  return (
    <Primitive.Root
      value={value}
      onValueChange={onValueChange}
      disabled={disabled}
    >
      <Primitive.Trigger
        aria-label={label}
        className={cx(
          "inline-flex min-w-0 items-center justify-between rounded-[5px] disabled:opacity-50",
          variant === "quiet"
            ? "h-6 gap-1 px-1.5 text-[12px] text-ink-2 hover:bg-subtle hover:text-ink data-[state=open]:bg-subtle pointer-coarse:h-9"
            : "h-7 gap-1.5 border border-line bg-surface px-2 text-[13px] hover:border-line-strong pointer-coarse:h-9",
          className,
        )}
      >
        {showLabel && <span className="text-ink-3">{label}</span>}
        <span
          className={cx(
            "flex-1 truncate text-left",
            muted
              ? "font-normal text-ink-3"
              : cx("font-medium", variant === "default" && "text-ink"),
          )}
        >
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
          collisionPadding={8}
          className={cx(
            "z-50 max-h-[min(22rem,var(--radix-select-content-available-height))] min-w-[var(--radix-select-trigger-width)] overflow-hidden rounded-[6px] border border-line bg-surface shadow-[0_8px_24px_-8px_rgb(0_0_0/0.2)]",
            hasDescriptions && "max-w-[min(20rem,calc(100vw-2rem))]",
          )}
        >
          <Primitive.Viewport className="p-1">
            {options.map((option) => (
              <Primitive.Item
                key={option.value}
                value={option.value}
                className={cx(
                  "relative flex cursor-default rounded-[4px] pr-3 pl-7 text-[13px] text-ink outline-none select-none",
                  option.description !== undefined
                    ? "flex-col items-start gap-0.5 py-1.5"
                    : "h-7 items-center",
                  "data-[highlighted]:bg-subtle data-[state=checked]:font-medium",
                )}
              >
                <Primitive.ItemIndicator
                  className={cx(
                    "absolute left-2",
                    option.description !== undefined && "top-2",
                  )}
                >
                  <Check className="size-3.5 text-focus" />
                </Primitive.ItemIndicator>
                <Primitive.ItemText>{option.label}</Primitive.ItemText>
                {option.description !== undefined && (
                  <span className="text-[11.5px] leading-snug font-normal text-ink-3">
                    {option.description}
                  </span>
                )}
              </Primitive.Item>
            ))}
          </Primitive.Viewport>
        </Primitive.Content>
      </Primitive.Portal>
    </Primitive.Root>
  );
}
