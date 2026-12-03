import { ToggleGroup } from "radix-ui";

import { cx } from "./cx";

/** A row of latching keys where exactly one is down. */
export function Segmented<T extends string>({
  value,
  onValueChange,
  options,
  label,
  className,
}: {
  value: T;
  onValueChange: (value: T) => void;
  options: readonly { value: T; label: string; count?: number }[];
  label: string;
  className?: string;
}) {
  return (
    <ToggleGroup.Root
      type="single"
      value={value}
      aria-label={label}
      onValueChange={(next) => {
        const option = options.find((item) => item.value === next);
        if (option) {
          onValueChange(option.value);
        }
      }}
      className={cx(
        "well inline-flex flex-wrap gap-1 rounded-[11px] p-1",
        className,
      )}
    >
      {options.map((option) => (
        <ToggleGroup.Item
          key={option.value}
          value={option.value}
          className={cx(
            "inline-flex h-8 items-center gap-1.5 rounded-[7px] px-3 text-sm font-medium",
            "text-ink-2 hover:text-ink",
            "data-[state=on]:cap data-[state=on]:text-ink",
          )}
        >
          {option.label}
          {option.count !== undefined && (
            <span className="text-xs text-ink-3 tabular-nums">
              {option.count}
            </span>
          )}
        </ToggleGroup.Item>
      ))}
    </ToggleGroup.Root>
  );
}
