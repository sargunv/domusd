import { SendHorizontal, Square } from "lucide-react";
import { useLayoutEffect, type ReactNode, type RefObject } from "react";

import { cx } from "../../ui/cx";
import { Key } from "../../ui/key";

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
        "well rounded-[16px] p-1.5 focus-within:outline-2 focus-within:outline-offset-2 focus-within:outline-signal",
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
        Message the agent
      </label>
      <textarea
        id="agent-prompt"
        ref={inputRef}
        value={value}
        rows={1}
        placeholder={placeholder}
        disabled={disabled}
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
        className="block max-h-56 min-h-11 w-full resize-none bg-transparent px-3 pt-2.5 pb-1 text-[15px] leading-6 text-ink placeholder:text-ink-3 focus:outline-none disabled:opacity-60"
      />
      <div className="flex items-center justify-between gap-3 pt-1 pl-3">
        <p className="min-w-0 truncate text-xs text-ink-3">{hint}</p>
        {running ? (
          <Key
            size="sm"
            tone="danger"
            onClick={onStop}
            disabled={stopping || onStop === undefined}
            aria-label="Stop the agent"
          >
            <Square className="size-3 fill-current" />
            {stopping ? "Stopping" : "Stop"}
          </Key>
        ) : (
          <Key
            type="submit"
            size="sm"
            disabled={!canSend}
            aria-label="Send"
            className="font-semibold"
          >
            <SendHorizontal className="size-3.5 text-signal" />
            {sending ? "Sending" : "Send"}
          </Key>
        )}
      </div>
    </form>
  );
}
