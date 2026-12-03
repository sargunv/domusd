import type { ConfigFileSummary } from "./api";

export type FileGroup = {
  key: string;
  /** "domusd.toml" for the root file, else the folder with a slash. */
  title: string | null;
  files: ConfigFileSummary[];
};

const ORDER = ["topology", "automations", "dashboards"] as const;

/**
 * Config files as the tree shows them: root files first (`domusd.toml`
 * leading), then `topology/`, `automations/`, `dashboards/` and any other
 * folder, each sorted by path.
 */
export function groupConfigFiles(
  files: readonly ConfigFileSummary[],
): FileGroup[] {
  const sorted = [...files].sort((a, b) => a.path.localeCompare(b.path));
  const root = sorted
    .filter((file) => !file.path.includes("/"))
    .sort(
      (a, b) =>
        Number(b.path === "domusd.toml") - Number(a.path === "domusd.toml"),
    );
  const folders = new Map<string, ConfigFileSummary[]>();
  for (const file of sorted) {
    const slash = file.path.indexOf("/");
    if (slash === -1) {
      continue;
    }
    const folder = file.path.slice(0, slash);
    folders.set(folder, [...(folders.get(folder) ?? []), file]);
  }
  const known: readonly string[] = ORDER;
  const folderOrder = [
    ...ORDER.filter((folder) => folders.has(folder)),
    ...[...folders.keys()].filter((folder) => !known.includes(folder)).sort(),
  ];
  const groups: FileGroup[] = [];
  if (root.length > 0) {
    groups.push({ key: "", title: null, files: root });
  }
  for (const folder of folderOrder) {
    groups.push({
      key: folder,
      title: `${folder}/`,
      files: folders.get(folder) ?? [],
    });
  }
  return groups;
}

/** The file to open when none is picked: `domusd.toml`, else the first. */
export function defaultConfigFile(
  files: readonly ConfigFileSummary[],
): string | undefined {
  return (
    files.find((file) => file.path === "domusd.toml")?.path ??
    groupConfigFiles(files)[0]?.files[0]?.path
  );
}

/** "topology/home.toml" as "home.toml". */
export function baseName(path: string): string {
  return path.slice(path.lastIndexOf("/") + 1);
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) {
    return `${bytes} B`;
  }
  return `${(bytes / 1024).toFixed(bytes < 10 * 1024 ? 1 : 0)} KB`;
}
