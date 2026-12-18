#!/usr/bin/env node

import { readdir, readFile, writeFile } from "node:fs/promises";
import path from "node:path";
import { pathToFileURL } from "node:url";

const releasesUrl = "https://github.com/fluxmailai/fluxmail-desktop/releases";
const architectures = ["arm64", "x64"];
const bundleScript = new URL("../native/scripts/bundle.sh", import.meta.url);

/** The oldest macOS the release runs on, which `bundle.sh` writes as `LSMinimumSystemVersion`. */
export async function minimumSystemVersion() {
  const script = await readFile(bundleScript, "utf8");
  const minimum = /^minimum_macos="(\d+(?:\.\d+){0,2})"$/m.exec(script)?.[1];
  if (!minimum) throw new Error("native/scripts/bundle.sh doesn't set minimum_macos.");
  return minimum;
}

/**
 * The feed in Squirrel.Mac's JSON format. Each release also names the oldest macOS it runs on,
 * beside its version, where Squirrel.Mac doesn't read, so the native updater can skip a release
 * the Mac can't open. Squirrel.Mac reads only `version` and `updateTo` from a release.
 * Electron installs (0.11 and earlier) and native ones before 0.14 don't check it, so a release
 * that raises the minimum still reaches those on an older macOS, and won't open there.
 */
export function renderUpdateManifest(tag, arch, publishedAt, minimumMacos) {
  const version = tag.replace(/^v/, "");
  return {
    currentRelease: version,
    releases: [
      {
        version,
        minimumSystemVersion: minimumMacos,
        updateTo: {
          version,
          name: version,
          notes: "",
          // Squirrel.Mac cannot parse fractional seconds.
          pub_date: publishedAt.toISOString().replace(/\.\d{3}Z$/, "Z"),
          url: `${releasesUrl}/download/${tag}/Fluxmail-darwin-${arch}-${version}.zip`,
        },
      },
    ],
  };
}

async function main(args) {
  const [tag, artifactRoot] = args;
  if (!tag?.startsWith("v") || !artifactRoot || args.length !== 2) {
    throw new Error("Usage: update-manifests.mjs <tag> <artifact-root>");
  }

  const artifacts = await readdir(artifactRoot, { recursive: true });
  const artifactNames = new Set(artifacts.map((artifact) => path.basename(artifact)));
  const publishedAt = new Date();
  const minimumMacos = await minimumSystemVersion();
  for (const arch of architectures) {
    const manifest = renderUpdateManifest(tag, arch, publishedAt, minimumMacos);
    const zipName = path.basename(manifest.releases[0].updateTo.url);
    if (!artifactNames.has(zipName)) throw new Error(`${zipName} is missing from ${artifactRoot}.`);
    await writeFile(
      path.join(artifactRoot, `RELEASES-darwin-${arch}.json`),
      `${JSON.stringify(manifest, null, 2)}\n`,
    );
  }
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  main(process.argv.slice(2)).catch((error) => {
    console.error(`Error: ${error.message}`);
    process.exitCode = 1;
  });
}
