import { Link, useNavigate } from "@tanstack/react-router";
import type { ReactNode } from "react";

/**
 * Opens a device's inspector as a sheet over the current page, without
 * leaving it. The page keeps its scroll position and filters.
 */
export function DeviceLink({
  id,
  children,
  className,
  title,
}: {
  id: string;
  children: ReactNode;
  className?: string;
  title?: string;
}) {
  return (
    <Link
      to="."
      search={(prev) => ({ ...prev, device: id })}
      resetScroll={false}
      title={title}
      className={className}
    >
      {children}
    </Link>
  );
}

/** Opens and closes the device sheet over whatever page is showing. */
export function useDeviceSheet() {
  const navigate = useNavigate();
  return {
    open: (id: string) =>
      void navigate({
        to: ".",
        search: (prev) => ({ ...prev, device: id }),
        resetScroll: false,
      }),
    close: () =>
      void navigate({
        to: ".",
        search: (prev) => ({ ...prev, device: undefined }),
        resetScroll: false,
        replace: true,
      }),
  };
}
