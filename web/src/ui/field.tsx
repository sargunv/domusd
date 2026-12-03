import type { ReactNode } from "react";

import { cx } from "./cx";

/** A labeled form control wrapper for settings and creation forms. */
export function Field({
  label,
  htmlFor,
  hint,
  className,
  children,
}: {
  label: string;
  htmlFor?: string;
  hint?: string;
  className?: string;
  children: ReactNode;
}) {
  return (
    <div className={cx("grid min-w-0 gap-1", className)}>
      {htmlFor ? (
        <label htmlFor={htmlFor} className="text-[12px] font-medium text-ink-2">
          {label}
        </label>
      ) : (
        <span className="text-[12px] font-medium text-ink-2">{label}</span>
      )}
      {children}
      {hint !== undefined && (
        <span className="text-[11.5px] text-ink-3">{hint}</span>
      )}
    </div>
  );
}
