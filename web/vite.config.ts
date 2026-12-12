import { defineConfig } from "vite";

// base "./" so the build works from a sub-path (GitHub Pages project site).
export default defineConfig({
  base: "./",
  worker: { format: "es" },
  build: { target: "es2022" },
});
