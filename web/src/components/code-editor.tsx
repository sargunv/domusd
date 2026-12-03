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
} from "@codemirror/view";
import { tags } from "@lezer/highlight";
import { useEffect, useRef } from "react";

import { cx } from "../ui/cx";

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
});

/**
 * A CodeMirror 6 editor for one config file. The document starts from
 * `value` and resets whenever `docKey` changes (a different file);
 * otherwise the editor owns the text and reports every change. While the
 * text is clean, pass the kernel's copy as `syncValue` so a rollback or an
 * edit made elsewhere shows up. Cmd/Ctrl+S calls `onSave`.
 */
export function CodeEditor({
  docKey,
  value,
  syncValue,
  path,
  readOnly,
  onChange,
  onSave,
  className,
  label,
}: {
  docKey: string;
  value: string;
  syncValue?: string;
  path: string;
  readOnly: boolean;
  onChange: (text: string) => void;
  onSave: () => void;
  className?: string;
  label: string;
}) {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView | null>(null);
  const editable = useRef(new Compartment());
  const handlers = useRef({ onChange, onSave });
  // What a new document starts from; later edits belong to the editor.
  const initial = useRef({ value, readOnly });
  // Declared first, so these run before the effect that builds the view.
  useEffect(() => {
    handlers.current = { onChange, onSave };
  });
  useEffect(() => {
    initial.current = { value, readOnly };
  });

  useEffect(() => {
    const parent = host.current;
    if (parent === null) {
      return;
    }
    const next = new EditorView({
      parent,
      state: EditorState.create({
        doc: initial.current.value,
        extensions: [
          lineNumbers(),
          highlightActiveLineGutter(),
          highlightSpecialChars(),
          history(),
          drawSelection(),
          indentOnInput(),
          bracketMatching(),
          highlightActiveLine(),
          syntaxHighlighting(highlight),
          editorLanguage(path),
          EditorState.tabSize.of(4),
          keymap.of([
            {
              key: "Mod-s",
              preventDefault: true,
              run: () => {
                handlers.current.onSave();
                return true;
              },
            },
            indentWithTab,
            ...defaultKeymap,
            ...historyKeymap,
          ]),
          editable.current.of([
            EditorState.readOnly.of(initial.current.readOnly),
            EditorView.editable.of(!initial.current.readOnly),
          ]),
          EditorView.contentAttributes.of({ "aria-label": label }),
          EditorView.updateListener.of((update) => {
            if (update.docChanged) {
              handlers.current.onChange(update.state.doc.toString());
            }
          }),
          theme,
        ],
      }),
    });
    view.current = next;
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
    view.current?.dispatch({
      effects: editable.current.reconfigure([
        EditorState.readOnly.of(readOnly),
        EditorView.editable.of(!readOnly),
      ]),
    });
  }, [readOnly]);

  return <div ref={host} className={cx("min-h-0 min-w-0", className)} />;
}
