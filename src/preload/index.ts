import { contextBridge, ipcRenderer } from "electron";
import { z } from "zod";
import {
  accountSchema,
  appErrorSchema,
  appearancePreferenceSchema,
  appEventSchema,
  attachmentInlineInputSchema,
  attachmentPrepareInputSchema,
  attachmentReleaseInputSchema,
  attachmentSaveInputSchema,
  bootstrapSchema,
  composeAttachmentSchema,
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
  licenseActivationResultSchema,
  licenseKeySchema,
  mailForwardInputSchema,
  mailModifyInputSchema,
  mailModifyResultSchema,
  mailUndoInputSchema,
  mailUndoResultSchema,
  oauthProviderSchema,
  outlookAppInputSchema,
  outlookSetupSchema,
  sendInputSchema,
  sendAsIdentitySchema,
  sendResultSchema,
  scheduledSendCancelInputSchema,
  scheduledSendCancelResultSchema,
  scheduledSendInputSchema,
  scheduledSendResultSchema,
  telemetryStatusSchema,
  threadListInputSchema,
  threadPageSchema,
  threadPrefetchInputSchema,
  threadSchema,
  threadTargetSchema,
  undoSendDelaySecondsSchema,
  updateStatusSchema,
  type FluxmailDesktopApi,
} from "../shared/contracts";

const api: FluxmailDesktopApi = {
  bootstrap: () => invoke(IPC.bootstrap, undefined, z.undefined(), bootstrapSchema),
  startupError: () => invoke(IPC.startupError, undefined, z.undefined(), appErrorSchema.nullable()),
  accounts: {
    list: () => invoke(IPC.accountsList, undefined, z.undefined(), z.array(accountSchema)),
    connect: (provider) =>
      invoke(IPC.accountsConnect, provider, oauthProviderSchema, accountSchema),
    connectImap: (input) =>
      invoke(IPC.accountsConnectImap, input, imapConnectInputSchema, imapConnectResultSchema),
    imapSettings: (accountId) =>
      invoke(IPC.accountsImapSettings, accountId, z.string(), imapSettingsSchema),
    outlookSetup: () =>
      invoke(IPC.accountsOutlookSetup, undefined, z.undefined(), outlookSetupSchema),
    configureOutlook: (input) =>
      invoke(IPC.accountsOutlookConfigure, input, outlookAppInputSchema, outlookSetupSchema),
    reconnect: (accountId) => invoke(IPC.accountsReconnect, accountId, z.string(), accountSchema),
    remove: (accountId) => invoke(IPC.accountsRemove, accountId, z.string(), z.void()),
    sendAs: (accountId) =>
      invoke(IPC.accountsSendAs, accountId, z.string(), z.array(sendAsIdentitySchema)),
  },
  mail: {
    listThreads: (input) => invoke(IPC.mailList, input, threadListInputSchema, threadPageSchema),
    search: (input) => invoke(IPC.mailSearch, input, threadListInputSchema, threadPageSchema),
    getThread: (target) => invoke(IPC.mailThread, target, threadTargetSchema, threadSchema),
    prefetchThreads: (targets) =>
      invoke(IPC.mailPrefetch, targets, threadPrefetchInputSchema, z.undefined()),
    modify: (input) => invoke(IPC.mailModify, input, mailModifyInputSchema, mailModifyResultSchema),
    undo: (input) => invoke(IPC.mailUndo, input, mailUndoInputSchema, mailUndoResultSchema),
    forward: (input) =>
      invoke(IPC.mailForward, input, mailForwardInputSchema, scheduledSendResultSchema.optional()),
  },
  drafts: {
    save: (input) => invoke(IPC.draftSave, input, composeInputSchema, draftResultSchema),
    delete: (input) => invoke(IPC.draftDelete, input, draftDeleteInputSchema, z.void()),
    recipientFields: (input) =>
      invoke(
        IPC.draftRecipientFields,
        input,
        draftRecipientFieldsInputSchema,
        draftRecipientFieldsSchema.optional(),
      ),
    send: (input) => invoke(IPC.draftSend, input, sendInputSchema, sendResultSchema),
    schedule: (input) =>
      invoke(IPC.draftSchedule, input, scheduledSendInputSchema, scheduledSendResultSchema),
    cancelScheduled: (input) =>
      invoke(
        IPC.draftCancelScheduled,
        input,
        scheduledSendCancelInputSchema,
        scheduledSendCancelResultSchema,
      ),
  },
  attachments: {
    pick: () =>
      invoke(IPC.attachmentPick, undefined, z.undefined(), z.array(composeAttachmentSchema)),
    prepare: (input) =>
      invoke(
        IPC.attachmentPrepare,
        input,
        attachmentPrepareInputSchema,
        z.array(composeAttachmentSchema),
      ),
    release: (tokens) =>
      invoke(IPC.attachmentRelease, tokens, attachmentReleaseInputSchema, z.void()),
    save: (input) => invoke(IPC.attachmentSave, input, attachmentSaveInputSchema, z.boolean()),
    inlineData: (input) =>
      invoke(IPC.attachmentInline, input, attachmentInlineInputSchema, z.string()),
  },
  sync: {
    refresh: (input = { view: "inbox" }) =>
      invoke(IPC.syncRefresh, input, threadListInputSchema, z.void()),
  },
  telemetry: {
    getStatus: () => invoke(IPC.telemetryStatus, undefined, z.undefined(), telemetryStatusSchema),
    setEnabled: (enabled) => invoke(IPC.telemetrySet, enabled, z.boolean(), telemetryStatusSchema),
  },
  preferences: {
    setAppearance: (appearance) =>
      invoke(
        IPC.preferencesAppearanceSet,
        appearance,
        appearancePreferenceSchema,
        appearancePreferenceSchema,
      ),
    setDockBadge: (enabled) =>
      invoke(IPC.preferencesDockBadgeSet, enabled, z.boolean(), z.boolean()),
    setOpenNextAfterArchive: (enabled) =>
      invoke(IPC.preferencesOpenNextAfterArchiveSet, enabled, z.boolean(), z.boolean()),
    setBlockRemoteImages: (enabled) =>
      invoke(IPC.preferencesBlockRemoteImagesSet, enabled, z.boolean(), z.boolean()),
    setImageRelay: (enabled) =>
      invoke(IPC.preferencesImageRelaySet, enabled, z.boolean(), z.boolean()),
    setUndoSendDelaySeconds: (delay) =>
      invoke(
        IPC.preferencesUndoSendDelaySet,
        delay,
        undoSendDelaySecondsSchema,
        undoSendDelaySecondsSchema,
      ),
  },
  images: {
    proxy: (urls) => invoke(IPC.imagesProxy, urls, imageRelayInputSchema, imageRelayResultSchema),
  },
  license: {
    activate: (key) =>
      invoke(IPC.licenseActivate, key, licenseKeySchema, licenseActivationResultSchema),
  },
  analytics: {
    trackFeature: (event) => invoke(IPC.analyticsFeature, event, featureEventSchema, z.void()),
  },
  system: {
    openExternal: (url) => invoke(IPC.systemOpenExternal, url, z.url(), z.void()),
    openLegalNotices: () => invoke(IPC.systemOpenLegalNotices, undefined, z.undefined(), z.void()),
    updateStatus: () =>
      invoke(IPC.systemUpdateStatus, undefined, z.undefined(), updateStatusSchema),
    checkForUpdates: () =>
      invoke(IPC.systemCheckForUpdates, undefined, z.undefined(), updateStatusSchema),
    installUpdate: () => invoke(IPC.systemInstallUpdate, undefined, z.undefined(), z.void()),
    cancelWindowClose: () =>
      invoke(IPC.systemWindowCloseCancel, undefined, z.undefined(), z.void()),
    confirmWindowClose: () =>
      invoke(IPC.systemWindowCloseConfirm, undefined, z.undefined(), z.void()),
    restart: () => invoke(IPC.systemRestart, undefined, z.undefined(), z.void()),
  },
  onEvent(callback) {
    const listener = (_event: Electron.IpcRendererEvent, raw: unknown) =>
      callback(appEventSchema.parse(raw));
    ipcRenderer.on(IPC.event, listener);
    return () => ipcRenderer.removeListener(IPC.event, listener);
  },
};

async function invoke<TInputSchema extends z.ZodType, TOutputSchema extends z.ZodType>(
  channel: string,
  rawInput: z.input<TInputSchema>,
  inputSchema: TInputSchema,
  outputSchema: TOutputSchema,
): Promise<z.output<TOutputSchema>> {
  const input = inputSchema.parse(rawInput);
  try {
    return outputSchema.parse(await ipcRenderer.invoke(channel, input));
  } catch (error) {
    if (error instanceof z.ZodError) {
      // The main process sent data of the wrong shape, which isn't a caller's TypeError.
      // oxlint-disable-next-line unicorn/prefer-type-error
      throw new Error("Fluxmail received data that did not match the desktop contract.");
    }
    throw normalizeIpcError(error);
  }
}

function normalizeIpcError(error: unknown): Error {
  const raw = error instanceof Error ? error.message : "Fluxmail could not complete that request.";
  const marker = raw.indexOf("FLUXMAIL_APP_ERROR:");
  if (marker >= 0) {
    try {
      const details = appErrorSchema.parse(
        JSON.parse(raw.slice(marker + "FLUXMAIL_APP_ERROR:".length)),
      );
      return Object.assign(new Error(details.message), {
        name: "FluxmailError",
        code: details.code,
        retryable: details.retryable,
        details: details.details,
      });
    } catch {
      // Fall through to a generic bridge error if the serialized error was malformed.
    }
  }
  const message = raw.replace(/^Error invoking remote method '[^']+': Error:\s*/, "");
  const normalized = new Error(message);
  normalized.name = "FluxmailError";
  return normalized;
}

contextBridge.exposeInMainWorld("fluxmail", api);
