//! Update status, as the Electron app shows it: an Updates row in Settings' About section, and in
//! the sidebar, Downloading update while a new version downloads and Restart to update once it
//! is ready. The sidecar runs the Electron app's updater, and Restart to update asks it to
//! install the update once the drafts are saved.

use gpui::{ClickEvent, Context, FontWeight, IntoElement, div, prelude::*, px};
use serde::Deserialize;
use serde_json::Value;

use super::{MailWindow, sync::spinning_icon};

/// `UpdateStatus` in `src/shared/contracts.ts`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(tag = "state", rename_all = "camelCase")]
pub(super) enum UpdateStatus {
    Unavailable {
        reason: String,
    },
    #[default]
    Idle,
    Checking,
    Current,
    Downloading,
    Ready {
        #[serde(default)]
        version: Option<String>,
    },
    Failed {
        stage: String,
    },
    /// A newer version needs a newer macOS than this Mac runs, so it wasn't downloaded.
    Unsupported {
        version: String,
        #[serde(rename = "minimumSystemVersion")]
        minimum_system_version: String,
    },
}

impl UpdateStatus {
    /// `updateStatusMessage` in `SettingsDialog.tsx`.
    pub fn message(&self) -> String {
        match self {
            Self::Unavailable { reason } if reason == "location" => {
                "Move Fluxmail to your Applications folder to get updates.".into()
            }
            Self::Unavailable { .. } => "Development builds can't install updates.".into(),
            Self::Idle => "Fluxmail checks for updates in the background.".into(),
            Self::Checking => "Checking for a new version.".into(),
            Self::Current => "You have the latest version.".into(),
            Self::Downloading => "Downloading a new version.".into(),
            Self::Ready {
                version: Some(version),
            } => format!("Version {version} is ready. Restart Fluxmail to install it."),
            Self::Ready { version: None } => {
                "A new version is ready. Restart Fluxmail to install it.".into()
            }
            Self::Failed { stage } if stage == "download" => {
                "Fluxmail couldn't download the update. Try again later.".into()
            }
            Self::Failed { .. } => {
                "Fluxmail couldn't check for updates. Check your internet connection and try again."
                    .into()
            }
            Self::Unsupported {
                version,
                minimum_system_version,
            } => format!(
                "Version {version} needs macOS {minimum_system_version} or later. Update macOS to install it."
            ),
        }
    }

    /// Whether a downloaded update waits for Restart to update.
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready { .. })
    }

    /// The label of the Settings button while a check or download runs.
    pub fn busy_label(&self) -> Option<&'static str> {
        match self {
            Self::Checking => Some("Checking..."),
            Self::Downloading => Some("Downloading..."),
            _ => None,
        }
    }
}

impl MailWindow {
    pub(super) fn load_update_status(&mut self, cx: &mut Context<Self>) {
        let request = self
            .bridge
            .request::<UpdateStatus>("fluxmail:system:update-status", Value::Null);
        cx.spawn(async move |this, cx| {
            let Ok(status) = request.await else {
                return;
            };
            this.update(cx, |this, cx| this.set_update_status(status, cx))
                .ok();
        })
        .detach();
    }

    pub(super) fn set_update_status(&mut self, status: UpdateStatus, cx: &mut Context<Self>) {
        log::debug!("update status: {status:?}");
        self.update_status = status;
        cx.notify();
    }

    /// Check for updates, in Settings. A request that fails reports a failed check.
    pub(super) fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        let request = self
            .bridge
            .request::<UpdateStatus>("fluxmail:system:check-for-updates", Value::Null);
        cx.spawn(async move |this, cx| {
            let status = request.await.unwrap_or(UpdateStatus::Failed {
                stage: "check".into(),
            });
            this.update(cx, |this, cx| this.set_update_status(status, cx))
                .ok();
        })
        .detach();
    }

    /// Restart to update: saves the drafts, as quitting does, then installs and quits.
    pub(super) fn install_update(&mut self, cx: &mut Context<Self>) {
        if !self.update_status.is_ready() {
            return;
        }
        self.save_before_leaving(
            Box::new(|this, cx| {
                log::debug!("installing the update");
                let request = this
                    .bridge
                    .request::<Value>("fluxmail:system:install-update", Value::Null);
                cx.spawn(async move |this, cx| {
                    if let Err(error) = request.await {
                        log::warn!("the update didn't install: {error:#}");
                        this.update(cx, |this, cx| {
                            this.show_toast(
                                "Fluxmail couldn't install the update.".into(),
                                None,
                                cx,
                            )
                        })
                        .ok();
                        return;
                    }
                    cx.update(crate::termination::leave);
                })
                .detach();
            }),
            cx,
        );
    }

    /// The sidebar's update button or download progress, beside Settings.
    pub(super) fn render_sidebar_update(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let theme = self.theme;
        let ready = self.update_status.is_ready();
        if !ready && self.update_status != UpdateStatus::Downloading {
            return None;
        }
        let pill = div()
            .id("sidebar-update")
            .h(px(31.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(7.))
            .px(px(10.))
            .rounded(px(8.))
            .bg(theme.accent_faint)
            .text_color(theme.accent)
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .child(spinning_icon(
                "sidebar-update-spin",
                "icons/refresh-cw.svg",
                14.,
                theme.accent,
                !ready,
            ));
        Some(if ready {
            pill.hover(|pill| pill.text_color(theme.accent_deep))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.install_update(cx)))
                .child("Restart to update")
        } else {
            pill.child("Downloading update")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_and_describes_each_status_as_electron_does() {
        let status = |value| serde_json::from_value::<UpdateStatus>(value).unwrap();
        assert_eq!(
            status(json!({ "state": "ready", "version": "99.0.0" })).message(),
            "Version 99.0.0 is ready. Restart Fluxmail to install it."
        );
        assert_eq!(
            status(json!({ "state": "unavailable", "reason": "development" })).message(),
            "Development builds can't install updates."
        );
        assert_eq!(
            status(json!({ "state": "failed", "stage": "download" })).message(),
            "Fluxmail couldn't download the update. Try again later."
        );
        assert_eq!(
            status(json!({
                "state": "unsupported",
                "version": "99.0.0",
                "minimumSystemVersion": "13.5"
            }))
            .message(),
            "Version 99.0.0 needs macOS 13.5 or later. Update macOS to install it."
        );
        assert_eq!(
            status(json!({ "state": "checking" })).busy_label(),
            Some("Checking...")
        );
        assert_eq!(status(json!({ "state": "ready" })).busy_label(), None);
    }
}
