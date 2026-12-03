import { useMemo } from "react";
import { encode } from "uqr";

import { cx } from "./cx";

/** The blank margin scanners need around a QR code, in modules. */
const QUIET_ZONE = 4;

/**
 * A crisp, scannable QR code drawn as one SVG path. It stays dark on white
 * in both themes, since many scanners can't read an inverted code.
 */
export function QrCode({
  value,
  label,
  className,
}: {
  value: string;
  label: string;
  className?: string;
}) {
  const { size, path } = useMemo(() => {
    const qr = encode(value, { ecc: "M", border: 0 });
    let d = "";
    qr.data.forEach((row, y) => {
      row.forEach((dark, x) => {
        if (dark) {
          d += `M${x + QUIET_ZONE} ${y + QUIET_ZONE}h1v1h-1z`;
        }
      });
    });
    return { size: qr.size + QUIET_ZONE * 2, path: d };
  }, [value]);
  return (
    <svg
      role="img"
      aria-label={label}
      viewBox={`0 0 ${size} ${size}`}
      shapeRendering="crispEdges"
      className={cx("block rounded-[6px]", className)}
    >
      <rect width={size} height={size} fill="#ffffff" />
      <path d={path} fill="#121417" />
    </svg>
  );
}
