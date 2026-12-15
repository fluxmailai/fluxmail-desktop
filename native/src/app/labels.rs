//! Labels, as the Electron app shows them: a Labels section in the sidebar that opens a label's
//! conversations, an Apply label menu for the open conversation and the checked ones, and the open
//! conversation's labels under its subject, each of which removes itself when clicked.

use gpui::{
    ClickEvent, Context, FontWeight, IntoElement, Rgba, SharedString, Transformation, div,
    prelude::*, px, radians, svg,
};
use serde_json::json;

use super::{MailWindow, menu::MenuItem, nav_item};

impl MailWindow {
    /// The labels the Apply label menu offers, as Electron's `availableLabels` lists them: the
    /// folders with no role, once each, of the chosen account or of every account.
    pub(super) fn available_labels(&self) -> Vec<String> {
        let mut labels: Vec<String> = Vec::new();
        let folders = self
            .bootstrap
            .iter()
            .flat_map(|bootstrap| &bootstrap.folders)
            .filter(|folder| {
                folder.role.is_none()
                    && self
                        .account
                        .as_ref()
                        .is_none_or(|account| &folder.account_id == account)
            });
        for folder in folders {
            if !labels.contains(&folder.name) {
                labels.push(folder.name.clone());
            }
        }
        labels
    }

    pub(super) fn open_label(&mut self, label: String, cx: &mut Context<Self>) {
        if self.label.as_ref() == Some(&label) && self.query.is_none() {
            return;
        }
        log::debug!("opening label {label:?}");
        self.show_new_list(self.mailbox, Some(label), None, cx);
    }

    /// The Apply label menu, for the open conversation or the checked ones.
    pub(super) fn label_menu(&self, open: bool) -> Vec<MenuItem> {
        self.available_labels()
            .into_iter()
            .map(|label| {
                MenuItem::new(label.clone(), None, move |this, _, cx| {
                    let action = json!({ "type": "addLabels", "labels": [label] });
                    if open {
                        this.act_on_open(action, cx);
                    } else {
                        this.act_on_checked(action, cx);
                    }
                })
            })
            .collect()
    }

    /// The sidebar's Labels section, closed until its title is clicked and absent without labels.
    pub(super) fn render_sidebar_labels(&self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let theme = self.theme;
        let mut labels = self.available_labels();
        if labels.is_empty() {
            return Vec::new();
        }
        labels.sort();
        let toggle = div()
            .id("labels-toggle")
            .pt(px(19.))
            .pb(px(7.))
            .px(px(10.))
            .flex()
            .items_center()
            .justify_between()
            .text_size(px(9.))
            .font_weight(FontWeight::BOLD)
            .text_color(theme.muted_faint)
            .hover(|toggle| toggle.text_color(theme.ink_soft))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.labels_open = !this.labels_open;
                log::debug!("labels section open: {}", this.labels_open);
                cx.notify();
            }))
            .child("LABELS")
            .child(
                svg()
                    .path("icons/chevron-down.svg")
                    .size(px(13.))
                    .text_color(theme.muted_faint)
                    .when(!self.labels_open, |chevron| {
                        chevron.with_transformation(Transformation::rotate(radians(
                            -std::f32::consts::FRAC_PI_2,
                        )))
                    }),
            )
            .into_any_element();
        let mut section = vec![toggle];
        if self.labels_open {
            section.extend(labels.into_iter().map(|label| {
                let selected = self.query.is_none() && self.label.as_ref() == Some(&label);
                nav_item(
                    SharedString::from(format!("label-{label}")),
                    "icons/tag.svg",
                    label.clone().into(),
                    selected,
                    None,
                    theme,
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.open_label(label.clone(), cx)
                    }),
                )
                .into_any_element()
            }));
        }
        section
    }

    /// The open conversation's labels that get a chip: those its account still has.
    pub(super) fn chip_labels(&self) -> Vec<String> {
        let available = self.available_labels();
        self.open_target()
            .map(|target| target.labels)
            .unwrap_or_default()
            .into_iter()
            .filter(|label| available.contains(label))
            .collect()
    }

    /// Takes `label` off the open conversation, from its chip in the reading pane.
    pub(super) fn remove_chip_label(&mut self, label: String, cx: &mut Context<Self>) {
        // Only a label the page was given a chip for.
        if self.chip_labels().contains(&label) {
            self.act_on_open(json!({ "type": "removeLabels", "labels": [label] }), cx);
        }
    }

    /// The open conversation's labels under its subject, where clicking one removes it. The reader
    /// draws them itself, so these show only while a draft fills the pane.
    pub(super) fn render_label_chips(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let theme = self.theme;
        let labels = self.chip_labels();
        if labels.is_empty() {
            return None;
        }
        let border = Rgba {
            a: 0.1,
            ..theme.accent
        };
        Some(div().mt(px(9.)).flex().flex_wrap().gap(px(5.)).children(
            labels.into_iter().enumerate().map(|(index, label)| {
                div()
                    .id(("label-chip", index))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(8.))
                    .py(px(3.))
                    .rounded_full()
                    .border_1()
                    .border_color(border)
                    .bg(theme.accent_faint)
                    .text_color(theme.accent_deep)
                    .text_size(px(9.))
                    .font_weight(FontWeight(560.))
                    .hover(|chip| {
                        chip.border_color(Rgba {
                            a: 0.4,
                            ..theme.accent
                        })
                    })
                    .child(label.clone())
                    .child(
                        svg()
                            .path("icons/x.svg")
                            .size(px(11.))
                            .text_color(theme.accent_deep),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.act_on_open(json!({ "type": "removeLabels", "labels": [label] }), cx)
                    }))
            }),
        ))
    }
}
