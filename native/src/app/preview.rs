//! Shows a PDF or image attachment in a dialog over the window, so the user can look at it without
//! saving it first. The dialog's header saves the file or closes the dialog, as Escape and a click
//! outside it do. The window's shortcuts are off while it has focus, as they are in Settings.
//!
//! The file comes from the mail service as data and stays in memory. A link clicked in a PDF goes
//! to the reader, which opens it as it would a link in a message. An image is decoded off the main
//! thread by GPUI's decoder, which refuses images too large to hold, and drawn at its own size or
//! smaller to fit.
//!
//! The dialog fades in as it grows to full size from its center over a backdrop that darkens in,
//! and fades out as it shrinks back and the backdrop clears. GPUI can't scale an element, so the
//! dialog's box grows and the image inside it, fitted to the box, grows with it. A PDF is a native view, which GPUI's opacity doesn't reach and
//! through which the reading pane would show, so it appears once the dialog has settled and goes
//! as the dialog starts to close. With Reduce Motion on, the dialog appears and goes at once.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use base64::Engine as _;
use futures::StreamExt as _;
use gpui::{
    Animation, AnimationExt as _, AnyElement, ClickEvent, Context, ElementId, FocusHandle,
    Focusable as _, Image, ImageFormat, ImageSource, IntoElement, MouseButton, ObjectFit, Pixels,
    RenderImage, Rgba, SharedString, Size, Window, actions, div, img, prelude::*, px, rgba, svg,
};
use serde_json::{Value, json};

use super::{
    MailWindow,
    composer_motion::{SETTLE, easing},
    icon_button, secondary_button, titlebar_drag,
    toasts::cubic_bezier,
};
use crate::pdf_view::PdfView;

actions!(mail, [ClosePreview]);

/// The dialog header's height, which includes its bottom border.
const HEADER_HEIGHT: f32 = 52.;
/// The space around an image in the dialog.
const IMAGE_PADDING: f32 = 24.;
/// The dialog's size as it starts to open, and as it finishes closing, against its full size.
const START_SCALE: f32 = 0.9;
/// How long the dialog takes to grow in. Long enough to see it zoom, where a shorter one would
/// be over in a frame or two.
const OPEN_DURATION: Duration = Duration::from_millis(240);
/// How long it takes to go, as quickly as the new message dialog does.
const CLOSE_DURATION: Duration = super::composer_motion::DURATION;
/// How long the dialog waits for its file before it opens without it, so a file that loads
/// quickly opens at its own size rather than growing to it from the loading dialog's.
const LOAD_WAIT: Duration = Duration::from_millis(300);
/// How long the dialog takes to grow from the loading dialog's size to the file's.
const RESIZE_DURATION: Duration = Duration::from_millis(220);
/// The narrowest the dialog gets around a small image, so the header's buttons and some of the
/// file's name still fit.
const MIN_WIDTH: f32 = 400.;
/// The dialog's size while its file loads, or when it can't show it.
const MESSAGE_SIZE: (f32, f32) = (480., 300.);
/// The longest side of an image the preview can draw, the largest texture Metal holds.
const MAX_IMAGE_SIDE: i32 = 16_384;
/// The space PDFKit leaves around a page, and below the PDF view at the dialog's rounded
/// corners.
const PDF_MARGINS: f32 = 24.;

/// Eases out gently as the dialog grows in, so the zoom is still visible after its first frames.
fn open_easing(delta: f32) -> f32 {
    cubic_bezier(0.2, 0.8, 0.3, 1.)(delta)
}

/// Tells previews apart, so each one's animation starts from the beginning.
static NEXT_SERIAL: AtomicU64 = AtomicU64::new(0);

/// A file as it came back from the mail service: a PDF's data, or a decoded image.
enum Loaded {
    Pdf(Result<String, String>),
    Image(Result<Arc<RenderImage>, String>),
}

/// The dialog's key context, which turns the window's shortcuts off while it has focus.
pub const KEY_CONTEXT: &str = "Preview";

pub(super) struct AttachmentPreview {
    /// The conversation the file belongs to. The dialog shows only while it is open.
    thread_id: String,
    message_id: String,
    attachment_id: String,
    filename: SharedString,
    kind: PreviewKind,
    state: PreviewState,
    /// Takes keyboard input while the PDF loads, and when it can't be shown.
    focus: FocusHandle,
    serial: u64,
    /// When the dialog showed: when its file loaded, or after `LOAD_WAIT` without it.
    appeared: Option<Instant>,
    /// Set once the dialog has grown to its full size, when a PDF can show.
    opened: bool,
    /// Counts the times the dialog has grown from the loading dialog's size to its file's, which
    /// it does when the file loads after the dialog showed.
    resizes: u64,
    /// How far the loading dialog had grown in, as its scale and opacity, when the file loaded and
    /// it began to grow to the file's size.
    resize_from: (f32, f32),
    /// Set once the dialog has closed and is sinking away. It takes no input meanwhile.
    closing: bool,
}

enum PreviewState {
    Loading,
    Pdf(PdfView),
    Image(Arc<RenderImage>),
    Failed(SharedString),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PreviewKind {
    Pdf,
    Image,
}

/// What Fluxmail previews instead of saving: a PDF, or an image in a format GPUI can draw, by the
/// file's type, or by its name when the sender's mail app sent it as generic data. SVG isn't one,
/// since a drawing can point at other files. Matches `previewKind` in `src/reader/main.ts`.
pub(super) fn preview_kind(attachment: &Value) -> Option<PreviewKind> {
    let mime_type = attachment["mimeType"].as_str().unwrap_or_default();
    let mime_type = mime_type.split(';').next().unwrap_or_default().trim();
    let filename = attachment["filename"].as_str().unwrap_or_default().trim();
    let extension = filename.rsplit_once('.').map(|(_, extension)| extension);
    let by_type = match mime_type.to_ascii_lowercase().as_str() {
        "application/pdf" => Some(PreviewKind::Pdf),
        "image/png" | "image/jpeg" | "image/jpg" | "image/pjpeg" | "image/gif" | "image/webp"
        | "image/bmp" | "image/x-ms-bmp" | "image/tiff" => Some(PreviewKind::Image),
        _ => None,
    };
    by_type.or_else(|| match extension?.to_ascii_lowercase().as_str() {
        "pdf" => Some(PreviewKind::Pdf),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" => {
            Some(PreviewKind::Image)
        }
        _ => None,
    })
}

/// The format an image's bytes are in, whatever its type or name says, so a JPEG sent as a PNG
/// still shows.
fn image_format(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(ImageFormat::Png)
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(ImageFormat::Jpeg)
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(ImageFormat::Gif)
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some(ImageFormat::Webp)
    } else if bytes.starts_with(b"BM") {
        Some(ImageFormat::Bmp)
    } else if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        Some(ImageFormat::Tiff)
    } else {
        None
    }
}

/// The dialog's size for what it shows: around an image at its own size or smaller, as wide as
/// it gets for a PDF and as tall as its first page, and small for a message.
fn dialog_size(state: &PreviewState, viewport: Size<Pixels>) -> (f32, f32) {
    let max_width = f32::from(viewport.width - px(96.)).clamp(320., 880.);
    let max_height = f32::from(viewport.height - px(64.)).max(240.);
    // The border, and the header above the file.
    let chrome = 2. + HEADER_HEIGHT;
    match state {
        PreviewState::Image(image) => {
            let size = image.size(0);
            let padding = 2. * IMAGE_PADDING;
            let (width, height) = fitted_size(
                (size.width.0 as f32, size.height.0 as f32),
                (max_width - 2. - padding, max_height - chrome - padding),
            );
            (
                (width + 2. + padding).max(MIN_WIDTH.min(max_width)),
                height + chrome + padding,
            )
        }
        PreviewState::Pdf(pdf) => (
            max_width,
            (chrome + (max_width - 2.) * pdf.page_aspect + PDF_MARGINS).min(max_height),
        ),
        PreviewState::Loading | PreviewState::Failed(_) => (
            MESSAGE_SIZE.0.min(max_width),
            MESSAGE_SIZE.1.min(max_height),
        ),
    }
}

/// The size to draw an image at: its own size in points, or smaller to fit the space.
fn fitted_size(image: (f32, f32), space: (f32, f32)) -> (f32, f32) {
    let (width, height) = image;
    if width <= 0. || height <= 0. {
        return (0., 0.);
    }
    let scale = (space.0 / width).min(space.1 / height).clamp(0., 1.);
    (width * scale, height * scale)
}

impl MailWindow {
    /// The attachment of the open conversation that a message and attachment ID name, with the
    /// conversation's ID.
    fn open_attachment(&self, message_id: &str, attachment_id: &str) -> Option<(String, &Value)> {
        let thread = self.open_thread.as_ref()?;
        let attachment = thread["messages"]
            .as_array()?
            .iter()
            .find(|message| message["id"] == message_id)?["attachments"]
            .as_array()?
            .iter()
            .find(|attachment| attachment["id"] == attachment_id)?;
        Some((thread["id"].as_str()?.to_string(), attachment))
    }

    /// Shows a PDF or image attachment of the open conversation in the preview dialog, or saves
    /// any other file as its button would.
    pub(super) fn preview_attachment(
        &mut self,
        message_id: &str,
        attachment_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((thread_id, attachment)) = self.open_attachment(message_id, attachment_id) else {
            return;
        };
        let Some(kind) = preview_kind(attachment) else {
            self.save_attachment(message_id, attachment_id, cx);
            return;
        };
        let mime_type = attachment["mimeType"]
            .as_str()
            .unwrap_or("application/octet-stream")
            .to_string();
        let Some((mut request, filename)) = self.attachment_request(message_id, attachment_id)
        else {
            return;
        };
        log::info!(
            "previewing {}",
            match kind {
                PreviewKind::Pdf => "a PDF attachment",
                PreviewKind::Image => "an image attachment",
            }
        );
        // A preview that's open, as when a demo opens one over another, gives its image back.
        self.drop_preview(cx);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.preview = Some(AttachmentPreview {
            thread_id,
            message_id: message_id.to_string(),
            attachment_id: attachment_id.to_string(),
            filename: filename.into(),
            kind,
            state: PreviewState::Loading,
            focus,
            serial: NEXT_SERIAL.fetch_add(1, Ordering::Relaxed),
            appeared: None,
            opened: false,
            resizes: 0,
            resize_from: (1., 1.),
            closing: false,
        });
        let serial = self.preview.as_ref().map_or(0, |preview| preview.serial);
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(LOAD_WAIT).await;
            this.update_in(cx, |this, window, cx| {
                if this
                    .preview
                    .as_ref()
                    .is_some_and(|preview| preview.serial == serial && preview.appeared.is_none())
                {
                    this.appear_preview(OPEN_DURATION, window, cx);
                }
            })
            .ok();
        })
        .detach();
        // The same request that loads `cid:` images, which answers with a data URL.
        request["mimeType"] = json!(mime_type);
        let load = self
            .bridge
            .request::<String>("fluxmail:attachment:inline", request);
        let svg_renderer = cx.svg_renderer();
        cx.spawn_in(window, async move |this, cx| {
            let data = load
                .await
                .map_err(|error| error.to_string())
                .and_then(|data_url| {
                    data_url
                        .split_once(',')
                        .map(|(_, base64)| base64.to_string())
                        .ok_or_else(|| "The file didn't load.".to_string())
                });
            let loaded = match kind {
                PreviewKind::Pdf => Loaded::Pdf(data),
                PreviewKind::Image => Loaded::Image(match data {
                    Ok(base64) => cx
                        .background_executor()
                        .spawn(async move {
                            let bytes =
                                base64::engine::general_purpose::STANDARD.decode(base64.trim())?;
                            let format = image_format(&bytes).ok_or_else(|| {
                                anyhow::anyhow!("the attachment isn't an image that can be shown")
                            })?;
                            let image =
                                Image::from_bytes(format, bytes).to_image_data(svg_renderer)?;
                            // Metal can't hold a texture longer than this on a side, so GPUI
                            // would draw nothing.
                            let size = image.size(0);
                            if size.width.0.max(size.height.0) > MAX_IMAGE_SIDE {
                                anyhow::bail!(
                                    "the image is {}×{}, larger than a texture can be",
                                    size.width.0,
                                    size.height.0
                                );
                            }
                            Ok(image)
                        })
                        .await
                        .map_err(|error| {
                            log::warn!("an image preview failed: {error:#}");
                            "Fluxmail can't show this image. Save it to open it in another app."
                                .to_string()
                        }),
                    Err(error) => Err(error),
                }),
            };
            this.update_in(cx, |this, window, cx| {
                let current = this
                    .preview
                    .as_ref()
                    .is_some_and(|preview| preview.serial == serial);
                if current {
                    this.show_preview(loaded, window, cx);
                } else if let Loaded::Image(Ok(image)) = loaded {
                    window.drop_image(image).ok();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Shows the dialog, which takes `duration` to grow to its full size. A PDF shows once it has,
    /// and takes keyboard input then.
    fn appear_preview(&mut self, duration: Duration, window: &mut Window, cx: &mut Context<Self>) {
        let reduce_motion = cx.reduce_motion();
        let Some(preview) = &mut self.preview else {
            return;
        };
        preview.appeared.get_or_insert_with(Instant::now);
        preview.opened = false;
        // A click while the dialog waited for its file may have moved keyboard input to the
        // reader. A PDF takes it once it shows.
        if !matches!(preview.state, PreviewState::Pdf(_)) && !preview.closing {
            window.focus(&preview.focus, cx);
        }
        let serial = preview.serial;
        let resizes = preview.resizes;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            if !reduce_motion {
                cx.background_executor().timer(duration + SETTLE).await;
            }
            this.update_in(cx, |this, window, cx| {
                let Some(preview) = this.preview.as_mut().filter(|preview| {
                    preview.serial == serial && preview.resizes == resizes && !preview.opened
                }) else {
                    return;
                };
                preview.opened = true;
                if let PreviewState::Pdf(pdf) = &preview.state
                    && !preview.closing
                {
                    window.focus(&pdf.view.focus_handle(cx), cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Shows the loaded file, or what went wrong, in the open preview. The dialog opens at the
    /// file's size, or grows to it from the loading dialog's if that already showed.
    fn show_preview(&mut self, loaded: Loaded, window: &mut Window, cx: &mut Context<Self>) {
        self.fill_preview(loaded, window, cx);
        let Some(preview) = &mut self.preview else {
            return;
        };
        let Some(appeared) = preview.appeared else {
            self.appear_preview(OPEN_DURATION, window, cx);
            return;
        };
        if !preview.closing {
            // The loading dialog may still be growing in, so the file's size grows from wherever
            // it got to.
            let shown = if cx.reduce_motion() {
                1.
            } else {
                open_easing(
                    (appeared.elapsed().as_secs_f32() / OPEN_DURATION.as_secs_f32()).min(1.),
                )
            };
            preview.resize_from = (START_SCALE + (1. - START_SCALE) * shown, shown);
            preview.resizes += 1;
            self.appear_preview(RESIZE_DURATION, window, cx);
        }
    }

    fn fill_preview(&mut self, loaded: Loaded, window: &mut Window, cx: &mut Context<Self>) {
        let background = self.theme.field;
        let shown = match loaded {
            Loaded::Pdf(data) => data.and_then(|base64| {
                PdfView::new(&base64, background, window, cx).map_err(|error| {
                    log::warn!("a PDF preview failed: {error:#}");
                    "Fluxmail can't show this PDF. Save it to open it in another app.".to_string()
                })
            }),
            Loaded::Image(image) => {
                let Some(preview) = &mut self.preview else {
                    return;
                };
                match image {
                    Ok(image) => {
                        let size = image.size(0);
                        log::info!(
                            "the image preview shows a {}×{} image",
                            size.width.0,
                            size.height.0
                        );
                        preview.state = PreviewState::Image(image);
                    }
                    Err(message) => preview.state = PreviewState::Failed(message.into()),
                }
                cx.notify();
                return;
            }
        };
        let Some(preview) = &mut self.preview else {
            return;
        };
        match shown {
            Ok((pdf, mut links)) => {
                log::info!("the PDF preview shows {} pages", pdf.page_count);
                preview.state = PreviewState::Pdf(pdf);
                // Links open as the reader opens a message's: web addresses in the browser
                // after the mail service checks them, and email addresses in the composer, which
                // takes the dialog's place.
                cx.spawn(async move |this, cx| {
                    while let Some(url) = links.next().await {
                        log::debug!("a link in the PDF preview was clicked");
                        let opened = this.update(cx, |this, cx| {
                            if url
                                .get(..7)
                                .is_some_and(|scheme| scheme.eq_ignore_ascii_case("mailto:"))
                            {
                                this.drop_preview(cx);
                            }
                            if let Some(reader) = &mut this.reader {
                                reader.open_link(&url);
                            }
                        });
                        if opened.is_err() {
                            return;
                        }
                    }
                })
                .detach();
            }
            Err(message) => preview.state = PreviewState::Failed(message.into()),
        }
        cx.notify();
    }

    /// Escape, the close button and a click outside the dialog. The dialog sinks away and the
    /// window takes keyboard input back at once.
    pub(super) fn close_preview(
        &mut self,
        _: &ClosePreview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reduce_motion = cx.reduce_motion();
        let Some(preview) = self.preview.as_mut().filter(|preview| !preview.closing) else {
            cx.propagate();
            return;
        };
        window.focus(&self.focus, cx);
        if reduce_motion || preview.appeared.is_none() {
            self.drop_preview(cx);
            return;
        }
        preview.closing = true;
        let serial = preview.serial;
        cx.notify();
        // The animation starts when the dialog is next drawn, so its last frame needs a moment
        // more than the animation takes.
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(CLOSE_DURATION + SETTLE)
                .await;
            this.update(cx, |this, cx| {
                if this
                    .preview
                    .as_ref()
                    .is_some_and(|preview| preview.serial == serial)
                {
                    this.drop_preview(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Closes the preview, if one is open. An image leaves GPUI's texture atlas on the next frame,
    /// which has the window that holds it.
    pub(super) fn drop_preview(&mut self, cx: &mut Context<Self>) {
        let Some(preview) = self.preview.take() else {
            return;
        };
        log::debug!("the attachment preview closed");
        if let PreviewState::Image(image) = preview.state {
            self.released_preview_images.push(image);
        }
        cx.notify();
    }

    fn shown_preview(&self) -> Option<&AttachmentPreview> {
        let thread_id = self.open_thread.as_ref()?["id"].as_str()?;
        self.preview
            .as_ref()
            .filter(|preview| preview.thread_id == thread_id)
    }

    /// Follows a change of appearance.
    pub(super) fn update_preview_theme(&self, cx: &mut Context<Self>) {
        if let Some(AttachmentPreview {
            state: PreviewState::Pdf(pdf),
            ..
        }) = &self.preview
        {
            pdf.set_background(self.theme.field, cx);
        }
    }

    /// The dialog over the window: the file's name, Save and a close button above the file.
    pub(super) fn render_preview(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        for image in self.released_preview_images.drain(..) {
            window.drop_image(image).ok();
        }
        let preview = self.shown_preview()?;
        // Until its file loads, or `LOAD_WAIT` passes, the dialog is an empty layer over the
        // window that holds keyboard input, so Escape still closes it and nothing else takes it.
        if preview.appeared.is_none() {
            return Some(
                div()
                    .id("preview")
                    .key_context(KEY_CONTEXT)
                    .track_focus(&preview.focus)
                    .on_action(cx.listener(Self::close_preview))
                    .absolute()
                    .inset_0()
                    .occlude()
                    .into_any_element(),
            );
        }
        let theme = self.theme;
        let backdrop = if theme.dark {
            rgba(0x0000008f)
        } else {
            rgba(0x191b1857)
        };
        let viewport = window.viewport_size();
        let (width, height) = dialog_size(&preview.state, viewport);
        let (from_width, from_height) = dialog_size(&PreviewState::Loading, viewport);
        let (from_scale, from_opacity) = preview.resize_from;
        let (from_width, from_height) = (from_width * from_scale, from_height * from_scale);
        let (message_id, attachment_id) =
            (preview.message_id.clone(), preview.attachment_id.clone());
        let save = secondary_button("save-preview", theme)
            .flex_none()
            .h(px(30.))
            .text_size(px(12.))
            .child(
                svg()
                    .path("icons/download.svg")
                    .size(px(14.))
                    .text_color(theme.ink_soft),
            )
            .child("Save")
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.save_attachment(&message_id, &attachment_id, cx)
            }));
        let header = div()
            .flex_none()
            .h(px(HEADER_HEIGHT))
            .pl(px(18.))
            .pr(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(theme.hairline_soft)
            .child(
                svg()
                    .flex_none()
                    .path(match preview.kind {
                        PreviewKind::Pdf => "icons/file-text.svg",
                        PreviewKind::Image => "icons/image.svg",
                    })
                    .size(px(16.))
                    .text_color(theme.muted),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(14.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme.ink)
                    .child(preview.filename.clone()),
            )
            .child(save)
            .child(icon_button(
                "close-preview",
                "icons/x.svg",
                theme.ink_soft,
                theme,
                cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.close_preview(&ClosePreview, window, cx)
                }),
            ));
        let message = |text: SharedString| {
            div()
                .max_w(px(440.))
                .text_size(px(13.))
                .text_color(theme.muted)
                .text_center()
                .child(text)
        };
        let body = div()
            .flex_1()
            .min_h_0()
            .relative()
            .rounded_b(px(13.))
            .bg(theme.field);
        let body = match &preview.state {
            // The PDF view sizes itself to its parent, so the parent needs a definite size. It
            // stops short of the dialog's rounded bottom corners, which don't clip a native view.
            PreviewState::Pdf(pdf) if preview.opened && !preview.closing => body.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .bottom(px(12.))
                    .child(pdf.view.clone()),
            ),
            // The dialog is sized around the image, which fills it inside the padding and so grows
            // and shrinks with it.
            PreviewState::Image(image) => body.p(px(IMAGE_PADDING)).child(
                img(ImageSource::Render(image.clone()))
                    .object_fit(ObjectFit::Contain)
                    .size_full(),
            ),
            // An empty page while a PDF waits for the dialog to settle, or as the dialog goes.
            PreviewState::Pdf(_) => body,
            // A file that can't be shown can still be saved from the header.
            PreviewState::Loading | PreviewState::Failed(_) => body
                .flex()
                .items_center()
                .justify_center()
                .px(px(24.))
                .child(message(match &preview.state {
                    PreviewState::Failed(text) => text.clone(),
                    _ => "Loading…".into(),
                })),
        };
        let closing = preview.closing;
        let resizes = preview.resizes;
        let name = if closing { "preview-out" } else { "preview-in" };
        let animation = move || {
            if closing {
                Animation::new(CLOSE_DURATION).with_easing(easing)
            } else {
                Animation::new(OPEN_DURATION).with_easing(open_easing)
            }
        };
        let dialog_name = match (closing, resizes) {
            (true, _) => "preview-out-dialog".to_string(),
            (false, 0) => "preview-in-dialog".to_string(),
            (false, resizes) => format!("preview-resize-{resizes}"),
        };
        let dialog_animation = if resizes > 0 && !closing {
            Animation::new(RESIZE_DURATION).with_easing(open_easing)
        } else {
            animation()
        };
        let serial = preview.serial;
        // How far in the dialog is, from 0 to 1, at `delta` through the animation.
        let shown = move |delta: f32| if closing { 1. - delta } else { delta };
        let dialog = div()
            .id("preview")
            .key_context(KEY_CONTEXT)
            .track_focus(&preview.focus)
            .on_action(cx.listener(Self::close_preview))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .flex()
            .flex_col()
            .overflow_hidden()
            .border_1()
            .border_color(theme.hairline)
            .rounded(px(14.))
            .bg(theme.paper)
            .shadow_lg()
            .text_color(theme.ink)
            .child(header)
            .child(body)
            .with_animation(
                ElementId::NamedInteger(dialog_name.into(), serial),
                dialog_animation,
                move |dialog, delta| {
                    // Grows from the loading dialog's size to the file's.
                    if resizes > 0 && !closing {
                        return dialog
                            .w(px(from_width + (width - from_width) * delta))
                            .h(px(from_height + (height - from_height) * delta))
                            .opacity(from_opacity + (1. - from_opacity) * delta);
                    }
                    let scale = START_SCALE + (1. - START_SCALE) * shown(delta);
                    dialog
                        .w(px(width * scale))
                        .h(px(height * scale))
                        .opacity(shown(delta))
                },
            );
        Some(
            div()
                .id("preview-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.close_preview(&ClosePreview, window, cx)
                    }),
                )
                .child(titlebar_drag("preview-titlebar-drag", window, cx))
                .child(dialog)
                // A dialog that has closed takes no input while it goes.
                .when(closing, |backdrop| {
                    backdrop.child(div().absolute().inset_0().occlude())
                })
                .with_animation(
                    ElementId::NamedInteger(name.into(), serial),
                    animation(),
                    move |backdrop_element, delta| {
                        backdrop_element.bg(Rgba {
                            a: backdrop.a * shown(delta),
                            ..backdrop
                        })
                    },
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{PreviewKind, fitted_size, image_format, preview_kind};

    #[test]
    fn previews_pdfs_and_images_by_type_or_name() {
        let kind = |filename: &str, mime_type: &str| {
            preview_kind(
                &json!({ "id": "a", "filename": filename, "mimeType": mime_type, "sizeBytes": 1 }),
            )
        };
        let (pdf, image) = (Some(PreviewKind::Pdf), Some(PreviewKind::Image));
        assert_eq!(kind("guide.pdf", "application/pdf"), pdf);
        assert_eq!(kind("guide", "Application/PDF; name=guide"), pdf);
        assert_eq!(kind("Guide.PDF", "application/octet-stream"), pdf);
        assert_eq!(kind(" scan.pdf ", ""), pdf);
        assert_eq!(kind("mark.png", "image/png"), image);
        assert_eq!(kind("photo", "IMAGE/JPEG"), image);
        assert_eq!(kind("Photo.JPG", "application/octet-stream"), image);
        assert_eq!(kind("loop.gif", ""), image);
        assert_eq!(kind("drawing.svg", "image/svg+xml"), None);
        assert_eq!(kind("photo.heic", "image/heic"), None);
        assert_eq!(kind("notes.pdf.zip", "application/zip"), None);
        assert_eq!(kind("pdf", "text/plain"), None);
        assert_eq!(kind("é.txt", "text/plain"), None);
    }

    #[test]
    fn reads_an_images_format_from_its_bytes() {
        use gpui::ImageFormat;
        assert_eq!(
            image_format(b"\x89PNG\r\n\x1a\n...."),
            Some(ImageFormat::Png)
        );
        assert_eq!(
            image_format(&[0xff, 0xd8, 0xff, 0xe0]),
            Some(ImageFormat::Jpeg)
        );
        assert_eq!(image_format(b"GIF89a.."), Some(ImageFormat::Gif));
        assert_eq!(
            image_format(b"RIFF\0\0\0\0WEBPVP8 "),
            Some(ImageFormat::Webp)
        );
        assert_eq!(image_format(b"RIFF\0\0\0\0WAVEfmt "), None);
        assert_eq!(image_format(b"<svg xmlns="), None);
        assert_eq!(image_format(b"test"), None);
        assert_eq!(image_format(b""), None);
    }

    #[test]
    fn draws_images_at_their_own_size_or_smaller() {
        assert_eq!(fitted_size((48., 48.), (800., 600.)), (48., 48.));
        assert_eq!(fitted_size((1600., 600.), (800., 600.)), (800., 300.));
        assert_eq!(fitted_size((600., 1200.), (800., 600.)), (300., 600.));
        assert_eq!(fitted_size((0., 10.), (800., 600.)), (0., 0.));
        assert_eq!(fitted_size((10., 10.), (-5., 600.)), (0., 0.));
    }
}
