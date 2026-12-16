# Fluxmail Desktop

Fluxmail Desktop is a fast, local-first email client for macOS. It works with Gmail, Outlook, and any mailbox that supports IMAP and SMTP. The app is a native macOS window drawn with [GPUI](https://github.com/zed-industries/gpui), in `native/`, with a Node process that calls the pinned Fluxmail npm package directly. There is no local REST server, MCP transport, or hosted web API between the interface and your mail provider. [native/README.md](native/README.md) describes how it fits together.

Versions through 0.11 were an Electron app. An Electron install moves to the native app with its next update and keeps its accounts, mail and settings. The Electron app's window code is no longer in the repository. Its mail service code in `src/main` and its mail rendering code in `src/renderer` stay, because the native app runs them.

The first release focuses on the work people do every day: a unified inbox, account and folder navigation, search, conversations, attachments, bulk actions, drafts, compose, reply, reply all, and forward. It supports multiple accounts from any of those providers and keeps the normal macOS app process running for sync and notifications after its last window closes.

## Requirements

- macOS 13 or newer
- Node.js 22.22.2 or newer (24.15 or newer on Node.js 24)
- pnpm 11.28.8
- Rust 1.100 or newer, for the native app
- A Google OAuth desktop client for live Gmail use

## Set up the repository

Clone the repository and install its dependencies:

```sh
git clone git@github.com:fluxmailai/fluxmail-desktop.git
cd fluxmail-desktop
pnpm install
```

Fluxmail uses the OAuth app included in the installed package by default. To use a different Google OAuth desktop client, copy `.env.example` to `.env` and set `FLUXMAIL_DESKTOP_GOOGLE_CLIENT_ID` and `FLUXMAIL_DESKTOP_GOOGLE_CLIENT_SECRET`. Vite injects these overrides into the mail service's bundle only. They are not available to the reading pane or the composer. The bundled client uses `gmail.modify`, while a custom client requests full Gmail access. Fluxmail shows permanent deletion only after Google grants that scope. Reconnect accounts that were added before the custom client was configured.

Outlook sign-in uses the Microsoft Entra app included in the installed package by default. To use your own, choose Change Microsoft app while connecting Outlook. In the app's Authentication settings, add the Mobile and desktop applications platform with the redirect URI `http://localhost:8976/oauth/microsoft/callback` and turn on Allow public client flows. The app does not need a client secret. Under API permissions, add the delegated Microsoft Graph permissions User.Read, Mail.ReadWrite, Mail.Send and MailboxSettings.ReadWrite. If your organization requires admin consent, an admin has to grant them before you can sign in. Fluxmail saves the Application (client) ID in `~/.fluxmail`, where the CLI can use it as well.

IMAP accounts need the IMAP and SMTP server names and a password. Fluxmail fills in the usual servers for common providers and tests both connections before it saves the account. iCloud, Yahoo, Gmail, and many other providers require an app-specific password here.

Private image relay is available with an active Pro, Team, or Enterprise license. It works with every supported mailbox provider and does not depend on the Google OAuth client. The desktop app exchanges its cached signed license lease for a relay token that lasts up to 24 hours. If the license is unavailable, expired, or in its grace period, Fluxmail leaves remote images blocked instead of loading them directly.

The image relay is operated by Fluxmail and remains a subscription service. The same applies to protected Fluxmail engine entitlements. The software licenses do not provide hosted-service access or paid license keys. See the [Fluxmail Terms](https://www.fluxmail.ai/terms) for subscription and service terms.

Build and start the app with:

```sh
pnpm dev
```

In the main checkout this uses your real profile and `~/.fluxmail`. To try the app on fake mail with a throwaway profile, follow [native/README.md](native/README.md#run-it).

Fluxmail uses `~/.fluxmail` for accounts, encrypted credentials, licensing, configuration, the analytics preference, and the anonymous installation ID. A separately installed `fluxmail` CLI uses the same directory by default, so it sees the same accounts and settings. Desktop and CLI versions may differ when both support the stored data format. An incompatible version stops before changing the shared data and asks the user to update it.

`FLUXMAIL_DATA_DIR` changes the whole shared data directory, while `FLUXMAIL_DB_PATH` changes only the SQLite database path. Shell variables and `.env.local` or `.env` files in the CLI working directory take priority over settings saved in `~/.fluxmail/config.env`. These overrides can intentionally give the CLI a separate installation.

Desktop message metadata and interface preferences live in the app's macOS Application Support directory. Fluxmail encrypts opened message bodies in the desktop cache with a key derived from its credential encryption key, stored at `~/.fluxmail/encryption.key` by default.

## Useful commands

- `pnpm typecheck` checks the desktop TypeScript project.
- `pnpm lint` runs Oxlint with the rules in `.oxlintrc.json`, including the ones that need types.
- `pnpm format` formats every file with oxfmt, and `pnpm format:check` only checks.
- `pnpm install` sets up git hooks from `hk.pkl` (Git 2.54 or later). Before a commit they format the staged files and lint them; before a push they run the format, lint, type and unit checks that CI runs. Those checks run on the checked-out files, so the hook refuses a push of a branch other than the checked-out commit, or with uncommitted changes. A push of only tags or branch deletions skips them. `HK=0` skips them. The hooks run the checked-out branch's own `hk.pkl`, scripts and tests, so set `HK=0` before you commit or push on a branch whose code you don't trust.
- `pnpm test` runs the unit and privacy tests with Vitest.
- `pnpm test:e2e` builds the app and runs every demo in `native/demos` on fake mail.
- `pnpm dev` (or `pnpm native:start`) builds and opens the app.
- `pnpm native:package` builds the release app bundle for the current architecture, and `bash native/scripts/make.sh` signs it and writes the DMG and ZIP release files.

## Keyboard shortcuts

- `C` compose
- `Command K` or `/` focus search
- `J` and `K` move through conversations
- `R` reply
- `E` archive
- `#` move to Trash
- `S` star or unstar
- `U` toggle read or unread
- `[` hide or show the sidebar
- `Command R` refresh
- `Command Enter` send from the compose window

## Security model

The window is drawn natively, and only the reading pane and the composer's message are web views. Their pages load no scripts, and the shell refuses every navigation away from them. The Node mail service handles mail and accounts, and it validates every request and response.

Email HTML is sanitized and rendered inside a scriptless sandboxed iframe with its own restrictive content security policy. Forms, scripts, nested frames, unsafe links, and tracking pixels from common email services are removed automatically. Remote images are off by default. CID images are resolved through the mail service, approved HTTPS links open in the default browser, and email links open in Fluxmail's composer.

## Analytics

Packaged production builds send anonymous product, reliability, and performance events through the first-party Fluxmail PostHog endpoint. Development and test builds do not send analytics. Only the mail service holds a PostHog client.

See [Desktop telemetry](docs/telemetry.md) for the event schema, prohibited data, installation ID details, and opt-out controls.

## Release configuration

Releases use the OAuth app bundled with the Fluxmail package. These GitHub secrets can override it:

- `FLUXMAIL_DESKTOP_GOOGLE_CLIENT_ID`
- `FLUXMAIL_DESKTOP_GOOGLE_CLIENT_SECRET`

Set the Google client ID and client secret together, or leave both unset.

Code signing is optional. A persistent self-signed identity requires these three GitHub secrets:

- `MACOS_CERTIFICATE_P12_BASE64`
- `MACOS_CERTIFICATE_PASSWORD`
- `APPLE_SIGNING_IDENTITY`

The workflow uses the same certificate for every release. Keep an encrypted backup of the P12 and its password outside GitHub. A self-signed certificate does not make the app trusted by Gatekeeper and cannot be notarized.

Developer ID signing and notarization also require these three secrets:

- `APPLE_API_KEY_P8_BASE64`
- `APPLE_API_KEY_ID`
- `APPLE_API_ISSUER`

Leave all Apple secrets unset to build with ad hoc signatures. Set only the signing group for persistent self-signed releases. Set both complete groups for Developer ID signing, hardened runtime, and notarization. The workflow rejects partial groups. macOS requires users to approve both ad hoc and self-signed apps before opening them.

The workflow attaches both architectures and their update manifests to the GitHub Release that matches the pushed tag. Unnotarized releases include a warning in their release notes. Running the workflow by hand from the Actions tab builds and signs the same files without publishing them, to check a release before tagging it.

## Updates

Fluxmail in the Applications folder checks GitHub Releases at launch and every six hours, downloads new versions in the background, and shows **Restart to update** in the sidebar. Fluxmail rejects any update that isn't signed with the same certificate as the installed app. The native app keeps the Electron app's bundle identifier and update feed, so an Electron install from version 0.11 or earlier accepts it as an update.

## License

Files owned by Fluxmail LLC in this repository are licensed under the [Mozilla Public License 2.0](LICENSE). Source code for released versions is available from this repository and its tags.

Fluxmail Desktop bundles the Fluxmail engine as a separate component. The engine packages keep their own license and source files, and their code is not copied into Desktop-owned source files. Other bundled software remains subject to its own license.

See [Distribution notices](DISTRIBUTION_NOTICES.md) for the component boundaries, source repositories, software licenses, and third-party notice locations.
