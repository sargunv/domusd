import { useEffect, useLayoutEffect, useRef, useState } from "react";

import { useReducedMotion } from "./motion";

/** How often a new run of words is revealed while streaming. */
const CADENCE_MS = 40;
/** The fewest characters revealed per step, rounded up to a word. */
const MIN_STEP = 3;
/** A backlog is worked off in about this many steps, so it never lags far. */
const CATCH_UP_STEPS = 10;
/** Reveal a trailing partial word once the stream has paused this long. */
const STALL_MS = 260;
/** Break inside a word only when one this long has no space in it. */
const MAX_WORD = 48;

function lastBoundary(text: string, from: number, to: number): number {
  for (let index = Math.min(to, text.length) - 1; index >= from; index -= 1) {
    if (/\s/.test(text.charAt(index))) {
      return index + 1;
    }
  }
  return -1;
}

/**
 * Where the next reveal should end: a few characters on, rounded to the next
 * whitespace so whole words appear together. Larger backlogs take larger
 * steps. A trailing partial word waits for its end unless the stream stalls.
 */
export function nextReveal(
  text: string,
  from: number,
  flushTail: boolean,
): number {
  const backlog = text.length - from;
  if (backlog <= 0) {
    return text.length;
  }
  const step = Math.max(MIN_STEP, Math.ceil(backlog / CATCH_UP_STEPS));
  const end = Math.min(from + step, text.length);
  // The first whitespace at or after the last character of the step.
  const ahead = text.slice(end - 1).search(/\s/);
  if (ahead !== -1 && ahead <= MAX_WORD) {
    return end + ahead;
  }
  if (flushTail) {
    return text.length;
  }
  const back = lastBoundary(text, from, text.length);
  if (back > from) {
    return back;
  }
  return backlog > MAX_WORD ? end : from;
}

/**
 * Reveals streaming text at a steady, readable pace instead of in uneven
 * network bursts. Words arrive whole every ~40ms; the pace quickens as a
 * backlog builds so the reveal never trails far behind. Whatever is already
 * there on mount shows at once, everything shows the moment `isStreaming`
 * turns false, and with reduced motion text is never held back.
 */
export function useSmoothedText(target: string, isStreaming: boolean): string {
  const reduced = useReducedMotion();
  const animate = isStreaming && !reduced;
  const [shown, setShown] = useState(target.length);
  const latest = useRef({ text: target, changedAt: 0 });

  // Never hold a position past the end of shorter, replaced text, or the
  // next growth would appear all at once; and when not animating, keep up so
  // a later stream resumes from what's already on screen.
  if (shown > target.length || (!animate && shown !== target.length)) {
    setShown(target.length);
  }
  const caughtUp = shown >= target.length;

  useLayoutEffect(() => {
    latest.current = { text: target, changedAt: performance.now() };
  }, [target]);

  // The loop only runs while there's something left to reveal; it stops once
  // caught up and starts again when more text arrives.
  useEffect(() => {
    if (!animate || caughtUp) {
      return;
    }
    let frame = 0;
    let last = 0;
    const tick = (time: number) => {
      frame = requestAnimationFrame(tick);
      if (time - last < CADENCE_MS) {
        return;
      }
      last = time;
      const { text, changedAt } = latest.current;
      setShown((count) =>
        count >= text.length
          ? text.length
          : nextReveal(text, count, time - changedAt > STALL_MS),
      );
    };
    frame = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(frame);
  }, [animate, caughtUp]);

  if (!animate) {
    return target;
  }
  return caughtUp ? target : target.slice(0, shown);
}
