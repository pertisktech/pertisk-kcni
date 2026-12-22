import { defineConfig } from "vite";
import { tanstackRouter } from "@tanstack/router-plugin/vite";
import viteReact from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

const relay = process.env["PERTISK_RELAY_URL"] ?? "http://127.0.0.1:8080";

export default defineConfig({
  base: "/",
  resolve: { tsconfigPaths: true },
  server: {
    port: 5173,
    proxy: {
      "/api": { target: relay, changeOrigin: true },
    },
  },
  preview: {
    proxy: {
      "/api": { target: relay, changeOrigin: true },
    },
  },
  build: {
    outDir: "dist",
    emptyOutDir: true,
    chunkSizeWarningLimit: 2000,
  },
  plugins: [
    tanstackRouter({ target: "react", autoCodeSplitting: true }),
    viteReact(),
    tailwindcss(),
  ],
});
