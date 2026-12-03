import {
  defaultKeymap,
  history,
  historyKeymap,
  indentWithTab,
} from "@codemirror/commands";
import { python } from "@codemirror/lang-python";
import {
  bracketMatching,
  HighlightStyle,
  indentOnInput,
  indentUnit,
  StreamLanguage,
  syntaxHighlighting,
} from "@codemirror/language";
import { toml } from "@codemirror/legacy-modes/mode/toml";
import {
  Compartment,
  EditorState,
  Transaction,
  type Extension,
} from "@codemirror/state";
import {
  drawSelection,
  EditorView,
  highlightActiveLine,
  highlightActiveLineGutter,
  highlightSpecialChars,
  keymap,
  lineNumbers,
  tooltips,
} from "@codemirror/view";
import { tags } from "@lezer/highlight";
import { useEffect, useRef } from "react";

import type { EditorJump } from "../lib/config-drafts";
import { FORMAT_LINE_WIDTH, indentWidthForPath } from "../lib/format";
import { cx } from "../ui/cx";
import { diffGutter, setDiffOriginal } from "./editor-diff-gutter";
import {
  lspExtensions,
  revealPosition,
  type JumpToLocation,
} from "./editor-lsp";

/** Starlark reads as Python; TOML through CodeMirror's legacy mode. */
export function editorLanguage(path: string): Extension {
  if (path.endsWith(".star") || path.endsWith(".bzl")) {
    return python();
  }
  if (path.endsWith(".toml")) {
    return StreamLanguage.define(toml);
  }
  return [];
}

/**
 * Syntax colours as CSS variables (see `styles.css`), so the editor follows
 * the console's light and dark themes without being rebuilt.
 */
const highlight = HighlightStyle.define([
  {
    tag: [
      tags.keyword,
      tags.controlKeyword,
      tags.definitionKeyword,
      tags.operatorKeyword,
    ],
    color: "var(--syn-keyword)",
  },
  { tag: [tags.string, tags.special(tags.string)], color: "var(--syn-string)" },
  {
    tag: [tags.number, tags.bool, tags.null, tags.atom],
    color: "var(--syn-number)",
  },
  {
    tag: [tags.comment, tags.lineComment, tags.blockComment],
    color: "var(--syn-comment)",
    fontStyle: "italic",
  },
  {
    tag: [tags.function(tags.variableName), tags.function(tags.propertyName)],
    color: "var(--syn-function)",
  },
  {
    tag: [
      tags.definition(tags.variableName),
      tags.definition(tags.function(tags.variableName)),
    ],
    color: "var(--syn-function)",
  },
  {
    tag: [tags.propertyName, tags.attributeName],
    color: "var(--syn-property)",
  },
  {
    tag: [tags.heading, tags.typeName, tags.className, tags.namespace],
    color: "var(--syn-heading)",
    fontWeight: "600",
  },
  {
    tag: [tags.operator, tags.punctuation, tags.bracket, tags.separator],
    color: "var(--syn-punct)",
  },
  { tag: tags.variableName, color: "var(--ink)" },
  { tag: tags.invalid, color: "var(--fault)" },
]);

const theme = EditorView.theme({
  "&": {
    height: "100%",
    fontSize: "13px",
    backgroundColor: "var(--surface)",
    color: "var(--ink)",
  },
  "&.cm-focused": { outline: "none" },
  ".cm-scroller": {
    fontFamily: "var(--font-mono)",
    lineHeight: "1.65",
    overflow: "auto",
  },
  ".cm-content": { padding: "10px 0", caretColor: "var(--ink)" },
  ".cm-line": { padding: "0 16px 0 12px" },
  ".cm-gutters": {
    backgroundColor: "var(--surface)",
    color: "var(--ink-3)",
    border: "none",
    borderRight: "1px solid var(--border)",
  },
  ".cm-lineNumbers .cm-gutterElement": {
    padding: "0 10px 0 14px",
    minWidth: "40px",
    fontVariantNumeric: "tabular-nums",
  },
  ".cm-activeLine": {
    backgroundColor:
      "color-mix(in oklab, var(--surface-subtle) 70%, transparent)",
  },
  ".cm-activeLineGutter": {
    backgroundColor:
      "color-mix(in oklab, var(--surface-subtle) 70%, transparent)",
    color: "var(--ink)",
  },
  ".cm-cursor, .cm-dropCursor": { borderLeftColor: "var(--ink)" },
  "&.cm-focused .cm-selectionBackground, .cm-selectionBackground, ::selection":
    {
      backgroundColor:
        "color-mix(in oklab, var(--focus) 24%, transparent) !important",
    },
  ".cm-matchingBracket": {
    backgroundColor: "color-mix(in oklab, var(--focus) 16%, transparent)",
    outline: "1px solid color-mix(in oklab, var(--focus) 40%, transparent)",
  },

  // Tooltips: hover docs, diagnostics and completions share one surface.
  ".cm-tooltip": {
    backgroundColor: "var(--surface)",
    color: "var(--ink)",
    border: "1px solid var(--border)",
    borderRadius: "6px",
    boxShadow: "0 10px 28px -10px rgb(0 0 0 / 0.28)",
    fontFamily: "var(--font-sans)",
    fontSize: "12.5px",
    lineHeight: "1.5",
  },
  // Completion info is positioned inside the list's tooltip, so only the
  // hover and lint tooltips clip to their rounded corners.
  ".cm-tooltip-hover, .cm-tooltip-lint": { overflow: "hidden" },
  ".cm-tooltip-section:not(:first-child)": {
    borderTop: "1px solid var(--border)",
  },
  ".cm-lsp-documentation": {
    padding: "7px 10px",
    maxWidth: "min(440px, 80vw)",
    maxHeight: "320px",
    overflowY: "auto",
    overflowWrap: "anywhere",
    color: "var(--ink-2)",
  },
  ".cm-lsp-documentation p, .cm-lsp-documentation ul, .cm-lsp-documentation ol, .cm-lsp-documentation pre":
    { margin: "0 0 6px" },
  ".cm-lsp-documentation > :last-child": { marginBottom: "0" },
  ".cm-lsp-documentation ul, .cm-lsp-documentation ol": {
    paddingLeft: "1.35em",
  },
  ".cm-lsp-documentation ul": { listStyleType: "disc" },
  ".cm-lsp-documentation ol": { listStyleType: "decimal" },
  ".cm-lsp-documentation strong, .cm-lsp-documentation h1, .cm-lsp-documentation h2, .cm-lsp-documentation h3":
    { color: "var(--ink)", fontWeight: "600" },
  ".cm-lsp-documentation h1, .cm-lsp-documentation h2, .cm-lsp-documentation h3":
    { fontSize: "13px", margin: "0 0 4px" },
  ".cm-lsp-documentation code": {
    fontFamily: "var(--font-mono)",
    fontSize: "11.5px",
    color: "var(--ink)",
    backgroundColor: "var(--surface-subtle)",
    borderRadius: "3px",
    padding: "0 3px",
  },
  ".cm-lsp-documentation pre": {
    backgroundColor: "var(--bg)",
    border: "1px solid var(--border)",
    borderRadius: "4px",
    padding: "6px 8px",
    overflowX: "auto",
  },
  ".cm-lsp-documentation pre code": {
    backgroundColor: "transparent",
    padding: "0",
  },
  ".cm-lsp-documentation hr": {
    border: "none",
    borderTop: "1px solid var(--border)",
    margin: "6px -10px",
  },
  ".cm-lsp-documentation a": { color: "var(--focus)" },

  ".cm-tooltip.cm-tooltip-autocomplete > ul": {
    fontFamily: "var(--font-mono)",
    fontSize: "12.5px",
    maxHeight: "16em",
    minWidth: "220px",
    maxWidth: "min(420px, 80vw)",
    padding: "3px",
  },
  ".cm-tooltip.cm-tooltip-autocomplete > ul > li": {
    display: "flex",
    alignItems: "baseline",
    gap: "12px",
    padding: "2px 8px",
    borderRadius: "4px",
    color: "var(--ink)",
  },
  ".cm-tooltip.cm-tooltip-autocomplete > ul > li[aria-selected]": {
    backgroundColor: "color-mix(in oklab, var(--focus) 14%, var(--surface))",
    color: "var(--ink)",
  },
  ".cm-completionLabel": { flex: "none" },
  ".cm-completionMatchedText": {
    textDecoration: "none",
    fontWeight: "600",
    color: "var(--focus)",
  },
  ".cm-completionDetail": {
    flex: "1 1 auto",
    minWidth: "0",
    marginLeft: "0",
    textAlign: "right",
    fontFamily: "var(--font-sans)",
    fontSize: "11.5px",
    fontStyle: "normal",
    color: "var(--ink-3)",
    whiteSpace: "nowrap",
    overflow: "hidden",
    textOverflow: "ellipsis",
  },
  ".cm-tooltip.cm-completionInfo": {
    padding: "0",
    maxWidth: "min(400px, 70vw)",
  },
  ".cm-completionInfo .cm-lsp-documentation": { padding: "7px 10px" },

  // Diagnostics: theme-aware squiggles and a coloured edge per severity.
  ".cm-lintRange": {
    backgroundImage: "none",
    textDecorationLine: "underline",
    textDecorationStyle: "wavy",
    textDecorationSkipInk: "none",
    textDecorationThickness: "1px",
    textUnderlineOffset: "3px",
  },
  ".cm-lintRange-error": { textDecorationColor: "var(--fault)" },
  ".cm-lintRange-warning": { textDecorationColor: "var(--warn)" },
  ".cm-lintRange-info": { textDecorationColor: "var(--focus)" },
  ".cm-lintRange-hint": {
    textDecorationStyle: "dotted",
    textDecorationColor: "var(--ink-3)",
  },
  ".cm-tooltip-lint": { padding: "0" },
  ".cm-diagnostic": {
    padding: "6px 10px 6px 9px",
    marginLeft: "0",
    borderLeft: "3px solid var(--ink-3)",
    fontSize: "12.5px",
    color: "var(--ink)",
    whiteSpace: "pre-wrap",
    maxWidth: "min(440px, 80vw)",
  },
  ".cm-diagnostic-error": { borderLeftColor: "var(--fault)" },
  ".cm-diagnostic-warning": { borderLeftColor: "var(--warn)" },
  ".cm-diagnostic-info": { borderLeftColor: "var(--focus)" },
});

const editorRulerTheme = EditorView.theme({
  ".cm-content": {
    minHeight: "100%",
    position: "relative",
  },
  ".cm-content::after": {
    content: '""',
    position: "absolute",
    top: "0",
    bottom: "0",
    // `.cm-line` has 12px left padding and uses IBM Plex Mono (`ch` = 1 col).
    left: `calc(12px + ${FORMAT_LINE_WIDTH}ch)`,
    width: "1px",
    backgroundColor: "color-mix(in oklab, var(--border) 75%, transparent)",
    pointerEvents: "none",
  },
});

const viewerTheme = EditorView.theme({
  "&": {
    height: "auto",
    maxHeight: "inherit",
    fontSize: "12.5px",
    backgroundColor: "var(--bg)",
  },
  ".cm-scroller": {
    lineHeight: "1.6",
  },
  ".cm-content": { padding: "8px 0" },
  ".cm-line": { padding: "0 12px 0 10px" },
  ".cm-gutters": {
    backgroundColor: "var(--bg)",
  },
  ".cm-lineNumbers .cm-gutterElement": {
    padding: "0 8px 0 10px",
    minWidth: "32px",
  },
});

/**
 * A CodeMirror 6 editor for one config file. The document starts from
 * `value` and resets whenever `docKey` changes (a different file);
 * otherwise the editor owns the text and reports every change. While the
 * text is clean, pass the kernel's copy as `syncValue` so a rollback or an
 * edit made elsewhere shows up. Cmd/Ctrl+S calls `onSave`.
 *
 * `originalValue`, the saved copy, drives the change gutter. TOML and
 * Starlark files get the kernel's language server: diagnostics,
 * completion, hover docs and jump to definition, with jumps into other
 * files handed to `onJumpToLocation`. A new `jumpTo` (by `seq`) moves the
 * cursor to that 0-based line and column.
 */
export function CodeEditor({
  docKey,
  value,
  syncValue,
  formatSync,
  originalValue,
  path,
  readOnly,
  onChange,
  onSave,
  onFormat,
  onJumpToLocation,
  jumpTo,
  onJumped,
  className,
  label,
}: {
  docKey: string;
  value: string;
  syncValue?: string;
  /** Applied to the editor (with undo history) when an explicit format runs. */
  formatSync?: { text: string; seq: number };
  originalValue?: string;
  path: string;
  readOnly: boolean;
  onChange: (text: string) => void;
  onSave: () => void;
  onFormat?: () => void;
  onJumpToLocation?: JumpToLocation;
  jumpTo?: EditorJump;
  /** Called once the editor has made a `jumpTo` jump. */
  onJumped?: (seq: number) => void;
  className?: string;
  label: string;
}) {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView | null>(null);
  const editable = useRef(new Compartment());
  const handlers = useRef({
    onChange,
    onSave,
    onFormat,
    onJumpToLocation,
    onJumped,
  });
  // What a new document starts from; later edits belong to the editor.
  const initial = useRef({ value, readOnly, originalValue });
  const lastJump = useRef<number | null>(null);
  const lastFormatSeq = useRef<number | null>(null);
  const pendingJump = useRef(jumpTo);
  // Declared first, so these run before the effect that builds the view.
  useEffect(() => {
    handlers.current = {
      onChange,
      onSave,
      onFormat,
      onJumpToLocation,
      onJumped,
    };
    pendingJump.current = jumpTo;
  });
  useEffect(() => {
    initial.current = { value, readOnly, originalValue };
  });

  useEffect(() => {
    const parent = host.current;
    if (parent === null) {
      return;
    }
    const start = initial.current;
    const indentWidth = indentWidthForPath(path);
    const next = new EditorView({
      parent,
      state: EditorState.create({
        doc: start.value,
        extensions: [
          lineNumbers(),
          diffGutter(start.originalValue ?? start.value),
          highlightActiveLineGutter(),
          highlightSpecialChars(),
          history(),
          drawSelection(),
          indentOnInput(),
          bracketMatching(),
          highlightActiveLine(),
          syntaxHighlighting(highlight),
          editorLanguage(path),
          indentUnit.of(" ".repeat(indentWidth)),
          EditorState.tabSize.of(indentWidth),
          keymap.of([
            {
              key: "Mod-s",
              preventDefault: true,
              run: () => {
                handlers.current.onSave();
                return true;
              },
            },
            {
              key: "Shift-Alt-f",
              preventDefault: true,
              run: () => {
                if (handlers.current.onFormat !== undefined) {
                  handlers.current.onFormat();
                  return true;
                }
                return false;
              },
            },
            indentWithTab,
            ...defaultKeymap,
            ...historyKeymap,
          ]),
          lspExtensions(path, () => handlers.current.onJumpToLocation),
          editable.current.of([
            EditorState.readOnly.of(start.readOnly),
            EditorView.editable.of(!start.readOnly),
          ]),
          EditorView.contentAttributes.of({ "aria-label": label }),
          EditorView.updateListener.of((update) => {
            if (update.docChanged) {
              handlers.current.onChange(update.state.doc.toString());
            }
          }),
          theme,
          editorRulerTheme,
        ],
      }),
    });
    view.current = next;
    lastJump.current = null;
    return () => {
      next.destroy();
      view.current = null;
    };
  }, [docKey, path, label]);

  useEffect(() => {
    const current = view.current;
    if (syncValue === undefined || current === null) {
      return;
    }
    const doc = current.state.doc.toString();
    if (doc !== syncValue) {
      current.dispatch({
        changes: { from: 0, to: doc.length, insert: syncValue },
        annotations: Transaction.addToHistory.of(false),
      });
    }
  }, [syncValue]);

  useEffect(() => {
    const current = view.current;
    if (
      formatSync === undefined ||
      current === null ||
      lastFormatSeq.current === formatSync.seq
    ) {
      return;
    }
    lastFormatSeq.current = formatSync.seq;
    const doc = current.state.doc.toString();
    if (doc !== formatSync.text) {
      current.dispatch({
        changes: { from: 0, to: doc.length, insert: formatSync.text },
      });
    }
  }, [formatSync]);

  useEffect(() => {
    if (originalValue === undefined) {
      return;
    }
    view.current?.dispatch({ effects: setDiffOriginal.of(originalValue) });
  }, [originalValue]);

  useEffect(() => {
    view.current?.dispatch({
      effects: editable.current.reconfigure([
        EditorState.readOnly.of(readOnly),
        EditorView.editable.of(!readOnly),
      ]),
    });
  }, [readOnly]);

  // Only a new jump (by seq), or a new document, moves the cursor.
  const jumpSeq = jumpTo?.seq;
  useEffect(() => {
    const current = view.current;
    const jump = pendingJump.current;
    if (current === null || jump === undefined || jumpSeq === undefined) {
      return;
    }
    if (lastJump.current === jump.seq) {
      return;
    }
    lastJump.current = jump.seq;
    revealPosition(current, jump.line, jump.character);
    handlers.current.onJumped?.(jump.seq);
  }, [jumpSeq, docKey]);

  return <div ref={host} className={cx("min-h-0 min-w-0", className)} />;
}

/**
 * A read-only, auto-sized CodeMirror 6 view for embedded Starlark and TOML
 * blocks. Shares syntax highlighting and theme variables with `CodeEditor`,
 * and optionally attaches the kernel's language server (hover docs,
 * diagnostics, and Cmd/Ctrl+click jump to definition) for real config files.
 */
export function CodeViewer({
  value,
  path,
  lsp = false,
  lineNumbers: showLineNumbers = true,
  onJumpToLocation,
  label,
  className,
  maxHeight,
}: {
  value: string;
  path: string;
  lsp?: boolean;
  lineNumbers?: boolean;
  onJumpToLocation?: JumpToLocation;
  label: string;
  className?: string;
  maxHeight?: string;
}) {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView | null>(null);
  const onJump = useRef(onJumpToLocation);
  const initialValue = useRef(value);
  useEffect(() => {
    onJump.current = onJumpToLocation;
    initialValue.current = value;
  });

  useEffect(() => {
    const parent = host.current;
    if (parent === null) {
      return;
    }
    const indentWidth = indentWidthForPath(path);
    const next = new EditorView({
      parent,
      state: EditorState.create({
        doc: initialValue.current,
        extensions: [
          ...(showLineNumbers ? [lineNumbers()] : []),
          highlightSpecialChars(),
          syntaxHighlighting(highlight),
          editorLanguage(path),
          indentUnit.of(" ".repeat(indentWidth)),
          EditorState.tabSize.of(indentWidth),
          EditorState.readOnly.of(true),
          EditorView.editable.of(false),
          EditorView.contentAttributes.of({ "aria-label": label }),
          ...(lsp
            ? [
                tooltips({ parent: document.body }),
                lspExtensions(path, () => onJump.current, { readOnly: true }),
              ]
            : []),
          theme,
          viewerTheme,
        ],
      }),
    });
    view.current = next;
    return () => {
      next.destroy();
      view.current = null;
    };
  }, [path, lsp, showLineNumbers, label]);

  useEffect(() => {
    const current = view.current;
    if (current === null) {
      return;
    }
    const doc = current.state.doc.toString();
    if (doc !== value) {
      current.dispatch({
        changes: { from: 0, to: doc.length, insert: value },
        annotations: Transaction.addToHistory.of(false),
      });
    }
  }, [value]);

  return (
    <div
      ref={host}
      style={maxHeight === undefined ? undefined : { maxHeight }}
      className={cx(
        "min-w-0 overflow-hidden rounded-[6px] border border-line bg-bg",
        className,
      )}
    />
  );
}
