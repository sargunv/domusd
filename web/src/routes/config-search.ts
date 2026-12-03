import { searchText } from "../lib/search";

export type ConfigTab = "files" | "history";

export type ConfigSearch = {
  tab?: ConfigTab;
  /** The file open in the editor. */
  file?: string;
  /** The commit whose diff is shown. */
  commit?: string;
};

/**
 * Reads `?tab=history`, `?file=<path>` and `?commit=<hash>` for the Config
 * page. A commit without a tab opens History, since that's where it shows;
 * an explicit `?tab=files` always wins.
 */
export function validateConfigSearch(
  search: Record<string, unknown>,
): ConfigSearch {
  const file = searchText(search, "file");
  const commit = searchText(search, "commit");
  let tab: ConfigTab | undefined;
  if (search.tab === "history" || search.tab === "files") {
    tab = search.tab;
  } else if (commit !== undefined) {
    tab = "history";
  }
  // Files is the default, so leave it out of the URL unless a commit would
  // otherwise pull the page back to History.
  if (tab === "files" && commit === undefined) {
    tab = undefined;
  }
  return { tab, file, commit };
}

/**
 * The search params after switching tabs. Leaving History drops the
 * selected commit, which would otherwise send the page straight back.
 */
export function switchConfigTab(
  prev: ConfigSearch,
  next: ConfigTab,
): ConfigSearch {
  if (next === "files") {
    return { ...prev, tab: undefined, commit: undefined };
  }
  return { ...prev, tab: next };
}
