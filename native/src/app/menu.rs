//! A popup menu under a button, such as More actions in the selection header, styled like the
//! Electron renderer's `MenuButton`, or at the pointer, like its `ContextMenu`. A click outside or
//! Escape closes it.

use std::rc::Rc;

use gpui::{
    Anchor, Context, FontWeight, IntoElement, MouseButton, Pixels, Point, ScrollHandle,
    SharedString, Window, actions, anchored, deferred, div, point, prelude::*, px, svg,
};

use super::MailWindow;

actions!(menu, [CloseMenu]);

/// Added to the window's key context while a menu is open, so Escape closes it.
pub const KEY_CONTEXT: &str = "Menu";

type Select = Rc<dyn Fn(&mut MailWindow, &mut Window, &mut Context<MailWindow>)>;

pub(super) struct Menu {
    position: Point<Pixels>,
    align_right: bool,
    items: Vec<MenuItem>,
    /// The conversation a right-click opened the menu on, which its row shows while it is open.
    row: Option<String>,
    /// The width of a menu as wide as the button that opened it, such as the account picker's.
    width: Option<Pixels>,
    /// The control that opened the menu, which looks pressed while it is open.
    pub(super) opener: Option<&'static str>,
    scroll: ScrollHandle,
}

/// An entry that runs `select`, or without one, a heading or, with no label either, a separator.
pub(super) struct MenuItem {
    label: SharedString,
    icon: Option<&'static str>,
    select: Option<Select>,
    shortcut: Option<&'static str>,
    danger: bool,
    checked: bool,
}

impl MenuItem {
    pub fn new(
        label: impl Into<SharedString>,
        icon: Option<&'static str>,
        select: impl Fn(&mut MailWindow, &mut Window, &mut Context<MailWindow>) + 'static,
    ) -> Self {
        Self {
            icon,
            select: Some(Rc::new(select)),
            ..Self::heading(label)
        }
    }

    pub fn heading(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            select: None,
            shortcut: None,
            danger: false,
            checked: false,
        }
    }

    pub fn separator() -> Self {
        Self::heading("")
    }

    /// The key that does the same, shown at the end of the entry.
    pub fn shortcut(mut self, shortcut: &'static str) -> Self {
        self.shortcut = Some(shortcut);
        self
    }

    pub fn danger(mut self, danger: bool) -> Self {
        self.danger = danger;
        self
    }

    /// Shows a check mark at the end of the entry, as on a label the conversations have.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }
}

impl MailWindow {
    /// Opens a menu under the pointer, which is on the button that opens it. A right-aligned menu
    /// ends at the pointer, as Electron's does for a button at the end of a row.
    pub(super) fn open_menu(
        &mut self,
        items: Vec<MenuItem>,
        align_right: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let mouse = window.mouse_position();
        log::debug!("menu opened with {} items", items.len());
        self.menu = Some(Menu {
            position: point(mouse.x, mouse.y + px(20.)),
            align_right,
            items,
            row: None,
            width: None,
            opener: None,
            scroll: ScrollHandle::new(),
        });
        cx.notify();
    }

    /// Opens a menu whose top left corner is at `position`, `width` wide, under the control
    /// `opener`, as Electron's account menu opens under the account picker at its width.
    pub(super) fn open_menu_under(
        &mut self,
        items: Vec<MenuItem>,
        position: Point<Pixels>,
        width: Pixels,
        opener: &'static str,
        cx: &mut Context<Self>,
    ) {
        log::debug!("menu opened with {} items", items.len());
        self.menu = Some(Menu {
            position,
            align_right: false,
            items,
            row: None,
            width: Some(width),
            opener: Some(opener),
            scroll: ScrollHandle::new(),
        });
        cx.notify();
    }

    /// Opens a menu at `position`, as a right-click does, for the conversation `row` if it has one.
    pub(super) fn open_context_menu(
        &mut self,
        items: Vec<MenuItem>,
        position: Point<Pixels>,
        row: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.menu = Some(Menu {
            position,
            align_right: false,
            items,
            row,
            width: None,
            opener: None,
            scroll: ScrollHandle::new(),
        });
        cx.notify();
    }

    /// The conversation the open menu was opened on with a right-click.
    pub(super) fn menu_row(&self) -> Option<&str> {
        self.menu.as_ref()?.row.as_deref()
    }

    /// The open menu's entries, for demos: `-` for a separator, `# ` before a heading, `✓ ` after a
    /// checked entry and `!` after a dangerous one.
    pub(super) fn describe_menu(&self) -> Option<String> {
        let menu = self.menu.as_ref()?;
        let entries: Vec<String> = menu
            .items
            .iter()
            .map(|item| match (&item.select, item.label.is_empty()) {
                (None, true) => "-".to_string(),
                (None, false) => format!("# {}", item.label),
                (Some(_), _) => format!(
                    "{}{}{}",
                    item.label,
                    if item.checked { " ✓" } else { "" },
                    if item.danger { " !" } else { "" }
                ),
            })
            .collect();
        Some(entries.join(" | "))
    }

    /// Selects the open menu's entry labelled `label`, as clicking it does.
    pub(super) fn pick_menu_item(
        &mut self,
        label: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(select) = self.menu.as_ref().and_then(|menu| {
            menu.items
                .iter()
                .find(|item| item.label == label)
                .and_then(|item| item.select.clone())
        }) else {
            return false;
        };
        self.choose(select, window, cx);
        true
    }

    /// Closes the menu and runs the chosen entry, which may open another menu in its place.
    fn choose(&mut self, select: Select, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        select(self, window, cx);
        cx.notify();
    }

    pub(super) fn close_menu(&mut self, _: &CloseMenu, _: &mut Window, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            log::debug!("menu closed");
            cx.notify();
        }
    }

    pub(super) fn menu_open(&self) -> bool {
        self.menu.is_some()
    }

    pub(super) fn render_menu(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let menu = self.menu.as_ref()?;
        let theme = self.theme;
        let items = menu
            .items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let Some(select) = item.select.clone() else {
                    if item.label.is_empty() {
                        return div()
                            .id(("menu-item", index))
                            .h(px(1.))
                            .mx(px(4.))
                            .my(px(4.))
                            .bg(theme.hairline);
                    }
                    return div()
                        .id(("menu-item", index))
                        .h(px(26.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.muted)
                        .child(item.label.clone());
                };
                let danger = item.danger;
                let color = if danger { theme.danger } else { theme.ink_soft };
                div()
                    .id(("menu-item", index))
                    .h(px(31.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(7.))
                    .px(px(8.))
                    .text_size(px(11.))
                    .text_color(color)
                    .hover(move |row| {
                        row.bg(theme.field_strong).text_color(if danger {
                            color
                        } else {
                            theme.ink
                        })
                    })
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.choose(select.clone(), window, cx);
                    }))
                    .children(item.icon.map(|icon| {
                        svg()
                            .path(icon)
                            .size(px(15.))
                            .flex_none()
                            .text_color(if danger { color } else { theme.muted })
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(item.label.clone()),
                    )
                    .when(item.checked, |entry| {
                        entry.child(
                            svg()
                                .path("icons/check.svg")
                                .size(px(14.))
                                .flex_none()
                                .text_color(theme.ink),
                        )
                    })
                    .children(item.shortcut.map(|shortcut| {
                        div()
                            .flex_none()
                            .pl(px(12.))
                            .text_color(theme.muted)
                            .child(shortcut)
                    }))
            })
            .collect::<Vec<_>>();
        let backdrop = div()
            .id("menu-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.prevent_default();
                    this.close_menu(&CloseMenu, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| this.close_menu(&CloseMenu, window, cx)),
            );
        let panel = anchored()
            .position(menu.position)
            .anchor(if menu.align_right {
                Anchor::TopRight
            } else {
                Anchor::TopLeft
            })
            .snap_to_window_with_margin(px(8.))
            .child(
                div()
                    .occlude()
                    .min_w(px(174.))
                    .when_some(menu.width, |panel, width| panel.w(width))
                    .border_1()
                    .border_color(theme.hairline)
                    .rounded(px(10.))
                    // Above and below the scrolling part, so the scrollbar clears the corners.
                    .py(px(4.))
                    .bg(theme.paper)
                    .shadow_lg()
                    .child(super::scrollbar::with_scrollbar(
                        "menu-scrollbar",
                        div()
                            .id("menu")
                            // Electron's menus grow with their items. A long label list scrolls
                            // here instead, as Electron's context submenus do, so it stays on
                            // screen.
                            .max_h(px(352.))
                            .overflow_y_scroll()
                            .track_scroll(&menu.scroll)
                            .px(px(4.))
                            .children(items),
                        &menu.scroll,
                        theme.muted,
                        window,
                        cx,
                    )),
            );
        // Over the whole window, without a hitbox of its own.
        Some(
            div()
                .absolute()
                .inset_0()
                .child(deferred(backdrop).with_priority(1))
                .child(deferred(panel).with_priority(2)),
        )
    }
}
