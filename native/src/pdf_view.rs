//! A PDFKit `PDFView` in a GPUI window, which previews a PDF attachment in a dialog.
//!
//! The document is read from memory, so a preview never writes the attachment to disk. PDFKit
//! runs no script in a PDF, and a link the user clicks comes back as a URL for the shell to check
//! and open, instead of PDFKit opening it with whatever app claims its scheme.

use std::{
    ffi::{CStr, c_char, c_void},
    ptr::NonNull,
    sync::OnceLock,
};

use anyhow::{Context as _, Result, bail};
use futures::channel::mpsc;
use gpui::{App, NativeView, Rgba, Window};
use objc2::{
    class, msg_send,
    rc::{Allocated, Retained},
    runtime::{AnyClass, AnyObject, Sel},
    sel,
};

use crate::web_view::{CGRect, SENDER, dealloc, ns_string};

#[link(name = "PDFKit", kind = "framework")]
unsafe extern "C" {}

pub struct PdfView {
    pub view: NativeView,
    pdf_view: Retained<AnyObject>,
    /// `PDFView` holds its delegate weakly, so this keeps it.
    _delegate: Retained<AnyObject>,
    pub page_count: usize,
    /// The first page's height over its width, as it shows.
    pub page_aspect: f32,
}

impl Drop for PdfView {
    fn drop(&mut self) {
        // SAFETY: `pdf_view` is the live PDFView this owns, on the main thread.
        unsafe {
            let _: () = msg_send![&*self.pdf_view, setDelegate: std::ptr::null::<AnyObject>()];
        }
    }
}

impl PdfView {
    /// Shows the PDF whose bytes `base64` holds, with `background` around its pages. Fails when
    /// the data isn't a PDF that PDFKit can read. The URLs of links the user clicks come back on
    /// the returned stream, unopened.
    pub fn new(
        base64: &str,
        background: Rgba,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(Self, mpsc::UnboundedReceiver<String>)> {
        /// `kPDFDisplaySinglePageContinuous`.
        const SINGLE_PAGE_CONTINUOUS: isize = 1;
        /// `kPDFDisplayBoxCropBox`, the part of a page a viewer shows.
        const CROP_BOX: isize = 1;
        /// A US Letter page's, for a document whose pages are locked.
        const LETTER_ASPECT: f32 = 11. / 8.5;
        let (sender, receiver) = mpsc::unbounded();
        // SAFETY: NSData, PDFDocument and PDFView come from the linked frameworks, and views are
        // created on the main thread. Each object is checked for nil before it is used.
        let (pdf_view, delegate, page_count, page_aspect) = unsafe {
            let data: Allocated<AnyObject> = msg_send![class!(NSData), alloc];
            let data: Option<Retained<AnyObject>> = msg_send![
                data,
                initWithBase64EncodedString: &*ns_string(base64),
                options: 0usize
            ];
            let data = data.context("the attachment's data didn't decode")?;
            let document: Allocated<AnyObject> = msg_send![class!(PDFDocument), alloc];
            let document: Option<Retained<AnyObject>> = msg_send![document, initWithData: &*data];
            let document = document.context("the attachment isn't a PDF that can be shown")?;
            let page_count: usize = msg_send![&*document, pageCount];
            let locked: bool = msg_send![&*document, isLocked];
            if page_count == 0 && !locked {
                bail!("the PDF has no pages");
            }
            let mut page_aspect = LETTER_ASPECT;
            if page_count > 0 {
                let page: *mut AnyObject = msg_send![&*document, pageAtIndex: 0usize];
                if !page.is_null() {
                    let bounds: CGRect = msg_send![page, boundsForBox: CROP_BOX];
                    let rotation: isize = msg_send![page, rotation];
                    let (width, height) = if rotation.rem_euclid(180) == 90 {
                        (bounds.height, bounds.width)
                    } else {
                        (bounds.width, bounds.height)
                    };
                    if width > 0. && height > 0. {
                        page_aspect = (height / width) as f32;
                    }
                }
            }

            let pdf_view: Allocated<AnyObject> = msg_send![class!(PDFView), alloc];
            let pdf_view: Retained<AnyObject> = msg_send![pdf_view, init];
            let _: () = msg_send![&*pdf_view, setDisplayMode: SINGLE_PAGE_CONTINUOUS];
            let _: () = msg_send![&*pdf_view, setDisplaysPageBreaks: true];
            let _: () = msg_send![&*pdf_view, setAutoScales: true];
            let _: () = msg_send![&*pdf_view, setBackgroundColor: &*ns_color(background)];
            let delegate = link_delegate(sender);
            let _: () = msg_send![&*pdf_view, setDelegate: &*delegate];
            let _: () = msg_send![&*pdf_view, setDocument: &*document];
            (pdf_view, delegate, page_count, page_aspect)
        };
        // SAFETY: `pdf_view` is a live NSView that isn't in another view hierarchy.
        let view = unsafe { NativeView::new(NonNull::from(&*pdf_view).cast(), window, cx) }
            .context("this platform cannot show a PDF")?;
        view.set_background(gpui::Hsla::from(background), cx);
        Ok((
            Self {
                view,
                pdf_view,
                _delegate: delegate,
                page_count,
                page_aspect,
            },
            receiver,
        ))
    }

    /// Sets the color around the pages, for a change of appearance.
    pub fn set_background(&self, background: Rgba, cx: &mut App) {
        // SAFETY: `pdf_view` is the live PDFView this owns, on the main thread.
        unsafe {
            let _: () = msg_send![&*self.pdf_view, setBackgroundColor: &*ns_color(background)];
        }
        self.view.set_background(gpui::Hsla::from(background), cx);
    }
}

fn ns_color(color: Rgba) -> Retained<AnyObject> {
    let (red, green, blue, alpha) = (
        f64::from(color.r),
        f64::from(color.g),
        f64::from(color.b),
        f64::from(color.a),
    );
    // SAFETY: NSColor comes from AppKit, which the app links, and this returns a new color.
    unsafe {
        msg_send![
            class!(NSColor),
            colorWithSRGBRed: red,
            green: green,
            blue: blue,
            alpha: alpha
        ]
    }
}

/// Creates the `PDFView` delegate that sends the URL of each clicked link to `sender` instead of
/// opening it. PDFKit follows links within the document itself, without asking the delegate.
fn link_delegate(sender: mpsc::UnboundedSender<String>) -> Retained<AnyObject> {
    extern "C" fn clicked(this: &AnyObject, _: Sel, _: *mut AnyObject, url: *mut AnyObject) {
        if url.is_null() {
            return;
        }
        let Some(ivar) = this.class().instance_variable(SENDER) else {
            return;
        };
        // SAFETY: PDFKit passes a live NSURL, checked for nil above. The ivar holds the sender
        // leaked below.
        unsafe {
            let address: *mut AnyObject = msg_send![url, absoluteString];
            if address.is_null() {
                return;
            }
            let text: *const c_char = msg_send![address, UTF8String];
            if text.is_null() {
                return;
            }
            let sender = *ivar.load::<*mut c_void>(this);
            let sender = &*sender.cast::<mpsc::UnboundedSender<String>>();
            sender
                .unbounded_send(CStr::from_ptr(text).to_string_lossy().into_owned())
                .ok();
        }
    }

    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    let class = CLASS.get_or_init(|| {
        let mut builder =
            objc2::runtime::ClassBuilder::new(c"FluxmailPdfViewDelegate", class!(NSObject))
                .expect("the class is only registered here");
        builder.add_ivar::<*mut c_void>(SENDER);
        // SAFETY: The functions match `-PDFViewWillClickOnLink:withURL:` and `-dealloc`.
        unsafe {
            builder.add_method(
                sel!(PDFViewWillClickOnLink:withURL:),
                clicked as extern "C" fn(_, _, _, _),
            );
            builder.add_method(
                sel!(dealloc),
                dealloc::<mpsc::UnboundedSender<String>> as extern "C" fn(_, _),
            );
        }
        builder.register()
    });
    // SAFETY: The class was built from NSObject above. `PdfView` keeps the delegate while the
    // PDF view lives, and its `dealloc` frees the sender.
    unsafe {
        let delegate: Allocated<AnyObject> = msg_send![*class, alloc];
        let delegate: Retained<AnyObject> = msg_send![delegate, init];
        if let Some(ivar) = class.instance_variable(SENDER) {
            ivar.load_ptr::<*mut c_void>(&delegate)
                .write(Box::into_raw(Box::new(sender)).cast());
        }
        delegate
    }
}
