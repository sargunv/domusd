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
 * page. A commit without a tab opens History, since that's where it shows.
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
  return { tab: tab === "files" ? undefined : tab, file, commit };
}
