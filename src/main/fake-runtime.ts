import type { Message } from "@fluxmail/core";
import {
  CURRENT_STORE_FORMAT,
  LICENSE_KEY_PATTERN,
  MAX_SUPPORTED_STORE_FORMAT,
  MIN_SUPPORTED_STORE_FORMAT,
  VERSION,
} from "fluxmail";
import type {
  AccountInfo,
  BootstrapState,
  ComposeInput,
  DraftRecipientFields,
  ImapConnectInput,
  ImapConnectResult,
  ImapSettings,
  LicenseActivationResult,
  MailModifyResult,
  MailThread,
  MailUndoResult,
  ModifyActionInput,
  OutlookAppInput,
  OutlookSetup,
  ScheduledSendInput,
  SendAsIdentity,
  ThreadListInput,
  ThreadPage,
  ThreadSummary,
  UndoSendDelaySeconds,
} from "../shared/contracts";
import type { DesktopAnalytics } from "./analytics";
import { replyRecipients } from "../shared/reply-recipients";
import { readableSnippet, withReadableSnippet } from "../shared/snippet";
import { threadParticipants, withDraftsSent } from "../shared/thread-participants";
import { buildQuotedReplyBody } from "./quoted-reply";
import {
  BRAND_GUIDE_PDF,
  DASHBOARD_SCREENSHOT_PNG,
  RECEIPT_PDF,
  samplePdf,
} from "./fake-attachments";
import { DEAL_ALERT_BANNER, DEAL_ALERT_HTML } from "./fake-deal-alert";
import { DEMO_ALIAS_EMAIL, gmailSnippet } from "./demo-fixtures/helpers";
import {
  buildDemoMessages,
  DEMO_ACCOUNT_EMAIL,
  DEMO_ACCOUNT_ID,
  DEMO_ACCOUNT_NAME,
} from "./demo-fixtures";

const MAX_TIMER_DELAY_MS = 2_147_483_647;

const account: AccountInfo = {
  id: DEMO_ACCOUNT_ID,
  email: DEMO_ACCOUNT_EMAIL,
  displayName: DEMO_ACCOUNT_NAME,
  provider: "gmail",
  status: "active",
  // Off, as for an account without full Gmail access, unless a demo of deleting from Trash
  // asks for it.
  canPermanentlyDelete: process.env.FLUXMAIL_DESKTOP_FAKE_PERMANENT_DELETE === "1",
};

// A second account, for demos of more than one account such as filtering the list by account.
const secondAccount: AccountInfo | undefined =
  process.env.FLUXMAIL_DESKTOP_FAKE_SECOND_ACCOUNT === "1"
    ? {
        id: "demo-outlook-account",
        email: "john.carter@northwind.example.com",
        displayName: "John Carter",
        provider: "outlook",
        status: "active",
        canPermanentlyDelete: false,
      }
    : undefined;

function todayAt(hour: number): string {
  const date = new Date();
  date.setHours(hour, 0, 0, 0);
  return date.toISOString();
}

const e2eMessages: Message[] = [
  {
    id: "welcome-message",
    threadId: "welcome-thread",
    accountId: account.id,
    folder: { id: "INBOX", name: "Inbox", role: "inbox" },
    from: { name: "Fluxmail Team", email: "team@fluxmail.test" },
    to: [{ email: account.email }],
    subject: "Welcome to Fluxmail",
    date: todayAt(23),
    snippet: "Your desktop inbox is ready.",
    body: {
      html: '<!doctype html><html><head><style>.newsletter-copy{font-size:22px;text-align:center}</style></head><body><p class="newsletter-copy">Your desktop inbox is ready.</p><script>window.evil = true</script><img src="https://tracker.invalid/pixel" width="1"><img src="https://t.yesware.com/tt/message-1"><img src = "https://images.invalid/welcome.png" width="320" height="180"></body></html>',
    },
    flags: { read: false, starred: false, draft: false },
  },
  {
    id: "receipt-message",
    threadId: "receipt-thread",
    accountId: account.id,
    folder: { id: "INBOX", name: "Inbox", role: "inbox" },
    labels: ["Receipts"],
    from: { name: "Corner Market", email: "receipts@market.test" },
    to: [{ email: account.email }],
    subject: "Receipt for Tuesday",
    date: todayAt(22),
    // Gmail escapes snippets, so this one arrives the same way.
    snippet: "Thanks for shopping with us &amp; we&#39;ll see you soon.",
    body: {
      html: '<p>Thanks for shopping with us &amp; we&#39;ll see you soon.</p><p><a href="mailto:help@market.test?subject=Receipt%20question">Contact us</a></p>',
    },
    flags: { read: true, starred: true, draft: false },
    attachments: [
      {
        id: "receipt-pdf",
        filename: "receipt.pdf",
        mimeType: "application/pdf",
        sizeBytes: RECEIPT_PDF.sizeBytes,
      },
    ],
  },
  {
    id: "draft-message",
    threadId: "draft-thread",
    accountId: account.id,
    draftId: "test-draft",
    folder: { id: "DRAFT", name: "Drafts", role: "drafts" },
    from: { name: account.displayName, email: account.email },
    to: [{ name: "Sam", email: "sam@example.test" }],
    cc: [{ email: "editor@example.test" }],
    subject: "Launch notes",
    date: todayAt(21),
    snippet: "The first draft is ready.",
    body: {
      html: "<p>The first <strong>draft</strong> is ready.</p>",
      text: "The first draft is ready.",
    },
    attachments: [
      {
        id: "draft-attachment",
        filename: "launch-notes.pdf",
        mimeType: "application/pdf",
        sizeBytes: 128,
      },
    ],
    flags: { read: true, starred: false, draft: true },
  },
  {
    // Archived, so the inbox stays as the tests expect. Search finds it.
    id: "brand-message",
    threadId: "brand-thread",
    accountId: account.id,
    folder: { id: "ALL", name: "All mail", role: "all" },
    from: { name: "Studio North", email: "hello@studio.test" },
    to: [{ email: account.email }],
    subject: "Brand board",
    date: todayAt(8),
    snippet: "The checkerboard mark is attached inline.",
    body: {
      html: '<p>The checkerboard mark is attached inline:</p><p><img src="cid:brand-mark@studio.test" alt="Brand mark" width="96" height="96"></p>',
    },
    flags: { read: true, starred: false, draft: false },
    attachments: [
      {
        id: "brand-mark",
        filename: "mark.png",
        mimeType: "image/png",
        sizeBytes: 140,
        contentId: "brand-mark@studio.test",
        disposition: "inline",
      },
      {
        id: "brand-guide",
        filename: "brand-guide.pdf",
        mimeType: "application/pdf",
        sizeBytes: BRAND_GUIDE_PDF.sizeBytes,
      },
      {
        // Its content is a few bytes of text (`fakeAttachmentContent`), so the PDF preview says it
        // can't show it (`native/demos/attachment-preview.txt`).
        id: "brand-scan",
        filename: "damaged-scan.pdf",
        mimeType: "application/pdf",
        sizeBytes: 4,
      },
      {
        // Also a few bytes of text, so the image preview says it can't show it.
        id: "brand-photo",
        filename: "damaged-photo.jpg",
        mimeType: "image/jpeg",
        sizeBytes: 4,
      },
    ],
  },
  {
    // Archived like the brand board. A dark price alert whose banners load after its text and
    // whose narrow "Buy" column only just fits its button (`native/demos/deal-alert.txt`).
    id: "deal-alert-message",
    threadId: "deal-alert-thread",
    accountId: account.id,
    folder: { id: "ALL", name: "All mail", role: "all" },
    from: { name: "Deal Watch", email: "alerts@deals.test" },
    to: [{ email: account.email }],
    subject: "Price alert: 5 games on your list",
    date: todayAt(7),
    snippet: "Harbor Diver, Moth Lantern, Tango Protocol and 2 more are on sale.",
    body: { html: DEAL_ALERT_HTML },
    flags: { read: true, starred: false, draft: false },
    attachments: [
      {
        id: "deal-banner",
        filename: "banner.png",
        mimeType: "image/png",
        sizeBytes: 960,
        contentId: DEAL_ALERT_BANNER.contentId,
        disposition: "inline",
      },
    ],
  },
  {
    // Archived like the brand board. A property manager's notice whose footer links its website
    // with no scheme, `href="ParkviewHomes.example.com"`, as some mail tools write it
    // (`native/demos/bare-link.txt`).
    id: "bare-link-message",
    threadId: "bare-link-thread",
    accountId: account.id,
    folder: { id: "ALL", name: "All mail", role: "all" },
    from: { name: "Parkview Homes", email: "donotreply@parkview.test" },
    to: [{ email: account.email }],
    subject: "Maintenance request #4182 completed",
    date: todayAt(6),
    snippet: "Maintenance request #4182 has been completed.",
    body: {
      html: `<p>Hello,</p>
<p>Maintenance request #4182 has been completed. <a href="ParkviewHomes.example.com/requests/4182" style="color: #006eb7;">View the request</a></p>
<p>Thank you for choosing Parkview Homes.</p>
<p>Parkview Homes<br>(555) 010-4182<br><a href="ParkviewHomes.example.com" style="color: #006eb7;">ParkviewHomes.example.com</a></p>`,
    },
    flags: { read: true, starred: false, draft: false },
  },
];

/** Attachment contents other than the default `test`, by attachment ID. */
const fakeAttachmentContent: Record<string, string> = {
  "deal-banner": DEAL_ALERT_BANNER.base64,
  "brand-guide": BRAND_GUIDE_PDF.base64,
  "receipt-pdf": RECEIPT_PDF.base64,
  "brand-scan": Buffer.from("test").toString("base64"),
  "brand-photo": Buffer.from("test").toString("base64"),
  "demo-thread-support-008-att1-1": DASHBOARD_SCREENSHOT_PNG.base64,
  // A 48×48 blue and white checkerboard PNG.
  "brand-mark":
    "iVBORw0KGgoAAAANSUhEUgAAADAAAAAwCAIAAADYYG7QAAAAU0lEQVR42u3WsQ0AIAgEQIZxFtd0RRNbCxfA0lhwCSUJVz0frY905trpvN4PICCgcqBfh2/7QEBA9UCSGggISB/yOoCA9CFJDQQEpA95HUBApUEHnKGVADV94McAAAAASUVORK5CYII=",
};

function secondAccountMessages(second: AccountInfo): Message[] {
  return [
    {
      id: "northwind-offsite-message",
      threadId: "northwind-offsite-thread",
      accountId: second.id,
      folder: { id: "INBOX", name: "Inbox", role: "inbox" },
      labels: ["Travel"],
      from: { name: "Priya Shah", email: "priya@northwind.example.com" },
      to: [{ email: second.email }],
      subject: "Offsite flights are booked",
      date: todayAt(16),
      snippet: "Your flight to Denver leaves Thursday at 8:05 AM.",
      body: { html: "<p>Your flight to Denver leaves Thursday at 8:05 AM.</p>" },
      flags: { read: false, starred: false, draft: false },
    },
    {
      id: "northwind-review-message",
      threadId: "northwind-review-thread",
      accountId: second.id,
      folder: { id: "INBOX", name: "Inbox", role: "inbox" },
      from: { name: "Marco Diaz", email: "marco@northwind.example.com" },
      to: [{ email: second.email }],
      subject: "Q1 planning review",
      date: todayAt(13),
      snippet: "Notes from today's review are in the shared folder.",
      body: { html: "<p>Notes from today's review are in the shared folder.</p>" },
      flags: { read: true, starred: false, draft: false },
    },
  ];
}

const seedMessages: Message[] = [
  ...(process.env.FLUXMAIL_DESKTOP_E2E_HEADLESS === "1" ? e2eMessages : []),
  ...buildDemoMessages(),
  ...(secondAccount ? secondAccountMessages(secondAccount) : []),
];

/** The fake account a message or request belongs to. */
function accountFor(accountId: string | undefined): AccountInfo {
  return secondAccount && accountId === secondAccount.id ? secondAccount : account;
}

export class FakeFluxmailRuntime {
  async imageRelayLicenseLease(_forceRefresh = false): Promise<string> {
    return "fake-image-relay-license";
  }

  imageRelayAccessDenied(): void {
    if (!this.licenseValue.canUsePrivateImageRelay) return;
    this.licenseValue = { ...this.licenseValue, canUsePrivateImageRelay: false };
    this.options.onLicenseChanged();
  }

  private connected = true;
  private secondConnected = Boolean(secondAccount);
  private outlookConfigured = false;
  private messages = structuredClone(seedMessages);
  private readonly draftRecipientValues = new Map<string, DraftRecipientFields>();
  private readonly scheduled = new Map<
    string,
    { draftId: string; sendAt: string; visible: boolean; timer: ReturnType<typeof setTimeout> }
  >();
  private latestUndo?: { token: string; threadIds: string[]; messages: Message[] };
  private mutationSequence = 0;
  private undoableMutationSequence = 0;
  private readonly threadMutationOwners = new Map<string, number>();
  private licenseValue: BootstrapState["license"] = {
    plan: "pro",
    maxMembers: 1,
    maxAccounts: 5,
    canUsePrivateImageRelay: true,
  };

  constructor(
    private readonly options: {
      analytics: DesktopAnalytics;
      onCacheChanged(): void;
      onLicenseChanged(): void;
    },
  ) {}

  async initialize(): Promise<void> {}
  isViewSyncing(): boolean {
    return false;
  }
  license(): BootstrapState["license"] {
    return this.licenseValue;
  }
  async shutdown(): Promise<void> {
    for (const item of this.scheduled.values()) clearTimeout(item.timer);
    this.scheduled.clear();
  }

  accounts(): AccountInfo[] {
    return [
      ...(this.connected ? [account] : []),
      ...(secondAccount && this.secondConnected ? [secondAccount] : []),
    ];
  }

  maxAttachmentBytes(): number {
    return 25 * 1024 * 1024;
  }

  unreadCount(accountIds?: string[]): number {
    return this.inboxUnreadCount(
      accountIds?.length ? this.accounts().filter(({ id }) => accountIds.includes(id)) : undefined,
    );
  }

  async bootstrap(
    sync: BootstrapState["sync"],
  ): Promise<Omit<BootstrapState, "desktopVersion" | "preferences">> {
    return {
      engine: {
        version: VERSION,
        storeFormat: CURRENT_STORE_FORMAT,
        minimumSupportedFormat: MIN_SUPPORTED_STORE_FORMAT,
        maximumSupportedFormat: MAX_SUPPORTED_STORE_FORMAT,
      },
      accounts: this.accounts(),
      folders: await this.folders(),
      unreadCount: this.inboxUnreadCount(),
      draftCount: this.draftCount(),
      scheduledCount: this.scheduledCount(),
      countsByAccount: Object.fromEntries(
        this.accounts().map((connected) => [
          connected.id,
          {
            unreadCount: this.inboxUnreadCount([connected]),
            draftCount: this.draftCount([connected]),
            scheduledCount: this.scheduledCount([connected]),
          },
        ]),
      ),
      sync,
      telemetry: this.options.analytics.status(),
      license: this.licenseValue,
    };
  }

  async activateLicense(rawKey: string): Promise<LicenseActivationResult> {
    if (!LICENSE_KEY_PATTERN.test(rawKey.trim())) {
      throw new Error("That license key does not look right. Check it and try again.");
    }
    this.licenseValue = {
      plan: "pro",
      maxMembers: 1,
      maxAccounts: 5,
      canUsePrivateImageRelay: true,
    };
    return { outcome: "activated", license: this.licenseValue };
  }

  async folders(_force = false): Promise<BootstrapState["folders"]> {
    return this.accounts().flatMap((owner) => {
      const customLabels = [
        ...new Set(
          this.messages
            .filter((message) => message.accountId === owner.id)
            .flatMap((message) => message.labels ?? []),
        ),
      ]
        .filter(
          (label) =>
            label !== "IMPORTANT" &&
            !label.startsWith("CATEGORY_") &&
            !label.startsWith("Fluxmail/"),
        )
        .sort((left, right) => left.localeCompare(right));
      return [
        {
          accountId: owner.id,
          id: "INBOX",
          name: "Inbox",
          role: "inbox",
          unreadCount: this.inboxUnreadCount([owner]),
        },
        { accountId: owner.id, id: "SENT", name: "Sent", role: "sent" },
        { accountId: owner.id, id: "DRAFT", name: "Drafts", role: "drafts" },
        ...customLabels.map((label) => ({ accountId: owner.id, id: label, name: label })),
      ];
    });
  }

  async connectGmail(_accountId?: string): Promise<AccountInfo> {
    this.connected = true;
    return account;
  }

  async connectOutlook(_accountId?: string): Promise<AccountInfo> {
    this.connected = true;
    return account;
  }

  async connectImap(input: ImapConnectInput): Promise<ImapConnectResult> {
    this.connected = true;
    const warnings = input.email.startsWith("no-archive@")
      ? ["No Archive folder was found. Archive will be unavailable."]
      : [];
    return { account, warnings };
  }

  imapSettings(_accountId: string): ImapSettings {
    throw new Error("The demo account does not use IMAP.");
  }

  outlookSetup(): OutlookSetup {
    return {
      configured: this.outlookConfigured,
      editable: true,
      redirectUri: "http://localhost:8976/oauth/microsoft/callback",
    };
  }

  configureOutlook(_input: OutlookAppInput): OutlookSetup {
    this.outlookConfigured = true;
    return this.outlookSetup();
  }

  async reconnect(accountId: string): Promise<AccountInfo> {
    return this.connectGmail(accountId);
  }

  /** Every address the account sends as, primary first, which the engine leaves out of replies. */
  private async ownAddresses(accountId: string): Promise<string[]> {
    return (await this.sendAs(accountId)).map((identity) => identity.email);
  }

  async sendAs(accountId: string): Promise<SendAsIdentity[]> {
    if (secondAccount && accountId === secondAccount.id)
      return [{ email: secondAccount.email, name: secondAccount.displayName, isPrimary: true }];
    return [
      { email: account.email, name: account.displayName, isPrimary: true },
      { email: DEMO_ALIAS_EMAIL, name: account.displayName, isPrimary: false },
    ];
  }

  removeAccount(accountId: string): void {
    if (secondAccount && accountId === secondAccount.id) this.secondConnected = false;
    else this.connected = false;
    this.options.onCacheChanged();
  }

  async listThreads(raw: ThreadListInput, _forceProviderSearch = false): Promise<ThreadPage> {
    const input = { pageSize: 100, ...raw };
    const offset = Number(input.cursor ?? 0);
    const scheduledDraftIds = new Set([...this.scheduled.values()].map((item) => item.draftId));
    const scheduledByDraft = new Map(
      [...this.scheduled.entries()]
        .filter(([, item]) => item.visible)
        .map(([scheduleId, item]) => [item.draftId, { scheduleId, sendAt: item.sendAt }]),
    );
    const activeScheduleByDraft = new Map(
      [...this.scheduled.entries()].map(([scheduleId, item]) => [
        item.draftId,
        { scheduleId, sendAt: item.sendAt, pendingSend: !item.visible },
      ]),
    );
    const summaries = this.summaries().map((thread) => {
      const scheduledDraft = [...this.messages]
        .reverse()
        .find(
          (message) =>
            message.threadId === thread.id &&
            message.draftId &&
            activeScheduleByDraft.has(message.draftId),
        );
      const schedule = scheduledDraft?.draftId
        ? activeScheduleByDraft.get(scheduledDraft.draftId)
        : undefined;
      return schedule && scheduledDraft?.draftId
        ? {
            ...thread,
            scheduleId: schedule.scheduleId,
            draftId: scheduledDraft.draftId,
            ...(schedule.pendingSend ? { pendingSend: true } : {}),
          }
        : thread;
    });
    const summariesByThread = new Map(summaries.map((thread) => [thread.id, thread]));
    const visibleThreads =
      input.view === "scheduled"
        ? [...scheduledByDraft.entries()].flatMap(([draftId, schedule]) => {
            const draft = this.messages.find((message) => message.draftId === draftId);
            const thread = draft ? summariesByThread.get(draft.threadId) : undefined;
            if (!draft || !thread) return [];

            const recipients = [...draft.to, ...(draft.cc ?? []), ...(draft.bcc ?? [])];
            return [
              {
                ...thread,
                scheduleId: schedule.scheduleId,
                draftId,
                subject: draft.subject,
                senderName:
                  recipients.map((recipient) => recipient.name || recipient.email).join(", ") ||
                  "No recipients",
                senderEmail: recipients[0]?.email ?? "",
                participants: undefined,
                snippet: readableSnippet(accountFor(draft.accountId).provider, draft.snippet ?? ""),
                date: schedule.sendAt,
                hasAttachments: Boolean(draft.attachments?.length),
              },
            ];
          })
        : summaries;
    const all = visibleThreads
      .filter((thread) => {
        if (input.accountIds?.length && !input.accountIds.includes(thread.accountId)) return false;
        if (input.view === "scheduled") return true;
        if (input.view === "starred" && !thread.starred) return false;
        if (input.view === "label" && input.label && !thread.labels.includes(input.label))
          return false;
        if (
          input.view === "search" &&
          thread.folderRoles.some((role) => role === "spam" || role === "trash")
        )
          return false;
        if (
          !["all", "starred", "label", "search"].includes(input.view) &&
          !(input.view === "sent" && thread.pendingSend) &&
          !thread.folderRoles.includes(input.view)
        )
          return false;
        if (
          input.view === "drafts" &&
          !this.messages.some(
            (message) =>
              message.threadId === thread.id &&
              message.flags.draft &&
              !scheduledDraftIds.has(message.draftId ?? ""),
          )
        )
          return false;
        const query = input.query?.trim().toLowerCase();
        return (
          !query ||
          `${thread.senderName} ${this.participantSearch(thread.id)} ${thread.subject} ${thread.snippet}`
            .toLowerCase()
            .includes(query)
        );
      })
      .sort((left, right) =>
        input.view === "scheduled"
          ? Date.parse(left.date) - Date.parse(right.date)
          : Date.parse(right.date) - Date.parse(left.date),
      );
    const items = all.slice(offset, offset + input.pageSize);
    return {
      items,
      totalCount: all.length,
      ...(offset + items.length < all.length ? { nextCursor: String(offset + items.length) } : {}),
      syncing: false,
    };
  }

  async getThread(_accountId: string, threadId: string): Promise<MailThread> {
    const messages = this.messages.filter((message) => message.threadId === threadId);
    if (!messages.length) throw new Error("This test conversation no longer exists.");
    const owner = accountFor(messages[0]!.accountId);
    return {
      id: threadId,
      accountId: owner.id,
      accountEmail: owner.email,
      subject: messages[0]!.subject,
      messages,
    };
  }

  prefetchThreads(_targets: Array<{ accountId: string; threadId: string }>): void {}

  async modify(
    targets: Array<{ threadId: string }>,
    action: ModifyActionInput,
    undoable = true,
  ): Promise<MailModifyResult> {
    const ids = new Set(targets.map((target) => target.threadId));
    const mutation = ++this.mutationSequence;
    for (const id of ids) this.threadMutationOwners.set(id, mutation);
    const canUndo = undoable && action.type !== "delete" && action.type !== "discardDraft";
    const undoableMutation = canUndo ? ++this.undoableMutationSequence : undefined;
    const supersedesCurrentUndo = this.latestUndo?.threadIds.some((threadId) => ids.has(threadId));
    if (canUndo || supersedesCurrentUndo) this.latestUndo = undefined;
    const previousMessages = canUndo
      ? structuredClone(this.messages.filter((message) => ids.has(message.threadId)))
      : undefined;
    try {
      if (action.type === "archive") {
        const delay = Number(process.env.FLUXMAIL_DESKTOP_FAKE_ARCHIVE_DELAY_MS ?? 0);
        if (delay > 0) await new Promise((resolve) => setTimeout(resolve, delay));
      }
      if (action.type === "discardDraft")
        for (const [scheduleId, item] of this.scheduled)
          if (
            this.messages.some(
              (message) =>
                ids.has(message.threadId) &&
                message.flags.draft &&
                message.draftId === item.draftId,
            )
          ) {
            clearTimeout(item.timer);
            this.scheduled.delete(scheduleId);
          }
      if (action.type === "discardDraft")
        this.messages = this.messages.filter(
          (message) => !ids.has(message.threadId) || !message.flags.draft,
        );
      else if (action.type === "delete")
        this.messages = this.messages.filter((message) => !ids.has(message.threadId));
      else {
        for (const message of this.messages.filter((item) => ids.has(item.threadId))) {
          if (action.type === "markRead") message.flags.read = true;
          if (action.type === "markUnread") message.flags.read = false;
          if (action.type === "star") message.flags.starred = true;
          if (action.type === "unstar") message.flags.starred = false;
          if (action.type === "archive" && message.folder?.role === "inbox")
            message.folder = { id: "ALL", name: "All mail", role: "all" };
          if (action.type === "trash")
            message.folder = { id: "TRASH", name: "Trash", role: "trash" };
          if (action.type === "untrash")
            message.folder = { id: "INBOX", name: "Inbox", role: "inbox" };
          if (action.type === "move")
            message.folder =
              action.folder === "spam"
                ? { id: "SPAM", name: "Spam", role: "spam" }
                : { id: action.folder, name: action.folder };
          if (action.type === "addLabels")
            message.labels = [...new Set([...(message.labels ?? []), ...action.labels])];
          if (action.type === "removeLabels")
            message.labels = (message.labels ?? []).filter(
              (label) => !action.labels.includes(label),
            );
        }
      }
      this.options.onCacheChanged();
      if (
        !previousMessages ||
        undoableMutation !== this.undoableMutationSequence ||
        [...ids].some((id) => this.threadMutationOwners.get(id) !== mutation)
      )
        return {};
      const token = `fake-undo-${mutation}`;
      this.latestUndo = { token, threadIds: [...ids], messages: previousMessages };
      return { undoToken: token };
    } finally {
      for (const id of ids)
        if (this.threadMutationOwners.get(id) === mutation) this.threadMutationOwners.delete(id);
    }
  }

  async undo(token: string): Promise<MailUndoResult> {
    if (!this.latestUndo || this.latestUndo.token !== token) return { undone: false };
    const entry = this.latestUndo;
    this.latestUndo = undefined;
    const threadIds = new Set(entry.threadIds);
    this.messages = [
      ...this.messages.filter((message) => !threadIds.has(message.threadId)),
      ...entry.messages,
    ];
    this.options.onCacheChanged();
    return { undone: true };
  }

  async saveDraft(input: ComposeInput): Promise<{ draftId: string; messageId: string }> {
    const existing = input.draftId
      ? this.messages.find((message) => message.draftId === input.draftId)
      : undefined;
    const draftId = input.draftId ?? `test-draft-${this.messages.length + 1}`;
    const messageId = existing?.id ?? `test-draft-message-${this.messages.length + 1}`;
    // Providers file a reply draft in the thread it answers.
    const replyTarget = input.replyToMessageId
      ? this.messages.find((message) => message.id === input.replyToMessageId)
      : undefined;
    // Like the engine, a reply draft saved without recipients gets the reply's.
    const sender = accountFor(input.accountId);
    const derived =
      replyTarget && !input.to.length
        ? replyRecipients(await this.ownAddresses(sender.id), replyTarget, Boolean(input.replyAll))
        : undefined;
    const cc = input.cc?.length ? input.cc : derived?.cc;
    const draft: Message = {
      id: messageId,
      threadId: existing?.threadId ?? replyTarget?.threadId ?? messageId,
      accountId: sender.id,
      draftId,
      folder: { id: "DRAFT", name: "Drafts", role: "drafts" },
      from: {
        name: sender.displayName,
        email: input.from ?? existing?.from?.email ?? sender.email,
      },
      to: derived?.to ?? input.to,
      ...(cc?.length ? { cc } : {}),
      ...(input.bcc?.length ? { bcc: input.bcc } : {}),
      subject: input.subject,
      date: new Date().toISOString(),
      snippet: gmailSnippet(input.text ?? ""),
      body: { text: input.text, html: input.html },
      attachments: (input.attachments ?? []).map(({ token, ...attachment }) => ({
        id: token,
        ...attachment,
      })),
      flags: { read: true, starred: false, draft: true },
    };
    if (existing) this.messages[this.messages.indexOf(existing)] = draft;
    else this.messages.push(draft);
    if (input.recipientFields) this.draftRecipientValues.set(draftId, input.recipientFields);
    this.options.onCacheChanged();
    return { draftId, messageId };
  }

  async deleteDraft(_accountId: string, draftId: string): Promise<void> {
    this.cancelFakeSchedulesForDraft(draftId);
    this.messages = this.messages.filter((message) => message.draftId !== draftId);
    this.draftRecipientValues.delete(draftId);
    this.options.onCacheChanged();
  }

  draftRecipientFields(_accountId: string, draftId: string): DraftRecipientFields | undefined {
    return this.draftRecipientValues.get(draftId);
  }

  /** Mirrors the real runtime, which appends the quoted original when a reply leaves the composer. */
  private withQuotedReply<T extends ComposeInput>(input: T): T {
    const original = input.replyToMessageId
      ? this.messages.find((message) => message.id === input.replyToMessageId)
      : undefined;
    if (!original) return input;
    const body = buildQuotedReplyBody(
      {
        ...(input.text === undefined ? {} : { text: input.text }),
        ...(input.html === undefined ? {} : { html: input.html }),
      },
      withReadableSnippet(accountFor(original.accountId).provider, original),
    );
    return {
      ...input,
      ...(body.text === undefined ? {} : { text: body.text }),
      ...(body.html === undefined ? {} : { html: body.html }),
    };
  }

  async send(rawInput: ComposeInput): Promise<{ id: string; threadId: string }> {
    const input = this.withQuotedReply(rawInput);
    if (input.draftId) {
      this.cancelFakeSchedulesForDraft(input.draftId);
      this.messages = this.messages.filter((message) => message.draftId !== input.draftId);
      this.draftRecipientValues.delete(input.draftId);
    }
    const id = this.unusedMessageId("sent");
    // Like the providers, file a reply in the thread it answers and derive missing recipients.
    const replyTarget = input.replyToMessageId
      ? this.messages.find((message) => message.id === input.replyToMessageId)
      : undefined;
    const sender = accountFor(input.accountId);
    const derived =
      replyTarget && !input.to.length
        ? replyRecipients(await this.ownAddresses(sender.id), replyTarget, Boolean(input.replyAll))
        : undefined;
    const cc = input.cc?.length ? input.cc : derived?.cc;
    this.messages.push({
      id,
      threadId: replyTarget?.threadId ?? id,
      accountId: sender.id,
      folder: { id: "SENT", name: "Sent", role: "sent" },
      from: { name: sender.displayName, email: input.from ?? sender.email },
      to: derived?.to ?? input.to,
      ...(cc?.length ? { cc } : {}),
      subject: input.subject,
      date: new Date().toISOString(),
      snippet: gmailSnippet(input.text ?? ""),
      body: { text: input.text, html: input.html },
      flags: { read: true, starred: false, draft: false },
    });
    this.options.onCacheChanged();
    return { id, threadId: replyTarget?.threadId ?? id };
  }

  async schedule(
    rawInput: ScheduledSendInput,
  ): Promise<{ scheduleId: string; draftId: string; sendAt: string }> {
    const input = this.withQuotedReply(rawInput);
    const draft = await this.saveDraft(input);
    this.cancelFakeSchedulesForDraft(draft.draftId);
    const sendAt = fakeScheduledSendAt(input);
    const scheduleId = `test-schedule-${draft.draftId}`;
    this.scheduleFakeDraft(scheduleId, draft.draftId, sendAt, !input.delaySeconds, () => {
      this.messages = this.messages.filter((message) => message.draftId !== draft.draftId);
      void this.send({ ...input, draftId: undefined });
    });
    return {
      scheduleId,
      draftId: draft.draftId,
      sendAt,
    };
  }

  async cancelScheduled(scheduleId: string): Promise<{ draftId: string }> {
    const item = this.scheduled.get(scheduleId);
    if (!item) throw new Error("This message has already been sent or canceled.");
    clearTimeout(item.timer);
    this.scheduled.delete(scheduleId);
    this.options.onCacheChanged();
    return { draftId: item.draftId };
  }

  async forward(input: {
    accountId: string;
    messageId: string;
    from?: string;
    to: Array<{ name?: string; email: string }>;
    cc?: Array<{ name?: string; email: string }>;
    bcc?: Array<{ name?: string; email: string }>;
    subject: string;
    comment?: string;
    text?: string;
    html?: string;
    attachments?: ComposeInput["attachments"];
    includeAttachments?: boolean;
    sendAt?: string;
    delaySeconds?: Exclude<UndoSendDelaySeconds, 0>;
  }): Promise<{ scheduleId: string; draftId: string; sendAt: string } | undefined> {
    const original = this.messages.find((message) => message.id === input.messageId);
    const id = this.unusedMessageId("forwarded");
    const subject = input.subject || original?.subject || "";
    const scheduled = Boolean(input.sendAt || input.delaySeconds);
    const draftId = scheduled ? `test-draft-${id}` : undefined;
    const sender = accountFor(input.accountId);
    this.messages.push({
      id,
      threadId: id,
      accountId: sender.id,
      ...(draftId ? { draftId } : {}),
      folder: draftId
        ? { id: "DRAFT", name: "Drafts", role: "drafts" }
        : { id: "SENT", name: "Sent", role: "sent" },
      from: { email: input.from ?? sender.email },
      to: input.to,
      ...(input.cc?.length ? { cc: input.cc } : {}),
      ...(input.bcc?.length ? { bcc: input.bcc } : {}),
      subject,
      date: new Date().toISOString(),
      snippet: gmailSnippet(input.text ?? input.comment ?? ""),
      body: { text: input.text ?? input.comment ?? "", html: input.html },
      attachments: [
        ...(input.includeAttachments ? (original?.attachments ?? []) : []),
        ...(input.attachments ?? []).map(({ token, ...attachment }) => ({
          id: token,
          ...attachment,
        })),
      ],
      flags: { read: true, starred: false, draft: Boolean(draftId) },
    });
    this.options.onCacheChanged();
    if (!scheduled || !draftId) return undefined;
    const sendAt = fakeScheduledSendAt(
      input.delaySeconds ? { delaySeconds: input.delaySeconds } : { sendAt: input.sendAt! },
    );
    const scheduleId = `test-schedule-${id}`;
    this.scheduleFakeDraft(scheduleId, draftId, sendAt, !input.delaySeconds, () => {
      const draft = this.messages.find((message) => message.draftId === draftId);
      if (!draft) return;
      delete draft.draftId;
      draft.folder = { id: "SENT", name: "Sent", role: "sent" };
      draft.flags.draft = false;
      this.options.onCacheChanged();
    });
    return { scheduleId, draftId, sendAt };
  }

  private scheduleFakeDraft(
    scheduleId: string,
    draftId: string,
    sendAt: string,
    visible: boolean,
    send: () => void,
  ): void {
    const armTimer = (): ReturnType<typeof setTimeout> => {
      const remainingMs = Math.max(0, Date.parse(sendAt) - Date.now());
      return setTimeout(
        () => {
          if (remainingMs > MAX_TIMER_DELAY_MS) {
            const current = this.scheduled.get(scheduleId);
            if (current) current.timer = armTimer();
            return;
          }
          this.scheduled.delete(scheduleId);
          send();
        },
        Math.min(remainingMs, MAX_TIMER_DELAY_MS),
      );
    };
    this.scheduled.set(scheduleId, { draftId, sendAt, visible, timer: armTimer() });
    this.options.onCacheChanged();
  }

  private cancelFakeSchedulesForDraft(draftId: string): void {
    for (const [scheduleId, item] of this.scheduled) {
      if (item.draftId !== draftId) continue;
      clearTimeout(item.timer);
      this.scheduled.delete(scheduleId);
    }
  }

  async attachment(
    _accountId: string,
    messageId: string,
    attachmentId: string,
  ): Promise<{
    meta: { filename: string; mimeType: string };
    content: Buffer;
  }> {
    // Lets a check see what a slow download looks like, such as the attachment preview's loading
    // dialog.
    const delay = Number(process.env.FLUXMAIL_DESKTOP_FAKE_ATTACHMENT_DELAY_MS ?? 0);
    if (delay > 0) await new Promise((resolve) => setTimeout(resolve, delay));
    const message = this.messages.find((candidate) => candidate.id === messageId);
    const attachment = message?.attachments?.find((candidate) => candidate.id === attachmentId);
    const filename = attachment?.filename ?? "attachment.bin";
    const mimeType = attachment?.mimeType ?? "application/octet-stream";
    let content: Buffer = Buffer.from("test");
    if (attachmentId in fakeAttachmentContent) {
      content = Buffer.from(fakeAttachmentContent[attachmentId]!, "base64");
    } else if (mimeType === "application/pdf") {
      content = samplePdf(filename, message?.subject ?? "");
    }
    return { meta: { filename, mimeType }, content };
  }

  async refresh(
    _trigger: "startup" | "poll" | "manual" | "resume" | "mutation" = "manual",
    _activeInput: ThreadListInput = { view: "inbox" },
  ): Promise<number> {
    this.options.onCacheChanged();
    return this.messages.length;
  }

  /** The list length can shrink when a draft is sent, so skip numbers already in use. */
  private unusedMessageId(prefix: string): string {
    let number = this.messages.length + 1;
    while (this.messages.some((message) => message.id === `${prefix}-${number}`)) number += 1;
    return `${prefix}-${number}`;
  }

  private participantSearch(threadId: string): string {
    const messages = this.messages
      .filter((message) => message.threadId === threadId)
      .sort((left, right) => Date.parse(left.date) - Date.parse(right.date));
    return threadParticipants(messages, accountFor(messages[0]?.accountId).email).search;
  }

  private summaries(): ThreadSummary[] {
    const messagesByThread = new Map<string, Message[]>();
    // A removed account takes its mail with it.
    const shown = new Set(this.accounts().map(({ id }) => id));
    for (const message of this.messages) {
      if (!shown.has(message.accountId)) continue;
      const messages = messagesByThread.get(message.threadId) ?? [];
      messages.push(message);
      messagesByThread.set(message.threadId, messages);
    }

    const sending = new Set(
      [...this.scheduled.values()].filter((item) => !item.visible).map((item) => item.draftId),
    );
    return [...messagesByThread.entries()]
      .map(([threadId, threadMessages]): ThreadSummary => {
        const sortedMessages = [...threadMessages].sort(
          (left, right) => Date.parse(left.date) - Date.parse(right.date),
        );
        const latest = sortedMessages.at(-1)!;
        const owner = accountFor(latest.accountId);
        const shownMessages = withDraftsSent(sortedMessages, sending);
        const participants = threadParticipants(shownMessages, owner.email);
        return {
          id: threadId,
          accountId: owner.id,
          accountEmail: owner.email,
          subject: latest.subject,
          senderName: participants.text,
          senderEmail: participants.email,
          ...(participants.labels.length ? { participants: participants.labels } : {}),
          snippet: readableSnippet(owner.provider, latest.snippet || ""),
          date: latest.date,
          unread: sortedMessages.some((message) => !message.flags.read),
          starred: sortedMessages.some((message) => message.flags.starred),
          draft: shownMessages.some((message) => message.flags.draft),
          hasAttachments: sortedMessages.some((message) => Boolean(message.attachments?.length)),
          messageCount: sortedMessages.length,
          labels: [...new Set<string>(sortedMessages.flatMap((message) => message.labels ?? []))],
          folderRoles: [
            ...new Set<string>(
              sortedMessages.flatMap((message) =>
                message.folder?.role ? [message.folder.role] : [],
              ),
            ),
          ],
        };
      })
      .sort((left, right) => Date.parse(right.date) - Date.parse(left.date));
  }

  /** Counts for `owners`, or for every connected account without them. */
  private inboxUnreadCount(owners?: AccountInfo[]): number {
    return this.summaries().filter(
      (thread) =>
        thread.folderRoles.includes("inbox") &&
        thread.unread &&
        (!owners || owners.some(({ id }) => id === thread.accountId)),
    ).length;
  }

  private scheduledCount(owners = this.accounts()): number {
    return [...this.scheduled.values()].filter(
      (item) =>
        item.visible &&
        owners.some(
          ({ id }) =>
            accountFor(this.messages.find((message) => message.draftId === item.draftId)?.accountId)
              .id === id,
        ),
    ).length;
  }

  private draftCount(owners = this.accounts()): number {
    const scheduledDraftIds = new Set([...this.scheduled.values()].map((item) => item.draftId));
    return new Set(
      this.messages.flatMap((message) =>
        message.flags.draft &&
        message.draftId &&
        !scheduledDraftIds.has(message.draftId) &&
        owners.some(({ id }) => id === message.accountId)
          ? [message.threadId]
          : [],
      ),
    ).size;
  }
}

function fakeScheduledSendAt(
  timing: { sendAt: string } | { delaySeconds: Exclude<UndoSendDelaySeconds, 0> },
): string {
  return "delaySeconds" in timing
    ? new Date(Date.now() + timing.delaySeconds * 1_000).toISOString()
    : timing.sendAt;
}
