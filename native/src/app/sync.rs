//! Keeping the list current, as the Electron app does: the Refresh icon spins while the open
//! mailbox syncs, the conversations around the open one load ahead of time, and the sidecar hears
//! when the window gains or loses focus, so it syncs on focus and polls more often while focused.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt, Context, IntoElement, Task, Transformation, percentage, prelude::*,
    px, svg,
};
use serde_json::{Value, json};

use super::{MailWindow, ThreadSummary};
use crate::theme::Theme;

/// How long the list waits after it or the open conversation changes before loading ahead.
const PREFETCH_DELAY: Duration = Duration::from_millis(300);

/// The conversations near the open one, which the reader is most likely to open next, as the
/// Electron app's `threadsToPrefetch` picks them: the two before it and five after it, or the
/// first eight when none is open. `selected` is the open row's `ThreadSummary::key`.
pub(super) fn threads_to_prefetch(threads: &[ThreadSummary], selected: Option<&str>) -> Vec<Value> {
    let index = selected.and_then(|key| threads.iter().position(|thread| thread.key() == key));
    let nearby = match index {
        Some(index) => &threads[index.saturating_sub(2)..(index + 6).min(threads.len())],
        None => &threads[..threads.len().min(8)],
    };
    nearby
        .iter()
        .filter(|thread| Some(thread.key().as_str()) != selected)
        .map(|thread| json!({ "accountId": thread.account_id, "threadId": thread.id }))
        .collect()
}

/// The request for the first page of a list. `params` are the list's, from `list_params`.
/// `opened` is true when the list was just opened, as when a mailbox, label, search or account is
/// chosen, and false when a list already shown loads again.
///
/// A search just opened asks the mail provider. Any other list just opened, except Inbox, asks
/// the service to sync it in the background, as the Electron renderer does: the service serves a
/// view it has synced before from its cache, which can be hours or sessions old, and says the
/// cache changed once the sync ends, which reloads the list. Inbox needs no such sync, since
/// every sync covers it.
pub(super) fn first_page_request(mut params: Value, opened: bool) -> (&'static str, Value) {
    if opened && params.get("query").is_some() {
        return ("fluxmail:mail:search", params);
    }
    if opened && params["view"] != "inbox" {
        params["backgroundRefresh"] = json!(true);
    }
    ("fluxmail:mail:list", params)
}

/// The Refresh icon, spinning as Electron's does while a sync runs.
pub(super) fn refresh_icon(spinning: bool, theme: Theme) -> gpui::AnyElement {
    spinning_icon(
        "refresh-spin",
        "icons/refresh-cw.svg",
        17.,
        theme.ink_soft,
        spinning,
    )
}

/// An icon that turns once every 0.9 seconds while `spinning`, as Electron's `.spin` does.
pub(super) fn spinning_icon(
    id: &'static str,
    path: &'static str,
    size: f32,
    color: gpui::Rgba,
    spinning: bool,
) -> gpui::AnyElement {
    let icon = svg().path(path).size(px(size)).text_color(color);
    if !spinning {
        return icon.into_any_element();
    }
    icon.with_animation(
        id,
        Animation::new(Duration::from_millis(900)).repeat(),
        |icon, delta| icon.with_transformation(Transformation::rotate(percentage(delta))),
    )
    .into_any_element()
}

impl MailWindow {
    /// Loads the conversations around the open one once the list and selection settle.
    pub(super) fn schedule_prefetch(&mut self, cx: &mut Context<Self>) {
        let targets = threads_to_prefetch(&self.threads, self.selected.as_deref());
        if targets.is_empty() {
            self.prefetch = Task::ready(());
            return;
        }
        let bridge = self.bridge.clone();
        self.prefetch = cx.spawn(async move |_, cx| {
            cx.background_executor().timer(PREFETCH_DELAY).await;
            log::debug!("prefetching {} conversations", targets.len());
            if let Err(error) = bridge
                .request::<Value>("fluxmail:mail:prefetch", Value::Array(targets))
                .await
            {
                log::debug!("prefetch failed: {error:#}");
            }
        });
    }

    /// Tells the sidecar the window gained or lost focus.
    pub(super) fn window_focus_changed(&mut self, focused: bool, cx: &mut Context<Self>) {
        log::debug!(
            "the window {}",
            if focused { "has focus" } else { "lost focus" }
        );
        let request = self.bridge.request::<Value>(
            "fluxmail:native:window:focus",
            json!({ "focused": focused }),
        );
        cx.spawn(async move |_, _| {
            if let Err(error) = request.await {
                log::warn!("the sidecar didn't hear about focus: {error:#}");
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn threads(count: usize) -> Vec<ThreadSummary> {
        (0..count)
            .map(|index| {
                serde_json::from_value(json!({
                    "id": format!("t{index}"),
                    "accountId": "a",
                    "subject": "",
                    "senderName": "",
                    "snippet": "",
                    "date": "",
                    "unread": false,
                    "starred": false,
                    "draft": false,
                    "hasAttachments": false,
                    "messageCount": 1,
                    "labels": [],
                }))
                .unwrap()
            })
            .collect()
    }

    fn ids(targets: Vec<Value>) -> Vec<String> {
        targets
            .iter()
            .map(|target| target["threadId"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn syncs_a_list_just_opened_unless_it_is_the_inbox() {
        let all = json!({ "view": "all", "pageSize": 100 });
        assert_eq!(
            first_page_request(all.clone(), true),
            (
                "fluxmail:mail:list",
                json!({ "view": "all", "pageSize": 100, "backgroundRefresh": true })
            )
        );
        let label = json!({ "view": "label", "label": "Work", "pageSize": 100 });
        assert_eq!(first_page_request(label, true).1["backgroundRefresh"], true);

        // A reload of the list shown doesn't sync again, or each sync's reload would start one.
        assert_eq!(
            first_page_request(all.clone(), false),
            ("fluxmail:mail:list", all)
        );
        // Every sync covers Inbox.
        let inbox = json!({ "view": "inbox", "pageSize": 100 });
        assert_eq!(
            first_page_request(inbox.clone(), true),
            ("fluxmail:mail:list", inbox)
        );
    }

    #[test]
    fn asks_the_provider_for_a_search_just_opened() {
        let search = json!({ "view": "search", "query": "invoice", "pageSize": 100 });
        assert_eq!(
            first_page_request(search.clone(), true),
            ("fluxmail:mail:search", search.clone())
        );
        assert_eq!(
            first_page_request(search.clone(), false),
            ("fluxmail:mail:list", search)
        );
    }

    #[test]
    fn prefetches_around_the_open_conversation() {
        let list = threads(20);
        assert_eq!(
            ids(threads_to_prefetch(&list, None)),
            ["t0", "t1", "t2", "t3", "t4", "t5", "t6", "t7"]
        );
        assert_eq!(
            ids(threads_to_prefetch(&list, Some("a:t10"))),
            ["t8", "t9", "t11", "t12", "t13", "t14", "t15"]
        );
        assert_eq!(
            ids(threads_to_prefetch(&list, Some("a:t0"))),
            ["t1", "t2", "t3", "t4", "t5"]
        );
        assert_eq!(
            ids(threads_to_prefetch(&list, Some("a:t19"))),
            ["t17", "t18"]
        );
        // A conversation that left the list counts as none open.
        assert_eq!(
            ids(threads_to_prefetch(&list[..3], Some("gone"))),
            ["t0", "t1", "t2"]
        );
    }
}
