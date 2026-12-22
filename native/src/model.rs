//! The parts of `src/shared/contracts.ts` that the shell reads. Fields the shell doesn't use are
//! left out, and serde ignores them.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: String,
    pub email: String,
    pub display_name: Option<String>,
    /// `gmail`, `outlook` or `imap`.
    #[serde(default)]
    pub provider: String,
    /// Whether the account's access lets Fluxmail delete mail for good, which the Trash offers.
    #[serde(default)]
    pub can_permanently_delete: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preferences {
    pub appearance: String,
    pub dock_badge: bool,
    pub open_next_after_archive: bool,
    pub block_remote_images: bool,
    pub image_relay: bool,
    pub undo_send_delay_seconds: u32,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct License {
    pub plan: String,
    pub max_members: u32,
    pub max_accounts: u32,
    pub can_use_private_image_relay: bool,
    pub warning: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Telemetry {
    pub enabled: bool,
    pub locked_by_environment: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Engine {
    pub version: String,
    pub store_format: u32,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LicenseActivation {
    pub outcome: String,
    pub license: License,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bootstrap {
    pub desktop_version: String,
    pub engine: Engine,
    pub accounts: Vec<Account>,
    pub unread_count: u32,
    pub draft_count: u32,
    pub scheduled_count: u32,
    pub preferences: Preferences,
    pub license: License,
    pub telemetry: Telemetry,
    pub folders: Vec<Folder>,
    /// The counts above for each account, by account ID, which the sidebar shows while the list
    /// is filtered to one account.
    #[serde(default)]
    pub counts_by_account: std::collections::HashMap<String, Counts>,
}

/// One account's mailbox counts.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub unread_count: u32,
    pub draft_count: u32,
    pub scheduled_count: u32,
}

/// A mailbox or label. Labels are the folders with no role.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    pub account_id: String,
    pub name: String,
    pub role: Option<String>,
}

/// What `src/shared/thread-participants.ts` calls a message with no one to name.
const NO_RECIPIENTS: &str = "No recipients";

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadSummary {
    pub id: String,
    pub account_id: String,
    pub subject: String,
    /// The conversation's names, Gmail style, such as "Steven, me" or "To: Steven Park"
    /// (`src/shared/thread-participants.ts`).
    pub sender_name: String,
    pub snippet: String,
    pub date: String,
    pub unread: bool,
    pub starred: bool,
    /// Whether the conversation has a draft that isn't being sent.
    pub draft: bool,
    pub has_attachments: bool,
    pub message_count: u32,
    pub labels: Vec<String>,
    /// The scheduled message's draft, in the Scheduled view.
    pub draft_id: Option<String>,
    /// The schedule of a message in the Scheduled view. Opening it cancels the schedule.
    pub schedule_id: Option<String>,
    /// Set on a message waiting out its undo delay, which opens without canceling.
    #[serde(default)]
    pub pending_send: bool,
}

impl ThreadSummary {
    /// The row's identity in the list, as `threadKey` in the Electron renderer builds it. Each
    /// account has its own thread IDs, and each scheduled message in a conversation has its own
    /// row in Scheduled.
    pub fn key(&self) -> String {
        let id = match &self.schedule_id {
            Some(schedule_id) if !self.pending_send => schedule_id,
            _ => &self.id,
        };
        format!("{}:{id}", self.account_id)
    }

    /// The red word after the row's names, as in Gmail's "Steven, me, Draft". A message in its
    /// undo delay is on its way, so it has none unless the conversation has another draft.
    pub fn draft_label(&self) -> Option<&'static str> {
        if !self.draft {
            None
        } else if self.schedule_id.is_some() && !self.pending_send {
            Some("Scheduled")
        } else {
            Some("Draft")
        }
    }

    /// The names the row shows. A draft with no recipients yet has none to show beside its label.
    pub fn names(&self) -> Option<&str> {
        let nobody = self.draft && self.sender_name == NO_RECIPIENTS;
        (!nobody).then_some(self.sender_name.as_str())
    }
}

/// A clicked mailto link's fields, with its body as editor HTML (`linkMessage` in
/// `src/renderer/email/link-message.ts`).
#[derive(Clone, Debug, Deserialize)]
pub struct MailtoFields {
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub html: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadPage {
    pub items: Vec<ThreadSummary>,
    pub next_cursor: Option<String>,
    pub total_count: u32,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModifyResult {
    pub undo_token: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadTarget {
    pub account_id: String,
    pub thread_id: String,
}

impl ThreadTarget {
    pub fn of(thread: &ThreadSummary) -> Self {
        Self {
            account_id: thread.account_id.clone(),
            thread_id: thread.id.clone(),
        }
    }

    /// Whether `thread` is this conversation, in any of its rows.
    pub fn names(&self, thread: &ThreadSummary) -> bool {
        self.thread_id == thread.id && self.account_id == thread.account_id
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mailbox {
    Inbox,
    Starred,
    Sent,
    Drafts,
    Scheduled,
    All,
    Spam,
    Trash,
}

impl Mailbox {
    pub const ALL: [Mailbox; 8] = [
        Mailbox::Inbox,
        Mailbox::Starred,
        Mailbox::Sent,
        Mailbox::Drafts,
        Mailbox::Scheduled,
        Mailbox::All,
        Mailbox::Spam,
        Mailbox::Trash,
    ];

    pub fn view(self) -> &'static str {
        match self {
            Mailbox::Inbox => "inbox",
            Mailbox::Starred => "starred",
            Mailbox::Sent => "sent",
            Mailbox::Drafts => "drafts",
            Mailbox::Scheduled => "scheduled",
            Mailbox::All => "all",
            Mailbox::Spam => "spam",
            Mailbox::Trash => "trash",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Mailbox::Inbox => "Inbox",
            Mailbox::Starred => "Starred",
            Mailbox::Sent => "Sent",
            Mailbox::Drafts => "Drafts",
            Mailbox::Scheduled => "Scheduled",
            Mailbox::All => "All mail",
            Mailbox::Spam => "Spam",
            Mailbox::Trash => "Trash",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Mailbox::Inbox => "icons/inbox.svg",
            Mailbox::Starred => "icons/star.svg",
            Mailbox::Sent => "icons/send.svg",
            Mailbox::Drafts => "icons/file-text.svg",
            Mailbox::Scheduled => "icons/clock-3.svg",
            Mailbox::All => "icons/mail.svg",
            Mailbox::Spam => "icons/shield-exclamation-point.svg",
            Mailbox::Trash => "icons/trash.svg",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(account: &str, schedule: Option<&str>, pending_send: bool) -> ThreadSummary {
        serde_json::from_value(json!({
            "id": "t1", "accountId": account, "subject": "", "senderName": "", "snippet": "",
            "date": "", "unread": false, "starred": false, "draft": false,
            "hasAttachments": false, "messageCount": 1, "labels": [],
            "scheduleId": schedule, "pendingSend": pending_send,
        }))
        .unwrap()
    }

    #[test]
    fn keys_rows_as_the_electron_renderer_does() {
        assert_eq!(row("a", None, false).key(), "a:t1");
        assert_eq!(row("b", None, false).key(), "b:t1");
        assert_eq!(row("a", Some("s1"), false).key(), "a:s1");
        assert_eq!(row("a", Some("s2"), false).key(), "a:s2");
        assert_eq!(row("a", Some("s1"), true).key(), "a:t1");
    }

    #[test]
    fn labels_a_draft_until_it_is_being_sent() {
        let label = |draft: bool, schedule: Option<&str>, pending_send: bool| {
            let mut row = row("a", schedule, pending_send);
            row.draft = draft;
            row.draft_label()
        };
        assert_eq!(label(true, None, false), Some("Draft"));
        assert_eq!(label(false, None, false), None);
        // The mail service leaves a draft being sent out of `draft`.
        assert_eq!(label(false, Some("s1"), true), None);
        // Another draft in the conversation is still a draft.
        assert_eq!(label(true, Some("s1"), true), Some("Draft"));
        assert_eq!(label(true, Some("s1"), false), Some("Scheduled"));
    }

    #[test]
    fn names_everyone_but_a_draft_without_recipients() {
        let mut row = row("a", None, false);
        row.sender_name = "Steven, me".into();
        assert_eq!(row.names(), Some("Steven, me"));
        row.draft = true;
        assert_eq!(row.names(), Some("Steven, me"));
        row.sender_name = NO_RECIPIENTS.into();
        assert_eq!(row.names(), None);
        row.draft = false;
        assert_eq!(row.names(), Some(NO_RECIPIENTS));
    }

    #[test]
    fn names_a_conversation_by_account_and_thread() {
        let target = ThreadTarget::of(&row("a", None, false));
        assert!(target.names(&row("a", Some("s1"), false)));
        assert!(!target.names(&row("b", None, false)));
    }
}
