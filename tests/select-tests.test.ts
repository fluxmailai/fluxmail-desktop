import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { afterAll, beforeAll, expect, test } from "vitest";
import { Graph, testFiles } from "../scripts/select-tests";

let root: string;
const tests = [
  "tests/a.test.ts",
  "tests/b.test.ts",
  "tests/io.test.ts",
  "tests/io-import.test.ts",
  "tests/script.test.ts",
  "tests/kinds.test.ts",
  "tests/shell.test.ts",
];

beforeAll(() => {
  root = mkdtempSync(join(tmpdir(), "select-tests-"));
  const files: Record<string, string> = {
    "src/a.ts": 'export { b } from "./b";\nexport const a = 1;\n',
    "src/b.ts": "export const b = 2;\n",
    "src/c/index.ts": "export const c = 3;\n",
    "src/reads.ts":
      'import { readFileSync } from "node:fs";\nexport const r = () => readFileSync("x");\n',
    "src/style.css": "a {}\n",
    "scripts/tool.mjs": "#!/usr/bin/env node\nexport const tool = 1;\n",
    "tests/a.test.ts": 'import { a } from "../src/a";\nimport "../src/style.css";\n',
    "tests/b.test.ts": 'import { b } from "../src/b";\nimport { c } from "../src/c";\n',
    "tests/io.test.ts": 'const data = import.meta.glob("../src/*.json");\n',
    "tests/io-import.test.ts": 'import { r } from "../src/reads";\n',
    "tests/script.test.ts": 'import { tool } from "../scripts/tool.mjs";\n',
    "src/data.json": "{}\n",
    "src/named-js.ts": "export const named = 1;\n",
    "src/lazy.ts": "export const lazy = 1;\n",
    "src/mocked.ts": "export const mocked = 1;\n",
    "src/types.ts": "export type T = number;\n",
    "tests/kinds.test.ts": [
      'import data from "../src/data";',
      'import "../src/named-js.js";',
      'import "../src/b?raw";',
      'const { lazy } = await import("../src/lazy");',
      'vi.mock("../src/mocked");',
      'import type { T } from "../src/types";',
      "",
    ].join("\n"),
    "tests/shell.test.ts": 'const { execSync } = require("node:child_process");\n',
  };
  for (const [file, text] of Object.entries(files)) {
    mkdirSync(join(root, dirname(file)), { recursive: true });
    writeFileSync(join(root, file), text);
  }
});

afterAll(() => rmSync(root, { recursive: true, force: true }));

const select = (...paths: string[]) =>
  new Graph(root).select(
    paths.map((path) => ({ path, deleted: false })),
    tests,
  ).tests;
const always = ["tests/io-import.test.ts", "tests/io.test.ts", "tests/shell.test.ts"];

test("runs the tests that import a changed file, directly or through other files", () => {
  expect(select("src/b.ts")).toEqual(
    ["tests/a.test.ts", "tests/b.test.ts", "tests/kinds.test.ts", ...always].sort(),
  );
  expect(select("src/a.ts")).toEqual(["tests/a.test.ts", ...always].sort());
  expect(select("src/c/index.ts")).toEqual(["tests/b.test.ts", ...always].sort());
  expect(select("src/style.css")).toEqual(["tests/a.test.ts", ...always].sort());
  expect(select("scripts/tool.mjs")).toEqual([...always, "tests/script.test.ts"].sort());
});

test("follows the modules a test loads, the way Vite resolves them", () => {
  for (const file of ["src/data.json", "src/named-js.ts", "src/lazy.ts", "src/mocked.ts"])
    expect(select(file), file).toEqual(["tests/kinds.test.ts", ...always].sort());
});

test("ignores imports of types only, which load nothing", () => {
  expect(select("src/types.ts")).toEqual(always);
});

test("lists the files Vitest finds", () => {
  expect(
    testFiles([
      "tests/a.test.ts",
      "tests/b.test.tsx",
      "tests/c.spec.ts",
      "tests/e2e/d.spec.ts",
      "tests/helpers.ts",
      "src/e.test.ts",
      "README.test.md",
    ]),
  ).toEqual(["tests/a.test.ts", "tests/b.test.tsx"]);
});

test("runs a changed test", () => {
  expect(select("tests/b.test.ts")).toEqual(["tests/b.test.ts", ...always].sort());
});

test("always runs tests that can read files, and those that import a file that can", () => {
  expect(select("README.md")).toEqual(always);
  expect(select("src/unimported.ts")).toEqual(always);
});

test("runs every test when an input in the rerun list changes", () => {
  for (const path of [
    "package.json",
    "pnpm-lock.yaml",
    "vitest.config.ts",
    "tsconfig.json",
    ".github/workflows/ci.yml",
    ".github/actions/setup-pnpm/action.yml",
    "scripts/select-tests.ts",
  ])
    expect(select("src/b.ts", path), path).toBe("all");
});

test("runs every test when a file is deleted or renamed", () => {
  const changes = [
    { path: "src/b.ts", deleted: false },
    { path: "src/old-name.ts", deleted: true },
  ];
  expect(new Graph(root).select(changes, tests).tests).toBe("all");
});
