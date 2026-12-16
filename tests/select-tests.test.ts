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
    "tests/io.test.ts": 'const text = await Bun.file("data.json").text();\n',
    "tests/io-import.test.ts": 'import { r } from "../src/reads";\n',
    "tests/script.test.ts": 'import { tool } from "../scripts/tool.mjs";\n',
    "src/data.json": "{}\n",
    "src/legacy.cts": "export const legacy = 1;\n",
    "src/named-js.ts": "export const named = 1;\n",
    "tests/kinds.test.ts":
      'import data from "../src/data";\nimport "../src/legacy";\nimport "../src/named-js.js";\nimport "../src/b?raw";\n',
    "tests/shell.test.ts": "await Bun.$`cat x`;\n",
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

test("follows imports the way Bun resolves them", () => {
  for (const file of ["src/data.json", "src/legacy.cts", "src/named-js.ts"])
    expect(select(file), file).toEqual(["tests/kinds.test.ts", ...always].sort());
});

test("lists the files bun test finds", () => {
  expect(
    testFiles([
      "tests/a.test.ts",
      "src/b_test.tsx",
      "tests/c.spec.mjs",
      "tests/e2e/d.spec.ts",
      "tests/helpers.ts",
      "README.test.md",
    ]),
  ).toEqual(["src/b_test.tsx", "tests/a.test.ts", "tests/c.spec.mjs"]);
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
    "bunfig.toml",
    "tsconfig.json",
    ".bun-version",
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
