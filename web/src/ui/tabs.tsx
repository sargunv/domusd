import { Tabs } from "radix-ui";
import type { ReactNode } from "react";

import { cx } from "./cx";

/** A 44px bar of tabs underlined in ink when selected. */
export function TabBar({
  label,
  children,
  className,
}: {
  label: string;
  children: ReactNode;
  className?: string;
}) {
  return (
    <Tabs.List
      aria-label={label}
      className={cx(
        "no-scrollbar flex h-11 shrink-0 items-stretch gap-4 overflow-x-auto border-b border-line bg-surface px-3 md:px-4",
        className,
      )}
    >
      {children}
    </Tabs.List>
  );
}

export function TabBarItem({
  value,
  children,
}: {
  value: string;
  children: ReactNode;
}) {
  return (
    <Tabs.Trigger
      value={value}
      className={cx(
        "relative inline-flex shrink-0 items-center gap-1.5 text-[13px] font-medium whitespace-nowrap text-ink-3",
        "hover:text-ink data-[state=active]:text-ink",
        "after:absolute after:inset-x-0 after:bottom-0 after:h-0.5 after:rounded-full data-[state=active]:after:bg-ink",
      )}
    >
      {children}
    </Tabs.Trigger>
  );
}
