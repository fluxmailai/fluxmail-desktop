# Manual publishing and release repair

Use this path only when GitHub Actions is unavailable for an infrastructure reason and the user has approved manual publishing, or when the user explicitly asks to replace assets on an existing release. For a failed tag that has no GitHub Release, return to the main skill and follow the separate tag-recovery procedure.

## Contents

- [Preconditions](#preconditions)
- [Build both architectures](#build-both-architectures)
- [Verify the app bundles](#verify-the-app-bundles)
- [Verify the archives](#verify-the-archives)
- [Diagnose macOS launch failures](#diagnose-macos-launch-failures)
- [Publish a new release manually](#publish-a-new-release-manually)
- [Replace an existing release](#replace-an-existing-release)
- [Verify GitHub after publishing](#verify-github-after-publishing)

## Preconditions

Require the complete local release preflight to pass. Do not use manual publishing to work around failing tests, broken packaging, branch protection, or missing permissions.

Build from the exact recorded release SHA. Require a clean separation between release changes and unrelated user work. Confirm the tag resolves to that SHA before publishing.

Prepare and commit the Common Changelog entry described in the main skill. Confirm the signing mode before building:

- Use Developer ID signing, hardened runtime, and notarization when all Apple credentials are configured.
- Use the persistent Fluxmail self-signed certificate without hardened runtime or notarization when only the signing credentials are configured.
- Use ad hoc signing without hardened runtime or notarization when Apple credentials are absent.

## Build both architectures

Build both `arm64` and `x64` DMGs and ZIPs. Fluxmail is the native shell in `native/` with its Node mail service. `pnpm native:package` builds the shell, the mail service and the bundle for the host's architecture only, and `native/scripts/make.sh` signs it with the same variables as the release workflow and writes the DMG and ZIP to `native/out/make/`. Build each architecture on a Mac with that architecture, as the release workflow's `macos-26` and `macos-26-intel` runners do:

```sh
pnpm install --frozen-lockfile
pnpm native:package
bash native/scripts/make.sh
```

The bundle carries the Node on `PATH`. Use the official Node 22 build from nodejs.org that `.github/workflows/release.yml` installs. `bundle.sh` refuses a Node that links libraries outside macOS, such as Homebrew's, or that needs a newer macOS than the app supports.

## Verify the app bundles

For each packaged app, inspect the shell, the bundled Node and the mail service's native modules:

```sh
file native/target/release/Fluxmail.app/Contents/MacOS/Fluxmail
file native/target/release/Fluxmail.app/Contents/MacOS/node
rg --files --hidden --no-ignore \
  native/target/release/Fluxmail.app/Contents/Resources \
  | rg '(better-sqlite3/prebuilds/darwin-[^/]+|argon2\.[^/]+)\.node$'
codesign --verify --deep --strict native/target/release/Fluxmail.app
```

Require `arm64` for the Apple Silicon target and `x86_64` for the Intel target, for the shell, Node, `better-sqlite3/prebuilds/darwin-<arch>.node` and the `argon2-darwin-<arch>` binary.

Inspect the outer app and the bundled Node:

```sh
codesign -dv --verbose=4 native/target/release/Fluxmail.app
codesign -dv --verbose=4 native/target/release/Fluxmail.app/Contents/MacOS/node
```

For an ad hoc build, require all of the following:

- `Signature=adhoc`
- `TeamIdentifier=not set`
- `CodeDirectory` flags contain `adhoc` but not `runtime`
- The outer app and the bundled Node use the same signing mode

For a self-signed build, require all of the following:

- `Authority=Fluxmail Self-Signed Code Signing`
- `TeamIdentifier=not set`
- `CodeDirectory` flags do not contain `adhoc` or `runtime`
- The outer app and the bundled Node use the same certificate
- `codesign -d -r-` contains the bundle identifier and the persistent certificate hash
- The designated requirement is identical across `arm64` and `x64` builds

Do not replace the persistent certificate when rebuilding. A new private key changes the designated requirement, so installed apps reject the update and macOS Keychain treats the app as a different program.

Launch each packaged app with a temporary `HOME` and `FLUXMAIL_DATA_DIR`, as the verifier does. A release build keeps its profile in `~/Library/Application Support/Fluxmail` and ignores the test data directory, so only a different `HOME` keeps it away from a real profile. Keep it running long enough to detect an immediate dyld or native-module crash, then terminate it cleanly. On Apple Silicon, confirm Rosetta is available before testing the x64 app:

```sh
arch -x86_64 uname -m
```

Do not substitute `open Fluxmail.app` for the packaged app smoke test. Launch the executable directly so its exit status and logs can be inspected.

## Verify the archives

Copy the other architecture's DMG and ZIP into `native/out/make` first, so it holds both. Then generate the update manifests and run the bundled verifier against all six artifacts before uploading:

```sh
node scripts/update-manifests.mjs "<tag>" native/out/make
.agents/skills/release/scripts/verify-release-artifacts.sh \
  "<version>" native/out/make "<signing-mode>"
```

The verifier mounts each DMG and extracts each ZIP before checking the app's architecture, native modules, signing metadata, designated requirement, and launch behavior. It also records the SHA-256 digest and byte size of every file. Upload the canonical filenames without suffixes such as `-fixed`, `-adhoc`, or `-retry`.

## Diagnose macOS launch failures

Treat "Fluxmail is damaged and can't be opened" as a signing, bundle-integrity, or quarantine signal until proven otherwise. Inspect:

```sh
codesign --verify --deep --strict --verbose=4 Fluxmail.app
spctl --assess --type execute --verbose=4 Fluxmail.app
xattr -lr Fluxmail.app
```

Treat "Fluxmail cannot be opened because of a problem" as a likely launch crash. Read the newest Fluxmail report under `~/Library/Logs/DiagnosticReports/`. Check dyld messages, native-module architecture, and signing metadata.

If the mail service never starts, run the bundled `Contents/MacOS/node --version` directly. A signing error there means `make.sh` didn't sign Node, or signed it with the hardened runtime but without `build/entitlements.mac.plist`.

Do not publish instructions to strip quarantine as the release fix. Removing quarantine is useful only as a diagnostic comparison. Ad hoc and self-signed apps still require manual approval in macOS and cannot be notarized.

## Publish a new release manually

Confirm the remote tag and its peeled commit one final time. Render the committed changelog entry to a temporary file, then create the release with the six verified files:

```sh
notes_path=$(mktemp)
trap 'rm -f "$notes_path"' EXIT
pnpm release:notes "<version>" > "$notes_path"

gh release create "<tag>" \
  native/out/make/Fluxmail-<version>-arm64.dmg \
  native/out/make/Fluxmail-<version>-x64.dmg \
  native/out/make/Fluxmail-darwin-arm64-<version>.zip \
  native/out/make/Fluxmail-darwin-x64-<version>.zip \
  native/out/make/RELEASES-darwin-arm64.json \
  native/out/make/RELEASES-darwin-x64.json \
  --verify-tag \
  --notes-file "$notes_path"
```

Do not use `--generate-notes`. It does not produce the required Common Changelog body and may add contributor sections.

## Replace an existing release

Require an explicit request to replace the release or its assets. Preserve the release record and tag. Do not delete the release, delete the tag, recreate the tag, or move it.

Before replacement:

1. Record the local tag commit, remote tag object, and remote peeled commit.
2. Read the release body and asset metadata.
3. Verify the six local replacements and their canonical filenames.
4. Prepare and commit the updated Common Changelog entry, including the correct signing notice.

Replace all six artifacts together so the release has one consistent signing and packaging policy:

Releases after v0.11.0 are the native app, which `native/scripts/make.sh` writes to `native/out/make/`. Earlier releases are the Electron app: Electron Forge 8 and later write each DMG to `out/make/dmg/<arch>/`, and releases through v0.10.0 to `out/make/Fluxmail-<version>-<arch>.dmg`. Rebuild an old release from its own tag with the tools it was made with.

```sh
gh release upload "<tag>" \
  native/out/make/Fluxmail-<version>-arm64.dmg \
  native/out/make/Fluxmail-<version>-x64.dmg \
  native/out/make/Fluxmail-darwin-arm64-<version>.zip \
  native/out/make/Fluxmail-darwin-x64-<version>.zip \
  native/out/make/RELEASES-darwin-arm64.json \
  native/out/make/RELEASES-darwin-x64.json \
  --clobber

notes_path=$(mktemp)
trap 'rm -f "$notes_path"' EXIT
pnpm release:notes "<version>" > "$notes_path"
gh release edit "<tag>" --notes-file "$notes_path"
```

## Verify GitHub after publishing

Read the final release metadata. Require exactly six uploaded assets with the expected names:

```sh
gh release view "<tag>" \
  --json tagName,url,isDraft,isPrerelease,body,assets
```

Compare each GitHub `assets[].digest` value with the local SHA-256 value. Confirm the body exactly matches `pnpm release:notes "<version>"`.

Read the remote tag object and peeled commit again. For replacement releases, compare them with the values recorded before `--clobber`. Stop and report any mismatch.
