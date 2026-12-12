import { builtinModules } from "node:module";
import { defineConfig, mergeConfig, type ConfigEnv, type UserConfig } from "vite";
import mainConfig, { mainExternalDependencies } from "./vite.main.config";

// Builds the Node mail service that the GPUI shell in native/ starts. It shares the main
// process's plugins and build-time constants, and runs on plain Node instead of Electron.
export default defineConfig(async (env: ConfigEnv) => {
  const base = (await (typeof mainConfig === "function"
    ? mainConfig(env)
    : mainConfig)) as UserConfig;
  return mergeConfig(base, {
    build: {
      outDir: ".vite/sidecar",
      emptyOutDir: true,
      minify: false,
      target: "node24",
      lib: {
        entry: "src/sidecar/index.ts",
        formats: ["cjs"],
        fileName: () => "sidecar.cjs",
      },
      rolldownOptions: {
        external: [
          ...mainExternalDependencies,
          "electron",
          ...builtinModules,
          ...builtinModules.map((name) => `node:${name}`),
        ],
      },
    },
    resolve: { conditions: ["node"], mainFields: ["module", "jsnext:main", "jsnext"] },
    ssr: { noExternal: true },
  } satisfies UserConfig);
});
