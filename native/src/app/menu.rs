//! A popup menu under a button, such as More actions in the selection header, styled like the
//! Electron renderer's `MenuButton`. A click outside or Escape closes it.

use std::rc::Rc;

use gpui::{
    Anchor, Context, IntoElement, MouseButton, Pixels, Point, SharedString, Window, actions,
    anchored, deferred, div, point, prelude::*, px, svg,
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
}

pub(super) struct MenuItem {
    label: SharedString,
    icon: Option<&'static str>,
    select: Select,
}

impl MenuItem {
    pub fn new(
        label: impl Into<SharedString>,
        icon: Option<&'static str>,
        select: impl Fn(&mut MailWindow, &mut Window, &mut Context<MailWindow>) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            icon,
            select: Rc::new(select),
        }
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
        });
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

    pub(super) fn render_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let menu = self.menu.as_ref()?;
        let theme = self.theme;
        let items = menu
            .items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let select = item.select.clone();
                div()
                    .id(("menu-item", index))
                    .h(px(31.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(7.))
                    .px(px(8.))
                    .text_size(px(11.))
                    .text_color(theme.ink_soft)
                    .cursor_pointer()
                    .hover(|row| row.bg(theme.field_strong).text_color(theme.ink))
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.menu = None;
                        select(this, window, cx);
                        cx.notify();
                    }))
                    .children(item.icon.map(|icon| {
                        svg()
                            .path(icon)
                            .size(px(15.))
                            .flex_none()
                            .text_color(theme.muted)
                    }))
                    .child(div().min_w_0().truncate().child(item.label.clone()))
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
                    .id("menu")
                    .occlude()
                    .min_w(px(174.))
                    // Electron's menus grow with their items. A long label list scrolls here
                    // instead, as Electron's context submenus do, so it stays on screen.
                    .max_h(px(360.))
                    .overflow_y_scroll()
                    .border_1()
                    .border_color(theme.hairline)
                    .rounded(px(10.))
                    .p(px(4.))
                    .bg(theme.paper)
                    .shadow_lg()
                    .children(items),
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
