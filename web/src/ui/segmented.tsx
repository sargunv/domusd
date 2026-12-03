import { ToggleGroup } from "radix-ui";

import { cx } from "./cx";

/** A row of options where exactly one is selected. */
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
        "inline-flex shrink-0 rounded-[6px] bg-subtle p-0.5",
        className,
      )}
    >
      {options.map((option) => (
        <ToggleGroup.Item
          key={option.value}
          value={option.value}
          className={cx(
            "inline-flex h-6 items-center gap-1.5 rounded-[4px] px-2 text-[12.5px] font-medium whitespace-nowrap pointer-coarse:h-10 pointer-coarse:px-2.5",
            "text-ink-2 hover:text-ink",
            "data-[state=on]:bg-surface data-[state=on]:text-ink data-[state=on]:shadow-[0_0_0_1px_var(--border),0_1px_1px_rgb(0_0_0/0.04)]",
          )}
        >
          {option.label}
          {option.count !== undefined && (
            <span className="text-[11.5px] text-ink-3 tabular-nums">
              {option.count}
            </span>
          )}
        </ToggleGroup.Item>
      ))}
    </ToggleGroup.Root>
  );
}
