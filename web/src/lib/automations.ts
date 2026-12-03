/**
 * The entity ids a Starlark automation mentions in string literals, in the
 * order they first appear, limited to ids the topology knows.
 */
export function entitiesInSource(
  source: string,
  known: ReadonlySet<string>,
): string[] {
  const found: string[] = [];
  for (const match of source.matchAll(/["']([A-Za-z0-9_.-]+)["']/g)) {
    const id = match[1];
    if (id !== undefined && known.has(id) && !found.includes(id)) {
      found.push(id);
    }
  }
  return found;
}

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
