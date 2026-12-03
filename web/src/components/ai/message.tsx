import { Bot, CircleAlert, RotateCw } from "lucide-react";
import { memo, type ReactNode } from "react";
import { Streamdown } from "streamdown";

import "streamdown/styles.css";

import { formatClock, formatTimestamp } from "../../lib/time";
import { cx } from "../../ui/cx";
import { Key } from "../../ui/key";

/** One turn in a conversation, from the person or the agent. */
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
          : "grid grid-cols-[minmax(0,1fr)] gap-x-3 sm:grid-cols-[2rem_minmax(0,1fr)]",
        className,
      )}
    >
      {children}
    </article>
  );
}

/** The agent's mark beside its turns. Its lamp glows while it works. */
export function MessageAvatar({ busy = false }: { busy?: boolean }) {
  return (
    <span
      aria-hidden
      className="cap relative hidden size-8 shrink-0 items-center justify-center rounded-[9px] sm:flex"
    >
      <Bot className="size-4 text-ink-2" strokeWidth={1.75} />
      {busy && (
        <span className="lamp-lit animate-converge absolute -top-0.5 -right-0.5 size-2 rounded-full" />
      )}
    </span>
  );
}

/** The column holding an agent turn's reasoning, tools and reply. */
export function MessageContent({
  children,
  className,
}: {
  children: ReactNode;
  className?: string;
}) {
  return (
    <div className={cx("flex min-w-0 flex-col gap-3", className)}>
      {children}
    </div>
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
    <p className="flex min-h-8 flex-wrap items-center gap-x-2 gap-y-1">
      <span className="text-sm font-semibold text-ink-2 capitalize">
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
      className="text-xs text-ink-3 tabular-nums"
    >
      {formatClock(iso)}
    </time>
  );
}

/** A prompt the person sent. */
export function UserBubble({
  children,
  at,
  pending = false,
}: {
  children: string;
  at?: string;
  pending?: boolean;
}) {
  return (
    <>
      <div
        className={cx(
          "cap max-w-[min(40rem,88%)] rounded-[16px] rounded-br-[5px] px-4 py-2.5 leading-relaxed break-words whitespace-pre-wrap text-ink",
          pending && "opacity-70",
        )}
      >
        {children}
      </div>
      {pending ? (
        <span className="text-xs text-ink-3">Sending…</span>
      ) : (
        at !== undefined && <MessageTime iso={at} />
      )}
    </>
  );
}

/**
 * Markdown from the agent, rendered as it streams. Unterminated syntax such
 * as an open code fence or a half-written table renders sensibly mid-stream.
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
      animated={streaming ? { animation: "fadeIn", duration: 160 } : false}
      caret={streaming && !muted ? "block" : undefined}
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
  title = "The agent stopped before finishing",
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
      className="flex flex-col gap-3 rounded-[12px] border border-fault/40 bg-[color-mix(in_oklab,var(--fault)_8%,transparent)] p-3.5 sm:flex-row sm:items-start"
    >
      <CircleAlert className="mt-0.5 size-5 shrink-0 text-fault" />
      <div className="min-w-0 flex-1">
        <p className="font-semibold text-ink">{title}</p>
        <p className="mt-1 font-mono text-[13px] leading-relaxed break-words whitespace-pre-wrap text-ink-2">
          {message}
        </p>
      </div>
      {onRetry !== undefined && (
        <Key
          size="sm"
          onClick={onRetry}
          disabled={retrying}
          className="self-start"
        >
          <RotateCw className="size-3.5" />
          Retry
        </Key>
      )}
    </div>
  );
}
