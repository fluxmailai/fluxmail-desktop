import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { describe, expect, it } from "vitest";
// @ts-expect-error The script is plain JavaScript without type declarations.
import { licensePermitted, renderNotices } from "../scripts/native-notices.mjs";

describe("native notices", () => {
  it("accepts a license expression with a permitted reading", () => {
    for (const expression of [
      "MIT",
      "MIT OR Apache-2.0",
      "MIT/Apache-2.0",
      "Apache-2.0 / MIT",
      "(MIT OR Apache-2.0) AND Unicode-3.0",
      "Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT",
      "GPL-3.0 OR MIT",
    ]) {
      expect(licensePermitted(expression), expression).toBe(true);
    }
  });

  it("refuses copyleft and missing licenses", () => {
    for (const expression of [
      "GPL-3.0",
      "LGPL-2.1",
      "MIT AND GPL-2.0",
      "(MIT OR Apache-2.0) AND (GPL-3.0)",
      "(MIT) AND (GPL-3.0)",
      "",
      undefined,
    ]) {
      expect(licensePermitted(expression), String(expression)).toBe(false);
    }
  });

  it("gives a crate without a license file the MIT text with its authors", () => {
    const crate = mkdtempSync(path.join(tmpdir(), "fluxmail-crate-"));
    writeFileSync(path.join(crate, "Cargo.toml"), "");
    const notices = renderNotices([
      {
        name: "tiny",
        version: "1.0.0",
        license: "MIT OR Apache-2.0",
        repository: "https://example.com/tiny",
        authors: ["Ada Lovelace <ada@example.com>"],
        manifest_path: path.join(crate, "Cargo.toml"),
      },
    ]);
    rmSync(crate, { recursive: true, force: true });
    expect(notices).toContain("## tiny 1.0.0 (Rust)");
    expect(notices).toContain("Declared license: MIT OR Apache-2.0");
    expect(notices).toContain("Copyright (c) Ada Lovelace\n");
    expect(notices).toContain("Permission is hereby granted, free of charge");
  });
});
