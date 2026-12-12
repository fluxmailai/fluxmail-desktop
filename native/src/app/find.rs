//! Find in the conversation, as the Electron reading pane's find bar works: ⌘F opens a field under
//! the toolbar, the reader highlights the matches as you type and says how many there are, Enter
//! and Shift-Enter or the arrows step through them, and Escape closes it.

use gpui::{
    ClickEvent, Context, Entity, IntoElement, Subscription, Transformation, Window, actions, div,
    prelude::*, px, radians, svg,
};

use super::{MailWindow, icon_button, icon_button_with};
use crate::text_field::{TextField, TextFieldEvent};

actions!(mail, [FindInConversation]);

pub(super) struct FindBar {
    field: Entity<TextField>,
    /// The number of matches, and which is current, as the reader last reported them.
    total: usize,
    active: usize,
    _events: Subscription,
}

impl MailWindow {
    /// ⌘F: opens find for the open conversation, or selects what it looks for if it is open.
    pub(super) fn find_in_conversation(
        &mut self,
        _: &FindInConversation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.open_thread.is_none() || self.settings_open() {
            return;
        }
        if let Some(find) = &self.find {
            find.field
                .update(cx, |field, cx| field.focus_all(window, cx));
            return;
        }
        log::debug!("find opened");
        let field = cx.new(|cx| {
            TextField::new(self.theme, cx)
                .placeholder("Find in conversation")
                .icon("icons/search.svg")
        });
        let events = cx.subscribe_in(
            &field,
            window,
            |this, field, event, window, cx| match event {
                TextFieldEvent::Changed => {
                    let query = field.read(cx).text().to_string();
                    if let Some(reader) = &mut this.reader {
                        reader.find(&query);
                    }
                }
                TextFieldEvent::Submit(_) => this.find_step(1),
                TextFieldEvent::SubmitBack => this.find_step(-1),
                TextFieldEvent::Cancel => this.close_find(window, cx),
                _ => {}
            },
        );
        field.update(cx, |field, cx| field.focus_all(window, cx));
        self.find = Some(FindBar {
            field,
            total: 0,
            active: 0,
            _events: events,
        });
        cx.notify();
    }

    pub(super) fn find_step(&mut self, direction: i32) {
        if let Some(reader) = &mut self.reader {
            reader.find_step(direction);
        }
    }

    /// Closes find, and puts the keyboard back on the list.
    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drop_find(cx);
        window.focus(&self.focus, cx);
    }

    /// Closes find without moving focus, as when the conversation changes.
    pub(super) fn drop_find(&mut self, cx: &mut Context<Self>) {
        if self.find.take().is_none() {
            return;
        }
        log::debug!("find closed");
        if let Some(reader) = &mut self.reader {
            reader.find("");
        }
        cx.notify();
    }

    /// What the reader reports after each search or step.
    pub(super) fn find_counted(&mut self, total: usize, active: usize, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else {
            return;
        };
        if total == 0 {
            log::info!("find: no matches");
        } else {
            log::info!("find: {} of {total}", active + 1);
        }
        (find.total, find.active) = (total, active);
        cx.notify();
    }

    /// Sends the open find again to a reader page that reloaded.
    pub(super) fn restore_find(&mut self, cx: &mut Context<Self>) {
        let Some(find) = &self.find else {
            return;
        };
        let query = find.field.read(cx).text().to_string();
        if let Some(reader) = &mut self.reader {
            reader.find(&query);
        }
    }

    /// The find bar, laid out as the Electron reading pane's.
    pub(super) fn render_find_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let find = self.find.as_ref()?;
        let theme = self.theme;
        let query_empty = find.field.read(cx).text().is_empty();
        let status = match (query_empty, find.total) {
            (true, _) => String::new(),
            (false, 0) => "No matches".to_string(),
            (false, total) => format!("{} of {total}", find.active + 1),
        };
        let arrow = |up: bool| {
            let icon = svg()
                .path("icons/chevron-down.svg")
                .size(px(16.))
                .text_color(if find.total > 0 {
                    theme.ink_soft
                } else {
                    theme.muted
                });
            if up {
                icon.with_transformation(Transformation::rotate(radians(std::f32::consts::PI)))
            } else {
                icon
            }
        };
        Some(
            div()
                .flex_none()
                .mx(px(12.))
                .mt(px(8.))
                .flex()
                .items_center()
                .gap(px(4.))
                .child(div().flex_1().min_w_0().child(find.field.clone()))
                .child(
                    div()
                        .flex_none()
                        .min_w(px(64.))
                        .text_size(px(12.))
                        .text_color(theme.muted)
                        .child(status),
                )
                .child(icon_button_with(
                    "find-previous",
                    arrow(true),
                    theme,
                    cx.listener(|this, _: &ClickEvent, _, _| this.find_step(-1)),
                ))
                .child(icon_button_with(
                    "find-next",
                    arrow(false),
                    theme,
                    cx.listener(|this, _: &ClickEvent, _, _| this.find_step(1)),
                ))
                .child(icon_button(
                    "close-find",
                    "icons/x.svg",
                    theme.ink_soft,
                    theme,
                    cx.listener(|this, _: &ClickEvent, window, cx| this.close_find(window, cx)),
                )),
        )
    }
}
