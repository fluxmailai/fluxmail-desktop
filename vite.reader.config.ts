import { defineConfig } from "vite";

// Builds the script that the GPUI shell in native/ injects into its WKWebView to show a
// conversation. It is one self-contained file because the page's policy allows no script loads.
export default defineConfig({
  define: { "process.env.NODE_ENV": JSON.stringify("production") },
  build: {
    outDir: ".vite/reader",
    emptyOutDir: true,
    target: "safari17",
    lib: {
      entry: "src/reader/main.ts",
      formats: ["iife"],
      name: "fluxmailReaderBundle",
      fileName: () => "reader.js",
    },
  },
});
