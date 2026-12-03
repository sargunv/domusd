import {
  LSPClient,
  LSPPlugin,
  serverDiagnostics,
  Workspace,
  type Transport,
  type WorkspaceFile,
} from "@codemirror/lsp-client";
import { Text } from "@codemirror/state";
import type { EditorView } from "@codemirror/view";

/**
 * The console's one connection to the kernel's language server
 * (`/api/v1/lsp`), shared by every editor on the page.
 *
 * It connects lazily when the first editor opens a file, reconnects with
 * backoff while editors stay open, and closes a little after the last one
 * goes. When the server can't be reached, editors simply work without
 * language features: requests resolve to nothing instead of throwing.
 */

/** LSP `{ line, character }`, both 0-based. */
export type LspPosition = { line: number; character: number };

/** A place in a config file, as the language server reports it. */
export type LspLocation = { uri: string; range: { start: LspPosition } };

const URI_PREFIX = "file:///";

/** The URI the kernel's language server uses for a config-relative path. */
export function configUri(path: string): string {
  return `${URI_PREFIX}${path.split("/").map(encodeURIComponent).join("/")}`;
}

/** The config-relative path behind a `file:///` URI, or null for others. */
export function configPathFromUri(uri: string): string | null {
  if (!uri.startsWith(URI_PREFIX)) {
    return null;
  }
  const rest = uri.slice(URI_PREFIX.length);
  try {
    const path = decodeURIComponent(rest);
    return path === "" ? null : path;
  } catch {
    return null;
  }
}

/** The LSP language id for a config file, or null when it has none. */
export function lspLanguageId(path: string): string | null {
  if (path.endsWith(".star")) {
    return "starlark";
  }
  if (path.endsWith(".toml")) {
    return "toml";
  }
  return null;
}

function record(value: unknown): Record<string, unknown> | null {
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? Object.fromEntries(Object.entries(value))
    : null;
}

function position(value: unknown): LspPosition | null {
  const pos = record(value);
  if (pos === null) {
    return null;
  }
  const { line, character } = pos;
  return typeof line === "number" && typeof character === "number"
    ? { line, character }
    : null;
}

function rangeStart(value: unknown): LspPosition | null {
  return position(record(value)?.start);
}

/**
 * The first location in a `textDocument/definition` result, which may be
 * a `Location`, a `Location[]` or a `LocationLink[]`.
 */
export function firstLocation(result: unknown): LspLocation | null {
  const first: unknown = Array.isArray(result) ? result[0] : result;
  const item = record(first);
  if (item === null) {
    return null;
  }
  if (typeof item.uri === "string") {
    const start = rangeStart(item.range);
    return start === null ? null : { uri: item.uri, range: { start } };
  }
  if (typeof item.targetUri === "string") {
    const start =
      rangeStart(item.targetSelectionRange) ?? rangeStart(item.targetRange);
    return start === null ? null : { uri: item.targetUri, range: { start } };
  }
  return null;
}

/* ---------------------------------------------------------------------------
 * Workspace: one view per open file, tracked for reconnects
 * ------------------------------------------------------------------------- */

class ConfigFile implements WorkspaceFile {
  readonly uri: string;
  readonly languageId: string;
  version: number;
  doc: Text;
  view: EditorView;

  constructor(
    uri: string,
    languageId: string,
    version: number,
    doc: Text,
    view: EditorView,
  ) {
    this.uri = uri;
    this.languageId = languageId;
    this.version = version;
    this.doc = doc;
    this.view = view;
  }

  getView(): EditorView {
    return this.view;
  }
}

class ConfigWorkspace extends Workspace {
  files: ConfigFile[] = [];
  private versions = new Map<string, number>();

  private readonly hooks: { opened: () => void; closed: () => void };

  constructor(
    client: LSPClient,
    hooks: { opened: () => void; closed: () => void },
  ) {
    super(client);
    this.hooks = hooks;
  }

  private nextVersion(uri: string): number {
    const version = (this.versions.get(uri) ?? -1) + 1;
    this.versions.set(uri, version);
    return version;
  }

  syncFiles() {
    const updates = [];
    for (const file of this.files) {
      const plugin = LSPPlugin.get(file.view);
      if (plugin === null || plugin.unsyncedChanges.empty) {
        continue;
      }
      updates.push({
        file,
        prevDoc: file.doc,
        changes: plugin.unsyncedChanges,
      });
      file.doc = file.view.state.doc;
      file.version = this.nextVersion(file.uri);
      plugin.clear();
    }
    return updates;
  }

  openFile(uri: string, languageId: string, view: EditorView) {
    const existing = this.files.find((file) => file.uri === uri);
    if (existing !== undefined) {
      // Close the previous registration cleanly before reopening the remounted view.
      this.client.didClose(uri);
      existing.view = view;
      existing.doc = view.state.doc;
      existing.version = this.nextVersion(uri);
      this.client.didOpen(existing);
      return;
    }
    const file = new ConfigFile(
      uri,
      languageId,
      this.nextVersion(uri),
      view.state.doc,
      view,
    );
    this.files.push(file);
    this.client.didOpen(file);
    this.hooks.opened();
  }

  closeFile(uri: string, view: EditorView) {
    const file = this.files.find((item) => item.uri === uri);
    if (file === undefined || file.view !== view) {
      return;
    }
    this.files = this.files.filter((item) => item !== file);
    this.client.didClose(uri);
    this.hooks.closed();
  }
}

/* ---------------------------------------------------------------------------
 * Transport: a WebSocket per connection, reconnecting with backoff
 * ------------------------------------------------------------------------- */

const IDLE_CLOSE_MS = 20_000;
const MAX_BACKOFF_MS = 30_000;

function socketUrl(): string | null {
  if (typeof window === "undefined" || typeof WebSocket === "undefined") {
    return null;
  }
  const { protocol, host } = window.location;
  return `${protocol === "https:" ? "wss:" : "ws:"}//${host}/api/v1/lsp`;
}

/** Only well-formed JSON-RPC objects reach the client's parser. */
function isJsonRpc(text: string): boolean {
  try {
    return record(JSON.parse(text)) !== null;
  } catch {
    return false;
  }
}

/**
 * Basic HTML sanitising for server Markdown: keeps formatting tags and
 * http(s) links, drops everything else (scripts, styles, handlers).
 */
const ALLOWED_TAGS = new Set([
  "A",
  "B",
  "BLOCKQUOTE",
  "BR",
  "CODE",
  "DIV",
  "EM",
  "H1",
  "H2",
  "H3",
  "H4",
  "H5",
  "H6",
  "HR",
  "I",
  "LI",
  "OL",
  "P",
  "PRE",
  "SPAN",
  "STRONG",
  "TABLE",
  "TBODY",
  "TD",
  "TH",
  "THEAD",
  "TR",
  "UL",
]);

const XHTML_NS = "http://www.w3.org/1999/xhtml";

/** Elements dropped with their content rather than unwrapped. */
const DROPPED_TAGS = new Set([
  "SCRIPT",
  "STYLE",
  "IFRAME",
  "OBJECT",
  "EMBED",
  "NOSCRIPT",
  "SVG",
  "MATH",
  "TEMPLATE",
]);

// Copies of the live collections, since the loops below mutate them.
function cleanTree(node: Node) {
  for (const child of Array.from(node.childNodes)) {
    if (!(child instanceof Element)) {
      if (child.nodeType !== Node.TEXT_NODE) {
        child.remove();
      }
      continue;
    }
    const tag = child.tagName.toUpperCase();
    if (child.namespaceURI !== XHTML_NS || DROPPED_TAGS.has(tag)) {
      child.remove();
      continue;
    }
    cleanTree(child);
    if (!ALLOWED_TAGS.has(tag)) {
      child.replaceWith(...child.childNodes);
      continue;
    }
    for (const attr of Array.from(child.attributes)) {
      const keep =
        (attr.name === "class" && tag === "SPAN") ||
        (attr.name === "href" &&
          tag === "A" &&
          /^https?:\/\//i.test(attr.value));
      if (!keep) {
        child.removeAttribute(attr.name);
      }
    }
    if (tag === "A") {
      child.setAttribute("target", "_blank");
      child.setAttribute("rel", "noreferrer noopener");
    }
  }
}

export function sanitizeLspHtml(html: string): string {
  if (typeof document === "undefined") {
    return "";
  }
  const template = document.createElement("template");
  template.innerHTML = html;
  cleanTree(template.content);
  return template.innerHTML;
}

class LspConnection {
  readonly client: LSPClient;
  private socket: WebSocket | null = null;
  private retries = 0;
  private openFiles = 0;
  private retryTimer: ReturnType<typeof setTimeout> | null = null;
  private idleTimer: ReturnType<typeof setTimeout> | null = null;

  constructor() {
    this.client = new LSPClient({
      timeout: 4000,
      sanitizeHTML: sanitizeLspHtml,
      workspace: (client) =>
        new ConfigWorkspace(client, {
          opened: () => this.retain(),
          closed: () => this.release(),
        }),
      extensions: [serverDiagnostics()],
      // The kernel's server doesn't send these, but stay quiet if it does.
      notificationHandlers: {
        "window/logMessage": () => true,
        "window/showMessage": () => true,
      },
    });
  }

  /** Whether the server has answered `initialize` on the live socket. */
  get ready(): boolean {
    return this.client.serverCapabilities !== null;
  }

  private retain() {
    this.openFiles++;
    if (this.idleTimer !== null) {
      clearTimeout(this.idleTimer);
      this.idleTimer = null;
    }
    if (this.socket === null && this.retryTimer === null) {
      // Opening a file is a fresh attempt, even after giving up.
      this.retries = 0;
      this.open();
    }
  }

  private release() {
    this.openFiles = Math.max(0, this.openFiles - 1);
    if (this.openFiles === 0 && this.idleTimer === null) {
      this.idleTimer = setTimeout(() => {
        this.idleTimer = null;
        this.close();
      }, IDLE_CLOSE_MS);
    }
  }

  private open() {
    const url = socketUrl();
    if (url === null || this.socket !== null) {
      return;
    }
    let socket: WebSocket;
    try {
      socket = new WebSocket(url);
    } catch {
      return;
    }
    this.socket = socket;
    const handlers = new Set<(message: string) => void>();
    const transport: Transport = {
      send: (message) => {
        if (socket.readyState !== WebSocket.OPEN) {
          throw new Error("The language server connection is closed.");
        }
        socket.send(message);
      },
      subscribe: (handler) => {
        handlers.add(handler);
      },
      unsubscribe: (handler) => {
        handlers.delete(handler);
      },
    };
    let connected = false;
    socket.addEventListener("open", () => {
      connected = true;
      this.client.connect(transport);
      this.client.initializing.then(
        () => {
          this.retries = 0;
        },
        () => socket.close(),
      );
    });
    socket.addEventListener("message", (event) => {
      const data: unknown = event.data;
      if (typeof data !== "string" || !isJsonRpc(data)) {
        return;
      }
      for (const handler of handlers) {
        handler(data);
      }
    });
    socket.addEventListener("close", () => {
      if (this.socket !== socket) {
        return;
      }
      this.socket = null;
      if (connected) {
        this.client.disconnect();
      }
      this.scheduleRetry();
    });
    // A failed socket also fires `close`; listening here keeps the
    // browser from treating the error as unhandled.
    socket.addEventListener("error", () => {});
  }

  private scheduleRetry() {
    if (this.openFiles === 0 || this.retryTimer !== null) {
      return;
    }
    const delay = Math.min(
      MAX_BACKOFF_MS,
      1000 * 2 ** Math.min(this.retries, 5),
    );
    this.retries++;
    this.retryTimer = setTimeout(() => {
      this.retryTimer = null;
      if (this.openFiles > 0) {
        this.open();
      }
    }, delay);
  }

  private close() {
    if (this.retryTimer !== null) {
      clearTimeout(this.retryTimer);
      this.retryTimer = null;
    }
    const socket = this.socket;
    this.socket = null;
    if (socket !== null) {
      this.client.disconnect();
      socket.close();
    }
  }
}

let connection: LspConnection | null = null;

/** The page's shared language-server connection, created on first use. */
export function lspConnection(): LspConnection {
  connection ??= new LspConnection();
  return connection;
}

export type { LspConnection };
