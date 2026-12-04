import type { DiffFileInput, FileContents } from "@pierre/diffs";
import { MultiFileDiff } from "@pierre/diffs/react";
import { useQuery } from "@tanstack/react-query";
import { useLayoutEffect, useState } from "react";

import type { ConfigDiffFile } from "../lib/api";
import { configDiffQuery } from "../lib/queries";
import { readString, writeString } from "../lib/storage";
import { formatRelative, formatTimestamp, useNow } from "../lib/time";
import { cx } from "../ui/cx";
import { Segmented } from "../ui/segmented";
import { Empty, ErrorState, Loading } from "../ui/state";

export type DiffLayout = "split" | "unified";

const LAYOUT_KEY = "domusd:diff:layout";

/** Minimum diff-pane width (px) before side-by-side split view is usable. */
const SPLIT_MIN_WIDTH = 760;

/**
 * Container-responsive diff layout: narrow viewports and side drawers always
 * use unified diffs (with no toggle); wider containers default to split and
 * remember an optional preference in localStorage.
 *
 * Uses a callback ref + `useLayoutEffect` so containers that mount after an
 * initial loading/empty state still attach `ResizeObserver` and measure
 * synchronously before paint.
 */
export function useResponsiveDiffLayout(storageKey = LAYOUT_KEY): {
  containerRef: (node: HTMLElement | null) => void;
  layout: DiffLayout;
  setLayout: (layout: DiffLayout) => void;
  canSplit: boolean;
} {
  const [node, setNode] = useState<HTMLElement | null>(null);
  const [canSplit, setCanSplit] = useState(false);
  const [preferred, setPreferred] = useState<DiffLayout>(() => {
    const stored = readString(storageKey);
    if (stored === "split" || stored === "unified") {
      return stored;
    }
    return "split";
  });

  useLayoutEffect(() => {
    if (node === null) {
      return;
    }
    const update = (width: number) => {
      setCanSplit(width >= SPLIT_MIN_WIDTH);
    };
    update(node.getBoundingClientRect().width);
    if (typeof ResizeObserver === "undefined") {
      return;
    }
    const observer = new ResizeObserver((entries) => {
      const width = entries[0]?.contentRect.width;
      if (width !== undefined) {
        update(width);
      }
    });
    observer.observe(node);
    return () => observer.disconnect();
  }, [node]);

  return {
    containerRef: setNode,
    layout: canSplit ? preferred : "unified",
    setLayout: (next) => {
      setPreferred(next);
      writeString(storageKey, next);
    },
    canSplit,
  };
}

export function DiffLayoutToggle({
  value,
  onChange,
}: {
  value: DiffLayout;
  onChange: (layout: DiffLayout) => void;
}) {
  return (
    <Segmented
      label="Diff layout"
      value={value}
      onValueChange={onChange}
      options={[
        { value: "split", label: "Split" },
        { value: "unified", label: "Unified" },
      ]}
    />
  );
}

/** Starlark highlights as Python; TOML as itself. */
function language(path: string): string | undefined {
  if (path.endsWith(".star") || path.endsWith(".bzl")) {
    return "python";
  }
  if (path.endsWith(".toml")) {
    return "toml";
  }
  return undefined;
}

function contents(
  hash: string,
  path: string,
  text: string,
  side: string,
): FileContents {
  const lang = language(path);
  return {
    name: path,
    contents: text,
    cacheKey: `${hash}:${side}:${path}`,
    ...(lang === undefined ? {} : { lang }),
  };
}

/** A file's change as the diff renderer wants it, or null if it's empty. */
function diffInput(hash: string, file: ConfigDiffFile): DiffFileInput | null {
  const added = file.old_content === "";
  const removed = file.new_content === "";
  if (added && removed) {
    return null;
  }
  if (added) {
    return {
      oldFile: null,
      newFile: contents(hash, file.path, file.new_content, "new"),
    };
  }
  if (removed) {
    return {
      oldFile: contents(hash, file.path, file.old_content, "old"),
      newFile: null,
    };
  }
  return {
    oldFile: contents(hash, file.path, file.old_content, "old"),
    newFile: contents(hash, file.path, file.new_content, "new"),
  };
}

export function FileChange({
  hash,
  file,
  layout,
}: {
  hash: string;
  file: ConfigDiffFile;
  layout: DiffLayout;
}) {
  const input = diffInput(hash, file);
  if (input === null) {
    return null;
  }
  return (
    <div className="overflow-hidden rounded-[8px] border border-line">
      <MultiFileDiff
        {...input}
        options={{
          diffStyle: layout,
          themeType: "system",
          theme: { dark: "pierre-dark", light: "pierre-light" },
          overflow: "scroll",
          lineDiffType: "word",
        }}
      />
    </div>
  );
}

/**
 * One config commit: its message, author and time, then each file it
 * touched as a highlighted diff (TOML, and Starlark as Python).
 */
export function ConfigDiff({
  hash,
  layout,
  className,
}: {
  hash: string;
  layout: DiffLayout;
  className?: string;
}) {
  const diff = useQuery(configDiffQuery(hash));
  const now = useNow(30_000);
  if (diff.isPending) {
    return <Loading rows={6} className={className} label="Loading diff" />;
  }
  if (diff.isError) {
    return (
      <ErrorState
        error={diff.error}
        title={`Couldn't load commit ${hash.slice(0, 7)}`}
        onRetry={() => void diff.refetch()}
        className={className}
      />
    );
  }
  const commit = diff.data;
  return (
    <div className={cx("grid min-w-0 content-start gap-3", className)}>
      <div className="grid gap-0.5">
        <p className="text-[14px] font-semibold break-words text-ink">
          {commit.message}
        </p>
        <p className="flex flex-wrap items-center gap-x-2 text-[12.5px] text-ink-3">
          <span className="font-mono">{commit.hash.slice(0, 7)}</span>
          <span>{commit.author}</span>
          <time
            dateTime={commit.timestamp}
            title={formatTimestamp(commit.timestamp)}
          >
            {formatRelative(commit.timestamp, now)}
          </time>
          <span>
            {commit.files.length} {commit.files.length === 1 ? "file" : "files"}
          </span>
        </p>
      </div>
      {commit.files.length === 0 ? (
        <Empty title="No file changes">
          This commit didn't change any declarative files.
        </Empty>
      ) : (
        commit.files.map((file) => (
          <FileChange
            key={`${commit.hash}:${file.path}`}
            hash={commit.hash}
            file={file}
            layout={layout}
          />
        ))
      )}
    </div>
  );
}
