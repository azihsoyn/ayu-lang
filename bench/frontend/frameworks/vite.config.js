import { defineConfig } from "vite";
import solid from "vite-plugin-solid";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import { resolve } from "node:path";
export default defineConfig({
  base: "./",
  plugins: [solid({ include: ["**/*.jsx"] }), svelte()],
  build: {
    outDir: "dist",
    modulePreload: false,
    rollupOptions: {
      input: Object.fromEntries(["solid", "svelte", "solid-dash", "svelte-dash"].map((n) => [n, resolve(import.meta.dirname, n, "index.html")])),
    },
  },
});
