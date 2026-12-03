import { CircleAlert, RotateCw } from "lucide-react";
import { memo, type ReactNode } from "react";
import { Streamdown } from "streamdown";

import "streamdown/styles.css";

import { formatClock, formatTimestamp } from "../../lib/time";
import { Button } from "../../ui/button";
import { cx } from "../../ui/cx";

/** One turn in a conversation, from the person or the steward. */
export function Message({
  from,
  children,
  className,
}: {
  from: "user" | "assistant";
  children: ReactNode;
  className?: string;
}) {
  return (
    <article
      data-from={from}
      className={cx(
        from === "user"
          ? "flex flex-col items-end gap-1"
          : "flex min-w-0 flex-col gap-2.5",
        className,
      )}
    >
      {children}
    </article>
  );
}

/** A turn's author and time, with room for a status on the right. */
export function MessageMeta({
  author,
  at,
  children,
}: {
  author: string;
  at?: string;
  children?: ReactNode;
}) {
  return (
    <p className="flex min-h-5 flex-wrap items-center gap-x-2 gap-y-1">
      <span className="text-[12.5px] font-semibold text-ink capitalize">
        {author}
      </span>
      {at !== undefined && <MessageTime iso={at} />}
      {children}
    </p>
  );
}

export function MessageTime({ iso }: { iso: string }) {
  return (
    <time
      dateTime={iso}
      title={formatTimestamp(iso)}
      className="text-[11.5px] text-ink-3 tabular-nums"
    >
      {formatClock(iso)}
    </time>
  );
}

/** Images sent with a prompt, as small rounded thumbnails. */
function BubbleImages({
  images,
  pending,
}: {
  images: readonly { name?: string | null; url: string }[];
  pending: boolean;
}) {
  return (
    <ul
      aria-label="Attached images"
      className={cx(
        "flex max-w-[min(38rem,88%)] flex-wrap justify-end gap-1.5",
        pending && "opacity-70",
      )}
    >
      {images.map((image, index) => (
        <li
          key={`${index}:${image.name ?? ""}`}
          title={image.name ?? undefined}
          className="overflow-hidden rounded-[8px] border border-line bg-subtle"
        >
          <img
            src={image.url}
            alt={image.name ?? "Attached image"}
            className="block size-24 object-cover sm:size-28"
          />
        </li>
      ))}
    </ul>
  );
}

/** A prompt the person sent, with any images that went with it. */
export function UserBubble({
  children,
  images = [],
  at,
  pending = false,
}: {
  children: string;
  images?: readonly { name?: string | null; url: string }[];
  at?: string;
  pending?: boolean;
}) {
  return (
    <>
      {images.length > 0 && <BubbleImages images={images} pending={pending} />}
      {children.trim() !== "" && (
        <div
          className={cx(
            "max-w-[min(38rem,88%)] rounded-[10px] rounded-br-[3px] bg-subtle px-3.5 py-2 text-[15px] leading-relaxed break-words whitespace-pre-wrap text-ink",
            pending && "opacity-70",
          )}
        >
          {children}
        </div>
      )}
      {pending ? (
        <span className="text-[11.5px] text-ink-3">Sending…</span>
      ) : (
        at !== undefined && <MessageTime iso={at} />
      )}
    </>
  );
}

/**
 * Markdown from the steward. Unterminated syntax such as an open code fence
 * or a half-written table renders sensibly mid-stream. Pacing is handled by
 * the caller, so no per-token animation runs here.
 */
export const MessageResponse = memo(function MessageResponse({
  children,
  streaming = false,
  muted = false,
  className,
}: {
  children: string;
  streaming?: boolean;
  muted?: boolean;
  className?: string;
}) {
  return (
    <Streamdown
      className={cx(
        "ai-markdown min-w-0",
        muted && "ai-markdown-muted",
        className,
      )}
      mode={streaming ? "streaming" : "static"}
      isAnimating={streaming}
      animated={false}
      controls={{
        code: { copy: true, download: false },
        table: { copy: true, download: false, fullscreen: true },
        mermaid: false,
      }}
      linkSafety={{ enabled: false }}
    >
      {children}
    </Streamdown>
  );
});

/** A run that ended in an error, with a way to try again. */
export function MessageError({
  title = "The steward stopped before finishing",
  message,
  onRetry,
  retrying = false,
}: {
  title?: string;
  message: string;
  onRetry?: () => void;
  retrying?: boolean;
}) {
  return (
    <div
      role="alert"
      className="flex flex-col gap-2.5 rounded-[6px] border border-fault/30 bg-fault/5 p-3 sm:flex-row sm:items-start"
    >
      <CircleAlert className="mt-0.5 size-4 shrink-0 text-fault" />
      <div className="min-w-0 flex-1">
        <p className="text-[13px] font-semibold text-ink">{title}</p>
        <p className="mt-1 font-mono text-[12px] leading-relaxed break-words whitespace-pre-wrap text-ink-2">
          {message}
        </p>
      </div>
      {onRetry !== undefined && (
        <Button
          size="xs"
          onClick={onRetry}
          disabled={retrying}
          className="self-start"
        >
          <RotateCw className="size-3" />
          Retry
        </Button>
      )}
    </div>
  );
}
