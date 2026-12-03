import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig, loadEnv } from "vite-plus";

export default defineConfig(({ mode }) => {
  // Set DOMUSD_API to point the dev server at another kernel.
  const kernel =
    loadEnv(mode, ".", "DOMUSD_").DOMUSD_API ?? "http://127.0.0.1:8080";
  return {
    plugins: [react(), tailwindcss()],
    resolve: {
      alias: [
        {
          // Diffs only ever show TOML and Starlark; ship just those grammars.
          find: /^shiki\/langs$/,
          replacement: "/src/lib/shiki-langs.ts",
        },
      ],
    },
    server: {
      host: true,
      proxy: {
        "/api": { target: kernel, changeOrigin: true, ws: true },
      },
    },
    preview: {
      proxy: {
        "/api": { target: kernel, changeOrigin: true, ws: true },
      },
    },
    build: {
      outDir: "dist",
      emptyOutDir: true,
      // The one chunk over Vite's 500 kB default is @pierre/diffs' optional
      // "highlights" backend: a single module wrapping its WASM, loaded only
      // when that highlighter is picked. The console uses Shiki's JS engine,
      // so it is never fetched.
      chunkSizeWarningLimit: 600,
      rolldownOptions: {
        output: {
          codeSplitting: {
            groups: [
              {
                name: "react",
                test: /node_modules[\\/](react|react-dom|scheduler)[\\/]/,
              },
              { name: "tanstack", test: /node_modules[\\/]@tanstack[\\/]/ },
              { name: "radix", test: /node_modules[\\/]@radix-ui[\\/]/ },
              {
                // Vite's preload helper, kept out of the lazy Markdown chunks
                // so the entry doesn't drag them in.
                name: "preload",
                test: /preload-helper/,
              },
              {
                // Streamdown renders agent Markdown; its parser stack is
                // split so no single chunk grows past the size budget.
                name: "markdown-html",
                test: /node_modules[\\/](parse5|entities|rehype-raw|hast-util-raw|hast-util-from-parse5|hast-util-to-parse5|character-entities[\w-]*|property-information|web-namespaces|zwitch)[\\/]/,
              },
              {
                name: "markdown-syntax",
                test: /node_modules[\\/](unified|remark-[\w-]+|rehype-[\w-]+|micromark[\w-]*|mdast-[\w-]+|hast-[\w-]+|hastscript|unist-[\w-]+|vfile[\w-]*|decode-named-character-reference|html-url-attributes)[\\/]/,
              },
              {
                name: "markdown",
                test: /node_modules[\\/](streamdown|marked|remend|tailwind-merge)[\\/]/,
              },
            ],
          },
        },
      },
    },
    fmt: {
      printWidth: 80,
      sortImports: { newlinesBetween: true },
      ignorePatterns: ["dist/**", "src/gen/**"],
    },
    lint: {
      ignorePatterns: ["dist/**", "src/gen/**"],
      options: { typeAware: true, typeCheck: true },
      plugins: ["typescript", "unicorn", "oxc", "import", "react"],
      rules: {
        curly: ["error", "all"],
        "no-nested-ternary": "error",
        "import/no-duplicates": "error",
        "typescript/no-explicit-any": "error",
        "typescript/no-unsafe-type-assertion": "error",
        "react/rules-of-hooks": "error",
        "react/exhaustive-deps": "error",
      },
    },
  };
});
