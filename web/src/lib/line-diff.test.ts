import { describe, expect, test } from "vite-plus/test";

import { diffLines, lineMarks, splitLines, type Hunk } from "./line-diff";

const lines = (text: string) => splitLines(text);

/** Applies hunks to `before`, to check they really produce `after`. */
function apply(before: string[], after: string[], hunks: Hunk[]): string[] {
  const out: string[] = [];
  let at = 0;
  for (const hunk of hunks) {
    out.push(...before.slice(at, hunk.oldStart));
    out.push(...after.slice(hunk.newStart, hunk.newStart + hunk.newLines));
    at = hunk.oldStart + hunk.oldLines;
  }
  out.push(...before.slice(at));
  return out;
}

const sorted = (set: ReadonlySet<number>) => [...set].sort((a, b) => a - b);

describe("diffLines", () => {
  test("finds nothing when the texts match", () => {
    expect(diffLines(lines("a\nb\nc"), lines("a\nb\nc"))).toEqual([]);
  });

  test("reports a pure insertion", () => {
    expect(diffLines(lines("a\nc"), lines("a\nb\nc"))).toEqual([
      { oldStart: 1, oldLines: 0, newStart: 1, newLines: 1 },
    ]);
  });

  test("reports a pure deletion", () => {
    expect(diffLines(lines("a\nb\nc"), lines("a\nc"))).toEqual([
      { oldStart: 1, oldLines: 1, newStart: 1, newLines: 0 },
    ]);
  });

  test("keeps separate hunks apart and reproduces the new text", () => {
    const before = lines("one\ntwo\nthree\nfour\nfive\nsix\nseven");
    const after = lines("one\n2\nthree\nfour\nfive\nsix\nseven\neight");
    const hunks = diffLines(before, after);
    expect(hunks).toEqual([
      { oldStart: 1, oldLines: 1, newStart: 1, newLines: 1 },
      { oldStart: 7, oldLines: 0, newStart: 7, newLines: 1 },
    ]);
    expect(apply(before, after, hunks)).toEqual(after);
  });

  test("handles interleaved edits in the middle", () => {
    const before = lines("a\nb\nc\nd\ne\nf\ng");
    const after = lines("a\nx\nc\ne\ny\nz\ng");
    const hunks = diffLines(before, after);
    expect(apply(before, after, hunks)).toEqual(after);
    expect(hunks.reduce((sum, h) => sum + h.oldLines + h.newLines, 0)).toBe(6);
  });

  test("survives a full rewrite", () => {
    const before = Array.from({ length: 300 }, (_, i) => `old ${i}`);
    const after = Array.from({ length: 280 }, (_, i) => `new ${i}`);
    const hunks = diffLines(before, after);
    expect(apply(before, after, hunks)).toEqual(after);
  });
});

describe("lineMarks", () => {
  test("marks added lines by their 1-based line number", () => {
    const marks = lineMarks("a\nb\n", "a\nb\nc\nd\n");
    expect(sorted(marks.added)).toEqual([3, 4]);
    expect(marks.modified.size).toBe(0);
    expect(marks.deleted.size).toBe(0);
  });

  test("marks replaced lines as modified", () => {
    const marks = lineMarks("a\nb\nc", "a\nB\nc");
    expect(sorted(marks.modified)).toEqual([2]);
    expect(marks.added.size).toBe(0);
  });

  test("splits a growing replacement into modified then added lines", () => {
    const marks = lineMarks("# old\nbody", "# new\nextra one\nextra two\nbody");
    expect(sorted(marks.modified)).toEqual([1]);
    expect(sorted(marks.added)).toEqual([2, 3]);
    expect(marks.deleted.size).toBe(0);
  });

  test("marks a shrinking replacement as modified with a deletion after", () => {
    const marks = lineMarks("keep\na\nb\nc\nend", "keep\nX\nend");
    expect(sorted(marks.modified)).toEqual([2]);
    expect(sorted(marks.deleted)).toEqual([2]);
    expect(marks.added.size).toBe(0);
  });

  test("marks deletions after the line that precedes them", () => {
    expect(sorted(lineMarks("a\nb\nc", "a\nc").deleted)).toEqual([1]);
    expect(sorted(lineMarks("a\nb\nc", "b\nc").deleted)).toEqual([0]);
    expect(sorted(lineMarks("a\nb\nc", "a\nb").deleted)).toEqual([2]);
  });

  test("treats CRLF on disk like LF in the editor", () => {
    const marks = lineMarks("a\r\nb\r\n", "a\nb\n");
    expect(marks.added.size + marks.modified.size + marks.deleted.size).toBe(0);
  });

  test("clears once the buffer matches the saved text", () => {
    const marks = lineMarks("same\n", "same\n");
    expect(marks.added.size + marks.modified.size + marks.deleted.size).toBe(0);
  });
});
