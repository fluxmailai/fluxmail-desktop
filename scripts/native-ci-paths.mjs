#!/usr/bin/env node
// Decides whether a pull request's changes need the native CI job: the GPUI shell's Rust checks
// and its demos. Reads the changed paths, one per line, on stdin and prints `true` or `false`.
//
// A file under src/ counts only if the native app builds from it: the reader, the composer's
// editor and the mail service, and every file they import, followed through relative imports.
// A src/ file that no longer exists counts too, since the native app may have built from it.
// Outside src/, every file counts except those listed in IGNORED, so a new file runs the job
// until someone decides it doesn't need to. The script fails on an import it can't follow, and
// CI runs the job when the script fails.

import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

/** The directories under src/ that the native app builds, in full. */
const ENTRY_DIRECTORIES = ["src/reader", "src/editor", "src/sidecar"];

/** Paths outside src/ that no native build or check reads. */
const IGNORED = [
  /^docs\//,
  /^tests\//,
  /^licenses\//,
  /^\.claude\//,
  /^\.agents\//,
  /\.md$/,
  /^LICENSE$/,
  /^index\.html$/,
  /^forge\.config\.ts$/,
  /^playwright\.config\.ts$/,
  /^bunfig\.toml$/,
  /^\.oxlintrc\.json$/,
  /^\.prettierignore$/,
  /^\.bun-version$/,
  /^scripts\/bun\.sh$/,
  /^scripts\/hk\.sh$/,
  /^scripts\/install-hooks\.sh$/,
  /^scripts\/pre-push\.sh$/,
  /^scripts\/select-tests\.ts$/,
  /^scripts\/within-budget\.sh$/,
  /^hk\.pkl$/,
  /^vite\.(renderer|preload)\.config\.ts$/,
  /^\.github\/workflows\/(?!ci\.yml$)/,
];

const EXTENSIONS = ["", ".ts", ".tsx", ".js", ".mjs", ".cjs", ".json", "/index.ts", "/index.tsx"];
// `from "./x"`, `import "./x"`, `import("./x")`, `require("./x")` and `new URL("./x", ...)`.
const RELATIVE_IMPORT =
  /(?:\bfrom\s*|\bimport\s*\(?\s*|\brequire\s*\(\s*|\bnew\s+URL\s*\(\s*)["'`](\.{1,2}\/[^"'`]+)["'`]/g;
// Ways of loading files that this script can't follow.
const UNFOLLOWABLE = /\bimport\.meta\.glob\b|\bimport\s*\(\s*`|\brequire\s*\(\s*`/;

function filesUnder(root, directory) {
  return readdirSync(path.join(root, directory), { recursive: true, encoding: "utf8" })
    .map((file) => path.posix.join(directory, file.split(path.sep).join("/")))
    .filter((file) => statSync(path.join(root, file)).isFile());
}

function resolveImport(root, fromFile, specifier) {
  const base = path.posix.join(path.posix.dirname(fromFile), specifier.replace(/\?.*$/, ""));
  // TypeScript lets `./x.js` name `./x.ts`.
  const bases = base.endsWith(".js") ? [base, base.slice(0, -3)] : [base];
  for (const stem of bases) {
    for (const extension of EXTENSIONS) {
      const candidate = stem + extension;
      if (existsSync(path.join(root, candidate)) && statSync(path.join(root, candidate)).isFile()) {
        return candidate;
      }
    }
  }
  throw new Error(`${fromFile} imports ${specifier}, which this script can't find`);
}

/** Every file under src/ that the native app builds from, as repository paths. */
export function nativeSourceFiles(root) {
  const found = new Set();
  const queue = ENTRY_DIRECTORIES.flatMap((directory) => filesUnder(root, directory));
  while (queue.length > 0) {
    const file = queue.pop();
    if (found.has(file)) continue;
    found.add(file);
    if (!/\.(ts|tsx|js|mjs|cjs)$/.test(file)) continue;
    const text = readFileSync(path.join(root, file), "utf8");
    if (UNFOLLOWABLE.test(text)) {
      throw new Error(`${file} loads files in a way this script can't follow`);
    }
    for (const [, specifier] of text.matchAll(RELATIVE_IMPORT)) {
      const resolved = resolveImport(root, file, specifier);
      if (!found.has(resolved)) queue.push(resolved);
    }
  }
  return found;
}

/** The first changed path that needs the native job, or undefined if none does. */
export function pathNeedingNative(changedFiles, root) {
  let sources;
  return changedFiles.find((file) => {
    if (file.startsWith("src/")) {
      if (!existsSync(path.join(root, file))) return true;
      sources ??= nativeSourceFiles(root);
      return sources.has(file);
    }
    return !IGNORED.some((pattern) => pattern.test(file));
  });
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
  const changed = readFileSync(0, "utf8")
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean);
  const file = pathNeedingNative(changed, root);
  console.error(file ? `native: needed for ${file}` : "native: no change needs it");
  console.log(file ? "true" : "false");
}
