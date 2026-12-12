import { defineConfig } from "vite";

// Builds the compose editor script that the GPUI shell in native/ injects into its editor's
// WKWebView. It is one self-contained file because the page's policy allows no script loads.
export default defineConfig({
  define: { "process.env.NODE_ENV": JSON.stringify("production") },
  build: {
    outDir: ".vite/editor",
    emptyOutDir: true,
    target: "safari17",
    lib: {
      entry: "src/editor/main.ts",
      formats: ["iife"],
      name: "fluxmailEditorBundle",
      fileName: () => "editor.js",
    },
  },
});
