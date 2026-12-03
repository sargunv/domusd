import { useState } from "react";

/**
 * Open/closed state for a panel that opens itself while `active` and, when
 * `closeWhenDone`, shuts itself once activity stops. The reader can still
 * toggle it at any time.
 */
export function useAutoDisclosure(
  active: boolean,
  { initialOpen = false, closeWhenDone = true } = {},
): [boolean, (open: boolean) => void] {
  const [open, setOpen] = useState(active || initialOpen);
  const [wasActive, setWasActive] = useState(active);
  if (active !== wasActive) {
    setWasActive(active);
    if (active) {
      setOpen(true);
    } else if (closeWhenDone) {
      setOpen(false);
    }
  }
  return [open, setOpen];
}
