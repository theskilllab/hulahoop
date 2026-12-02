import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// The server is a local process; the webview talks to it over HTTP, so the dev
// server must not try to proxy anything.
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: { port: 5183, strictPort: true },
  build: {
    outDir: "dist",
    target: "safari15",
    rollupOptions: {
      output: {
        // ProseMirror alone is 370 kB; with TipTap in the same chunk the lazy
        // editor code is over Vite's 500 kB warning.
        manualChunks(id) {
          if (/node_modules\/(\.pnpm\/[^/]+\/node_modules\/)?prosemirror-/.test(id)) return "prosemirror";
        },
      },
    },
  },
});
