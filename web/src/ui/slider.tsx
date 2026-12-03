import { Slider as Primitive } from "radix-ui";

import { cx } from "./cx";

/** A slim horizontal slider. `onCommit` fires once the thumb is released. */
export function Slider({
  value,
  onChange,
  onCommit,
  label,
  min = 0,
  max = 100,
  step = 1,
  disabled,
  tone = "lit",
  dim = false,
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
  tone?: "lit" | "focus" | "ink";
  /** Draws the filled part in grey, e.g. for a light that's off. */
  dim?: boolean;
  className?: string;
}) {
  let range = "bg-ink-2";
  if (dim) {
    range = "bg-line-strong";
  } else if (tone === "lit") {
    range = "bg-lit";
  } else if (tone === "focus") {
    range = "bg-focus";
  }
  return (
    <Primitive.Root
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
        "group/slider relative flex h-5 w-full touch-none items-center select-none pointer-coarse:h-10",
        "data-[disabled]:opacity-50",
        className,
      )}
    >
      <Primitive.Track className="relative h-1 grow overflow-hidden rounded-full bg-subtle shadow-[inset_0_0_0_1px_var(--border)]">
        <Primitive.Range
          className={cx("absolute h-full rounded-full", range)}
        />
      </Primitive.Track>
      <Primitive.Thumb
        aria-label={label}
        className={cx(
          "touch-hit block size-3.5 rounded-full border border-line-strong bg-white shadow-[0_1px_2px_rgb(0_0_0/0.28)] pointer-coarse:size-5",
          "transition-transform duration-100 hover:scale-110 motion-reduce:transition-none",
        )}
      />
    </Primitive.Root>
  );
}
