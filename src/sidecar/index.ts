/**
 * The mail service for the GPUI shell in `native/`. It runs the runtime, cache, analytics and
 * preferences in `src/main/`, which the Electron app's main process ran through version 0.11, and
 * answers the requests in `IPC` over stdin and stdout.
 *
 * Each line on stdin is a request: `{"id": 1, "method": "fluxmail:mail:list", "params": {...}}`.
 * Each line on stdout is a response, `{"id": 1, "result": ...}` or `{"id": 1, "error": AppError}`,
 * or an event, `{"event": AppEvent}`. Logging goes to stderr, so stdout carries only protocol.
 */
import { execFile } from "node:child_process";
import { writeFile } from "node:fs/promises";
import { homedir } from "node:os";
import path from "node:path";
import { createInterface } from "node:readline";
import { z } from "zod";
import * as fluxmail from "fluxmail";
import {
  attachmentInlineInputSchema,
  attachmentPrepareInputSchema,
  attachmentReleaseInputSchema,
  composeAttachmentSchema,
  accountSchema,
  addressSchema,
  appErrorSchema,
  appEventSchema,
  appearancePreferenceSchema,
  bootstrapSchema,
  composeInputSchema,
  draftDeleteInputSchema,
  draftRecipientFieldsInputSchema,
  draftRecipientFieldsSchema,
  draftResultSchema,
  featureEventSchema,
  imageRelayInputSchema,
  imageRelayResultSchema,
  imapConnectInputSchema,
  imapConnectResultSchema,
  imapSettingsSchema,
  IPC,
  mailForwardInputSchema,
  messageSchema,
  licenseActivationResultSchema,
  licenseKeySchema,
  mailModifyInputSchema,
  mailModifyResultSchema,
  mailUndoInputSchema,
  mailUndoResultSchema,
  oauthProviderSchema,
  outlookAppInputSchema,
  outlookSetupSchema,
  scheduledSendCancelInputSchema,
  scheduledSendCancelResultSchema,
  scheduledSendInputSchema,
  scheduledSendResultSchema,
  sendAsIdentitySchema,
  sendInputSchema,
  sendResultSchema,
  telemetryStatusSchema,
  threadListInputSchema,
  threadPageSchema,
  threadPrefetchInputSchema,
  threadSchema,
  threadTargetSchema,
  undoSendDelaySecondsSchema,
  updateStatusSchema,
  type AppEvent,
  type SendAsIdentity,
  type SyncState,
  type ThreadListInput,
  type UpdateStatus,
} from "../shared/contracts";
import { FakeUpdateClient } from "../main/fake-updater";
import { DesktopUpdater, type UpdateClient } from "../main/updater";
import { NativeUpdateClient } from "./native-updater";
import { PendingAttachments } from "../main/pending-attachments";
import { formatAddresses, parseAddressField } from "../shared/addresses";
import {
  hasUnsendableReplyRecipient,
  replyRecipients,
  shouldOfferReplyAll,
} from "../shared/reply-recipients";
import { forwardSubject, replySubject } from "../renderer/email/quoted-reply";
import { parseExternalUrl } from "../shared/external-url";
import { defaultSender } from "../shared/senders";
import { DesktopAnalytics } from "../main/analytics";
import { MailCache } from "../main/cache";
import { createCacheCipher } from "../main/cache-cipher";
import { FakeFluxmailRuntime } from "../main/fake-runtime";
import { FluxmailRuntime, prepareFluxmailConfiguration } from "../main/fluxmail-runtime";
import { HostedImageRelay, HostedImageRelayAccess } from "../main/image-relay";
import { mailboxRefreshInput } from "../main/mailbox-input";
import { safeMimeType } from "../main/mime";
import { openLegalNotices } from "../main/legal-notices";
import { newMailNotification } from "../main/new-mail-notifications";
import { DesktopPreferences } from "../main/preferences";
import { shouldSyncOnFocus } from "../main/focus-sync";
import { publicErrorPayload } from "../main/public-error";
import { createSyncQueue, type SyncTrigger } from "../main/sync-queue";

declare const __FLUXMAIL_GOOGLE_CLIENT_ID__: string;
declare const __FLUXMAIL_GOOGLE_CLIENT_SECRET__: string;

// stdout carries the protocol, so anything a library logs goes to stderr.
console.log = console.error;
console.info = console.error;
console.debug = console.error;

process.umask(0o077);
process.env.FLUXMAIL_DATA_DIR ??= path.join(homedir(), ".fluxmail");

const userDataDir = process.env.FLUXMAIL_DESKTOP_USER_DATA_DIR;
const appVersion = process.env.FLUXMAIL_DESKTOP_VERSION ?? "0.0.0";
// The app bundle's resources folder, with the license files, when the shell runs from a bundle.
const resourcesPath = process.env.FLUXMAIL_DESKTOP_RESOURCES_PATH ?? "";
const packaged = process.env.FLUXMAIL_DESKTOP_PACKAGED === "1";
const fakeMail = !packaged && process.env.FLUXMAIL_DESKTOP_FAKE_MAIL === "1";

type Runtime = FluxmailRuntime | FakeFluxmailRuntime;
type Handler = (params: unknown) => Promise<unknown>;

let runtime: Runtime | null = null;
let imageRelay: HostedImageRelay | null = null;
let analytics: DesktopAnalytics | null = null;
let cache: MailCache | null = null;
let preferences: DesktopPreferences | null = null;
let startupError: unknown;
let syncState: SyncState = { status: "idle" };
let activeMailboxInput: ThreadListInput = { view: "inbox", pageSize: 100 };
let activeViewSyncing = false;
let pollTimer: NodeJS.Timeout | undefined;
let lastSyncStartedAt: number | undefined;
let updater: DesktopUpdater | null = null;
/**
 * What Settings says when this copy can't update: a development build, or a bundle outside an
 * Applications folder, as in the Electron app.
 */
let unavailableUpdateStatus: UpdateStatus = { state: "unavailable", reason: "development" };
/** Whether the shell's window has focus, which it reports as it changes. */
let windowFocused = true;
let shuttingDown = false;
const syncQueue = createSyncQueue(runSync);
/** Requests added for the GPUI shell, beside the ones in `IPC` that the Electron app also made. */
const NATIVE = {
  attachmentWrite: "fluxmail:native:attachment:write",
  attachmentAdd: "fluxmail:native:attachment:add",
  replyOptions: "fluxmail:native:reply:options",
  senders: "fluxmail:native:senders",
  addressesParse: "fluxmail:native:addresses:parse",
  windowFocus: "fluxmail:native:window:focus",
} as const;

const replyStartSchema = z.object({
  subject: z.string(),
  namesRecipients: z.boolean(),
  to: z.string(),
  cc: z.string(),
});
const replyOptionsSchema = z.object({
  offerReplyAll: z.boolean(),
  reply: replyStartSchema,
  replyAll: replyStartSchema,
  forwardSubject: z.string(),
});

/** Files the composer holds by token, as in the Electron app's main process. */
const pendingAttachments = new PendingAttachments(requireRuntime);

/** Files the user chose in the shell's open panel. */
const attachmentAddInputSchema = z
  .array(z.string().refine((value) => path.isAbsolute(value), "The path must be absolute."))
  .max(20, "You can attach up to 20 files at a time.");

const attachmentWriteInputSchema = z.object({
  accountId: z.string(),
  messageId: z.string(),
  attachmentId: z.string(),
  /** Where the user chose to save it, from the shell's save panel. */
  path: z.string().refine((value) => path.isAbsolute(value), "The path must be absolute."),
});

const handlers = new Map<string, Handler>();

function send(message: unknown, written?: () => void): void {
  process.stdout.write(`${JSON.stringify(message)}\n`, written);
}

function sendEvent(event: AppEvent): void {
  send({ event: appEventSchema.parse(event) });
}

function handle<TSchema extends z.ZodType, TResultSchema extends z.ZodType>(
  method: string,
  schema: TSchema,
  resultSchema: TResultSchema,
  callback: (input: z.infer<TSchema>) => Promise<z.input<TResultSchema>> | z.input<TResultSchema>,
): void {
  handlers.set(method, async (params) => resultSchema.parse(await callback(schema.parse(params))));
}

async function dispatch(line: string): Promise<void> {
  let id: unknown;
  try {
    const request = z
      .object({ id: z.number().int(), method: z.string(), params: z.unknown().optional() })
      .parse(JSON.parse(line));
    id = request.id;
    const handler = handlers.get(request.method);
    if (!handler) throw new Error(`Fluxmail does not support ${request.method} here yet.`);
    const result = await handler(request.params ?? undefined);
    send({ id, result: result ?? null });
  } catch (error) {
    send({ id: typeof id === "number" ? id : null, error: publicErrorPayload(readable(error)) });
  }
}

/** A validation error's first message, such as "Enter a server name such as imap.example.com." */
function readable(error: unknown): unknown {
  if (!(error instanceof z.ZodError)) return error;
  return new Error(error.issues[0]?.message ?? "Fluxmail could not read that request.");
}

function requireRuntime(): Runtime {
  if (!runtime) throw new Error("Fluxmail is still starting.");
  return runtime;
}

/** Each account's send-as addresses as last loaded, for the reply options. */
const sendAsAddresses = new Map<string, string[]>();

/** Loads an account's send-as identities and remembers their addresses. */
async function loadSendAs(accountId: string): Promise<SendAsIdentity[]> {
  const identities = await requireRuntime().sendAs(accountId);
  sendAsAddresses.set(
    accountId,
    identities.map((identity) => identity.email),
  );
  return identities;
}

/**
 * The addresses an account sends as, with `accountEmail` first. Opening a conversation never
 * waits for the provider: this uses the list the shell's sender prefetch loaded and refreshes it
 * in the background. Until a list loads, only the account's own address counts.
 */
function ownAddresses(accountId: string, accountEmail: string): string[] {
  loadSendAs(accountId).catch((error: unknown) =>
    console.warn("The send-as addresses didn't load for the reply options.", error),
  );
  return [accountEmail, ...(sendAsAddresses.get(accountId) ?? [])];
}

function requireAnalytics(): DesktopAnalytics {
  if (!analytics) throw new Error("Fluxmail analytics is not ready.");
  return analytics;
}

function requirePreferences(): DesktopPreferences {
  if (!preferences) throw new Error("Fluxmail preferences are not ready.");
  return preferences;
}

async function openTrustedExternal(rawUrl: string): Promise<void> {
  const url = parseExternalUrl(rawUrl);
  if (!url) throw new Error("Fluxmail only opens web and email links.");
  await new Promise<void>((resolve, reject) =>
    execFile("/usr/bin/open", [url.toString()], (error) => (error ? reject(error) : resolve())),
  );
}

async function createServices(): Promise<void> {
  if (!userDataDir) throw new Error("FLUXMAIL_DESKTOP_USER_DATA_DIR is not set.");
  preferences = new DesktopPreferences(userDataDir);
  await preferences.load();
  analytics = new DesktopAnalytics({
    dataDir: process.env.FLUXMAIL_DATA_DIR!,
    packaged,
    appVersion,
    shell: "gpui",
  });
  prepareFluxmailConfiguration(
    fluxmail,
    __FLUXMAIL_GOOGLE_CLIENT_ID__,
    __FLUXMAIL_GOOGLE_CLIENT_SECRET__,
  );
  cache = new MailCache(userDataDir, createCacheCipher(fluxmail.loadConfig().encryptionKey));
  const onCacheChanged = () => sendEvent({ type: "cache-changed" });
  const onLicenseChanged = () => {
    void disableImageRelayIfUnavailable().finally(() => sendEvent({ type: "license-changed" }));
  };
  runtime = fakeMail
    ? new FakeFluxmailRuntime({ analytics, onCacheChanged, onLicenseChanged })
    : new FluxmailRuntime({
        cache,
        analytics,
        openExternal: openTrustedExternal,
        resolveAttachment: (attachment) => pendingAttachments.resolve(attachment),
        onNewMessages: (messages, account) => {
          if (!messages.length) return;
          // The shell decides whether to show it, from its window's focus and the idle time.
          send({ notification: newMailNotification(messages, account.email) });
          sendEvent({ type: "new-mail", count: messages.length });
        },
        onCacheChanged,
        onViewSyncChanged: sendViewSyncStatus,
        onLicenseChanged,
      });
  await runtime.initialize();
  analytics.captureStarted({
    cacheState: cache.hasCachedMail ? "hit" : "miss",
    onboardingComplete: runtime.accounts().length > 0,
  });
}

async function runSync(trigger: SyncTrigger, input = activeMailboxInput): Promise<void> {
  if (!runtime) return;
  lastSyncStartedAt = performance.now();
  setSyncState({ status: "syncing", lastSyncedAt: syncState.lastSyncedAt });
  try {
    await runtime.refresh(trigger, input);
    setSyncState({ status: "idle", lastSyncedAt: new Date().toISOString() });
  } catch (error) {
    setSyncState({
      status: "error",
      error: publicErrorPayload(error).message,
      lastSyncedAt: syncState.lastSyncedAt,
    });
  } finally {
    schedulePolling();
  }
}

/**
 * Syncs after an account is added, as the Electron main process does. The request waits only for
 * its own sync, not one already running ahead of it, because loading the list afterwards fetches
 * the new account's Inbox on demand.
 */
function refreshAfterAccountAdded(): Promise<void> {
  const behindRunningSync = syncQueue.isBusy();
  const sync = syncQueue.request("mutation");
  return behindRunningSync ? Promise.resolve() : sync;
}

/** Polls as the Electron main process does: every 30 seconds with focus, 2 minutes without. */
function schedulePolling(): void {
  clearTimeout(pollTimer);
  if (!runtime || shuttingDown) return;
  const delay = windowFocused ? 30_000 : 120_000;
  pollTimer = setTimeout(() => void syncQueue.request("poll"), delay);
  pollTimer.unref();
}

function setSyncState(state: SyncState): void {
  syncState = state;
  sendEvent({ type: "sync-status", state });
}

function setActiveMailbox(input: ThreadListInput): void {
  activeMailboxInput = mailboxRefreshInput(input);
  sendViewSyncStatus();
}

function sendViewSyncStatus(): void {
  const syncing = runtime?.isViewSyncing(activeMailboxInput) ?? false;
  if (syncing === activeViewSyncing) return;
  activeViewSyncing = syncing;
  sendEvent({ type: "view-sync-status", syncing });
}

function registerHandlers(): void {
  handle(IPC.startupError, z.undefined(), appErrorSchema.nullable(), () =>
    startupError ? publicErrorPayload(startupError) : null,
  );
  handle(IPC.bootstrap, z.undefined(), bootstrapSchema, async () => {
    if (startupError) throw startupError;
    await disableImageRelayIfUnavailable();
    const prefs = requirePreferences();
    const bootstrap = await requireRuntime().bootstrap(syncState);
    return {
      ...bootstrap,
      desktopVersion: appVersion,
      preferences: {
        appearance: prefs.appearance(),
        dockBadge: prefs.dockBadge(),
        openNextAfterArchive: prefs.openNextAfterArchive(),
        blockRemoteImages: prefs.blockRemoteImages(),
        imageRelay: prefs.imageRelay(),
        undoSendDelaySeconds: prefs.undoSendDelaySeconds(),
      },
    };
  });
  handle(IPC.imagesProxy, imageRelayInputSchema, imageRelayResultSchema, (urls) =>
    requireImageRelay().proxy(urls),
  );
  handle(IPC.accountsList, z.undefined(), z.array(accountSchema), () =>
    requireRuntime().accounts(),
  );
  // Sign-in waits for the browser, so these requests can take minutes. Requests run side by
  // side, and the shell sets no timeout, so the rest of the window keeps working meanwhile.
  handle(IPC.accountsConnect, oauthProviderSchema, accountSchema, async (provider) => {
    const runtime = requireRuntime();
    const account =
      provider === "outlook" ? await runtime.connectOutlook() : await runtime.connectGmail();
    sendEvent({ type: "accounts-changed" });
    await refreshAfterAccountAdded();
    return account;
  });
  handle(
    IPC.accountsConnectImap,
    imapConnectInputSchema,
    imapConnectResultSchema,
    async (input) => {
      const result = await requireRuntime().connectImap(input);
      sendEvent({ type: "accounts-changed" });
      await refreshAfterAccountAdded();
      return result;
    },
  );
  handle(IPC.accountsImapSettings, z.string(), imapSettingsSchema, async (accountId) =>
    requireRuntime().imapSettings(accountId),
  );
  handle(IPC.accountsOutlookSetup, z.undefined(), outlookSetupSchema, async () =>
    requireRuntime().outlookSetup(),
  );
  handle(IPC.accountsOutlookConfigure, outlookAppInputSchema, outlookSetupSchema, async (input) =>
    requireRuntime().configureOutlook(input),
  );
  handle(IPC.accountsReconnect, z.string(), accountSchema, async (accountId) => {
    const account = await requireRuntime().reconnect(accountId);
    sendEvent({ type: "accounts-changed" });
    await syncQueue.request("mutation");
    return account;
  });
  handle(IPC.mailList, threadListInputSchema, threadPageSchema, (input) => {
    setActiveMailbox(input);
    return requireRuntime().listThreads(input);
  });
  handle(IPC.mailSearch, threadListInputSchema, threadPageSchema, (input) => {
    setActiveMailbox(input);
    return requireRuntime().listThreads(input, true);
  });
  handle(IPC.mailThread, threadTargetSchema, threadSchema, (target) =>
    requireRuntime().getThread(target.accountId, target.threadId),
  );
  handle(IPC.mailPrefetch, threadPrefetchInputSchema, z.undefined(), (targets) => {
    requireRuntime().prefetchThreads(targets);
    return undefined;
  });
  handle(IPC.mailModify, mailModifyInputSchema, mailModifyResultSchema, (input) =>
    requireRuntime().modify(input.targets, input.action, input.undoable),
  );
  handle(IPC.mailUndo, mailUndoInputSchema, mailUndoResultSchema, ({ token }) =>
    requireRuntime().undo(token),
  );
  handle(IPC.draftSave, composeInputSchema, draftResultSchema, (input) =>
    requireRuntime().saveDraft(input),
  );
  handle(IPC.draftDelete, draftDeleteInputSchema, z.void(), (input) =>
    requireRuntime().deleteDraft(input.accountId, input.draftId),
  );
  handle(
    IPC.draftRecipientFields,
    draftRecipientFieldsInputSchema,
    draftRecipientFieldsSchema.optional(),
    (input) => requireRuntime().draftRecipientFields(input.accountId, input.draftId),
  );
  handle(IPC.draftSend, sendInputSchema, sendResultSchema, (input) => requireRuntime().send(input));
  handle(IPC.draftSchedule, scheduledSendInputSchema, scheduledSendResultSchema, (input) =>
    requireRuntime().schedule(input),
  );
  handle(
    IPC.draftCancelScheduled,
    scheduledSendCancelInputSchema,
    scheduledSendCancelResultSchema,
    (input) => requireRuntime().cancelScheduled(input.scheduleId),
  );
  handle(IPC.syncRefresh, threadListInputSchema, z.void(), async (input) => {
    activeMailboxInput = mailboxRefreshInput(input);
    await syncQueue.request("manual", activeMailboxInput);
  });
  handle(IPC.telemetryStatus, z.undefined(), telemetryStatusSchema, () =>
    requireAnalytics().status(),
  );
  handle(IPC.telemetrySet, z.boolean(), telemetryStatusSchema, (enabled) =>
    requireAnalytics().setEnabled(enabled),
  );
  handle(
    IPC.preferencesAppearanceSet,
    appearancePreferenceSchema,
    appearancePreferenceSchema,
    (appearance) => requirePreferences().setAppearance(appearance),
  );
  // Unlike Electron's handler, this only saves the setting: the shell draws the Dock badge itself.
  handle(IPC.preferencesDockBadgeSet, z.boolean(), z.boolean(), (enabled) =>
    requirePreferences().setDockBadge(enabled),
  );
  handle(IPC.preferencesOpenNextAfterArchiveSet, z.boolean(), z.boolean(), (enabled) =>
    requirePreferences().setOpenNextAfterArchive(enabled),
  );
  handle(IPC.preferencesImageRelaySet, z.boolean(), z.boolean(), async (enabled) => {
    if (enabled && !requireRuntime().license().canUsePrivateImageRelay) {
      throw new Error("Private image relay is available on Pro, Team, and Enterprise.");
    }
    return requirePreferences().setImageRelay(enabled);
  });
  handle(IPC.licenseActivate, licenseKeySchema, licenseActivationResultSchema, (key) =>
    requireRuntime().activateLicense(key),
  );
  handle(IPC.accountsRemove, z.string(), z.void(), async (accountId) => {
    requireRuntime().removeAccount(accountId);
    sendEvent({ type: "accounts-changed" });
  });
  handle(IPC.systemOpenLegalNotices, z.undefined(), z.void(), () =>
    openLegalNotices({
      // A bare shell binary runs the service from the repository's `.vite/sidecar`.
      isPackaged: Boolean(resourcesPath),
      resourcesPath,
      repositoryRoot: path.resolve(__dirname, "../.."),
      openPath: (filePath) =>
        new Promise((resolve) =>
          execFile("/usr/bin/open", [filePath], (error) => resolve(error ? error.message : "")),
        ),
    }),
  );
  handle(IPC.preferencesBlockRemoteImagesSet, z.boolean(), z.boolean(), (enabled) =>
    requirePreferences().setBlockRemoteImages(enabled),
  );
  handle(
    IPC.preferencesUndoSendDelaySet,
    undoSendDelaySecondsSchema,
    undoSendDelaySecondsSchema,
    (delay) => requirePreferences().setUndoSendDelaySeconds(delay),
  );
  handle(IPC.analyticsFeature, featureEventSchema, z.void(), (event) =>
    requireAnalytics().captureFeature(event),
  );
  handle(IPC.systemOpenExternal, z.url(), z.void(), openTrustedExternal);
  handle(IPC.attachmentInline, attachmentInlineInputSchema, z.string(), async (input) => {
    const result = await requireRuntime().attachment(
      input.accountId,
      input.messageId,
      input.attachmentId,
    );
    return `data:${safeMimeType(result.meta.mimeType)};base64,${result.content.toString("base64")}`;
  });
  // The Electron app saves through its own dialog. The GPUI shell shows the save panel itself and
  // passes the chosen path, so this channel is the shell's alone.
  handle(NATIVE.attachmentWrite, attachmentWriteInputSchema, z.void(), async (input) => {
    const result = await requireRuntime().attachment(
      input.accountId,
      input.messageId,
      input.attachmentId,
    );
    await writeFile(input.path, result.content, { mode: 0o600 });
  });
  // The Electron app picks files with its own dialog. The GPUI shell shows the open panel itself
  // and passes the chosen paths, so this channel is the shell's alone.
  handle(
    NATIVE.attachmentAdd,
    attachmentAddInputSchema,
    z.array(composeAttachmentSchema),
    (paths) => pendingAttachments.addFiles(paths),
  );
  handle(
    IPC.attachmentPrepare,
    attachmentPrepareInputSchema,
    z.array(composeAttachmentSchema),
    (input) => pendingAttachments.prepare(input),
  );
  handle(IPC.attachmentRelease, attachmentReleaseInputSchema, z.void(), (tokens) =>
    pendingAttachments.release(tokens),
  );
  // The composer's To, Cc and Bcc fields, read with the Electron composer's rules, so the shell
  // validates addresses the way the mail service will.
  handle(
    NATIVE.addressesParse,
    z.array(draftRecipientFieldsSchema.shape.to).max(3),
    z.array(z.object({ addresses: z.array(addressSchema), invalid: z.boolean() })),
    (fields) => fields.map(parseAddressField),
  );
  // What Reply, Reply all and Forward start with for a message, by the Electron reading pane's
  // rules. A reply names its recipients only when the message has an address the mail service
  // won't take, so the user can correct it. The account's aliases count as the account, so mail
  // sent to an alias alone doesn't offer Reply all.
  handle(
    NATIVE.replyOptions,
    z.object({ accountEmail: z.string(), message: messageSchema }),
    replyOptionsSchema,
    ({ accountEmail, message }) => {
      const own = ownAddresses(message.accountId, accountEmail);
      const reply = (replyAll: boolean) => {
        const namesRecipients = hasUnsendableReplyRecipient(own, message, replyAll);
        const recipients = namesRecipients
          ? replyRecipients(own, message, replyAll)
          : { to: [], cc: [] };
        return {
          subject: replySubject(message.subject),
          namesRecipients,
          to: formatAddresses(recipients.to),
          cc: formatAddresses(recipients.cc),
        };
      };
      return {
        offerReplyAll: shouldOfferReplyAll(own, message),
        reply: reply(false),
        replyAll: reply(true),
        forwardSubject: forwardSubject(message.subject),
      };
    },
  );
  // The addresses each account sends from, for the composer's From menu, with the one Electron's
  // `defaultSender` picks when the composer names none. An account whose list fails to load is
  // left out, as the Electron composer leaves it out until a later load succeeds.
  handle(
    IPC.systemUpdateStatus,
    z.undefined(),
    updateStatusSchema,
    () => updater?.status ?? unavailableUpdateStatus,
  );
  handle(
    IPC.systemCheckForUpdates,
    z.undefined(),
    updateStatusSchema,
    () => updater?.check() ?? unavailableUpdateStatus,
  );
  // A failure to start the install comes back as an error, and the shell stays open.
  handle(IPC.systemInstallUpdate, z.undefined(), z.void(), () => {
    if (updater?.ready) updater.install();
  });
  // As the Electron window's focus and blur handlers do, focus syncs unless a sync started in the
  // last 15 seconds, and either way the next poll comes sooner or later to suit.
  handle(NATIVE.windowFocus, z.object({ focused: z.boolean() }), z.undefined(), ({ focused }) => {
    windowFocused = focused;
    if (focused && shouldSyncOnFocus(lastSyncStartedAt, performance.now())) {
      void syncQueue.request("poll");
    } else {
      schedulePolling();
    }
    return undefined;
  });
  handle(
    NATIVE.senders,
    z.object({ accountIds: z.array(z.string()).max(100), replyTo: messageSchema.optional() }),
    z.array(
      z.object({
        accountId: z.string(),
        identities: z.array(sendAsIdentitySchema),
        defaultEmail: z.string().optional(),
      }),
    ),
    async ({ accountIds, replyTo }) => {
      const lists = await Promise.allSettled(accountIds.map((accountId) => loadSendAs(accountId)));
      return lists.flatMap((list, index) =>
        list.status === "fulfilled"
          ? [
              {
                accountId: accountIds[index]!,
                identities: list.value,
                defaultEmail: defaultSender(list.value, replyTo)?.email,
              },
            ]
          : [],
      );
    },
  );
  handle(
    IPC.mailForward,
    mailForwardInputSchema,
    scheduledSendResultSchema.optional(),
    ({ target, ...input }) => requireRuntime().forward({ accountId: target.accountId, ...input }),
  );
}

/** Whether the bundle is in /Applications or ~/Applications, as Electron's `isInApplicationsFolder`. */
function inApplicationsFolder(appPath: string): boolean {
  const folder = path.dirname(appPath);
  return folder === "/Applications" || folder === path.join(homedir(), "Applications");
}

/**
 * Runs the Electron app's updater. A release bundle in an Applications folder installs updates
 * from the release feed, `RELEASES-darwin-<arch>.json`, with `NativeUpdateClient`. A development
 * build uses the fake update client when `FLUXMAIL_DESKTOP_FAKE_UPDATES` asks for one, so the
 * shell's update states can be tried.
 */
function startUpdater(): void {
  let client: UpdateClient;
  const fakeUpdates = packaged ? undefined : process.env.FLUXMAIL_DESKTOP_FAKE_UPDATES;
  if (fakeUpdates) {
    const delayMs = Number(process.env.FLUXMAIL_DESKTOP_FAKE_UPDATE_DELAY_MS);
    client = new FakeUpdateClient(
      fakeUpdates,
      // The shell quits once the install request returns.
      () => undefined,
      delayMs > 0 ? { checkMs: delayMs, downloadMs: delayMs } : undefined,
    );
  } else {
    // Contents/Resources inside the bundle.
    const appPath = resourcesPath ? path.resolve(resourcesPath, "../..") : "";
    if (!packaged || !userDataDir || !appPath.endsWith(".app")) return;
    if (!inApplicationsFolder(appPath)) {
      unavailableUpdateStatus = { state: "unavailable", reason: "location" };
      return;
    }
    client = new NativeUpdateClient({
      appPath,
      version: appVersion,
      workDir: path.join(userDataDir, "update"),
      shellPid: process.ppid,
    });
  }
  updater = new DesktopUpdater(client, {
    arch: process.arch,
    onStatus: (status) => sendEvent({ type: "update-status", status }),
    onInstallFailed: () => undefined,
  });
  updater.start();
}

async function shutdown(): Promise<void> {
  if (shuttingDown) return;
  shuttingDown = true;
  clearTimeout(pollTimer);
  await Promise.allSettled([runtime?.shutdown(), analytics?.shutdown()]);
  cache?.close();
  process.exit(0);
}

async function main(): Promise<void> {
  try {
    await createServices();
  } catch (error) {
    if ((error as { code?: unknown } | null)?.code !== "incompatible_store") throw error;
    startupError = error;
    await analytics?.shutdown().catch(() => undefined);
    cache?.close();
    runtime = null;
    analytics = null;
    cache = null;
  }
  registerHandlers();
  const lines = createInterface({ input: process.stdin });
  lines.on("line", (line) => {
    if (line.trim()) void dispatch(line);
  });
  // The shell closes stdin when it quits, so the sidecar never outlives it.
  lines.on("close", () => void shutdown());
  process.on("SIGTERM", () => void shutdown());
  send({ ready: true });
  startUpdater();
  if (!startupError) void syncQueue.request("startup");
}

main().catch((error: unknown) => {
  console.error("Fluxmail could not start:", error);
  // A pipe write finishes later on macOS, so exit once the shell has the reason.
  send({ fatal: publicErrorPayload(error) }, () => process.exit(1));
});

// The same checks as the Electron main process: images only go through the hosted relay, and the
// relay preference turns off when the license no longer includes it.
async function disableImageRelayIfUnavailable(): Promise<void> {
  try {
    if (!runtime || !preferences) return;
    if (!runtime.license().canUsePrivateImageRelay && preferences.imageRelay()) {
      await preferences.setImageRelay(false);
    }
  } catch {
    // Leave the saved preference untouched when the license state is unknown.
  }
}

function requireImageRelay(): HostedImageRelay {
  if (imageRelay) return imageRelay;
  const access = new HostedImageRelayAccess(
    (forceRefresh) => requireRuntime().imageRelayLicenseLease(forceRefresh),
    (input, init) => fetch(input, init),
    () => requireRuntime().imageRelayAccessDenied(),
  );
  imageRelay = new HostedImageRelay(
    (forceRefresh) => access.token(forceRefresh),
    (input, init) => fetch(input, init),
  );
  return imageRelay;
}
