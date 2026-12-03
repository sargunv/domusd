import { useSyncExternalStore } from "react";

const REDUCED_MOTION = "(prefers-reduced-motion: reduce)";

function subscribe(listener: () => void) {
  const query = window.matchMedia(REDUCED_MOTION);
  query.addEventListener("change", listener);
  return () => query.removeEventListener("change", listener);
}

function snapshot(): boolean {
  return window.matchMedia(REDUCED_MOTION).matches;
}

/** Whether the reader has asked for less motion. */
export function useReducedMotion(): boolean {
  return useSyncExternalStore(subscribe, snapshot);
}
