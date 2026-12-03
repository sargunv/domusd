import { useSyncExternalStore } from "react";

export type ToastTone = "ok" | "fault" | "info";

export type ToastMessage = {
  id: number;
  tone: ToastTone;
  title: string;
  body?: string;
};

let next = 1;
let messages: readonly ToastMessage[] = [];
const listeners = new Set<() => void>();

function emit() {
  for (const listener of listeners) {
    listener();
  }
}

export function toast(message: Omit<ToastMessage, "id">) {
  messages = [...messages.slice(-3), { ...message, id: next++ }];
  emit();
}

export function dismissToast(id: number) {
  messages = messages.filter((message) => message.id !== id);
  emit();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function useToasts(): readonly ToastMessage[] {
  return useSyncExternalStore(subscribe, () => messages);
}
