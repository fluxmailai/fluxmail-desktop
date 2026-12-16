// Picks the unit tests a pull request's changes can reach. The merge queue and main run every
// test, so a narrower selection only makes a pull request's own feedback faster.
//
//   scripts/bun.sh scripts/select-tests.ts <base>   prints the test files to run, or `all`
//   scripts/bun.sh scripts/select-tests.ts --list   prints every test file bun test finds
//   scripts/bun.sh scripts/select-tests.ts --audit  checks that the selection can be trusted
//
// A test runs when the diff changes it or a repository file it imports, directly or through
// other files. Tests that can read files or start programs, or that import a file that can,
// always run, because what they read isn't in their imports. Every test runs when the diff
// changes an input in RERUN_ALL, or deletes or renames a file.
//
// The audit runs each test file on its own with coverage and fails when one loads a repository
// file its imports don't reach, such as through `import(variable)`. Main and the merge queue run
// it, so a gap that would let a pull request skip a test turns their run red.
import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, statSync } from "node:fs";
import { availableParallelism, tmpdir } from "node:os";
import path from "node:path";

// The type check loads only Bun's test types, so app code can't use Bun's globals by mistake.
// This script needs one of them.
declare const Bun: {
  Transpiler: new (options: { loader: "tsx" }) => {
    scanImports(source: string): { path: string }[];
  };
};

// Changes to these rerun every test: the toolchain and its settings, CI, and this script.
export const RERUN_ALL = [
  /^package\.json$/,
  /^pnpm-lock\.yaml$/,
  /^pnpm-workspace\.yaml$/,
  /^bunfig\.toml$/,
  /^\.bun-version$/,
  /^tsconfig[^/]*\.json$/,
  /^scripts\/bun\.sh$/,
  /^scripts\/select-tests\.ts$/,
  /^\.github\/workflows\/ci\.yml$/,
  /^\.github\/actions\//,
];

const IO_MODULES =
  /^((node:)?(fs|fs\/promises|child_process|worker_threads|sqlite)|bun|bun:sqlite)$/;
// Bun's global can read files and start programs in many ways (Bun.file, Bun.$, a destructured
// Bun), so any use of it counts.
const IO_GLOBALS = /\bBun\b|\bimport\.meta\.glob\b/;
const CODE = /\.[mc]?[jt]sx?$/;
// The ones Bun tries, in its order.
const EXTENSIONS = [
  "",
  ".tsx",
  ".jsx",
  ".ts",
  ".mjs",
  ".js",
  ".cts",
  ".cjs",
  ".mts",
  ".json",
  "/index.tsx",
  "/index.jsx",
  "/index.ts",
  "/index.mjs",
  "/index.js",
  "/index.json",
];
const transpiler = new Bun.Transpiler({ loader: "tsx" });

export type Change = { path: string; deleted: boolean };

// Answers about the files under one folder, with paths relative to it.
export class Graph {
  readonly #root: string;
  readonly #imports = new Map<string, string[]>();

  constructor(root: string) {
    this.#root = root;
  }

  #read(file: string): string {
    return readFileSync(path.join(this.#root, file), "utf8");
  }

  #specifiers(file: string): string[] {
    let specifiers = this.#imports.get(file);
    if (!specifiers) {
      const source = this.#read(file).replace(/^#!.*/, "");
      specifiers = transpiler.scanImports(source).map((entry) => entry.path);
      this.#imports.set(file, specifiers);
    }
    return specifiers;
  }

  #resolve(from: string, specifier: string): string | undefined {
    if (!specifier.startsWith(".")) return undefined;
    const base = path.join(path.dirname(from), specifier.replace(/[?#].*$/, ""));
    // TypeScript lets `./x.js` name `./x.ts`.
    const stems = /\.[mc]?jsx?$/.test(base) ? [base, base.replace(/\.([mc]?)jsx?$/, "")] : [base];
    for (const stem of stems) {
      for (const extension of EXTENSIONS) {
        const candidate = path.normalize(stem + extension);
        const full = path.join(this.#root, candidate);
        if (existsSync(full) && statSync(full).isFile()) return candidate;
      }
    }
    return undefined;
  }

  // Every file a test imports, directly or through other files, including the test.
  reachable(test: string): Set<string> {
    const seen = new Set<string>();
    const queue = [test];
    while (queue.length > 0) {
      const file = queue.pop()!;
      if (seen.has(file)) continue;
      seen.add(file);
      if (!CODE.test(file)) continue;
      for (const specifier of this.#specifiers(file)) {
        const resolved = this.#resolve(file, specifier);
        if (resolved) queue.push(resolved);
      }
    }
    return seen;
  }

  // Whether a file can read other files or start programs.
  doesIO(file: string): boolean {
    if (!CODE.test(file)) return false;
    return (
      this.#specifiers(file).some((specifier) => IO_MODULES.test(specifier)) ||
      IO_GLOBALS.test(this.#read(file))
    );
  }

  select(changes: Change[], tests: string[]): { tests: string[] | "all"; reason: string } {
    const rerun = changes.find(
      (change) => change.deleted || RERUN_ALL.some((pattern) => pattern.test(change.path)),
    );
    if (rerun) {
      const what = rerun.deleted ? "is deleted or renamed" : "changed";
      return { tests: "all", reason: `${rerun.path} ${what}, so every test runs.` };
    }
    const changed = new Set(changes.map((change) => change.path));
    const selected = tests.filter((test) =>
      [...this.reachable(test)].some((file) => changed.has(file) || this.doesIO(file)),
    );
    return {
      tests: selected.sort(),
      reason: `${selected.length} of ${tests.length} test files can reach the changes or read files.`,
    };
  }
}

// Test files that load a repository file their imports don't reach, with the files.
export async function audit(root: string, tests: string[]): Promise<string[]> {
  const graph = new Graph(root);
  const out = mkdtempSync(path.join(tmpdir(), "select-tests-audit-"));
  const problems: string[] = [];
  try {
    const queue = [...tests];
    const worker = async () => {
      for (let test = queue.shift(); test; test = queue.shift()) {
        const dir = path.join(out, test.replaceAll("/", "_"));
        const args = ["test", "--isolate", "--timeout=10000", "--coverage"];
        args.push("--coverage-reporter=lcov", `--coverage-dir=${dir}`, `./${test}`);
        // The output is ignored, so no amount of it can stop the run.
        const code = await new Promise<number | string>((done) => {
          spawn("scripts/bun.sh", args, { cwd: root, stdio: "ignore" })
            .on("error", (error) => done(error.message))
            .on("close", (status, signal) => done(status ?? signal ?? "no status"));
        });
        const lcov = path.join(dir, "lcov.info");
        // A failing test still reports what it loaded. A file that loads no repository code
        // reports nothing, which only counts when its run finished cleanly.
        if (!existsSync(lcov)) {
          if (code !== 0) problems.push(`${test} reported no coverage and exited with ${code}`);
          continue;
        }
        const reached = graph.reachable(test);
        for (const line of readFileSync(lcov, "utf8").split("\n")) {
          const file = line.startsWith("SF:") ? line.slice(3) : undefined;
          if (file && !reached.has(file)) {
            problems.push(
              `${test} loads ${file}, which its imports don't reach. Import it by its path.`,
            );
          }
        }
      }
    };
    await Promise.all(Array.from({ length: availableParallelism() }, worker));
  } finally {
    rmSync(out, { recursive: true, force: true });
  }
  return problems.sort();
}

// The files bun test finds: a name with .test, _test, .spec or _spec before a JavaScript or
// TypeScript extension, outside bunfig.toml's pathIgnorePatterns.
const TEST_FILE = /[._](test|spec)\.[mc]?[jt]sx?$/;

export function testFiles(files: string[]): string[] {
  return files.filter((file) => TEST_FILE.test(file) && !file.startsWith("tests/e2e/")).sort();
}

if (import.meta.main) {
  // -z keeps paths as they are: without it, git quotes unusual ones.
  const git = (...args: string[]) =>
    execFileSync("git", ["-c", "core.quotePath=false", ...args, "-z"], { encoding: "utf8" })
      .split("\0")
      .filter(Boolean);
  const tests = testFiles(git("ls-files"));
  const mode = process.argv[2];
  if (mode === "--list") {
    console.log(tests.join("\n"));
    process.exit(0);
  }
  if (mode === "--audit") {
    const problems = await audit(process.cwd(), tests);
    for (const problem of problems) console.error(`::error::${problem}`);
    console.error(`Audited ${tests.length} test files: ${problems.length} problems.`);
    process.exit(problems.length > 0 ? 1 : 0);
  }
  if (!mode) throw new Error("Pass the base commit, such as origin/main, --list or --audit.");
  // --no-renames lists a renamed file's old path as deleted. With -z, each status and path is
  // its own field.
  const fields = git("diff", "--name-status", "--no-renames", `${mode}...HEAD`);
  const changes: Change[] = [];
  for (let index = 0; index + 1 < fields.length; index += 2) {
    changes.push({ path: fields[index + 1]!, deleted: fields[index] === "D" });
  }
  const { tests: selected, reason } = new Graph(process.cwd()).select(changes, tests);
  console.error(reason);
  console.log(selected === "all" ? "all" : selected.join("\n"));
}
