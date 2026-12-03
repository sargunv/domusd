import {
  createFromBuffer,
  createStreaming,
  type Formatter,
} from "@dprint/formatter";
import tomlWasmUrl from "@dprint/toml/plugin.wasm?url";
import ruffWasmUrl from "@wasm-fmt/ruff_fmt/wasm?url";
import initRuff, {
  format as formatRuff,
  type Config as RuffConfig,
} from "@wasm-fmt/ruff_fmt/web";

export type FormattableKind = "toml" | "starlark";

/** Shared line width across dprint/Ruff formatting and the editor's column guide. */
export const FORMAT_LINE_WIDTH = 80;

export function formattableKind(path: string): FormattableKind | null {
  if (path.endsWith(".toml")) {
    return "toml";
  }
  if (path.endsWith(".star") || path.endsWith(".bzl")) {
    return "starlark";
  }
  return null;
}

/**
 * Opinionated indent width matching each formatter: Ruff formats Starlark at
 * 4 spaces (wrapping at 80 cols), while dprint's TOML plugin uses 2 spaces.
 */
export function indentWidthForPath(path: string): number {
  return formattableKind(path) === "starlark" ? 4 : 2;
}

export const STARLARK_RUFF_CONFIG: RuffConfig = {
  indent_style: "space",
  indent_width: 4,
  line_width: FORMAT_LINE_WIDTH,
  line_ending: "lf",
  quote_style: "double",
};

let tomlFormatter: Promise<Formatter> | undefined;
let ruffReady: Promise<void> | undefined;

async function loadDprintWasm(url: string): Promise<Formatter> {
  const response = await fetch(url);
  if (!response.ok) {
    throw new Error(`Failed to fetch formatter wasm (${response.status})`);
  }
  if (
    typeof WebAssembly.compileStreaming === "function" &&
    response.headers.get("content-type")?.includes("application/wasm")
  ) {
    return createStreaming(Promise.resolve(response));
  }
  return createFromBuffer(await response.arrayBuffer());
}

function getTomlFormatter(): Promise<Formatter> {
  if (tomlFormatter !== undefined) {
    return tomlFormatter;
  }
  const pending = loadDprintWasm(tomlWasmUrl).then((formatter) => {
    formatter.setConfig(
      { lineWidth: FORMAT_LINE_WIDTH, indentWidth: 2, newLineKind: "lf" },
      {},
    );
    return formatter;
  });
  // Drop rejected entries so a transient network hiccup can recover on retry.
  pending.catch(() => {
    tomlFormatter = undefined;
  });
  tomlFormatter = pending;
  return pending;
}

function ensureRuffReady(): Promise<void> {
  if (ruffReady !== undefined) {
    return ruffReady;
  }
  const pending = initRuff(ruffWasmUrl).then(() => undefined);
  pending.catch(() => {
    ruffReady = undefined;
  });
  ruffReady = pending;
  return pending;
}

export type FormatOutcome =
  | { status: "formatted"; text: string; changed: boolean }
  | { status: "unsupported"; text: string }
  | { status: "error"; text: string; message: string };

/**
 * Formats TOML with `@dprint/toml` and Starlark with Ruff's WASM formatter
 * (`@wasm-fmt/ruff_fmt`), wrapping both at 80 columns. Never throws; on syntax
 * errors it returns the original text unchanged so callers can save or display
 * the kernel's validation diagnostics normally.
 */
export async function formatConfigText(
  path: string,
  text: string,
): Promise<FormatOutcome> {
  const kind = formattableKind(path);
  if (kind === null) {
    return { status: "unsupported", text };
  }
  try {
    let formatted: string;
    if (kind === "toml") {
      const formatter = await getTomlFormatter();
      formatted = formatter.formatText({ filePath: path, fileText: text });
    } else {
      await ensureRuffReady();
      // Starlark is a syntactic subset of Python 3; pass a `.py` filename so
      // Ruff parses and wraps it cleanly at 80 columns.
      formatted = formatRuff(text, "config.py", STARLARK_RUFF_CONFIG);
    }
    return {
      status: "formatted",
      text: formatted,
      changed: formatted !== text,
    };
  } catch (err) {
    return {
      status: "error",
      text,
      message: err instanceof Error ? err.message : String(err),
    };
  }
}
