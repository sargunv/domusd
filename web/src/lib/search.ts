/** Search params every page understands. */
export type RootSearch = {
  /** The device whose inspector sheet is open over the current page. */
  device?: string;
};

export function validateRootSearch(
  search: Record<string, unknown>,
): RootSearch {
  const device = search.device;
  return {
    device: typeof device === "string" && device !== "" ? device : undefined,
  };
}

/** A non-empty string search param, or undefined. */
export function searchText(
  search: Record<string, unknown>,
  key: string,
): string | undefined {
  const value = search[key];
  return typeof value === "string" && value !== "" ? value : undefined;
}
