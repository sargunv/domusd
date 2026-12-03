import type { QueryClient } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";

/** Whether the kernel's event stream is connected. */
export type LiveStatus = "connecting" | "open" | "closed";

let status: LiveStatus = "connecting";
let lastEventAt: number | null = null;
const listeners = new Set<() => void>();

function setStatus(value: LiveStatus) {
  if (status !== value) {
    status = value;
    for (const listener of listeners) {
      listener();
    }
  }
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function getLiveStatus(): LiveStatus {
  return status;
}

export function getLastEventAt(): number | null {
  return lastEventAt;
}

export function useLiveStatus(): LiveStatus {
  return useSyncExternalStore(subscribe, getLiveStatus);
}

function socketUrl(): string {
  const protocol = window.location.protocol === "https:" ? "wss:" : "ws:";
  return `${protocol}//${window.location.host}/api/v1/ws`;
}

/**
 * Connects to `/api/v1/ws` and refetches active queries whenever the kernel
 * reports a change. Bursts are coalesced, and a reconnect refetches
 * everything in case events were missed while disconnected.
 */
export function connectLive(queryClient: QueryClient): () => void {
  let socket: WebSocket | null = null;
  let retry = 0;
  let retryTimer: number | undefined;
  let flushTimer: number | undefined;
  let stopped = false;

  const flush = () => {
    flushTimer = undefined;
    void queryClient.invalidateQueries();
  };

  const schedule = () => {
    flushTimer ??= window.setTimeout(flush, 200);
  };

  const open = () => {
    setStatus("connecting");
    const ws = new WebSocket(socketUrl());
    socket = ws;
    ws.addEventListener("open", () => {
      const reconnect = retry > 0;
      retry = 0;
      setStatus("open");
      if (reconnect) {
        schedule();
      }
    });
    ws.addEventListener("message", () => {
      lastEventAt = Date.now();
      schedule();
    });
    ws.addEventListener("close", () => {
      socket = null;
      if (stopped) {
        return;
      }
      setStatus("closed");
      const delay = Math.min(30_000, 1000 * 2 ** retry);
      retry += 1;
      retryTimer = window.setTimeout(open, delay);
    });
    ws.addEventListener("error", () => {
      ws.close();
    });
  };

  open();

  return () => {
    stopped = true;
    window.clearTimeout(retryTimer);
    window.clearTimeout(flushTimer);
    socket?.close();
  };
}
