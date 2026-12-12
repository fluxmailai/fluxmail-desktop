//! Filter suggestions under the search field, as the Electron renderer's `MailSearchBox` shows
//! them: the list opens when ⌘K or a click focuses the field or the user types, follows the word
//! at the caret, and closes on Escape. It only shows while the field has focus. Up and Down
//! highlight a suggestion, and Enter or Tab inserts the highlighted one; with none highlighted,
//! Enter searches.
//!
//! The list doesn't follow GPUI's focus and blur events, which only fire while the window is
//! active, so that it works the same in a recording, where the window never becomes key.

use gpui::{
    App, Context, Focusable, FontWeight, IntoElement, MouseButton, Window, deferred, div,
    prelude::*, px,
};

use super::MailWindow;
use crate::{
    search_suggestions::{self, Autocomplete},
    text_field::TextFieldEvent,
};

/// The search field's height, where the list starts.
const FIELD_HEIGHT: f32 = 32.;

#[derive(Default)]
pub(super) struct Suggestions {
    open: bool,
    /// The highlighted suggestion, which Enter and Tab insert. It can be past the end after the
    /// list gets shorter, and then the last one is highlighted.
    index: Option<usize>,
}

impl MailWindow {
    fn search_autocomplete(&self, cx: &App) -> Autocomplete {
        let field = self.search.read(cx);
        search_suggestions::autocomplete(field.text(), field.cursor())
    }

    /// The suggestions on screen: the list is open, the field has focus, and some fit the word at
    /// the caret.
    fn visible_suggestions(&self, window: &Window, cx: &App) -> Option<Autocomplete> {
        if !self.suggestions.open || !self.search.focus_handle(cx).is_focused(window) {
            return None;
        }
        Some(self.search_autocomplete(cx)).filter(|result| !result.suggestions.is_empty())
    }

    fn highlighted(&self, count: usize) -> Option<usize> {
        self.suggestions
            .index
            .map(|index| index.min(count.saturating_sub(1)))
    }

    /// Opens the list. The first suggestion is highlighted when the caret is in a word, so Enter
    /// completes what the user is typing.
    pub(super) fn open_suggestions(&mut self, cx: &mut Context<Self>) {
        let in_word = !self.search_autocomplete(cx).fragment.is_empty();
        self.suggestions = Suggestions {
            open: true,
            index: in_word.then_some(0),
        };
        cx.notify();
    }

    pub(super) fn search_event(
        &mut self,
        event: &TextFieldEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TextFieldEvent::Changed => self.open_suggestions(cx),
            TextFieldEvent::Click => {
                self.suggestions = Suggestions {
                    open: true,
                    index: None,
                };
                cx.notify();
            }
            TextFieldEvent::Up | TextFieldEvent::Down => {
                let Some(result) = self.visible_suggestions(window, cx) else {
                    return;
                };
                let count = result.suggestions.len();
                let down = matches!(event, TextFieldEvent::Down);
                self.suggestions.index = Some(match (self.suggestions.index, down) {
                    (None, true) => 0,
                    (None, false) => count - 1,
                    (Some(index), true) => (index + 1) % count,
                    (Some(index), false) => (index + count - 1) % count,
                });
                cx.notify();
            }
            TextFieldEvent::Tab => {
                self.insert_highlighted(window, cx);
            }
            TextFieldEvent::Submit(text) => {
                if !self.insert_highlighted(window, cx) {
                    self.submit_search(text, cx);
                }
            }
            TextFieldEvent::Cancel => {
                if self.visible_suggestions(window, cx).is_some() {
                    self.suggestions.open = false;
                    cx.notify();
                } else {
                    window.focus(&self.focus, cx);
                }
            }
            TextFieldEvent::SubmitBack => {}
        }
        if log::log_enabled!(log::Level::Debug) {
            let shown = self.visible_suggestions(window, cx);
            log::debug!(
                "search {:?}, suggestions {:?}, highlighted {:?}",
                self.search.read(cx).text(),
                shown.as_ref().map(|result| result
                    .suggestions
                    .iter()
                    .map(|suggestion| suggestion.label.as_str())
                    .collect::<Vec<_>>()),
                shown
                    .as_ref()
                    .and_then(|result| self.highlighted(result.suggestions.len())),
            );
        }
    }

    /// Inserts the highlighted suggestion, if the list shows one.
    fn insert_highlighted(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(result) = self.visible_suggestions(window, cx) else {
            return false;
        };
        let Some(index) = self.highlighted(result.suggestions.len()) else {
            return false;
        };
        self.insert_suggestion(&result, index, window, cx);
        true
    }

    fn insert_suggestion(
        &mut self,
        result: &Autocomplete,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(suggestion) = result.suggestions.get(index) else {
            return;
        };
        let text = self.search.read(cx).text().to_string();
        let (text, cursor) = search_suggestions::apply(&text, result, suggestion);
        log::debug!("inserted {:?}, search {text:?}", suggestion.label);
        self.search.update(cx, |search, cx| {
            search.set_text_at(&text, cursor, window, cx)
        });
        self.suggestions = Suggestions {
            open: true,
            index: None,
        };
        cx.notify();
    }

    /// The list under the field, painted over the thread list.
    pub(super) fn render_search_suggestions(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let result = self.visible_suggestions(window, cx)?;
        let highlighted = self.highlighted(result.suggestions.len());
        let theme = self.theme;
        let rows = result
            .suggestions
            .iter()
            .enumerate()
            .map(|(index, suggestion)| {
                let active = highlighted == Some(index);
                let chosen = result.clone();
                div()
                    .id(("search-suggestion", index))
                    .h(px(34.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded(px(7.))
                    .px(px(8.))
                    .text_color(if active { theme.ink } else { theme.muted })
                    .when(active, |row| row.bg(theme.field_strong))
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered && this.suggestions.index != Some(index) {
                            this.suggestions.index = Some(index);
                            cx.notify();
                        }
                    }))
                    // Inserting on mouse down, with the default prevented, keeps focus in the
                    // field: otherwise the window under the list would take it.
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.insert_suggestion(&chosen, index, window, cx);
                        }),
                    )
                    .child(
                        div()
                            .min_w(px(88.))
                            .flex_none()
                            .text_size(px(11.))
                            .font_weight(FontWeight(650.))
                            .text_color(theme.accent_deep)
                            .child(suggestion.label.clone()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .text_size(px(10.))
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(suggestion.description),
                    )
            })
            .collect::<Vec<_>>();
        Some(deferred(
            div()
                .id("search-suggestions")
                .absolute()
                .top(px(FIELD_HEIGHT + 6.))
                .left_0()
                .right_0()
                .occlude()
                .overflow_hidden()
                .border_1()
                .border_color(theme.hairline)
                .rounded(px(10.))
                .p(px(4.))
                .bg(theme.paper)
                .shadow_lg()
                .children(rows),
        ))
    }
}
