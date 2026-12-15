//! The composer's From menu, as the Electron app's `SenderSelect` works: every address each
//! account sends from, shown only when there is more than one to choose. Once a draft exists the
//! other accounts can't be chosen, since the draft belongs to its account.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
};

use gpui::{
    AnyElement, App, ClickEvent, Context, FontWeight, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, div,
    prelude::FluentBuilder as _, px, svg,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Composer, field_label};
use crate::{bridge::Bridge, model::Account};

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Identity {
    email: String,
    name: Option<String>,
    #[serde(default)]
    is_primary: bool,
}

/// The addresses each account sends from, as last loaded, which the window keeps for its
/// composers. Asking the mail service takes a round trip, and for a Gmail account a request to
/// Google the first time in ten minutes, so a composer starts from these and From shows in its
/// first frame instead of appearing once the answer arrives.
#[derive(Clone, Default)]
pub struct KnownSenders(Rc<RefCell<Known>>);

#[derive(Default)]
struct Known {
    known: HashMap<String, Vec<Identity>>,
    /// The accounts [`KnownSenders::prefetch`] has asked about, whether or not they answered. A
    /// composer that opens still asks for its account.
    prefetched: HashSet<String>,
}

impl KnownSenders {
    /// Loads the addresses of the accounts in `accounts` not asked about before. It runs whenever
    /// the accounts load again, so an account whose addresses fail to load isn't asked again
    /// until a composer opens for it.
    pub fn prefetch(&self, bridge: &Bridge, accounts: &[Account], cx: &mut App) {
        let ids: Vec<&str> = {
            let mut senders = self.0.borrow_mut();
            accounts
                .iter()
                .map(|account| account.id.as_str())
                .filter(|id| senders.prefetched.insert((*id).to_owned()))
                .collect()
        };
        if ids.is_empty() {
            return;
        }
        let request = bridge.request::<Vec<AccountSenders>>(
            "fluxmail:native:senders",
            json!({ "accountIds": ids }),
        );
        let known = self.clone();
        cx.spawn(async move |_| match request.await {
            Ok(loaded) => known.remember(loaded),
            Err(error) => log::warn!("the addresses to send from didn't load: {error:#}"),
        })
        .detach();
    }

    fn remember(&self, loaded: impl IntoIterator<Item = AccountSenders>) {
        let known = &mut self.0.borrow_mut().known;
        for account in loaded {
            known.insert(account.account_id, account.identities);
        }
    }

    fn get(&self, account_id: &str) -> Option<Vec<Identity>> {
        self.0.borrow().known.get(account_id).cloned()
    }
}

/// The address the engine sends from when the composer names none, as `defaultSender` in
/// `src/shared/senders.ts` picks it: a reply goes out from the address the original was sent to,
/// and anything else from the primary address.
fn default_sender<'a>(
    identities: &'a [Identity],
    reply_to: Option<&Value>,
) -> Option<&'a Identity> {
    let addresses = reply_to.into_iter().flat_map(|message| {
        let list = |field: &str| {
            message[field]
                .as_array()
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
        };
        std::iter::once(&message["from"])
            .chain(list("to"))
            .chain(list("cc"))
            .filter_map(|address| address["email"].as_str())
            .collect::<Vec<_>>()
    });
    for address in addresses {
        if let Some(identity) = identities
            .iter()
            .find(|identity| identity.email.eq_ignore_ascii_case(address))
        {
            return Some(identity);
        }
    }
    identities
        .iter()
        .find(|identity| identity.is_primary)
        .or(identities.first())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountSenders {
    account_id: String,
    identities: Vec<Identity>,
    default_email: Option<String>,
}

/// The accounts the composer can send from and their addresses, once the sidecar has said.
#[derive(Default)]
pub(super) struct Senders {
    accounts: Vec<Account>,
    identities: HashMap<String, Vec<Identity>>,
    /// The address Electron's `defaultSender` picks for each account.
    defaults: HashMap<String, String>,
    open: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Choice {
    account_id: String,
    email: String,
    name: Option<String>,
}

impl Choice {
    fn label(&self) -> String {
        match &self.name {
            Some(name) if !name.is_empty() => format!("{name} <{}>", self.email),
            _ => self.email.clone(),
        }
    }
}

impl Senders {
    /// Every choice in account order. An account whose list hasn't loaded offers its own
    /// address, and a saved draft's address that its account no longer lists stays visible.
    fn choices(&self, account_id: &str, email: &str) -> Vec<Choice> {
        self.accounts
            .iter()
            .flat_map(|account| {
                let mut list: Vec<Choice> = match self.identities.get(&account.id) {
                    Some(identities) => identities
                        .iter()
                        .map(|identity| Choice {
                            account_id: account.id.clone(),
                            email: identity.email.clone(),
                            name: identity.name.clone(),
                        })
                        .collect(),
                    None if !account.email.is_empty() => vec![Choice {
                        account_id: account.id.clone(),
                        email: account.email.clone(),
                        name: account.display_name.clone(),
                    }],
                    None => Vec::new(),
                };
                let missing = account.id == account_id
                    && !email.is_empty()
                    && !list
                        .iter()
                        .any(|choice| choice.email.eq_ignore_ascii_case(email));
                if missing {
                    list.push(Choice {
                        account_id: account.id.clone(),
                        email: email.to_string(),
                        name: None,
                    });
                }
                list
            })
            .collect()
    }
}

impl Composer {
    /// Loads the addresses `accounts` send from. `reply_to` is the message a reply answers,
    /// whose recipients decide which address a reply goes out from by default. The addresses in
    /// `known` show at once, and the answer replaces them and updates `known`.
    pub fn load_senders(
        &mut self,
        accounts: Vec<Account>,
        reply_to: Option<&Value>,
        known: &KnownSenders,
        cx: &mut Context<Self>,
    ) {
        for account in &accounts {
            if let Some(identities) = known.get(&account.id) {
                if let Some(identity) = default_sender(&identities, reply_to) {
                    self.senders
                        .defaults
                        .insert(account.id.clone(), identity.email.clone());
                }
                self.senders
                    .identities
                    .insert(account.id.clone(), identities);
            }
        }
        let known = known.clone();
        let ids: Vec<&str> = accounts.iter().map(|account| account.id.as_str()).collect();
        let mut input = json!({ "accountIds": ids });
        if let Some(reply_to) = reply_to {
            input["replyTo"] = reply_to.clone();
        }
        let request = self
            .bridge
            .request::<Vec<AccountSenders>>("fluxmail:native:senders", input);
        self.senders.accounts = accounts;
        cx.spawn(async move |this, cx| {
            let loaded = request.await;
            this.update(cx, |this, cx| match loaded {
                Ok(loaded) => {
                    known.remember(loaded.iter().map(|account| AccountSenders {
                        account_id: account.account_id.clone(),
                        identities: account.identities.clone(),
                        default_email: None,
                    }));
                    for account in loaded {
                        match account.default_email {
                            Some(email) => {
                                this.senders
                                    .defaults
                                    .insert(account.account_id.clone(), email);
                            }
                            None => {
                                this.senders.defaults.remove(&account.account_id);
                            }
                        }
                        this.senders
                            .identities
                            .insert(account.account_id, account.identities);
                    }
                    cx.notify();
                }
                Err(error) => log::warn!("the addresses to send from didn't load: {error:#}"),
            })
            .ok();
        })
        .detach();
    }

    /// The address shown in From: the one chosen or saved, or else the account's default.
    pub(super) fn sender_email(&self) -> String {
        self.from
            .clone()
            .or_else(|| self.senders.defaults.get(&self.account_id).cloned())
            .or_else(|| {
                self.senders
                    .accounts
                    .iter()
                    .find(|account| account.id == self.account_id)
                    .map(|account| account.email.clone())
            })
            .unwrap_or_default()
    }

    /// Whether only the composer's own account can be chosen, as once a draft exists.
    pub(super) fn locks_account(&self) -> bool {
        self.draft_id.is_some() || self.save.is_some()
    }

    fn choose_sender(&mut self, choice: Choice, cx: &mut Context<Self>) {
        self.senders.open = false;
        if choice.account_id != self.account_id && self.locks_account() {
            return cx.notify();
        }
        log::debug!("chose an address to send from");
        self.account_id = choice.account_id;
        self.from = Some(choice.email);
        self.changed(cx);
    }

    /// Chooses the nth address in the From menu, for a demo step.
    pub fn demo_choose_sender(&mut self, index: usize, cx: &mut Context<Self>) {
        let choices = self.senders.choices(&self.account_id, &self.sender_email());
        match choices.get(index) {
            Some(choice) => self.choose_sender(choice.clone(), cx),
            None => log::warn!("the From menu has {} addresses", choices.len()),
        }
    }

    /// The From row, with its menu open below it, when there is more than one address.
    pub(super) fn render_sender(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let email = self.sender_email();
        let choices = self.senders.choices(&self.account_id, &email);
        if choices.len() < 2 || email.is_empty() {
            return None;
        }
        let theme = self.theme;
        let selected = choices
            .iter()
            .find(|choice| choice.account_id == self.account_id && choice.email == email)
            .map_or_else(|| email.clone(), Choice::label);
        let row = div()
            .min_h(px(39.))
            .flex()
            .items_center()
            .border_b_1()
            .border_color(theme.hairline_soft)
            .child(field_label("From", theme))
            .child(
                // The whole rest of the row opens the list, while the hover background stays
                // around the address.
                div()
                    .id("from")
                    .group("from")
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .text_size(px(12.))
                    .text_color(theme.ink)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.senders.open = !this.senders.open;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            // The background reaches past the text, which stays where it was.
                            .px(px(6.))
                            .ml(px(-6.))
                            .py(px(4.))
                            .rounded(px(6.))
                            .group_hover("from", |pill| pill.bg(theme.field))
                            .child(div().truncate().child(selected))
                            .child(
                                svg()
                                    .path("icons/chevron-down.svg")
                                    .size(px(14.))
                                    .flex_none()
                                    .text_color(theme.muted),
                            ),
                    ),
            );
        let locked = self.locks_account();
        let menu = self.senders.open.then(|| {
            div()
                .py(px(4.))
                .border_b_1()
                .border_color(theme.hairline_soft)
                .children(choices.into_iter().enumerate().map(|(index, choice)| {
                    let current = choice.account_id == self.account_id && choice.email == email;
                    let disabled = locked && choice.account_id != self.account_id;
                    let label = SharedString::from(choice.label());
                    div()
                        .id(("sender", index))
                        .h(px(30.))
                        .pl(px(58.))
                        .pr(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(7.))
                        .text_size(px(12.))
                        .when(current, |option| option.font_weight(FontWeight::SEMIBOLD))
                        .when(disabled, |option| {
                            option.text_color(theme.muted).opacity(0.6)
                        })
                        .when(!disabled, |option| {
                            option
                                .text_color(theme.ink)
                                .hover(|option| option.bg(theme.accent_faint))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.choose_sender(choice.clone(), cx)
                                }))
                        })
                        .child(div().flex_1().min_w_0().truncate().child(label))
                        .when(current, |option| {
                            option.child(
                                svg()
                                    .path("icons/check.svg")
                                    .size(px(14.))
                                    .flex_none()
                                    .text_color(theme.accent),
                            )
                        })
                }))
        });
        Some(div().child(row).children(menu).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(id: &str, email: &str) -> Account {
        Account {
            id: id.into(),
            email: email.into(),
            display_name: None,
            provider: "gmail".into(),
            can_permanently_delete: false,
        }
    }

    #[test]
    fn lists_choices_as_electron_does() {
        let mut senders = Senders {
            accounts: vec![account("a", "me@a.test"), account("b", "me@b.test")],
            ..Senders::default()
        };
        senders.identities.insert(
            "a".into(),
            vec![
                Identity {
                    email: "me@a.test".into(),
                    name: Some("Me".into()),
                    is_primary: true,
                },
                Identity {
                    email: "team@a.test".into(),
                    name: None,
                    is_primary: false,
                },
            ],
        );
        let labels = |choices: Vec<Choice>| {
            choices
                .iter()
                .map(|choice| format!("{}:{}", choice.account_id, choice.label()))
                .collect::<Vec<_>>()
        };
        // Account b's list hasn't loaded, so it offers its own address.
        assert_eq!(
            labels(senders.choices("a", "me@a.test")),
            ["a:Me <me@a.test>", "a:team@a.test", "b:me@b.test"]
        );
        // A saved draft's address the account no longer lists stays visible.
        assert_eq!(
            labels(senders.choices("a", "old@a.test"))[2],
            "a:old@a.test"
        );
        assert_eq!(senders.choices("a", "TEAM@a.test").len(), 3);
    }

    #[test]
    fn picks_the_default_address_as_electron_does() {
        let identities = [
            Identity {
                email: "team@a.test".into(),
                name: None,
                is_primary: false,
            },
            Identity {
                email: "me@a.test".into(),
                name: None,
                is_primary: true,
            },
        ];
        let email = |reply_to: Option<&Value>| {
            default_sender(&identities, reply_to).map(|identity| identity.email.as_str())
        };
        // A new message or a forward goes out from the primary address.
        assert_eq!(email(None), Some("me@a.test"));
        // A reply goes out from the address the message was sent to, in any case.
        let reply_to = json!({
            "from": { "email": "ana@example.test" },
            "to": [{ "email": "someone@example.test" }],
            "cc": [{ "email": "TEAM@a.test" }],
        });
        assert_eq!(email(Some(&reply_to)), Some("team@a.test"));
        let unrelated = json!({ "from": { "email": "ana@example.test" }, "to": [] });
        assert_eq!(email(Some(&unrelated)), Some("me@a.test"));
        assert_eq!(
            default_sender(&[], None).map(|identity| identity.email.as_str()),
            None
        );
    }
}
