/**
 * Small, forgiving wrappers around `localStorage`. Storage can be missing,
 * full or blocked (private windows, embedded previews); every call here
 * fails quietly so the console works without it.
 */

export function readString(key: string): string | null {
  try {
    return window.localStorage.getItem(key);
  } catch {
    return null;
  }
}

export function writeString(key: string, value: string | null): void {
  try {
    if (value === null) {
      window.localStorage.removeItem(key);
    } else {
      window.localStorage.setItem(key, value);
    }
  } catch {
    // Storage is unavailable; the value lives only for this page.
  }
}

/** Reads a JSON object of strings, dropping anything that isn't one. */
export function readStringMap(key: string): Record<string, string> {
  const raw = readString(key);
  if (raw === null) {
    return {};
  }
  try {
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== "object" || parsed === null) {
      return {};
    }
    return Object.fromEntries(
      Object.entries(parsed).filter(
        (entry): entry is [string, string] => typeof entry[1] === "string",
      ),
    );
  } catch {
    return {};
  }
}

export function writeStringMap(
  key: string,
  value: Record<string, string>,
): void {
  writeString(key, JSON.stringify(value));
}
