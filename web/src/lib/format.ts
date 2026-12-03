import buildifierWasmUrl from "@dprint/buildifier/plugin.wasm?url";
import {
  createFromBuffer,
  createStreaming,
  type Formatter,
} from "@dprint/formatter";
import tomlWasmUrl from "@dprint/toml/plugin.wasm?url";

export type FormattableKind = "toml" | "starlark";

/** Shared line width across dprint formatting and the editor's column guide. */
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
 * Opinionated indent width matching each formatter: buildifier formats
 * Starlark at 4 spaces, while dprint's TOML plugin uses 2 spaces.
 */
export function indentWidthForPath(path: string): number {
  return formattableKind(path) === "starlark" ? 4 : 2;
}

const cache: Partial<Record<FormattableKind, Promise<Formatter>>> = {};

async function loadWasm(url: string): Promise<Formatter> {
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

function getFormatter(kind: FormattableKind): Promise<Formatter> {
  const existing = cache[kind];
  if (existing !== undefined) {
    return existing;
  }
  const url = kind === "toml" ? tomlWasmUrl : buildifierWasmUrl;
  const pending = loadWasm(url).then((formatter) => {
    formatter.setConfig(
      {
        lineWidth: FORMAT_LINE_WIDTH,
        indentWidth: kind === "starlark" ? 4 : 2,
        newLineKind: "lf",
      },
      {},
    );
    return formatter;
  });
  // Drop rejected entries so a transient network hiccup can recover on retry.
  pending.catch(() => {
    delete cache[kind];
  });
  cache[kind] = pending;
  return pending;
}

export type FormatOutcome =
  | { status: "formatted"; text: string; changed: boolean }
  | { status: "unsupported"; text: string }
  | { status: "error"; text: string; message: string };

/**
 * Formats a TOML or Starlark config buffer with dprint's WASM plugins
 * (`@dprint/toml` and `@dprint/buildifier`). Never throws; on syntax errors
 * it returns the original text unchanged so callers can save or display the
 * kernel's validation diagnostics normally.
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
    const formatter = await getFormatter(kind);
    const formatted = formatter.formatText({
      filePath: path,
      fileText: text,
    });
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
