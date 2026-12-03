import type { DiscoveredDevice } from "./api";
import { traitLabel } from "./traits";

/**
 * A concise brief asking the steward to adopt a discovered device into the
 * topology, with everything it needs to identify the device.
 */
export function adoptPrompt(device: DiscoveredDevice, room?: string): string {
  const maker = [device.manufacturer, device.model]
    .filter((part) => typeof part === "string" && part !== "")
    .join(" ");
  const traits = device.suggested_traits.map(traitLabel).join(", ");
  const lines = [
    `Adopt the discovered device "${device.name}" into my topology.`,
    "",
    `- Driver: ${device.driver}`,
    `- External ID: ${device.external_id}`,
    `- Manufacturer/model: ${maker || "unknown"}`,
    `- Suggested traits: ${traits || "none"}`,
  ];
  if (room !== undefined && room !== "") {
    lines.push(`- Room: ${room}`);
  }
  lines.push(
    "",
    "Pick a clear entity id and name, add it to the right topology file, and show me the diff before saving.",
  );
  return lines.join("\n");
}
