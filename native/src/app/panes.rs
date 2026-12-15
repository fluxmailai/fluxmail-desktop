//! The sidebar's and the conversation list's widths, which their right edges drag, and whether
//! each is hidden. `[` and `]` hide and show them, as do the buttons in the titlebars. The layout
//! saves to `pane-layout.json` in the profile, so the window opens the way it was left.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use gpui::{
    AnyElement, Context, CursorStyle, DispatchPhase, Focusable as _, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Rgba, Window, actions, canvas, div, prelude::*,
    px,
};
use serde::{Deserialize, Serialize};

use super::{Compose, MailWindow, icon_button, tooltip::Tooltip};

actions!(fluxmail, [ToggleSidebar, ToggleConversationList]);

/// How wide a pane may be dragged, and how wide it starts.
#[derive(Clone, Copy, Debug)]
pub(super) struct Range {
    pub default: f32,
    pub min: f32,
    pub max: f32,
}

/// The Electron app's limits for each pane.
pub(super) const SIDEBAR: Range = Range {
    default: 228.,
    min: 188.,
    max: 320.,
};
pub(super) const LIST: Range = Range {
    default: 410.,
    min: 330.,
    max: 560.,
};
/// The reading pane keeps at least this much of the window. With the window at its narrowest,
/// 900 points, both panes still fit at their narrowest beside it.
const READER_MIN: f32 = 360.;
/// How far left of the traffic lights' right edge a titlebar's controls start, for a pane that
/// is leftmost in the window because the panes left of it are hidden.
pub(super) const TRAFFIC_LIGHTS_INSET: f32 = 78.;
/// How far a drag goes past a pane's narrowest width before it hides the pane.
const COLLAPSE_PAST: f32 = 60.;
/// How far each handle reaches left and right of a pane's right edge, in points. It stays off the
/// pane's scrollbar thumb, which ends one point inside the edge, behind the pane's border.
const HANDLE: (f32, f32) = (1., 4.);
/// How far the reader's web view sits right of the list, leaving the list's handle a strip the
/// web view doesn't take presses from. The web view's background is the pane's, so it doesn't show.
pub(super) const READER_INSET: f32 = HANDLE.1;
const FILE_NAME: &str = "pane-layout.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pane {
    Sidebar,
    List,
}

impl Pane {
    fn range(self) -> Range {
        match self {
            Pane::Sidebar => SIDEBAR,
            Pane::List => LIST,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PaneLayout {
    pub sidebar_width: f32,
    pub list_width: f32,
    pub sidebar_collapsed: bool,
    pub list_collapsed: bool,
}

impl Default for PaneLayout {
    fn default() -> Self {
        Self {
            sidebar_width: SIDEBAR.default,
            list_width: LIST.default,
            sidebar_collapsed: false,
            list_collapsed: false,
        }
    }
}

/// The layout the window opens with, and the file it saves to.
pub struct Panes {
    pub layout: PaneLayout,
    pub file: Option<Arc<LayoutFile>>,
}

impl Panes {
    /// The layout saved in the profile at `user_data_dir`.
    pub fn load(user_data_dir: &Path) -> Self {
        Self {
            layout: PaneLayout::load(user_data_dir),
            file: Some(Arc::new(LayoutFile {
                path: PaneLayout::path(user_data_dir),
                latest: AtomicU64::new(0),
                writing: Mutex::new(()),
            })),
        }
    }
}

/// `pane-layout.json`, written off the main thread one save at a time.
pub struct LayoutFile {
    path: PathBuf,
    /// The number of the last save asked for. An older save that hasn't written yet skips its
    /// write, so the file always ends with the last layout.
    latest: AtomicU64,
    writing: Mutex<()>,
}

impl LayoutFile {
    fn write(&self, number: u64, layout: PaneLayout) {
        let _writing = self
            .writing
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if self.latest.load(Ordering::SeqCst) != number {
            return;
        }
        let write = || -> std::io::Result<()> {
            let text = serde_json::to_string(&layout).map_err(std::io::Error::other)?;
            let temporary = self
                .path
                .with_extension(format!("json.{}.tmp", std::process::id()));
            std::fs::write(&temporary, format!("{text}\n"))?;
            std::fs::rename(&temporary, &self.path)
        };
        if let Err(error) = write() {
            log::warn!("could not save {}: {error}", self.path.display());
        }
    }
}

/// What each pane takes of the window this frame: None while it's hidden.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Widths {
    pub sidebar: Option<f32>,
    pub list: Option<f32>,
}

impl Widths {
    /// Where the list's right edge, and the reading pane, start.
    pub fn reader_left(&self) -> f32 {
        self.sidebar.unwrap_or(0.) + self.list.unwrap_or(0.)
    }
}

impl PaneLayout {
    /// The saved layout in the profile, or the default one when there is none or it can't be
    /// read.
    pub fn load(user_data_dir: &Path) -> Self {
        let path = user_data_dir.join(FILE_NAME);
        let layout = match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str::<PaneLayout>(&text).unwrap_or_else(|error| {
                log::warn!("ignored {}: {error}", path.display());
                PaneLayout::default()
            }),
            Err(error) => {
                if error.kind() != std::io::ErrorKind::NotFound {
                    log::warn!("could not read {}: {error}", path.display());
                }
                PaneLayout::default()
            }
        };
        layout.sanitized()
    }

    pub fn path(user_data_dir: &Path) -> PathBuf {
        user_data_dir.join(FILE_NAME)
    }

    /// The layout with widths inside their ranges, as a file edited by hand might not have.
    fn sanitized(self) -> Self {
        let fit = |width: f32, range: Range| {
            if width.is_finite() {
                width.clamp(range.min, range.max)
            } else {
                range.default
            }
        };
        Self {
            sidebar_width: fit(self.sidebar_width, SIDEBAR),
            list_width: fit(self.list_width, LIST),
            ..self
        }
    }

    fn width(&self, pane: Pane) -> f32 {
        match pane {
            Pane::Sidebar => self.sidebar_width,
            Pane::List => self.list_width,
        }
    }

    fn set_width(&mut self, pane: Pane, width: f32) {
        match pane {
            Pane::Sidebar => self.sidebar_width = width,
            Pane::List => self.list_width = width,
        }
    }

    pub(super) fn collapsed(&self, pane: Pane) -> bool {
        match pane {
            Pane::Sidebar => self.sidebar_collapsed,
            Pane::List => self.list_collapsed,
        }
    }

    fn set_collapsed(&mut self, pane: Pane, collapsed: bool) {
        match pane {
            Pane::Sidebar => self.sidebar_collapsed = collapsed,
            Pane::List => self.list_collapsed = collapsed,
        }
    }

    /// The panes' widths in a window this wide. When the window is too narrow for both at their
    /// saved widths and the reading pane, the list gives way first, then the sidebar, down to
    /// their narrowest. The saved widths stay, so a wider window shows them again.
    pub(super) fn widths(&self, window_width: f32) -> Widths {
        let mut sidebar = (!self.sidebar_collapsed).then_some(self.sidebar_width);
        let mut list = (!self.list_collapsed).then_some(self.list_width);
        let mut excess =
            sidebar.unwrap_or(0.) + list.unwrap_or(0.) - (window_width - READER_MIN).max(0.);
        for (width, range) in [(&mut list, LIST), (&mut sidebar, SIDEBAR)] {
            if let Some(width) = width
                && excess > 0.
            {
                let give = excess.min(*width - range.min).max(0.);
                *width -= give;
                excess -= give;
            }
        }
        Widths { sidebar, list }
    }

    /// The room a pane has in a window this wide: what the reading pane and the other pane leave.
    /// The list gives way before the sidebar, so the sidebar's room counts the list at its
    /// narrowest, and a narrow window still lets the sidebar widen by narrowing the list.
    fn room(&self, pane: Pane, window_width: f32) -> f32 {
        let other = match pane {
            Pane::Sidebar => (!self.list_collapsed).then_some(LIST.min),
            Pane::List => self.widths(window_width).sidebar,
        };
        window_width - READER_MIN - other.unwrap_or(0.)
    }
}

/// The new width for a pane `start_width` wide whose edge was dragged `moved` points, with `room`
/// points for it in the window. None when the drag goes far enough past its narrowest to hide it.
pub(super) fn dragged_width(pane: Pane, start_width: f32, moved: f32, room: f32) -> Option<f32> {
    let range = pane.range();
    let wanted = start_width + moved;
    if wanted < range.min - COLLAPSE_PAST {
        return None;
    }
    Some(wanted.clamp(range.min, range.max.min(room).max(range.min)))
}

/// A drag of a pane's edge.
#[derive(Clone, Copy, Debug)]
pub(super) struct PaneDrag {
    pane: Pane,
    start_x: f32,
    /// The width on screen when the drag started, which a narrow window can make less than the
    /// saved one.
    start_width: f32,
    /// The saved width when the drag started, kept if the drag hides the pane.
    saved_width: f32,
}

impl MailWindow {
    pub(super) fn toggle_sidebar(
        &mut self,
        _: &ToggleSidebar,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_pane_collapsed(Pane::Sidebar, !self.panes.sidebar_collapsed, window, cx);
    }

    pub(super) fn toggle_list(
        &mut self,
        _: &ToggleConversationList,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_pane_collapsed(Pane::List, !self.panes.list_collapsed, window, cx);
    }

    /// Shows the conversation list if it's hidden, as opening a mailbox or the search field does.
    pub(super) fn show_list(&mut self, cx: &mut Context<Self>) {
        if self.panes.list_collapsed {
            self.panes.list_collapsed = false;
            self.save_panes(cx);
            cx.notify();
        }
    }

    pub(super) fn set_pane_collapsed(
        &mut self,
        pane: Pane,
        collapsed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.panes.collapsed(pane) == collapsed {
            return;
        }
        self.panes.set_collapsed(pane, collapsed);
        if collapsed && pane == Pane::List {
            // Keys would go on typing into the search field out of sight, and `e` or `#` would
            // act on checked rows out of sight instead of the open conversation.
            if self.search.focus_handle(cx).is_focused(window) {
                window.focus(&self.focus, cx);
            }
            self.checked.clear();
        }
        self.save_panes(cx);
        cx.notify();
    }

    /// Writes the layout to the profile, off the main thread.
    fn save_panes(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.panes_file.clone() else {
            return;
        };
        let layout = self.panes;
        let number = file.latest.fetch_add(1, Ordering::SeqCst) + 1;
        cx.background_spawn(async move { file.write(number, layout) })
            .detach();
    }

    fn start_pane_drag(
        &mut self,
        pane: Pane,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Keep the press from the titlebar strip, which would move the window.
        window.prevent_default();
        cx.stop_propagation();
        if event.click_count == 2 {
            // A double click puts the pane back to its first width, as in Finder's columns.
            self.panes.set_width(pane, pane.range().default);
            self.pane_drag = None;
            self.save_panes(cx);
        } else {
            let widths = self.panes.widths(f32::from(window.viewport_size().width));
            let start_width = match pane {
                Pane::Sidebar => widths.sidebar,
                Pane::List => widths.list,
            }
            .unwrap_or(self.panes.width(pane));
            self.pane_drag = Some(PaneDrag {
                pane,
                start_x: f32::from(event.position.x),
                start_width,
                saved_width: self.panes.width(pane),
            });
        }
        cx.notify();
    }

    fn drag_pane(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.pane_drag else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            // The button went up where no release reached the window.
            self.end_pane_drag(cx);
            return;
        }
        let room = self
            .panes
            .room(drag.pane, f32::from(window.viewport_size().width));
        let moved = f32::from(event.position.x) - drag.start_x;
        if moved == 0. {
            // A press that hasn't moved keeps the saved width, which a narrow window may show
            // narrower.
            return;
        }
        match dragged_width(drag.pane, drag.start_width, moved, room) {
            Some(width) => {
                if width != self.panes.width(drag.pane) {
                    self.panes.set_width(drag.pane, width);
                    cx.notify();
                }
            }
            None => {
                // Dragged well past its narrowest: hide it, as a macOS split view does, and keep
                // the width it had for when it shows again.
                self.panes.set_width(drag.pane, drag.saved_width);
                self.pane_drag = None;
                self.set_pane_collapsed(drag.pane, true, window, cx);
            }
        }
    }

    fn end_pane_drag(&mut self, cx: &mut Context<Self>) {
        if self.pane_drag.take().is_some() {
            self.save_panes(cx);
            cx.notify();
        }
    }

    /// The button that hides or shows a pane, with a tooltip naming what it does and its key.
    pub(super) fn pane_toggle(&self, pane: Pane, cx: &mut Context<Self>) -> impl IntoElement {
        let hidden = self.panes.collapsed(pane);
        let (id, icon, label, shortcut) = match (pane, hidden) {
            (Pane::Sidebar, false) => ("hide-sidebar", "icons/panel-left.svg", "Hide sidebar", "["),
            (Pane::Sidebar, true) => ("show-sidebar", "icons/panel-left.svg", "Show sidebar", "["),
            (Pane::List, false) => ("hide-list", "icons/list.svg", "Hide conversation list", "]"),
            (Pane::List, true) => ("show-list", "icons/list.svg", "Show conversation list", "]"),
        };
        icon_button(
            id,
            icon,
            self.theme.ink_soft,
            self.theme,
            cx.listener(move |this, _, window, cx| {
                this.set_pane_collapsed(pane, !hidden, window, cx)
            }),
        )
        .tooltip(Tooltip::build(label, Some(shortcut)))
    }

    /// Show sidebar and Compose, which stand in for the hidden sidebar's titlebar in the leftmost
    /// pane's.
    pub(super) fn sidebar_buttons(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex_none()
            .h(px(32.))
            .flex()
            .items_center()
            .gap(px(2.))
            .child(self.pane_toggle(Pane::Sidebar, cx))
            .child(
                icon_button(
                    "compose",
                    "icons/pencil.svg",
                    self.theme.ink_soft,
                    self.theme,
                    cx.listener(|this, _, window, cx| this.open_compose(&Compose, window, cx)),
                )
                .tooltip(Tooltip::build("Compose", Some("C"))),
            )
    }

    /// The handles on the panes' right edges, placed over the window by the panes' widths.
    pub(super) fn render_pane_handles(
        &self,
        widths: Widths,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let line = Rgba {
            a: 0.42,
            ..self.theme.muted
        };
        let dragging = self.pane_drag.map(|drag| drag.pane);
        let mut handles = Vec::new();
        if let Some(sidebar) = widths.sidebar {
            handles.push(pane_handle(
                Pane::Sidebar,
                sidebar,
                HANDLE,
                line,
                dragging,
                cx,
            ));
        }
        if widths.list.is_some() {
            handles.push(pane_handle(
                Pane::List,
                widths.reader_left(),
                HANDLE,
                line,
                dragging,
                cx,
            ));
        }
        handles
    }

    /// While a pane's edge is dragged: a layer over the window that keeps the resize pointer
    /// wherever the pointer goes and hears the moves and the release.
    pub(super) fn render_pane_drag(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        self.pane_drag?;
        let entity = cx.entity().downgrade();
        Some(
            div()
                .id("pane-drag")
                .absolute()
                .inset_0()
                .occlude()
                .cursor(CursorStyle::ResizeColumn)
                .child(
                    canvas(
                        |_, _, _| {},
                        move |_, _, window, _| {
                            window.on_mouse_event({
                                let entity = entity.clone();
                                move |event: &MouseMoveEvent, phase, window, cx| {
                                    if phase != DispatchPhase::Capture {
                                        return;
                                    }
                                    entity
                                        .update(cx, |this, cx| this.drag_pane(event, window, cx))
                                        .ok();
                                    cx.stop_propagation();
                                }
                            });
                            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                                if phase == DispatchPhase::Capture {
                                    entity.update(cx, |this, cx| this.end_pane_drag(cx)).ok();
                                }
                            });
                        },
                    )
                    .size_full(),
                ),
        )
    }
}

/// The handle on a pane's right edge, at `edge` points from the window's left. `reach` is how far
/// it reaches left and right of the edge. The pane's border darkens while the pointer is over it.
fn pane_handle(
    pane: Pane,
    edge: f32,
    reach: (f32, f32),
    line: Rgba,
    dragging: Option<Pane>,
    cx: &mut Context<MailWindow>,
) -> AnyElement {
    let (id, group) = match pane {
        Pane::Sidebar => ("sidebar-resize", "sidebar-resize"),
        Pane::List => ("list-resize", "list-resize"),
    };
    let (left, right) = reach;
    div()
        .id(id)
        .group(group)
        .absolute()
        .top_0()
        .bottom_0()
        .left(px(edge - left))
        .w(px(left + right))
        .cursor(CursorStyle::ResizeColumn)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                this.start_pane_drag(pane, event, window, cx)
            }),
        )
        // A release in the same frame as the press comes before the drag layer is drawn.
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _: &MouseUpEvent, _, cx| this.end_pane_drag(cx)),
        )
        .child(
            // Over the pane's 1-point border, the last point of its width.
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(left - 1.))
                .w(px(1.))
                .when(dragging == Some(pane), |line_div| line_div.bg(line))
                .group_hover(group, |style| style.bg(line)),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_saved_widths_in_a_wide_window() {
        let layout = PaneLayout {
            sidebar_width: 300.,
            list_width: 500.,
            ..PaneLayout::default()
        };
        assert_eq!(
            layout.widths(1440.),
            Widths {
                sidebar: Some(300.),
                list: Some(500.)
            }
        );
    }

    #[test]
    fn narrows_the_list_then_the_sidebar_in_a_narrow_window() {
        let layout = PaneLayout {
            sidebar_width: 320.,
            list_width: 560.,
            ..PaneLayout::default()
        };
        // 1000 - 360 leaves 640: the list gives up 230 to reach 330, and the sidebar 10 more.
        assert_eq!(
            layout.widths(1000.),
            Widths {
                sidebar: Some(310.),
                list: Some(330.)
            }
        );
        // At the narrowest window the list is at its narrowest, and the reader keeps its room.
        let widths = layout.widths(900.);
        assert_eq!(
            widths,
            Widths {
                sidebar: Some(210.),
                list: Some(330.)
            }
        );
        assert!(900. - widths.reader_left() >= READER_MIN);
    }

    #[test]
    fn hidden_panes_take_no_room() {
        let layout = PaneLayout {
            sidebar_collapsed: true,
            list_width: 560.,
            ..PaneLayout::default()
        };
        let widths = layout.widths(1000.);
        assert_eq!(
            widths,
            Widths {
                sidebar: None,
                list: Some(560.)
            }
        );
        assert_eq!(widths.reader_left(), 560.);
    }

    #[test]
    fn drags_within_the_range_and_the_room() {
        assert_eq!(dragged_width(Pane::Sidebar, 228., 40., 1000.), Some(268.));
        assert_eq!(dragged_width(Pane::Sidebar, 228., 400., 1000.), Some(320.));
        assert_eq!(dragged_width(Pane::Sidebar, 228., -60., 1000.), Some(188.));
        // The reading pane's room caps the list before its own limit does.
        assert_eq!(dragged_width(Pane::List, 410., 200., 450.), Some(450.));
        // With less room than its narrowest, the pane keeps its narrowest.
        assert_eq!(dragged_width(Pane::List, 410., 200., 300.), Some(330.));
    }

    #[test]
    fn lets_the_sidebar_widen_in_a_narrow_window() {
        // 1000 - 360 leaves 640. The list, saved at 560, shows at 412 beside a 228 sidebar.
        let mut layout = PaneLayout {
            list_width: 560.,
            ..PaneLayout::default()
        };
        // Narrowing the sidebar widens the list, but the sidebar can still widen again, up to
        // what the list leaves at its narrowest.
        layout.sidebar_width = 200.;
        assert_eq!(layout.room(Pane::Sidebar, 1000.), 310.);
        assert_eq!(
            dragged_width(Pane::Sidebar, 200., 100., layout.room(Pane::Sidebar, 1000.)),
            Some(300.)
        );
        layout.sidebar_width = 300.;
        assert_eq!(
            layout.widths(1000.),
            Widths {
                sidebar: Some(300.),
                list: Some(340.)
            }
        );
        // With the list hidden, the sidebar has the room up to its own limit.
        layout.list_collapsed = true;
        assert_eq!(layout.room(Pane::Sidebar, 1000.), 640.);
    }

    #[test]
    fn hides_a_pane_dragged_well_past_its_narrowest() {
        assert_eq!(dragged_width(Pane::Sidebar, 228., -100., 1000.), Some(188.));
        assert_eq!(dragged_width(Pane::Sidebar, 228., -101., 1000.), None);
        assert_eq!(dragged_width(Pane::List, 410., -141., 1000.), None);
    }

    #[test]
    fn reads_a_saved_layout_and_mends_a_bad_one() {
        let directory = std::env::temp_dir().join(format!("fluxmail-panes-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = PaneLayout::path(&directory);
        assert_eq!(PaneLayout::load(&directory), PaneLayout::default());

        std::fs::write(
            &path,
            r#"{"sidebarWidth":250,"listWidth":480,"sidebarCollapsed":true,"listCollapsed":false}"#,
        )
        .unwrap();
        assert_eq!(
            PaneLayout::load(&directory),
            PaneLayout {
                sidebar_width: 250.,
                list_width: 480.,
                sidebar_collapsed: true,
                list_collapsed: false,
            }
        );

        // Out of range widths come back inside it, and missing fields take their defaults.
        std::fs::write(&path, r#"{"sidebarWidth":9000,"listWidth":-4}"#).unwrap();
        assert_eq!(
            PaneLayout::load(&directory),
            PaneLayout {
                sidebar_width: 320.,
                list_width: 330.,
                ..PaneLayout::default()
            }
        );

        std::fs::write(&path, "not json").unwrap();
        assert_eq!(PaneLayout::load(&directory), PaneLayout::default());
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
