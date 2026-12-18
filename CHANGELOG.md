# Changelog

Fluxmail Desktop records user-facing changes in this file. The format follows [Common Changelog](https://common-changelog.org/).

## [Unreleased](https://github.com/fluxmailai/fluxmail-desktop/compare/v0.14.0...HEAD)

## [0.14.0](https://github.com/fluxmailai/fluxmail-desktop/releases/tag/v0.14.0) - 2026-12-18

_These artifacts use Fluxmail's self-signed certificate and have not been notarized by Apple, so macOS will require approval before opening the app._

### Changed

- **Breaking:** Require macOS 13.5 or later instead of 13.0. On macOS 13.0 to 13.4, Fluxmail updates to this version and then won't open until you install the free macOS 13 update from Software Update. Your accounts, mail and settings are kept ([#238](https://github.com/fluxmailai/fluxmail-desktop/pull/238))
- Show the toast for archiving, starring or another change you can undo as soon as you make it, instead of after the mail provider answers. Toasts now slide in and fade out ([#205](https://github.com/fluxmailai/fluxmail-desktop/pull/205))
- Show each recipient's address on the To line of a message header, not only their name ([#231](https://github.com/fluxmailai/fluxmail-desktop/pull/231))
- Show a draft's Saving and Saved status next to its trash button, in place of the red Draft title ([#210](https://github.com/fluxmailai/fluxmail-desktop/pull/210))
- Keep an IMAP account's connection open for a minute after a list or search loads, so the next one starts without signing in again ([#236](https://github.com/fluxmailai/fluxmail-desktop/pull/236))

### Added

- Preview PDF and image attachments in a dialog when you click them, with a Save button in its header. Other files still save as before ([#237](https://github.com/fluxmailai/fluxmail-desktop/pull/237))
- Pick an account at the top of the sidebar to see only its mail, counts and labels ([#211](https://github.com/fluxmailai/fluxmail-desktop/pull/211))
- Resize the sidebar and the conversation list by dragging their edges, and double-click an edge to reset it. Hide the sidebar with the button beside Compose or with `[` ([#208](https://github.com/fluxmailai/fluxmail-desktop/pull/208))
- Animate the reply composer and the new message dialog as they open and close ([#210](https://github.com/fluxmailai/fluxmail-desktop/pull/210))
- Say in Settings when an update needs a newer version of macOS than this Mac has, instead of downloading it ([#240](https://github.com/fluxmailai/fluxmail-desktop/pull/240))

### Fixed

- Check for new mail in the background when you open All mail, Sent, a label or another mailbox. Before, it showed the list from its last sync until you pressed Refresh ([#213](https://github.com/fluxmailai/fluxmail-desktop/pull/213))
- Show a reply in the conversation as soon as you send it, during the undo delay. Before, it appeared only once the undo delay ended ([#209](https://github.com/fluxmailai/fluxmail-desktop/pull/209))
- Archive, mark read or star from a row's hover buttons every time. Before, moving the pointer slightly during the click, or pressing near a button's edge, could open the conversation instead ([#217](https://github.com/fluxmailai/fluxmail-desktop/pull/217), [#233](https://github.com/fluxmailai/fluxmail-desktop/pull/233))
- Open website links that a message writes without `http://`, such as `example.com` ([#235](https://github.com/fluxmailai/fluxmail-desktop/pull/235))
- Show the whole message when its images load late. Before, the reading pane could cut off the end. Short link buttons such as "Buy" no longer break across two lines ([#230](https://github.com/fluxmailai/fluxmail-desktop/pull/230))
- Hide Reply all on mail sent only to one of your send-as aliases, where it would reach no one that Reply doesn't ([#232](https://github.com/fluxmailai/fluxmail-desktop/pull/232))
- Style newsletters correctly in dark mode when their stylesheets use `:is()`, `:where()` or a comma inside an attribute value ([#218](https://github.com/fluxmailai/fluxmail-desktop/pull/218))
- Open a composer in dark mode without a white flash, and show From from its first frame ([#210](https://github.com/fluxmailai/fluxmail-desktop/pull/210))
- Highlight every clickable control under the pointer, including sidebar mailboxes and the settings gear in light mode ([#207](https://github.com/fluxmailai/fluxmail-desktop/pull/207))
- Fail a scheduled IMAP send right away when the mail server's copy of its draft can't be read, instead of retrying until it runs out of attempts ([#236](https://github.com/fluxmailai/fluxmail-desktop/pull/236))
- Close an IMAP account's old connections when the Fluxmail CLI changes its sign-in details. Before, they stayed open and could use up the mail server's connection limit ([#236](https://github.com/fluxmailai/fluxmail-desktop/pull/236))

## [0.13.0](https://github.com/fluxmailai/fluxmail-desktop/releases/tag/v0.13.0) - 2026-12-14

_These artifacts use Fluxmail's self-signed certificate and have not been notarized by Apple, so macOS will require approval before opening the app._

### Changed

- Scroll the subject and labels with the conversation, and show the labels beside the subject when they fit ([#203](https://github.com/fluxmailai/fluxmail-desktop/pull/203))
- Keep Settings and account setup open when you click near the top of the window. That click now moves the window, and clicking the bare titlebar leaves the search field focused ([#198](https://github.com/fluxmailai/fluxmail-desktop/pull/198))

### Added

- Show a scrollbar on the conversation list, the sidebar, menus, Settings, account setup, the reading pane and the composer while the pointer is over them or you move through the list with the keyboard, the same everywhere. Drag it to scroll ([#203](https://github.com/fluxmailai/fluxmail-desktop/pull/203))
- Add an Edit menu with Cut, Copy, Paste and Select All ([#197](https://github.com/fluxmailai/fluxmail-desktop/pull/197))

### Fixed

- Open links you click in a message. Web links open in your browser and email links start a new message to that address ([#202](https://github.com/fluxmailai/fluxmail-desktop/pull/202))
- Copy text from an open message, and paste, cut or select all in a message you're writing. Before, Command-C, Command-V, Command-X and Command-A did nothing there ([#197](https://github.com/fluxmailai/fluxmail-desktop/pull/197))
- Show a placeholder for up to a second while a message's remote images load, instead of showing the message without its images and redrawing it as each one arrives ([#200](https://github.com/fluxmailai/fluxmail-desktop/pull/200))
- Select text in the search field by dragging across it. Before, the drag moved the window ([#198](https://github.com/fluxmailai/fluxmail-desktop/pull/198))

## [0.12.0](https://github.com/fluxmailai/fluxmail-desktop/releases/tag/v0.12.0) - 2026-12-13

_These artifacts use Fluxmail's self-signed certificate and have not been notarized by Apple, so macOS will require approval before opening the app._

### Changed

- **Breaking:** Fluxmail is now a native macOS app instead of an Electron app. It starts faster, uses less memory and is about half the download size. Installed copies update to it like to any other version and keep their accounts, mail, drafts and settings ([#187](https://github.com/fluxmailai/fluxmail-desktop/pull/187), [#188](https://github.com/fluxmailai/fluxmail-desktop/pull/188), [#190](https://github.com/fluxmailai/fluxmail-desktop/pull/190))
- Stop showing new-mail notifications while the Fluxmail window is in front, including after you click Refresh. New mail still notifies you when you are in another app, the screen is locked or you have been away from the computer for a minute ([#177](https://github.com/fluxmailai/fluxmail-desktop/pull/177))
- Type the time for Send at as `YYYY-MM-DD HH:MM` instead of picking it from a calendar ([#188](https://github.com/fluxmailai/fluxmail-desktop/pull/188))
- Show labels in place of the conversation menu's other entries when you open Label from a right-click, instead of in a submenu beside it ([#188](https://github.com/fluxmailai/fluxmail-desktop/pull/188))
- Say that trying again won't help when the mail server sends a message in a form Fluxmail can't read, and suggest opening it in the mail provider's own app ([#189](https://github.com/fluxmailai/fluxmail-desktop/pull/189))

### Fixed

- Show apostrophes and other punctuation in Gmail message previews instead of codes such as `&#39;`, and find those conversations when you search for the punctuation ([#186](https://github.com/fluxmailai/fluxmail-desktop/pull/186))
- Show new mail in the inbox before its notification appears when several accounts are connected. Before, a slow account could hold the list back for seconds ([#183](https://github.com/fluxmailai/fluxmail-desktop/pull/183))
- Schedule a send or forward from an IMAP account when the server stops answering while Fluxmail reads back the draft it just saved. Before, the send failed and trying again saved a second copy of the draft ([#189](https://github.com/fluxmailai/fluxmail-desktop/pull/189))
- Keep one copy of an IMAP draft that the server saved but couldn't send back, instead of saving another copy at the next autosave ([#189](https://github.com/fluxmailai/fluxmail-desktop/pull/189))
- Stop naming Gmail in errors from Outlook and IMAP accounts, such as when an account's access has expired or its mail provider is busy ([#189](https://github.com/fluxmailai/fluxmail-desktop/pull/189))
- List every message in an IMAP folder on servers other than Gmail, even when the server's search leaves some out ([#180](https://github.com/fluxmailai/fluxmail-desktop/pull/180))
- List and read IMAP messages that the server describes with broken syntax or a malformed flag or date, as iCloud Mail does for some messages. Before, Fluxmail left them out ([#189](https://github.com/fluxmailai/fluxmail-desktop/pull/189))
- Download IMAP attachments and message bodies whole from servers such as Yahoo Mail that sometimes answer part of a download with the wrong amount. Before, Fluxmail could keep only the first 64 KiB ([#189](https://github.com/fluxmailai/fluxmail-desktop/pull/189))

## [0.11.0](https://github.com/fluxmailai/fluxmail-desktop/releases/tag/v0.11.0) - 2026-12-04

_These artifacts use Fluxmail's self-signed certificate and have not been notarized by Apple, so macOS will require approval before opening the app._

### Added

- Hide older read messages in long conversations behind a row that shows how many there are. Click the row to show them. The first message, the two newest and unread messages stay visible, so an unread message in the middle splits the hidden ones into two rows ([#150](https://github.com/fluxmailai/fluxmail-desktop/pull/150))
- Check for updates from the About section in Settings, which also says when you have the latest version, when a check fails, and when a copy outside the Applications folder can't update ([#144](https://github.com/fluxmailai/fluxmail-desktop/pull/144))
- Show "Downloading update" at the bottom of the sidebar while a new version downloads. It changes to "Restart to update" when the update is ready to install ([#144](https://github.com/fluxmailai/fluxmail-desktop/pull/144))
- Check for new mail when you switch back to the Fluxmail window, at most once every 15 seconds ([#157](https://github.com/fluxmailai/fluxmail-desktop/pull/157))

### Fixed

- Show a reply you send from another email app, such as Gmail on the web, in its Inbox conversation at the next sync. Before, it appeared only after you opened All Mail or Sent ([#157](https://github.com/fluxmailai/fluxmail-desktop/pull/157))
- Remove the Bcc header before sending an IMAP draft that another mail app saved with LF line endings. Before, every recipient could see the Bcc addresses ([#147](https://github.com/fluxmailai/fluxmail-desktop/pull/147))
- Try again when the connection to Outlook drops while Fluxmail reads mail, instead of showing an error ([#158](https://github.com/fluxmailai/fluxmail-desktop/pull/158))
- Save drafts and sent copies on IMAP servers that advertise a very large message size limit ([#158](https://github.com/fluxmailai/fluxmail-desktop/pull/158))
- Cancel a draft's scheduled send when you delete the draft. Before, the send stayed pending and failed at its scheduled time ([#158](https://github.com/fluxmailai/fluxmail-desktop/pull/158))
- Try again once when an IMAP server briefly refuses to open a folder, instead of showing an error ([#153](https://github.com/fluxmailai/fluxmail-desktop/pull/153))
- Stop showing an error when you delete a Gmail draft that Gmail already deleted on an earlier attempt ([#153](https://github.com/fluxmailai/fluxmail-desktop/pull/153))
- Use the existing Gmail label when adding a label runs into one with the same name, instead of showing an error ([#153](https://github.com/fluxmailai/fluxmail-desktop/pull/153))
- Retry a scheduled send from an IMAP account later when its outgoing mail server temporarily turns the connection away ([#158](https://github.com/fluxmailai/fluxmail-desktop/pull/158))

## [0.10.0](https://github.com/fluxmailai/fluxmail-desktop/releases/tag/v0.10.0) - 2026-11-20

_These artifacts use Fluxmail's self-signed certificate and have not been notarized by Apple, so macOS will require approval before opening the app._

### Changed

- Move the shared Fluxmail store to format 9 after making a backup. If you use the CLI with the same store, quit Desktop and stop any CLI processes before upgrading and use Fluxmail CLI 0.28.0 or later after the migration ([upgrade guide](https://fluxmail.ai/docs/upgrades/0.28.0/)) ([#129](https://github.com/fluxmailai/fluxmail-desktop/pull/129), [#139](https://github.com/fluxmailai/fluxmail-desktop/pull/139))
- Ask Microsoft for permission to change mailbox settings when you add or reconnect an Outlook account, so the Fluxmail CLI and MCP server can create and delete its Outlook categories. Accounts you added earlier keep working, and need to be reconnected before the CLI or MCP server can change their categories. If you use your own Microsoft app, add the MailboxSettings.ReadWrite permission to it first ([#140](https://github.com/fluxmailai/fluxmail-desktop/pull/140))
- Name everyone who wrote in a conversation on its row in the thread list, with your own messages shown as "me", instead of only the latest sender. A conversation only you wrote in shows "To:" and its recipients ([#141](https://github.com/fluxmailai/fluxmail-desktop/pull/141))
- Hide "Re:" prefixes in conversation titles in the thread list and the conversation header ([#133](https://github.com/fluxmailai/fluxmail-desktop/pull/133))
- Open IMAP folders and mark IMAP messages read or starred faster ([#140](https://github.com/fluxmailai/fluxmail-desktop/pull/140))
- Use less memory when sending or saving a draft with large attachments from a Gmail or IMAP account ([#142](https://github.com/fluxmailai/fluxmail-desktop/pull/142))

### Added

- Collapse read messages when a conversation opens, and keep unread messages and the newest message expanded ([#121](https://github.com/fluxmailai/fluxmail-desktop/pull/121))
- Hide the quoted history in replies behind a "Show quoted text" button ([#122](https://github.com/fluxmailai/fluxmail-desktop/pull/122))

### Fixed

- Stop adding a second prefix to reply and forward subjects, such as "Re: [EXT] RE: Plans" or "Fwd: FW: Plans" ([#134](https://github.com/fluxmailai/fluxmail-desktop/pull/134))
- Find new IMAP mail that arrives after Fluxmail has opened a folder of more than 2,000 messages ([#140](https://github.com/fluxmailai/fluxmail-desktop/pull/140))
- Search every folder of an IMAP account with many folders, instead of stopping after the first ten ([#142](https://github.com/fluxmailai/fluxmail-desktop/pull/142))
- Stop searching other folders for an IMAP conversation's messages after 25 seconds, and show the ones found by then ([#142](https://github.com/fluxmailai/fluxmail-desktop/pull/142))
- Stop listing images embedded in an IMAP message as attachments ([#142](https://github.com/fluxmailai/fluxmail-desktop/pull/142))
- Load message bodies from IMAP servers, such as Yahoo, that send body parts as quoted strings ([#139](https://github.com/fluxmailai/fluxmail-desktop/pull/139))
- Block Sendinblue (Brevo) tracking pixels, which the tracker list missed because of a typo ([#125](https://github.com/fluxmailai/fluxmail-desktop/pull/125))
- Block trackers hidden in email stylesheets when images load directly ([#126](https://github.com/fluxmailai/fluxmail-desktop/pull/126))
- Stop crafted image URLs and stylesheets from freezing the app while it checks a message for trackers and remote images or shows it in dark mode ([#125](https://github.com/fluxmailai/fluxmail-desktop/pull/125), [#126](https://github.com/fluxmailai/fluxmail-desktop/pull/126))

## [0.9.1](https://github.com/fluxmailai/fluxmail-desktop/releases/tag/v0.9.1) - 2026-11-11

_These artifacts use Fluxmail's self-signed certificate and have not been notarized by Apple, so macOS will require approval before opening the app._

### Changed

- Move the shared Fluxmail store to format 8 after making a backup. If you use the CLI with the same store, quit Desktop and stop any CLI processes before upgrading and use Fluxmail CLI 0.25.0 or later after the migration ([upgrade guide](https://fluxmail.ai/docs/upgrades/0.25.0/)).

### Fixed

- Open Fluxmail data in format 8, including stores already upgraded by Fluxmail CLI 0.25.0 or later.

## [0.9.0](https://github.com/fluxmailai/fluxmail-desktop/releases/tag/v0.9.0) - 2026-11-11

_These artifacts use Fluxmail's self-signed certificate and have not been notarized by Apple, so macOS will require approval before opening the app._

### Added

- Download future updates in the background after you manually install 0.9.0 in Applications, then click **Restart to update** in the sidebar when an update is ready ([#86](https://github.com/fluxmailai/fluxmail-desktop/pull/86))
- Right-click a conversation to reply, forward, or manage it from the list, and right-click a selection to act on multiple conversations ([#110](https://github.com/fluxmailai/fluxmail-desktop/pull/110))

### Fixed

- Show **Update Fluxmail to continue** when your data comes from a newer version ([#88](https://github.com/fluxmailai/fluxmail-desktop/pull/88))
- Quit and restart properly from the startup error screen ([#88](https://github.com/fluxmailai/fluxmail-desktop/pull/88))
- Stop the remaining macOS Keychain password prompt when you open email after an update ([#85](https://github.com/fluxmailai/fluxmail-desktop/pull/85))
- Update the unread count as soon as you mark a conversation read or unread ([#108](https://github.com/fluxmailai/fluxmail-desktop/pull/108))
- Keep the refresh icon spinning while the open mailbox syncs ([#105](https://github.com/fluxmailai/fluxmail-desktop/pull/105))

## [0.8.0](https://github.com/fluxmailai/fluxmail-desktop/releases/tag/v0.8.0) - 2026-11-01

_These artifacts use Fluxmail's self-signed certificate and have not been notarized by Apple, so macOS will require approval before opening the app._

### Changed

- Back up the shared Fluxmail data directory before opening Desktop: the bundled Fluxmail 0.20.0 engine moves it to format 7, which Fluxmail CLI versions before 0.17.0 cannot read ([upgrade guide](https://fluxmail.ai/docs/upgrades/0.17.0/))
- Speed up Outlook bulk moves, permanent deletion, and IMAP listings and searches ([#84](https://github.com/fluxmailai/fluxmail-desktop/pull/84))

### Added

- Connect Outlook without registering a Microsoft Entra app; Desktop uses Fluxmail's built-in app unless you saved your own ([#84](https://github.com/fluxmailai/fluxmail-desktop/pull/84))

### Fixed

- Open Fluxmail data updated by Fluxmail 0.17.0 or later, which Desktop 0.7.0 refused to open ([#84](https://github.com/fluxmailai/fluxmail-desktop/pull/84))
- Show Gmail messages correctly when UTF-8 text arrives under a single-byte charset header such as ISO-8859-1 ([#84](https://github.com/fluxmailai/fluxmail-desktop/pull/84))
- Parse recipient addresses correctly when sending through Gmail or SMTP ([#84](https://github.com/fluxmailai/fluxmail-desktop/pull/84))
- Download attachments with malformed characters in their names instead of failing ([#84](https://github.com/fluxmailai/fluxmail-desktop/pull/84))
- Stop asking you to reconnect an IMAP account after a DNS or TLS failure ([#84](https://github.com/fluxmailai/fluxmail-desktop/pull/84))

## [0.7.0](https://github.com/fluxmailai/fluxmail-desktop/releases/tag/v0.7.0) - 2026-10-19

_These artifacts use Fluxmail's self-signed certificate and have not been notarized by Apple, so macOS will require approval before opening the app._

### Changed

- Open conversations faster, and show recently opened conversations right away when you return to them ([#80](https://github.com/fluxmailai/fluxmail-desktop/pull/80))

### Added

- Connect Outlook accounts through a Microsoft Entra app you register, and connect any IMAP and SMTP mailbox, with server settings filled in for common providers ([#81](https://github.com/fluxmailai/fluxmail-desktop/pull/81))
- Choose which address to send from, including Gmail send-as aliases, when writing a message, reply, or forward; replies start from the address the original was sent to ([#79](https://github.com/fluxmailai/fluxmail-desktop/pull/79))
- Open `mailto:` links from a message in a new Fluxmail compose window with the recipients, subject, and body filled in ([#78](https://github.com/fluxmailai/fluxmail-desktop/pull/78))
- Right-click a link to open it in your browser or copy it, and right-click selected text, images, or text fields to copy, paste, or correct spelling ([#77](https://github.com/fluxmailai/fluxmail-desktop/pull/77))

### Fixed

- Keep images with a set width at their intended size inside table-based emails instead of shrinking them ([#76](https://github.com/fluxmailai/fluxmail-desktop/pull/76))

## [0.6.0](https://github.com/fluxmailai/fluxmail-desktop/releases/tag/v0.6.0) - 2026-10-17

_These artifacts use Fluxmail's self-signed certificate and have not been notarized by Apple, so macOS will require approval before opening the app._

### Changed

- Back up the shared Fluxmail data directory before opening Desktop: the bundled Fluxmail 0.15.0 engine moves it to format 6, which Fluxmail CLI versions before 0.13.0 cannot read ([upgrade guide](https://fluxmail.ai/docs/upgrade-fluxmail/))

### Added

- Show the Fluxmail Desktop version in Settings → About, next to the Fluxmail engine version ([#72](https://github.com/fluxmailai/fluxmail-desktop/pull/72))

### Fixed

- Stop the macOS Keychain password prompt when opening a message after an update; messages opened before this update download again the next time you open them ([#68](https://github.com/fluxmailai/fluxmail-desktop/pull/68))
- Keep line breaks and blank lines in sent email so it looks the same to recipients as it did in the composer ([#73](https://github.com/fluxmailai/fluxmail-desktop/pull/73))
- Show earlier messages in a conversation after sending a reply with undo send turned on ([#70](https://github.com/fluxmailai/fluxmail-desktop/pull/70))
- Keep text that the sender marked as non-wrapping, such as newsletter headings, on one line ([#71](https://github.com/fluxmailai/fluxmail-desktop/pull/71))
- Keep the retry delay of a failed scheduled send when Desktop restarts ([fluxmail#125](https://github.com/fluxmailai/fluxmail/pull/125))
- Show IMAP search results from the folders that finished when a later folder times out ([fluxmail#145](https://github.com/fluxmailai/fluxmail/pull/145))
- Ask to reconnect a Gmail account that no longer has Gmail permission ([fluxmail#145](https://github.com/fluxmailai/fluxmail/pull/145))
- Download Outlook attachments that Microsoft reports as larger than they are, and read Outlook inline attachment details correctly ([fluxmail#111](https://github.com/fluxmailai/fluxmail/pull/111))

## [0.5.1](https://github.com/fluxmailai/fluxmail-desktop/releases/tag/v0.5.1) - 2026-09-27

_These artifacts use Fluxmail's self-signed certificate and have not been notarized by Apple, so macOS will require approval before opening the app._

### Fixed

- Stop repeated background checks after a message loads to reduce CPU use while reading it ([#65](https://github.com/fluxmailai/fluxmail-desktop/pull/65))

## [0.5.0](https://github.com/fluxmailai/fluxmail-desktop/releases/tag/v0.5.0) - 2026-09-25

_These artifacts use Fluxmail's self-signed certificate and have not been notarized by Apple, so macOS will require approval before opening the app._

### Changed

- Back up the shared Fluxmail data directory before opening Desktop: the bundled Fluxmail 0.11.0 engine moves it to format 5, which older CLI versions cannot read ([upgrade guide](https://fluxmail.ai/docs/upgrades/0.11.0/))

### Fixed

- Stop older inbox messages from triggering new-mail notifications when they appear after archiving ([#62](https://github.com/fluxmailai/fluxmail-desktop/pull/62))
- Size email content before remote images finish loading so messages remain readable ([#63](https://github.com/fluxmailai/fluxmail-desktop/pull/63))
- Reuse proxy connections for Gmail sign-in and mail requests to avoid repeated connection delays ([#99](https://github.com/fluxmailai/fluxmail/pull/99), [#100](https://github.com/fluxmailai/fluxmail/pull/100))

## [0.4.2](https://github.com/fluxmailai/fluxmail-desktop/releases/tag/v0.4.2) - 2026-09-16

_These artifacts use Fluxmail's self-signed certificate and have not been notarized by Apple, so macOS will require approval before opening the app._

### Fixed

- Open messages even when a sender includes a malformed header address, and show invalid reply recipients so they can be corrected before sending ([#57](https://github.com/fluxmailai/fluxmail-desktop/pull/57))
- Preserve original message formatting when reopening an undone reply, and keep the reply linked to the message it answers ([#58](https://github.com/fluxmailai/fluxmail-desktop/pull/58))
- Turn off private image relay when the active license no longer includes it ([#59](https://github.com/fluxmailai/fluxmail-desktop/pull/59))

## [0.4.1](https://github.com/fluxmailai/fluxmail-desktop/releases/tag/v0.4.1) - 2026-08-04

_These artifacts use Fluxmail's self-signed certificate and have not been notarized by Apple, so macOS will require approval before opening the app._

### Fixed

- Show Undo Send messages immediately in Sent and keep their content visible while delivery is pending ([#54](https://github.com/fluxmailai/fluxmail-desktop/pull/54))
- Restore bullets, numbers, and indentation for lists in compose and quick reply ([#55](https://github.com/fluxmailai/fluxmail-desktop/pull/55))

## [0.4.0](https://github.com/fluxmailai/fluxmail-desktop/releases/tag/v0.4.0) - 2026-07-25

_These artifacts use Fluxmail's self-signed certificate and have not been notarized by Apple, so macOS will require approval before opening the app._

### Changed

- License Fluxmail Desktop under the Mozilla Public License 2.0 and link to its source, software notices, and service terms from Settings ([#48](https://github.com/fluxmailai/fluxmail-desktop/pull/48), [#49](https://github.com/fluxmailai/fluxmail-desktop/pull/49))
- Open saved drafts in the reading pane with their recipients, body, reply context, and attachments restored ([#37](https://github.com/fluxmailai/fluxmail-desktop/pull/37))
- Open the next visible conversation after archiving, with a Behavior setting to turn this off ([#38](https://github.com/fluxmailai/fluxmail-desktop/pull/38))
- Show To, CC, and BCC email addresses in message headers ([#45](https://github.com/fluxmailai/fluxmail-desktop/pull/45))

### Added

- Schedule messages for later, manage them in the Scheduled mailbox, and configure Undo Send for compose, reply, and forward ([#41](https://github.com/fluxmailai/fluxmail-desktop/pull/41))
- Undo read, star, archive, trash, move, and label actions from the toast or with Command-Z ([#40](https://github.com/fluxmailai/fluxmail-desktop/pull/40))
- Find text across an open conversation with Command-F and move between every visible match ([#39](https://github.com/fluxmailai/fluxmail-desktop/pull/39))

### Fixed

- Keep late-loading images and fonts from clipping message content and preserve responsive newsletter styles ([#42](https://github.com/fluxmailai/fluxmail-desktop/pull/42))

## [0.3.0](https://github.com/fluxmailai/fluxmail-desktop/releases/tag/v0.3.0) - 2026-07-21

_These artifacts use Fluxmail's self-signed certificate and have not been notarized by Apple, so macOS will require approval before opening the app._

### Changed

- Include the original message and citation in replies, restore reply drafts, and attach referenced inline images ([#32](https://github.com/fluxmailai/fluxmail-desktop/pull/32))
- Use an overlay scrollbar in the sidebar to match the thread list and reading pane ([#31](https://github.com/fluxmailai/fluxmail-desktop/pull/31))

### Added

- Search mail with Boolean expressions and filters for people, folders, labels, dates, attachments, files, and accounts, with autocomplete for filters and known values ([#35](https://github.com/fluxmailai/fluxmail-desktop/pull/35))
- Compose replies and forwards in the reading pane, use R, A, and F shortcuts, and confirm before replacing an unsent message ([#30](https://github.com/fluxmailai/fluxmail-desktop/pull/30))

### Fixed

- Start the app when the local Fluxmail data store uses the latest format ([#28](https://github.com/fluxmailai/fluxmail-desktop/pull/28))
- Open a conversation from any non-action area of its thread row ([#33](https://github.com/fluxmailai/fluxmail-desktop/pull/33))

## [0.2.0](https://github.com/fluxmailai/fluxmail-desktop/releases/tag/v0.2.0) - 2026-07-20

_These artifacts use Fluxmail's self-signed certificate and have not been notarized by Apple, so macOS will require approval before opening the app._

### Changed

- Use Fluxmail artwork and center the installer layout ([#19](https://github.com/fluxmailai/fluxmail-desktop/pull/19))
- Keep email headers on the standard arrow cursor ([#21](https://github.com/fluxmailai/fluxmail-desktop/pull/21))

### Added

- Block email tracking pixels before rendering messages and show the blocked domains and reasons ([#22](https://github.com/fluxmailai/fluxmail-desktop/pull/22))
- Relay remote images through Fluxmail for active Pro, Team and Enterprise licenses ([#20](https://github.com/fluxmailai/fluxmail-desktop/pull/20))
- Activate license keys from Desktop Settings and share activated licenses with compatible CLI and MCP apps ([#25](https://github.com/fluxmailai/fluxmail-desktop/pull/25))
- Block remote images by default, with per-message controls and an opt-out preference ([#18](https://github.com/fluxmailai/fluxmail-desktop/pull/18))

### Fixed

- Keep messages readable without caching their bodies when Keychain access is unavailable ([#19](https://github.com/fluxmailai/fluxmail-desktop/pull/19))
- Open DevTools at the bottom and preserve draggable title-bar areas in the empty conversation pane ([#23](https://github.com/fluxmailai/fluxmail-desktop/pull/23))

## [0.1.0](https://github.com/fluxmailai/fluxmail-desktop/releases/tag/v0.1.0) - 2026-07-18

_First release; these artifacts use Fluxmail's self-signed certificate and have not been notarized by Apple, so macOS will require approval before opening the app._

### Added

- Add a macOS Gmail client with inbox navigation, search, threads, compose, drafts, attachments, notifications and mailbox actions ([#1](https://github.com/fluxmailai/fluxmail-desktop/pull/1))
- Encrypt opened messages in the local cache, require approval before loading remote images and provide anonymous telemetry controls ([#1](https://github.com/fluxmailai/fluxmail-desktop/pull/1))
- Load cached mailboxes before refreshing and prevent stale requests from replacing newer views or selections ([#2](https://github.com/fluxmailai/fluxmail-desktop/pull/2), [#7](https://github.com/fluxmailai/fluxmail-desktop/pull/7), [#13](https://github.com/fluxmailai/fluxmail-desktop/pull/13), [#15](https://github.com/fluxmailai/fluxmail-desktop/pull/15))
- Share `~/.fluxmail` data with compatible CLI versions and back up stores before migrations ([#5](https://github.com/fluxmailai/fluxmail-desktop/pull/5))
- Open HTTP, HTTPS and mailto links from rendered messages ([#3](https://github.com/fluxmailai/fluxmail-desktop/pull/3))
- Convert sender colors, backgrounds, gradients and borders for readable messages in dark mode ([#16](https://github.com/fluxmailai/fluxmail-desktop/pull/16))
- Keep mailbox shortcuts working while a message is focused and preserve focus during archive actions ([#4](https://github.com/fluxmailai/fluxmail-desktop/pull/4), [#10](https://github.com/fluxmailai/fluxmail-desktop/pull/10))
- Keep Settings usable at minimum window sizes and simplify the About details ([#11](https://github.com/fluxmailai/fluxmail-desktop/pull/11))
- Streamline the first-run Gmail connection screen ([#12](https://github.com/fluxmailai/fluxmail-desktop/pull/12))
- Bundle Fluxmail 0.5.0, use the built-in Google OAuth client and hide permanent deletion unless an account grants the required scope ([#9](https://github.com/fluxmailai/fluxmail-desktop/pull/9), [#14](https://github.com/fluxmailai/fluxmail-desktop/pull/14), [#17](https://github.com/fluxmailai/fluxmail-desktop/pull/17))
