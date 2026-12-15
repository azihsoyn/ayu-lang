import { defineConfig } from "vite";
import solid from "vite-plugin-solid";
import react from "@vitejs/plugin-react";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import { resolve } from "node:path";
const pages = ["solid", "svelte", "solid-dash", "svelte-dash", "react-dash", "solid-orders", "svelte-orders", "react-orders", "solid-pages", "svelte-pages", "react-pages"];
export default defineConfig({
  base: "./",
  plugins: [solid({ include: ["solid*/**/*.jsx"] }), react({ include: ["react*/**/*.jsx"] }), svelte()],
  build: {
    outDir: "dist",
    modulePreload: false,
    rollupOptions: {
      input: Object.fromEntries(pages.map((n) => [n, resolve(import.meta.dirname, n, "index.html")])),
    },
  },
});
