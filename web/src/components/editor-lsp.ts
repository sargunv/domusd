import {
  autocompletion,
  closeCompletion,
  type CompletionSource,
} from "@codemirror/autocomplete";
import { LSPPlugin, serverCompletionSource } from "@codemirror/lsp-client";
import type { Extension, Text } from "@codemirror/state";
import {
  EditorView,
  hoverTooltip,
  keymap,
  type Tooltip,
} from "@codemirror/view";

import {
  configPathFromUri,
  configUri,
  firstLocation,
  lspConnection,
  lspLanguageId,
  type LspPosition,
} from "../lib/lsp-client";

/** Opens another config file at a 0-based line and column. */
export type JumpToLocation = (
  path: string,
  line: number,
  character: number,
) => void;

type TextDocumentPositionParams = {
  textDocument: { uri: string };
  position: LspPosition;
};

/** An LSP position as a document offset, clamped to the document. */
function offsetOf(doc: Text, pos: LspPosition): number {
  const line = doc.line(Math.min(Math.max(pos.line + 1, 1), doc.lines));
  return line.from + Math.min(Math.max(pos.character, 0), line.length);
}

/** Moves the cursor to a 0-based line and column and centres it. */
export function revealPosition(
  view: EditorView,
  line: number,
  character: number,
) {
  const pos = offsetOf(view.state.doc, { line, character });
  view.dispatch({
    selection: { anchor: pos },
    effects: EditorView.scrollIntoView(pos, { y: "center" }),
    userEvent: "select.definition",
  });
  view.focus();
}

function ready(view: EditorView): LSPPlugin | null {
  const plugin = LSPPlugin.get(view);
  return plugin !== null && lspConnection().ready ? plugin : null;
}

function params(plugin: LSPPlugin, pos: number): TextDocumentPositionParams {
  return {
    textDocument: { uri: plugin.uri },
    position: plugin.toPosition(pos),
  };
}

function record(value: unknown): Record<string, unknown> | null {
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? Object.fromEntries(Object.entries(value))
    : null;
}

/** Hover `contents` (any of LSP's shapes) as HTML. */
function hoverHtml(plugin: LSPPlugin, contents: unknown): string {
  if (typeof contents === "string") {
    return plugin.docToHTML(contents, "markdown");
  }
  if (Array.isArray(contents)) {
    return contents
      .map((part) => hoverHtml(plugin, part))
      .filter((html) => html !== "")
      .join("<hr>");
  }
  const item = record(contents);
  if (item === null || typeof item.value !== "string") {
    return "";
  }
  if (typeof item.language === "string") {
    return plugin.docToHTML(
      `\`\`\`${item.language}\n${item.value}\n\`\`\``,
      "markdown",
    );
  }
  return plugin.docToHTML(
    item.value,
    item.kind === "plaintext" ? "plaintext" : "markdown",
  );
}

function hoverSource(view: EditorView, pos: number): Promise<Tooltip | null> {
  const plugin = ready(view);
  if (plugin === null) {
    return Promise.resolve(null);
  }
  plugin.client.sync();
  return plugin.client
    .request<TextDocumentPositionParams, unknown>(
      "textDocument/hover",
      params(plugin, pos),
    )
    .then(
      (result): Tooltip | null => {
        const hover = record(result);
        if (hover === null) {
          return null;
        }
        const html = hoverHtml(plugin, hover.contents);
        if (html.trim() === "") {
          return null;
        }
        const range = record(hover.range);
        const start = record(range?.start);
        const end = record(range?.end);
        const doc = view.state.doc;
        const from =
          start !== null &&
          typeof start.line === "number" &&
          typeof start.character === "number"
            ? offsetOf(doc, { line: start.line, character: start.character })
            : pos;
        const to =
          end !== null &&
          typeof end.line === "number" &&
          typeof end.character === "number"
            ? offsetOf(doc, { line: end.line, character: end.character })
            : pos;
        return {
          pos: Math.min(from, pos),
          end: Math.max(to, pos),
          above: true,
          create() {
            const dom = document.createElement("div");
            dom.className = "cm-lsp-hover-tooltip cm-lsp-documentation";
            dom.innerHTML = html;
            return { dom };
          },
        };
      },
      () => null,
    );
}

/** Server completions, or none at all while the server is away. */
const completionSource: CompletionSource = (context) => {
  if (context.view === undefined || ready(context.view) === null) {
    return null;
  }
  try {
    return Promise.resolve(serverCompletionSource(context)).catch(() => null);
  } catch {
    return null;
  }
};

/**
 * Asks the server where the symbol at `pos` is defined, then moves there
 * in this editor or hands another file to `onJump`. Returns false when
 * the server isn't available, so the key does its usual thing.
 */
function goToDefinition(
  view: EditorView,
  pos: number,
  onJump: () => JumpToLocation | undefined,
): boolean {
  const plugin = ready(view);
  if (plugin === null) {
    return false;
  }
  plugin.client.sync();
  void plugin.client
    .request<TextDocumentPositionParams, unknown>(
      "textDocument/definition",
      params(plugin, pos),
    )
    .then(
      (result) => {
        const location = firstLocation(result);
        if (location === null || !view.dom.isConnected) {
          return;
        }
        const { line, character } = location.range.start;
        if (location.uri === plugin.uri) {
          revealPosition(view, line, character);
          return;
        }
        const path = configPathFromUri(location.uri);
        if (path !== null) {
          onJump()?.(path, line, character);
        }
      },
      () => {},
    );
  return true;
}

const lspTheme = EditorView.theme({
  "&.cm-lsp-mod .cm-content": { cursor: "pointer" },
});

/**
 * Language-server features for one config file: diagnostics, completion,
 * hover docs, and jump to definition (F12, or Cmd/Ctrl+click). Returns
 * nothing for files the server doesn't understand.
 */
export function lspExtensions(
  path: string,
  onJump: () => JumpToLocation | undefined,
  options?: { readOnly?: boolean },
): Extension {
  const languageId = lspLanguageId(path);
  if (languageId === null) {
    return [];
  }
  const readOnly = options?.readOnly === true;
  const client = lspConnection().client;
  return [
    client.plugin(configUri(path), languageId),
    ...(readOnly
      ? []
      : [
          autocompletion({
            override: [completionSource],
            icons: false,
            activateOnTypingDelay: 120,
          }),
        ]),
    hoverTooltip(hoverSource, {
      hideOn: (tr) => tr.docChanged,
      hoverTime: 350,
    }),
    keymap.of([
      {
        key: "F12",
        preventDefault: true,
        run: (view) =>
          goToDefinition(view, view.state.selection.main.head, onJump),
      },
    ]),
    EditorView.domEventHandlers({
      mousedown(event, view) {
        const isMac =
          typeof navigator !== "undefined" &&
          /Mac|iPhone|iPad|iPod/i.test(navigator.userAgent);
        const modPressed = isMac
          ? event.metaKey && !event.ctrlKey
          : event.ctrlKey && !event.metaKey;
        if (event.button !== 0 || !modPressed) {
          return false;
        }
        const pos = view.posAtCoords({ x: event.clientX, y: event.clientY });
        if (pos === null) {
          return false;
        }
        event.preventDefault();
        closeCompletion(view);
        view.dispatch({ selection: { anchor: pos } });
        goToDefinition(view, pos, onJump);
        return true;
      },
      keydown(event, view) {
        const isMac =
          typeof navigator !== "undefined" &&
          /Mac|iPhone|iPad|iPod/i.test(navigator.userAgent);
        if (
          (isMac && event.key === "Meta") ||
          (!isMac && event.key === "Control")
        ) {
          view.dom.classList.add("cm-lsp-mod");
        }
        return false;
      },
      keyup(event, view) {
        if (event.key === "Meta" || event.key === "Control") {
          view.dom.classList.remove("cm-lsp-mod");
        }
        return false;
      },
      blur(_event, view) {
        view.dom.classList.remove("cm-lsp-mod");
        return false;
      },
    }),
    lspTheme,
  ];
}
