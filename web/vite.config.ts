import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig, loadEnv } from "vite-plus";

export default defineConfig(({ mode }) => {
  // Set DOMUSD_API to point the dev server at another kernel.
  const kernel =
    loadEnv(mode, ".", "DOMUSD_").DOMUSD_API ?? "http://127.0.0.1:8080";
  return {
    plugins: [react(), tailwindcss()],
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
