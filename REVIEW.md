# Code review guide

The `code-reviewer` agent reads this file before it reviews a branch. Keep it short. When a bug ships that review should have caught, add its pattern to the list of failures below.

When a branch changes this file, review it under both the base's version and the branch's, and use whichever is stricter for each rule.

## Review model and effort

Use the latest Opus (the `opus` alias) at `high` effort for every review.

## Security review

Run a security review as well when the branch changes a file in one of these paths:

- Web views and the mail service's requests: `native/src/web_view.rs`, `native/src/reader.rs`, `native/src/editor.rs`, `native/src/bridge.rs`, `src/reader/`, `src/editor/`, `src/sidecar/`, `src/shared/contracts.ts`
- Untrusted mail and links: `src/renderer/components/EmailHtml.ts`, `src/renderer/email/`, `src/main/quoted-reply.ts`, `src/shared/quoted-reply.ts`, `src/shared/external-url.ts`, `src/shared/mailto.ts`
- Accounts, stored data and licensing: `src/main/oauth.ts`, `vite.main.config.ts`, `src/main/cache.ts`, `src/main/cache-cipher.ts`, `src/main/preferences.ts`, `src/main/fluxmail-runtime.ts`
- Updates, image relay, signing and CI: `src/main/updater.ts`, `src/main/image-relay.ts`, `src/shared/image-relay.ts`, `scripts/update-manifests.mjs`, `src/sidecar/native-updater.ts`, `build/entitlements.mac.plist`, `native/scripts/bundle.sh`, `native/scripts/make.sh`, `.github/workflows/`

Run one too when the diff anywhere renders mail content, opens a URL or file, adds an IPC channel, reads a credential or token, or loads remote content.

## Failures to look for

Report every correctness bug and every High or Medium security finding as Important. Report these as Important too:

- A web view that gets more reach than it needs: script from mail, a loosened Content Security Policy, navigation the shell doesn't cancel, or a message handler or mail service request that exposes general file, shell or network access. The mail service must validate every request's arguments.
- Mail content that can run script, load remote content the user didn't allow, leak the user's address or IP through tracking pixels, or navigate the app window. Treat every message, attachment name and link as hostile.
- A link or attachment opened without the URL scheme check in `src/shared/external-url.ts`.
- Credentials, tokens or cached mail written in plain text, logged, or sent anywhere other than the provider or Fluxmail service that needs them.
- A change to how the app calls Fluxmail's website services that released servers don't accept, such as the image-relay token and signing endpoints.
- Anything that lets someone use paid features or extra accounts without a valid license, or weakens a license check.
- An auto-update, signing or notarization change that could install an unsigned build or stop installed apps from updating.
- Telemetry that sends mail content, addresses, identifiers, file paths, search text or error messages. `docs/telemetry.md` lists what may be collected.
- A test that sends mail from, or changes, a real account.
- A `CHANGELOG.md` entry that `scripts/release-notes.mjs` can't parse, such as a heading or signing notice in the wrong format. The release fails after the tag is pushed.

## Skip

- `pnpm-lock.yaml`, `src/main/demo-fixtures/`, `scripts/third-party-license-fallbacks/` and binary files
- formatting and style that oxfmt, oxlint and TypeScript already check

## Reporting

Give a file and line for each finding and say what goes wrong and when. Tag each finding Important or Nit, and report at most three nits.
