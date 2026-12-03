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
  info: "text-signal",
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
            className="plate flex w-full items-start gap-3 rounded-[14px] p-3.5 pr-2.5"
          >
            <Icon
              className={cx("mt-0.5 size-5 shrink-0", TONE_TEXT[message.tone])}
            />
            <div className="min-w-0 flex-1">
              <Toast.Title className="font-semibold text-ink">
                {message.title}
              </Toast.Title>
              {message.body && (
                <Toast.Description className="mt-0.5 text-sm text-ink-2">
                  {message.body}
                </Toast.Description>
              )}
            </div>
            <Toast.Close
              aria-label="Dismiss"
              className="rounded-md p-1 text-ink-3 hover:text-ink"
            >
              <X className="size-4" />
            </Toast.Close>
          </Toast.Root>
        );
      })}
      <Toast.Viewport className="fixed right-0 bottom-20 z-50 flex w-full max-w-sm flex-col gap-2 p-4 outline-none md:bottom-0" />
    </Toast.Provider>
  );
}
