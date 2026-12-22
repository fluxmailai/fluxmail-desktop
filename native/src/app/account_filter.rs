//! Filtering the mail by account, as the Electron app's account picker does. The picker at the
//! top of the sidebar offers All accounts and each account by its address. Picking one limits the
//! list, its searches and refreshes, the sidebar's counts and labels, and the account a new
//! message starts from to that account. The open mailbox, label or search stays open.

use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, IntoElement, MouseButton, SharedString, div,
    point, prelude::*, px, svg,
};

use super::{MailWindow, TITLEBAR_HEIGHT, menu::MenuItem};
use crate::model::Counts;

/// The picker's ID, which also marks the menu it opens.
const PICKER: &str = "account-picker";
const PICKER_HEIGHT: f32 = 36.;
/// The picker's margin on each side, as Electron's `.account-picker` has.
const PICKER_INSET: f32 = 8.;
/// Electron's `.account-menu` is as wide as the picker, and at least this wide.
const MENU_MIN_WIDTH: f32 = 190.;

impl MailWindow {
    /// The counts the sidebar shows: the chosen account's, or every account's.
    pub(super) fn sidebar_counts(&self) -> Counts {
        let Some(bootstrap) = &self.bootstrap else {
            return Counts::default();
        };
        match &self.account {
            // An account the service hasn't counted yet has nothing to show, as in Electron.
            Some(account) => bootstrap
                .counts_by_account
                .get(account)
                .cloned()
                .unwrap_or_default(),
            None => Counts {
                unread_count: bootstrap.unread_count,
                draft_count: bootstrap.draft_count,
                scheduled_count: bootstrap.scheduled_count,
            },
        }
    }

    /// Shows only `account`'s mail, or every account's with `None`, as Electron's `changeAccount`
    /// does. The open draft saves, or the unsent reply is dropped, first, and the list loads again
    /// for the same mailbox, label or search.
    pub(super) fn choose_account(&mut self, account: Option<String>, cx: &mut Context<Self>) {
        if account == self.account {
            return;
        }
        // A menu left open, or a switch waiting for a draft to save, can name a removed account.
        let exists = |account: &String| {
            self.bootstrap
                .iter()
                .flat_map(|bootstrap| &bootstrap.accounts)
                .any(|known| &known.id == account)
        };
        if account.as_ref().is_some_and(|account| !exists(account)) {
            log::debug!("the account to show is gone");
            return;
        }
        let later = account.clone();
        if self.wait_to_leave(move |this, cx| this.choose_account(later, cx), cx) {
            return;
        }
        log::debug!(
            "showing {}",
            match &account {
                Some(account) => format!("account {account}"),
                None => "all accounts".to_string(),
            }
        );
        self.account = account;
        self.start_list(cx);
    }

    /// Goes back to every account's mail when the chosen account is gone, as Electron's
    /// `reconcileAccountSelection` does. Returns whether it did.
    pub(super) fn forget_removed_account(&mut self) -> bool {
        let Some(bootstrap) = &self.bootstrap else {
            return false;
        };
        let removed = self.account.as_ref().is_some_and(|chosen| {
            !bootstrap
                .accounts
                .iter()
                .any(|account| &account.id == chosen)
        });
        if removed {
            log::debug!("the chosen account is gone; showing all accounts");
            self.account = None;
        }
        removed
    }

    /// All accounts, then each account by its address, with a check on the one shown.
    fn account_menu(&self) -> Vec<MenuItem> {
        let accounts = self
            .bootstrap
            .iter()
            .flat_map(|bootstrap| &bootstrap.accounts);
        std::iter::once(
            MenuItem::new("All accounts", None, |this, _, cx| {
                this.choose_account(None, cx)
            })
            .checked(self.account.is_none()),
        )
        .chain(accounts.map(|account| {
            let id = account.id.clone();
            MenuItem::new(account.email.clone(), None, move |this, _, cx| {
                this.choose_account(Some(id.clone()), cx)
            })
            .checked(self.account.as_ref() == Some(&account.id))
        }))
        .collect()
    }

    /// The account picker under the sidebar's titlebar, absent before the first account.
    pub(super) fn render_account_picker(
        &self,
        sidebar_width: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let accounts = &self.bootstrap.as_ref()?.accounts;
        if accounts.is_empty() {
            return None;
        }
        let theme = self.theme;
        let title: SharedString = self
            .account
            .as_ref()
            .and_then(|chosen| accounts.iter().find(|account| &account.id == chosen))
            .map_or_else(
                || "All accounts".into(),
                |account| account.email.clone().into(),
            );
        let open = self
            .menu
            .as_ref()
            .is_some_and(|menu| menu.opener == Some(PICKER));
        let width = sidebar_width - 2. * PICKER_INSET;
        Some(
            div()
                .id(PICKER)
                .flex_none()
                .mx(px(PICKER_INSET))
                .mb(px(4.))
                .h(px(PICKER_HEIGHT))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(9.))
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.ink_soft)
                // Electron's picker takes the open mailbox's color under the pointer.
                .hover(|picker| picker.bg(theme.row_selected).text_color(theme.ink))
                .when(open, |picker| {
                    picker.bg(theme.row_selected).text_color(theme.ink)
                })
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let items = this.account_menu();
                    this.open_menu_under(
                        items,
                        point(px(PICKER_INSET), px(TITLEBAR_HEIGHT + PICKER_HEIGHT + 4.)),
                        px(width.max(MENU_MIN_WIDTH)),
                        PICKER,
                        cx,
                    );
                }))
                .child(div().flex_1().min_w_0().truncate().child(title))
                .child(
                    svg()
                        .path("icons/chevrons-up-down.svg")
                        .size(px(14.))
                        .flex_none()
                        .text_color(theme.muted),
                )
                .into_any_element(),
        )
    }

    /// Logs what the list shows and for which account, for the demos.
    pub(super) fn describe_list(&self) -> String {
        let counts = self.sidebar_counts();
        let rows: Vec<String> = self
            .threads
            .iter()
            .map(|thread| {
                let names: Vec<&str> = thread
                    .names()
                    .into_iter()
                    .chain(thread.draft_label())
                    .collect();
                format!(
                    "{} ({}) from {:?}",
                    thread.subject,
                    thread.account_id,
                    names.join(", ")
                )
            })
            .collect();
        format!(
            "account {}, {}, inbox {} drafts {} scheduled {}, labels {:?}, {} rows: {}",
            self.account.as_deref().unwrap_or("all"),
            self.list_title(),
            counts.unread_count,
            counts.draft_count,
            counts.scheduled_count,
            self.available_labels(),
            self.threads.len(),
            rows.join(" | "),
        )
    }
}
