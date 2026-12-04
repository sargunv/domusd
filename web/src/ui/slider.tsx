import { Slider as Primitive } from "radix-ui";
import { useRef } from "react";

import { cx } from "./cx";

/**
 * A slim horizontal slider. `onCommit` fires once the thumb is released.
 * On touch screens, vertical swipes pass through to scroll the page and only
 * dragging the thumb moves the value, so scrolling past a slider never jumps it.
 */
export function Slider({
  value,
  onChange,
  onCommit,
  onCancel,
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
  onCancel?: () => void;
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
  const dragging = useRef(false);
  const committed = useRef(false);
  let range = "bg-ink-2";
  if (dim) {
    range = "bg-line-strong";
  } else if (tone === "lit") {
    range = "bg-lit";
  } else if (tone === "focus") {
    range = "bg-focus";
  }
  const cancelDrag = () => {
    if (!dragging.current) {
      return;
    }
    dragging.current = false;
    onCancel?.();
  };
  return (
    <Primitive.Root
      value={[value]}
      min={min}
      max={max}
      step={step}
      disabled={disabled}
      onPointerDown={(event) => {
        const onThumb =
          event.target instanceof Element &&
          event.target.closest('[role="slider"]') !== null;
        if (event.pointerType !== "mouse" && !onThumb) {
          event.preventDefault();
          return;
        }
        dragging.current = true;
        committed.current = false;
      }}
      onPointerUp={() => {
        // Radix skips onValueCommit when the user drags back to the starting
        // value; clear any active draft once the pointer finishes.
        window.queueMicrotask(() => {
          if (dragging.current && !committed.current) {
            dragging.current = false;
            onCancel?.();
          }
        });
      }}
      onPointerCancel={cancelDrag}
      onValueChange={([next]) => {
        if (next !== undefined) {
          onChange(next);
        }
      }}
      onValueCommit={([next]) => {
        dragging.current = false;
        committed.current = true;
        if (next !== undefined) {
          onCommit(next);
        }
      }}
      className={cx(
        "group/slider relative flex h-5 w-full touch-pan-y items-center select-none pointer-coarse:h-10",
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
        onPointerCancel={cancelDrag}
        className={cx(
          "touch-hit block size-3.5 touch-none rounded-full border border-line-strong bg-white shadow-[0_1px_2px_rgb(0_0_0/0.28)] pointer-coarse:size-6",
          "transition-transform duration-100 hover:scale-110 motion-reduce:transition-none",
        )}
      />
    </Primitive.Root>
  );
}
