/**
 * The first comment block of a Starlark file, as a one-line description:
 * "# Level-triggered grow light reconciler." reads as that sentence.
 */
export function sourceSummary(source: string): string | null {
  const lines: string[] = [];
  for (const raw of source.split("\n")) {
    const line = raw.trim();
    if (line.startsWith("#")) {
      lines.push(line.replace(/^#+\s?/, ""));
    } else if (line === "" && lines.length === 0) {
      continue;
    } else {
      break;
    }
  }
  const text = lines.join(" ").trim();
  return text === "" ? null : text;
}

/** "grow_lights" as "Grow lights". */
export function automationTitle(name: string): string {
  const words = name.replaceAll(/[_-]+/g, " ").trim();
  return words.charAt(0).toUpperCase() + words.slice(1);
}
