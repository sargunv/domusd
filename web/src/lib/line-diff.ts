/**
 * Line-level diffs for the editor's change gutter: which lines of the
 * buffer were added or modified since the file was saved, and where lines
 * were deleted.
 */

/** One run of changed lines; starts are 0-based line indexes. */
export type Hunk = {
  oldStart: number;
  oldLines: number;
  newStart: number;
  newLines: number;
};

/** What the change gutter draws, by 1-based line number in the buffer. */
export type LineMarks = {
  added: ReadonlySet<number>;
  modified: ReadonlySet<number>;
  /**
   * Lines after which saved lines were deleted; 0 means above the first
   * line.
   */
  deleted: ReadonlySet<number>;
};

/**
 * Past this many edits the diff stops looking for the shortest script and
 * reports the whole differing middle as one change. Config files are
 * small, so this only bounds pathological cases such as a pasted rewrite.
 */
const MAX_EDIT_DISTANCE = 2000;

/** Splits text into lines the way CodeMirror does. */
export function splitLines(text: string): string[] {
  return text.split(/\r\n?|\n/);
}

type Edit = "equal" | "delete" | "insert";

/** Typed-array reads; every index here is in bounds by construction. */
function get(array: Int32Array, index: number): number {
  return array[index] ?? 0;
}

/**
 * Myers' O(ND) shortest edit script between two sequences of line ids.
 * Returns null when the edit distance exceeds `maxD`.
 */
function myers(a: Int32Array, b: Int32Array, maxD: number): Edit[] | null {
  const n = a.length;
  const m = b.length;
  const limit = Math.min(n + m, maxD);
  const offset = limit + 1;
  const v = new Int32Array(2 * offset + 1);
  // Each entry is `v` before step d, covering k in [-(d+1), d+1].
  const trace: Int32Array[] = [];
  for (let d = 0; d <= limit; d++) {
    trace.push(v.slice(offset - d - 1, offset + d + 2));
    for (let k = -d; k <= d; k += 2) {
      const down = get(v, offset + k + 1);
      const right = get(v, offset + k - 1);
      let x = k === -d || (k !== d && right < down) ? down : right + 1;
      let y = x - k;
      while (x < n && y < m && get(a, x) === get(b, y)) {
        x++;
        y++;
      }
      v[offset + k] = x;
      if (x >= n && y >= m) {
        return backtrack(trace, n, m);
      }
    }
  }
  return null;
}

function backtrack(trace: readonly Int32Array[], n: number, m: number) {
  const edits: Edit[] = [];
  let x = n;
  let y = m;
  for (let d = trace.length - 1; d >= 0; d--) {
    const v = trace[d] ?? new Int32Array(0);
    const at = (k: number) => get(v, k + d + 1);
    const k = x - y;
    const prevK =
      k === -d || (k !== d && at(k - 1) < at(k + 1)) ? k + 1 : k - 1;
    const prevX = at(prevK);
    const prevY = prevX - prevK;
    while (x > prevX && y > prevY) {
      edits.push("equal");
      x--;
      y--;
    }
    if (d > 0) {
      edits.push(x === prevX ? "insert" : "delete");
    }
    x = prevX;
    y = prevY;
  }
  return edits.reverse();
}

/** The hunks that turn `before` into `after`. */
export function diffLines(
  before: readonly string[],
  after: readonly string[],
): Hunk[] {
  let prefix = 0;
  const shortest = Math.min(before.length, after.length);
  while (prefix < shortest && before[prefix] === after[prefix]) {
    prefix++;
  }
  let suffix = 0;
  while (
    suffix < shortest - prefix &&
    before[before.length - 1 - suffix] === after[after.length - 1 - suffix]
  ) {
    suffix++;
  }
  const oldCount = before.length - prefix - suffix;
  const newCount = after.length - prefix - suffix;
  if (oldCount === 0 && newCount === 0) {
    return [];
  }
  const whole: Hunk = {
    oldStart: prefix,
    oldLines: oldCount,
    newStart: prefix,
    newLines: newCount,
  };
  if (oldCount === 0 || newCount === 0) {
    return [whole];
  }

  // Compare small integers, not strings, in the inner loop.
  const ids = new Map<string, number>();
  const encode = (lines: readonly string[], count: number) => {
    const out = new Int32Array(count);
    for (let i = 0; i < count; i++) {
      const line = lines[prefix + i] ?? "";
      let id = ids.get(line);
      if (id === undefined) {
        id = ids.size;
        ids.set(line, id);
      }
      out[i] = id;
    }
    return out;
  };
  const edits = myers(
    encode(before, oldCount),
    encode(after, newCount),
    MAX_EDIT_DISTANCE,
  );
  if (edits === null) {
    return [whole];
  }

  const hunks: Hunk[] = [];
  let x = prefix;
  let y = prefix;
  let open: Hunk | null = null;
  for (const edit of edits) {
    if (edit === "equal") {
      open = null;
      x++;
      y++;
      continue;
    }
    if (open === null) {
      open = { oldStart: x, oldLines: 0, newStart: y, newLines: 0 };
      hunks.push(open);
    }
    if (edit === "delete") {
      open.oldLines++;
      x++;
    } else {
      open.newLines++;
      y++;
    }
  }
  return hunks;
}

/**
 * Gutter marks for the buffer `after` against the saved `before`: a run
 * that only adds lines is added, and one that only removes lines leaves a
 * deletion mark. A run that replaces lines marks as many lines modified
 * as it replaced; any extra new lines are added, and any extra saved lines
 * leave a deletion mark after the last modified one.
 */
export function lineMarks(before: string, after: string): LineMarks {
  const added = new Set<number>();
  const modified = new Set<number>();
  const deleted = new Set<number>();
  if (before !== after) {
    for (const hunk of diffLines(splitLines(before), splitLines(after))) {
      if (hunk.newLines === 0) {
        deleted.add(hunk.newStart);
        continue;
      }
      const changed = Math.min(hunk.oldLines, hunk.newLines);
      for (let i = 0; i < hunk.newLines; i++) {
        (i < changed ? modified : added).add(hunk.newStart + i + 1);
      }
      if (hunk.oldLines > hunk.newLines) {
        deleted.add(hunk.newStart + hunk.newLines);
      }
    }
  }
  return { added, modified, deleted };
}
