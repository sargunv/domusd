import { useSyncExternalStore } from "react";

/**
 * Unsaved config edits, kept in memory for the life of the page so they
 * survive leaving Config and coming back, and so other pages (such as
 * System → Discovery) can hand Config a draft to review and save.
 */

/** Where an editor should put the cursor; `line` and `character` are 0-based. */
export type EditorJump = { line: number; character: number; seq: number };

type Snapshot = {
  drafts: Readonly<Record<string, string>>;
  hints: Readonly<Record<string, string>>;
  jumps: Readonly<Record<string, EditorJump>>;
};

const EMPTY: Snapshot = { drafts: {}, hints: {}, jumps: {} };

let state: Snapshot = EMPTY;
let nextSeq = 1;
const listeners = new Set<() => void>();

function commit(next: Snapshot) {
  if (next === state) {
    return;
  }
  state = next;
  for (const listener of listeners) {
    listener();
  }
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

// Warn before a reload or close would throw unsaved drafts away, wherever
// in the console the person is.
if (typeof window !== "undefined") {
  window.addEventListener("beforeunload", (event) => {
    if (Object.keys(state.drafts).length > 0) {
      event.preventDefault();
    }
  });
}

/** Every unsaved draft, by config-relative path. */
export function getConfigDrafts(): Readonly<Record<string, string>> {
  return state.drafts;
}

/** Stores `text` as the unsaved draft for `path`, or drops it when undefined. */
export function setConfigDraft(
  path: string,
  text: string | undefined,
  hint?: string,
) {
  const drafts = state.drafts;
  const hints = state.hints;
  if (text === undefined) {
    if (!(path in drafts) && !(path in hints)) {
      return;
    }
    const nextDrafts = { ...drafts };
    delete nextDrafts[path];
    const nextHints = { ...hints };
    delete nextHints[path];
    commit({ ...state, drafts: nextDrafts, hints: nextHints });
    return;
  }
  const nextHints =
    hint !== undefined && hints[path] !== hint
      ? { ...hints, [path]: hint }
      : hints;
  if (drafts[path] === text && nextHints === hints) {
    return;
  }
  commit({ ...state, drafts: { ...drafts, [path]: text }, hints: nextHints });
}

/** Asks the editor for `path` to move its cursor to this position. */
export function requestConfigJump(
  path: string,
  line: number,
  character = 0,
): EditorJump {
  const jump = { line, character, seq: nextSeq++ };
  commit({ ...state, jumps: { ...state.jumps, [path]: jump } });
  return jump;
}

export function getConfigJump(path: string): EditorJump | undefined {
  return state.jumps[path];
}

/** Forgets a jump once the editor has made it, unless a newer one arrived. */
export function clearConfigJump(path: string, seq: number) {
  if (state.jumps[path]?.seq !== seq) {
    return;
  }
  const next = { ...state.jumps };
  delete next[path];
  commit({ ...state, jumps: next });
}

/** For tests: forget every draft and jump. */
export function resetConfigDrafts() {
  commit(EMPTY);
}

export function useConfigDrafts(): Readonly<Record<string, string>> {
  return useSyncExternalStore(subscribe, getConfigDrafts, getConfigDrafts);
}

export function useConfigDraftHint(path: string): string | undefined {
  const get = () => state.hints[path];
  return useSyncExternalStore(subscribe, get, get);
}

export function useConfigJump(path: string): EditorJump | undefined {
  const get = () => state.jumps[path];
  return useSyncExternalStore(subscribe, get, get);
}

/**
 * The 0-based line of the `[entities."<id>"]` table in a topology file, or
 * null when it isn't there.
 */
export function entityTableLine(
  content: string,
  entityId: string,
): number | null {
  const quoted = [JSON.stringify(entityId), `'${entityId}'`];
  const bare = /^[A-Za-z0-9_-]+$/.test(entityId) ? [entityId] : [];
  const keys = [...quoted, ...bare];
  const lines = content.split(/\r\n?|\n/);
  for (const [index, line] of lines.entries()) {
    const key = /^\s*\[\s*entities\s*\.\s*(.+?)\s*\]\s*(?:#.*)?$/.exec(
      line,
    )?.[1];
    if (key !== undefined && keys.includes(key)) {
      return index;
    }
  }
  return null;
}
