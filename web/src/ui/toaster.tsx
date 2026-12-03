import { CircleAlert, CircleCheck, Info, X } from "lucide-react";
import { Toast } from "radix-ui";

import { dismissToast, useToasts, type ToastTone } from "../lib/toast";
import { cx } from "./cx";

const ICONS: Record<ToastTone, typeof Info> = {
  ok: CircleCheck,
  fault: CircleAlert,
  info: Info,
};

const TONE_TEXT: Record<ToastTone, string> = {
  ok: "text-ok",
  fault: "text-fault",
  info: "text-focus",
};

export function Toaster() {
  const toasts = useToasts();
  return (
    <Toast.Provider swipeDirection="right" duration={5000}>
      {toasts.map((message) => {
        const Icon = ICONS[message.tone];
        return (
          <Toast.Root
            key={message.id}
            type={message.tone === "fault" ? "foreground" : "background"}
            duration={message.tone === "fault" ? 9000 : 4500}
            onOpenChange={(open) => {
              if (!open) {
                dismissToast(message.id);
              }
            }}
            className="flex w-full items-start gap-2.5 rounded-[6px] border border-line bg-surface p-3 pr-2 shadow-[0_8px_28px_-10px_rgb(0_0_0/0.25)]"
          >
            <Icon
              className={cx("mt-0.5 size-4 shrink-0", TONE_TEXT[message.tone])}
            />
            <div className="min-w-0 flex-1">
              <Toast.Title className="text-[13px] font-semibold text-ink">
                {message.title}
              </Toast.Title>
              {message.body && (
                <Toast.Description className="mt-0.5 text-[13px] text-ink-2">
                  {message.body}
                </Toast.Description>
              )}
            </div>
            <Toast.Close
              aria-label="Dismiss"
              className="rounded-[4px] p-0.5 text-ink-3 hover:text-ink"
            >
              <X className="size-3.5" />
            </Toast.Close>
          </Toast.Root>
        );
      })}
      <Toast.Viewport className="fixed right-0 bottom-14 z-50 flex w-full max-w-sm flex-col gap-2 p-3 outline-none md:bottom-0" />
    </Toast.Provider>
  );
}
