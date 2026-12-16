import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { describe, expect, it } from "vitest";
// @ts-expect-error The script is plain JavaScript without type declarations.
import { nativeSourceFiles, pathNeedingNative } from "../scripts/native-ci-paths.mjs";

const root = process.cwd();
const needs = (files: string[]) => pathNeedingNative(files, root) as string | undefined;

/** A checkout holding only the given files, for the cases this repository doesn't have. */
function withCheckout(files: Record<string, string>, check: (checkout: string) => void) {
  const checkout = mkdtempSync(path.join(tmpdir(), "native-ci-paths-"));
  try {
    for (const directory of ["src/reader", "src/editor", "src/sidecar"]) {
      mkdirSync(path.join(checkout, directory), { recursive: true });
    }
    for (const [file, text] of Object.entries(files)) {
      mkdirSync(path.dirname(path.join(checkout, file)), { recursive: true });
      writeFileSync(path.join(checkout, file), text);
    }
    check(checkout);
  } finally {
    rmSync(checkout, { recursive: true, force: true });
  }
}

describe("native CI path filter", () => {
  it("follows imports from the reader, the editor and the mail service", () => {
    const sources = nativeSourceFiles(root) as Set<string>;
    expect(sources).toContain("src/reader/shell.html");
    expect(sources).toContain("src/sidecar/index.ts");
    // Imported by the reader, and outside the entry directories.
    expect(sources).toContain("src/renderer/conversation-folding.ts");
    expect(sources).toContain("src/shared/contracts.ts");
    expect(sources).not.toContain("src/renderer/components/Sidebar.tsx");
    expect(sources).not.toContain("src/main/index.ts");
  });

  it("runs the job for the native app's own files and the source it builds", () => {
    expect(needs(["native/src/main.rs"])).toBe("native/src/main.rs");
    expect(needs(["src/renderer/conversation-folding.ts"])).toBe(
      "src/renderer/conversation-folding.ts",
    );
    expect(needs(["pnpm-lock.yaml"])).toBe("pnpm-lock.yaml");
    expect(needs([".github/workflows/ci.yml"])).toBe(".github/workflows/ci.yml");
  });

  it("runs the job for a deleted source file, which it can no longer trace", () => {
    expect(needs(["src/renderer/components/Removed.tsx"])).toBe(
      "src/renderer/components/Removed.tsx",
    );
  });

  it("follows require, new URL and .js names for TypeScript files", () => {
    withCheckout(
      {
        "src/sidecar/index.ts": [
          'import { a } from "../shared/a.js";',
          'const b = require("../shared/b");',
          'const c = new URL("../shared/c.wasm", import.meta.url);',
        ].join("\n"),
        "src/shared/a.ts": "",
        "src/shared/b.ts": "",
        "src/shared/c.wasm": "",
      },
      (checkout) => {
        const sources = nativeSourceFiles(checkout) as Set<string>;
        expect([...sources].sort()).toEqual([
          "src/shared/a.ts",
          "src/shared/b.ts",
          "src/shared/c.wasm",
          "src/sidecar/index.ts",
        ]);
      },
    );
  });

  it("fails on an import it can't follow, so CI runs the job", () => {
    const missing = { "src/reader/main.ts": 'import "../shared/missing";', "src/shared/x.ts": "" };
    withCheckout(missing, (checkout) => {
      expect(() => pathNeedingNative(["src/shared/x.ts"], checkout)).toThrow(/can't find/);
    });
    withCheckout(
      { "src/reader/main.ts": 'const pages = import.meta.glob("../pages/*.ts");' },
      (checkout) => {
        expect(() => nativeSourceFiles(checkout)).toThrow(/can't follow/);
      },
    );
  });

  it("runs the job for a file it doesn't know about", () => {
    expect(needs(["docs/telemetry.md", "something-new.config.ts"])).toBe("something-new.config.ts");
  });

  it("skips the job for Electron-only, test and documentation changes", () => {
    expect(
      needs([
        "src/renderer/components/Sidebar.tsx",
        "src/main/index.ts",
        "tests/sidebar.test.tsx",
        "docs/telemetry.md",
        "native/README.md",
        "forge.config.ts",
        ".github/workflows/release.yml",
        "bunfig.toml",
        ".oxlintrc.json",
        ".prettierignore",
        ".bun-version",
        "scripts/bun.sh",
        "scripts/hk.sh",
        "scripts/install-hooks.sh",
        "scripts/pre-push.sh",
        "scripts/select-tests.ts",
        "scripts/within-budget.sh",
        "hk.pkl",
      ]),
    ).toBeUndefined();
  });
});
