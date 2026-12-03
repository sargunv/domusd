import {
  RangeSet,
  StateEffect,
  StateField,
  type EditorState,
  type Extension,
} from "@codemirror/state";
import { EditorView, gutter, GutterMarker } from "@codemirror/view";

import { lineMarks } from "../lib/line-diff";

/** Replaces the saved text the change gutter compares the buffer with. */
export const setDiffOriginal = StateEffect.define<string>();

class ChangeMarker extends GutterMarker {
  readonly change: "added" | "modified" | null;
  readonly deletedBefore: boolean;
  readonly deletedAfter: boolean;

  constructor(
    change: "added" | "modified" | null,
    deletedBefore: boolean,
    deletedAfter: boolean,
  ) {
    super();
    this.change = change;
    this.deletedBefore = deletedBefore;
    this.deletedAfter = deletedAfter;
    this.elementClass = [
      change === null ? "" : `cm-change-${change}`,
      deletedBefore ? "cm-change-deleted-before" : "",
      deletedAfter ? "cm-change-deleted-after" : "",
    ]
      .filter(Boolean)
      .join(" ");
  }

  override eq(other: GutterMarker): boolean {
    return (
      other instanceof ChangeMarker &&
      other.change === this.change &&
      other.deletedBefore === this.deletedBefore &&
      other.deletedAfter === this.deletedAfter
    );
  }
}

type DiffState = {
  original: string;
  markers: RangeSet<GutterMarker>;
};

function computeMarkers(
  original: string,
  state: EditorState,
): RangeSet<GutterMarker> {
  const marks = lineMarks(original, state.doc.toString());
  const lines = state.doc.lines;
  const touched = new Set<number>([
    ...marks.added,
    ...marks.modified,
    ...[...marks.deleted].map((line) => Math.min(Math.max(line, 1), lines)),
  ]);
  const ranges = [...touched]
    .sort((a, b) => a - b)
    .map((line) => {
      const change =
        (marks.added.has(line) && "added") ||
        (marks.modified.has(line) && "modified") ||
        null;
      const marker = new ChangeMarker(
        change,
        line === 1 && marks.deleted.has(0),
        marks.deleted.has(line),
      );
      return marker.range(state.doc.line(line).from);
    });
  return RangeSet.of(ranges);
}

const diffField = StateField.define<DiffState>({
  create: () => ({ original: "", markers: RangeSet.empty }),
  update(value, tr) {
    let original = value.original;
    for (const effect of tr.effects) {
      if (effect.is(setDiffOriginal)) {
        original = effect.value;
      }
    }
    if (original === value.original && !tr.docChanged) {
      return value;
    }
    return { original, markers: computeMarkers(original, tr.state) };
  },
});

const diffTheme = EditorView.theme({
  ".cm-change-gutter": { width: "7px" },
  ".cm-change-gutter .cm-gutterElement": {
    position: "relative",
    padding: "0",
  },
  ".cm-change-gutter .cm-change-added::before, .cm-change-gutter .cm-change-modified::before":
    {
      content: '""',
      position: "absolute",
      top: "0",
      bottom: "0",
      left: "2px",
      width: "3px",
      borderRadius: "1px",
    },
  ".cm-change-gutter .cm-change-added::before": {
    backgroundColor: "var(--ok)",
  },
  ".cm-change-gutter .cm-change-modified::before": {
    backgroundColor: "var(--accent)",
  },
  ".cm-change-gutter .cm-change-deleted-after::after, .cm-change-gutter .cm-change-deleted-before::before":
    {
      content: '""',
      position: "absolute",
      left: "1px",
      width: "0",
      height: "0",
      borderTop: "4.5px solid transparent",
      borderBottom: "4.5px solid transparent",
      borderLeft: "6px solid var(--fault)",
      zIndex: "1",
    },
  ".cm-change-gutter .cm-change-deleted-after::after": { bottom: "-4.5px" },
  ".cm-change-gutter .cm-change-deleted-before::before": { top: "-4.5px" },
});

/**
 * A VS Code-style change gutter: green bars for added lines, accent bars
 * for modified ones, and a small red wedge where saved lines were deleted.
 * Starts from `original`; update it with {@link setDiffOriginal}.
 */
export function diffGutter(original: string): Extension {
  return [
    diffField.init((state) => ({
      original,
      markers: computeMarkers(original, state),
    })),
    gutter({
      class: "cm-change-gutter",
      markers: (view) => view.state.field(diffField).markers,
    }),
    diffTheme,
  ];
}
