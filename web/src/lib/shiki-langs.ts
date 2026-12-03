/**
 * The only Shiki grammars the console needs: config diffs are TOML and
 * Starlark, which highlights as Python. `vite.config.ts` points
 * `@pierre/diffs`' import of `shiki/langs` here, so the build ships these
 * two instead of every grammar Shiki bundles.
 */
export const bundledLanguages = {
  python: () => import("@shikijs/langs/python"),
  toml: () => import("@shikijs/langs/toml"),
};
