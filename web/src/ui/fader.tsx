import { Slider } from "radix-ui";

import { cx } from "./cx";

/** A horizontal fader. `onCommit` fires once the thumb is released. */
export function Fader({
  value,
  onChange,
  onCommit,
  label,
  min = 0,
  max = 100,
  step = 1,
  disabled,
  tone = "lamp",
  className,
}: {
  value: number;
  onChange: (value: number) => void;
  onCommit: (value: number) => void;
  label: string;
  min?: number;
  max?: number;
  step?: number;
  disabled?: boolean;
  tone?: "lamp" | "signal";
  className?: string;
}) {
  return (
    <Slider.Root
      value={[value]}
      min={min}
      max={max}
      step={step}
      disabled={disabled}
      onValueChange={([next]) => {
        if (next !== undefined) {
          onChange(next);
        }
      }}
      onValueCommit={([next]) => {
        if (next !== undefined) {
          onCommit(next);
        }
      }}
      className={cx(
        "relative flex h-9 w-full touch-none items-center select-none",
        "data-[disabled]:opacity-50",
        className,
      )}
    >
      <Slider.Track className="well relative h-2.5 grow overflow-hidden rounded-full">
        <Slider.Range
          className={cx(
            "absolute h-full rounded-full",
            tone === "lamp"
              ? "bg-lamp shadow-[0_0_10px_var(--lamp)]"
              : "bg-signal",
          )}
        />
      </Slider.Track>
      <Slider.Thumb
        aria-label={label}
        className="cap flex h-8 w-[18px] flex-col items-center justify-center gap-[3px] rounded-[6px]"
      >
        <span aria-hidden className="h-px w-2 bg-ink-3" />
        <span aria-hidden className="h-px w-2 bg-ink-3" />
        <span aria-hidden className="h-px w-2 bg-ink-3" />
      </Slider.Thumb>
    </Slider.Root>
  );
}
