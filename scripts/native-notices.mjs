#!/usr/bin/env node
// Lists the Rust crates the GPUI shell in native/ ships, with each crate's declared license and
// the license files it carries, in the format of THIRD_PARTY_NOTICES.md. native/scripts/bundle.sh
// adds the result to the bundle's copy of that file, which Settings opens.
//
// Usage: native-notices.mjs <output> [target triple]
// The target defaults to the host's, so the list matches the build.

import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

const root = path.resolve(import.meta.dirname, "..");
const licenseFile = /^(licen[cs]e|copying|notice|unlicense)([-._].*)?$/i;
// Licenses a crate may ship under without review. An expression passes when every part joined
// by AND, or one alternative joined by OR, is on this list.
const permitted = new Set([
  "0BSD",
  "Apache-2.0",
  "Apache-2.0 WITH LLVM-exception",
  "BSD-2-Clause",
  "BSD-3-Clause",
  "BSL-1.0",
  "CC0-1.0",
  "ISC",
  "MIT",
  "MPL-2.0",
  "Unicode-3.0",
  "Unicode-DFS-2016",
  "Unlicense",
  "Zlib",
]);

// The MIT license, for crates that offer it but carry no license file.
const MIT_TEXT = `Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.`;

/** Whether an SPDX expression, or Cargo's older `MIT/Apache-2.0` form, has a permitted reading. */
export function licensePermitted(expression) {
  const allows = (text) => {
    const value = unwrap(text.trim());
    const alternatives = splitTop(value, /\s+OR\s+|\s*\/\s*/);
    if (alternatives.length > 1) return alternatives.some(allows);
    const required = splitTop(value, /\s+AND\s+/);
    if (required.length > 1) return required.every(allows);
    return permitted.has(value);
  };
  return Boolean(expression) && allows(expression);
}

/** Drops parentheses around the whole expression, but not around `(A) AND (B)`'s first part. */
function unwrap(text) {
  if (!text.startsWith("(") || !text.endsWith(")")) return text;
  let depth = 0;
  for (let index = 0; index < text.length; index += 1) {
    if (text[index] === "(") depth += 1;
    if (text[index] === ")") depth -= 1;
    if (depth === 0 && index < text.length - 1) return text;
  }
  return unwrap(text.slice(1, -1).trim());
}

/** Splits at `separator` outside parentheses. */
function splitTop(text, separator) {
  const parts = [];
  let depth = 0;
  let current = "";
  let index = 0;
  while (index < text.length) {
    const character = text[index];
    if (character === "(") depth += 1;
    if (character === ")") depth -= 1;
    const match = depth === 0 ? separator.exec(text.slice(index)) : null;
    if (match && match.index === 0 && match[0].length) {
      parts.push(current);
      current = "";
      index += match[0].length;
      continue;
    }
    current += character;
    index += 1;
  }
  parts.push(current);
  return parts.filter((part) => part.trim());
}

/** The license files in a crate's folder, or in the repository folders above a git dependency. */
function licenseTexts(manifestPath) {
  let folder = path.dirname(manifestPath);
  const top = manifestPath.includes(`${path.sep}checkouts${path.sep}`)
    ? manifestPath.split(`${path.sep}checkouts${path.sep}`)[0]
    : folder;
  for (;;) {
    const files = readdirSync(folder)
      .filter((name) => licenseFile.test(name))
      .map((name) => path.join(folder, name))
      .filter((file) => statSync(file).isFile())
      .sort();
    if (files.length) return files.map((file) => readFileSync(file, "utf8").trim());
    const parent = path.dirname(folder);
    if (parent === folder || !parent.startsWith(top) || existsSync(path.join(folder, ".git"))) {
      return [];
    }
    folder = parent;
  }
}

export function collectCrates(target) {
  const metadata = JSON.parse(
    execFileSync(
      "cargo",
      [
        "metadata",
        "--format-version",
        "1",
        "--locked",
        "--manifest-path",
        path.join(root, "native/Cargo.toml"),
        "--filter-platform",
        target,
      ],
      { encoding: "utf8", maxBuffer: 256 * 1024 * 1024 },
    ),
  );
  const nodes = new Map(metadata.resolve.nodes.map((node) => [node.id, node]));
  const shipped = new Set();
  const pending = [metadata.resolve.root];
  while (pending.length) {
    const id = pending.pop();
    if (shipped.has(id)) continue;
    shipped.add(id);
    for (const dependency of nodes.get(id).deps) {
      // Build scripts and proc macros run at build time but carry their crates' notices too.
      if (dependency.dep_kinds.some((kind) => kind.kind !== "dev")) pending.push(dependency.pkg);
    }
  }
  return metadata.packages
    .filter((crate) => shipped.has(crate.id) && crate.id !== metadata.resolve.root)
    .sort((a, b) => a.name.localeCompare(b.name) || a.version.localeCompare(b.version));
}

export function renderNotices(crates) {
  const sections = crates.map((crate) => {
    const texts = licenseTexts(crate.manifest_path);
    const lines = [`## ${crate.name} ${crate.version} (Rust)`, ""];
    lines.push(`Declared license: ${crate.license ?? "see the license file"}`);
    if (crate.repository) lines.push(`Project: ${crate.repository}`);
    lines.push("");
    if (texts.length) {
      lines.push(texts.join("\n\n"));
    } else {
      // A crate without a license file is used under MIT, with its authors as the holders.
      const holders = crate.authors.map((author) => author.replace(/\s*<[^>]*>/, "")).join(", ");
      lines.push(
        "The crate carries no license file, so it is used under the MIT license it offers.",
        "",
        `Copyright (c) ${holders || `the ${crate.name} authors`}`,
        "",
        MIT_TEXT,
      );
    }
    return lines.join("\n");
  });
  return `# Rust crates in the native app\n\nThe native app's shell is built from the Rust crates below.\n\n${sections.join("\n\n")}\n`;
}

function main(args) {
  const [output, target = hostTarget()] = args;
  if (!output || args.length > 2) throw new Error("Usage: native-notices.mjs <output> [target]");
  const crates = collectCrates(target);
  const refused = crates.filter(
    (crate) =>
      !licensePermitted(crate.license) ||
      (!licenseTexts(crate.manifest_path).length && !/\bMIT\b/.test(crate.license)),
  );
  if (refused.length) {
    throw new Error(
      `Review these crates' licenses and add them to scripts/native-notices.mjs: ${refused
        .map((crate) => `${crate.name} ${crate.version} (${crate.license ?? "no license"})`)
        .join(", ")}`,
    );
  }
  writeFileSync(output, renderNotices(crates));
  console.log(`${crates.length} crates in ${output}`);
}

function hostTarget() {
  const info = execFileSync("rustc", ["-vV"], { encoding: "utf8" });
  return /^host: (.+)$/m.exec(info)[1];
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    console.error(`Error: ${error.message}`);
    process.exitCode = 1;
  }
}
