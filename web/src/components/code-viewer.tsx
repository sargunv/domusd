import { lazy, Suspense, type ComponentProps } from "react";

import { cx } from "../ui/cx";
import type { CodeViewer as CodeViewerComponent } from "./code-editor";

const LazyCodeViewer = lazy(() =>
  import("./code-editor").then((module) => ({ default: module.CodeViewer })),
);

export type CodeViewerProps = ComponentProps<typeof CodeViewerComponent>;

/**
 * Lazy-loaded wrapper around CodeMirror's read-only `CodeViewer`, so routes
 * outside Config don't pull the editor bundle until a code block is shown.
 */
export function CodeViewer(props: CodeViewerProps) {
  return (
    <Suspense
      fallback={
        <pre
          style={
            props.maxHeight === undefined
              ? undefined
              : { maxHeight: props.maxHeight }
          }
          className={cx(
            "min-w-0 overflow-auto rounded-[6px] border border-line bg-bg p-3 font-mono text-[12.5px] leading-relaxed text-ink",
            props.className,
          )}
        >
          <code>{props.value}</code>
        </pre>
      }
    >
      <LazyCodeViewer {...props} />
    </Suspense>
  );
}
