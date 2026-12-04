import { ImagePlus, SendHorizontal, Square, X } from "lucide-react";
import {
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
  type RefObject,
} from "react";

import {
  ATTACHMENT_TYPES,
  MAX_ATTACHMENTS,
  type DraftAttachment,
} from "../../lib/attachments";
import { Button } from "../../ui/button";
import { cx } from "../../ui/cx";

const MAX_HEIGHT_PX = 224;

function hasFiles(types: readonly string[]): boolean {
  return types.includes("Files");
}

/** Images waiting to go with the next message, each removable. */
function Attachments({
  items,
  onRemove,
}: {
  items: readonly DraftAttachment[];
  onRemove: (id: string) => void;
}) {
  return (
    <ul
      aria-label="Attached images"
      className="flex flex-wrap gap-1.5 px-1.5 pt-1.5"
    >
      {items.map((item) => (
        <li
          key={item.id}
          className="flex h-11 max-w-52 items-center gap-2 rounded-[6px] border border-line bg-bg py-1 pr-1 pl-1"
        >
          <img
            src={item.url}
            alt=""
            className="size-9 shrink-0 rounded-[4px] object-cover shadow-[inset_0_0_0_1px_var(--border)]"
          />
          <span
            className="min-w-0 flex-1 truncate text-[12px] text-ink-2"
            title={item.name}
          >
            {item.name}
          </span>
          <button
            type="button"
            onClick={() => onRemove(item.id)}
            aria-label={`Remove ${item.name}`}
            className="touch-hit flex size-6 shrink-0 items-center justify-center rounded-[4px] text-ink-3 hover:bg-subtle hover:text-ink"
          >
            <X className="size-3.5" />
          </button>
        </li>
      ))}
    </ul>
  );
}

/**
 * The docked composer: a growing text field with Send, which becomes Stop
 * while a run is in flight. Enter sends; Shift+Enter starts a new line.
 * Images can be attached with the picker, pasted, or dropped on it.
 */
export function PromptInput({
  value,
  onChange,
  onSubmit,
  onStop,
  attachments = [],
  onAddFiles,
  onRemoveAttachment,
  toolbar,
  running = false,
  sending = false,
  stopping = false,
  disabled = false,
  placeholder,
  inputRef,
  className,
}: {
  value: string;
  onChange: (value: string) => void;
  onSubmit: () => void;
  onStop?: () => void;
  attachments?: readonly DraftAttachment[];
  /** Images picked, pasted or dropped; the caller checks and reads them. */
  onAddFiles?: (files: File[]) => void;
  onRemoveAttachment?: (id: string) => void;
  /** Controls for the footer's left side, such as a model picker. */
  toolbar?: ReactNode;
  running?: boolean;
  sending?: boolean;
  stopping?: boolean;
  disabled?: boolean;
  placeholder: string;
  inputRef: RefObject<HTMLTextAreaElement | null>;
  className?: string;
}) {
  const picker = useRef<HTMLInputElement>(null);
  const [dragging, setDragging] = useState(false);

  // Grow with the text, up to a limit, in every browser.
  useLayoutEffect(() => {
    const field = inputRef.current;
    if (field === null) {
      return;
    }
    field.style.height = "auto";
    field.style.height = `${Math.min(field.scrollHeight, MAX_HEIGHT_PX)}px`;
  }, [inputRef, value]);

  const empty = value.trim() === "" && attachments.length === 0;
  const canSend = !empty && !running && !sending && !disabled;
  const canAttach =
    onAddFiles !== undefined &&
    !disabled &&
    !running &&
    attachments.length < MAX_ATTACHMENTS;

  return (
    <form
      className={cx(
        "rounded-[8px] border border-line bg-surface p-1 shadow-[0_1px_2px_rgb(0_0_0/0.04)] focus-within:border-focus",
        (disabled || running) && "bg-subtle shadow-none",
        dragging && "border-focus bg-focus/5",
        className,
      )}
      onSubmit={(event) => {
        event.preventDefault();
        if (canSend) {
          onSubmit();
        }
      }}
      onDragOver={(event) => {
        if (!canAttach || !hasFiles([...event.dataTransfer.types])) {
          return;
        }
        event.preventDefault();
        event.dataTransfer.dropEffect = "copy";
        setDragging(true);
      }}
      onDragLeave={(event) => {
        if (
          !(event.relatedTarget instanceof Node) ||
          !event.currentTarget.contains(event.relatedTarget)
        ) {
          setDragging(false);
        }
      }}
      onDrop={(event) => {
        setDragging(false);
        if (!canAttach || event.dataTransfer.files.length === 0) {
          return;
        }
        event.preventDefault();
        onAddFiles([...event.dataTransfer.files]);
      }}
    >
      {attachments.length > 0 && onRemoveAttachment !== undefined && (
        <Attachments items={attachments} onRemove={onRemoveAttachment} />
      )}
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
        aria-keyshortcuts="Enter Shift+Enter"
        onChange={(event) => onChange(event.target.value)}
        onPaste={(event) => {
          if (!canAttach) {
            return;
          }
          const images = [...event.clipboardData.files].filter((file) =>
            file.type.startsWith("image/"),
          );
          if (images.length === 0) {
            return;
          }
          // Keep any text that came along; take the images as attachments.
          if (event.clipboardData.getData("text/plain") === "") {
            event.preventDefault();
          }
          onAddFiles(images);
        }}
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
      <div className="flex min-w-0 flex-wrap items-center gap-1 pt-0.5">
        {onAddFiles !== undefined && (
          <>
            <input
              ref={picker}
              type="file"
              accept={ATTACHMENT_TYPES.join(",")}
              multiple
              hidden
              onChange={(event) => {
                const files = [...(event.target.files ?? [])];
                event.target.value = "";
                if (files.length > 0) {
                  onAddFiles(files);
                }
              }}
            />
            <Button
              variant="ghost"
              size="icon"
              aria-label="Attach images"
              title="Attach images (PNG, JPEG, WebP or GIF, up to 4)"
              disabled={!canAttach}
              onClick={() => picker.current?.click()}
            >
              <ImagePlus className="size-4" />
            </Button>
          </>
        )}
        <div className="flex min-w-0 flex-wrap items-center gap-0.5">
          {toolbar}
        </div>
        {running ? (
          <Button
            variant="danger"
            className="ml-auto"
            onClick={onStop}
            disabled={stopping || onStop === undefined}
            aria-label="Stop the steward"
            title="Stop. A run keeps going if you leave or refresh this page."
          >
            <Square className="size-2.5 fill-current" />
            {stopping ? "Stopping" : "Stop"}
          </Button>
        ) : (
          <Button
            type="submit"
            variant="primary"
            className="ml-auto"
            disabled={!canSend}
            title="Send (Enter). Shift+Enter starts a new line."
          >
            <SendHorizontal className="size-3.5" />
            {sending ? "Sending" : "Send"}
          </Button>
        )}
      </div>
    </form>
  );
}
