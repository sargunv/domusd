import { SendHorizontal, Square } from "lucide-react";
import { useLayoutEffect, type ReactNode, type RefObject } from "react";

import { Button } from "../../ui/button";
import { cx } from "../../ui/cx";

const MAX_HEIGHT_PX = 224;

/**
 * The docked composer: a growing text field with Send, which becomes Stop
 * while a run is in flight. Enter sends; Shift+Enter starts a new line.
 */
export function PromptInput({
  value,
  onChange,
  onSubmit,
  onStop,
  running = false,
  sending = false,
  stopping = false,
  disabled = false,
  placeholder,
  inputRef,
  hint,
  className,
}: {
  value: string;
  onChange: (value: string) => void;
  onSubmit: () => void;
  onStop?: () => void;
  running?: boolean;
  sending?: boolean;
  stopping?: boolean;
  disabled?: boolean;
  placeholder: string;
  inputRef: RefObject<HTMLTextAreaElement | null>;
  hint?: ReactNode;
  className?: string;
}) {
  // Grow with the text, up to a limit, in every browser.
  useLayoutEffect(() => {
    const field = inputRef.current;
    if (field === null) {
      return;
    }
    field.style.height = "auto";
    field.style.height = `${Math.min(field.scrollHeight, MAX_HEIGHT_PX)}px`;
  }, [inputRef, value]);

  const empty = value.trim() === "";
  const canSend = !empty && !running && !sending && !disabled;

  return (
    <form
      className={cx(
        "rounded-[8px] border border-line bg-surface p-1 shadow-[0_1px_2px_rgb(0_0_0/0.04)] focus-within:border-focus",
        (disabled || running) && "bg-subtle shadow-none",
        className,
      )}
      onSubmit={(event) => {
        event.preventDefault();
        if (canSend) {
          onSubmit();
        }
      }}
    >
      <label htmlFor="agent-prompt" className="sr-only">
        Message the steward
      </label>
      <textarea
        id="agent-prompt"
        ref={inputRef}
        value={value}
        rows={1}
        placeholder={placeholder}
        disabled={disabled || running}
        aria-describedby={hint ? "agent-prompt-hint" : undefined}
        onChange={(event) => onChange(event.target.value)}
        onKeyDown={(event) => {
          if (
            event.key === "Enter" &&
            !event.shiftKey &&
            !event.nativeEvent.isComposing
          ) {
            event.preventDefault();
            if (canSend) {
              onSubmit();
            }
          }
        }}
        className="block max-h-56 min-h-10 w-full resize-none bg-transparent px-2.5 pt-2 pb-1 text-[15px] leading-6 text-ink placeholder:text-ink-3 focus:outline-none disabled:cursor-not-allowed disabled:text-ink-2"
      />
      <div className="flex items-center justify-between gap-3 pt-0.5 pl-2.5">
        <p
          id="agent-prompt-hint"
          className="min-w-0 truncate text-[11.5px] text-ink-3"
        >
          {hint}
        </p>
        {running ? (
          <Button
            variant="danger"
            onClick={onStop}
            disabled={stopping || onStop === undefined}
            aria-label="Stop the steward"
          >
            <Square className="size-2.5 fill-current" />
            {stopping ? "Stopping" : "Stop"}
          </Button>
        ) : (
          <Button type="submit" variant="primary" disabled={!canSend}>
            <SendHorizontal className="size-3.5" />
            {sending ? "Sending" : "Send"}
          </Button>
        )}
      </div>
    </form>
  );
}
