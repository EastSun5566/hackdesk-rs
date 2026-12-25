//! A web page inside a GPUI window: the system's web view (WKWebView on macOS, WebKitGTK on Linux),
//! as a child of the window. Only slides use it; everything else is drawn natively.
//!
//! A web view is not part of what GPUI draws. It lies above all of it, so it has to be placed and
//! hidden by hand, and on Linux it works only in an X11 window.

use futures::channel::mpsc;
use gpui::{App, Bounds, Pixels, Window};
use serde_json::Value;
use std::cell::Cell;
use wry::dpi::{LogicalPosition, LogicalSize};

pub struct WebPage {
    view: wry::WebView,
    /// Where it was put last, if it is shown.
    place: Cell<Option<Bounds<Pixels>>>,
}

impl WebPage {
    /// Opens a page that is all in `html`, not shown yet. The stream has what the page sends with
    /// `window.ipc.postMessage`, as JSON. The page cannot go anywhere else.
    pub fn open(
        html: &str,
        window: &Window,
        cx: &mut App,
    ) -> Result<(Self, mpsc::UnboundedReceiver<Value>), String> {
        toolkit::start(cx)?;
        let parent = ParentWindow::of(window)?;
        let (sender, messages) = mpsc::unbounded();
        let view = wry::WebViewBuilder::new()
            .with_html(html)
            .with_visible(false)
            .with_focused(false)
            .with_navigation_handler(|url| url.starts_with("about:") || url.starts_with("data:"))
            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
            .with_ipc_handler(move |request| {
                if let Ok(message) = serde_json::from_str(request.body()) {
                    let _ = sender.unbounded_send(message);
                }
            })
            .build_as_child(&parent)
            .map_err(|error| error.to_string())?;
        Ok((Self { view, place: Cell::default() }, messages))
    }

    /// Calls a function of the page.
    pub fn call(&self, function: &str, argument: &Value) {
        let _ = self.view.evaluate_script(&format!("{function}({argument})"));
    }

    /// Shows the page here, or hides it.
    pub fn put(&self, place: Option<Bounds<Pixels>>) {
        let before = self.place.replace(place);
        if before == place {
            return;
        }
        // WebKitGTK takes a size only while it is shown.
        if before.is_some() != place.is_some() {
            let _ = self.view.set_visible(place.is_some());
        }
        if let Some(bounds) = place {
            let _ = self.view.set_bounds(wry::Rect {
                position: LogicalPosition::new(f64::from(bounds.origin.x), f64::from(bounds.origin.y)).into(),
                size: LogicalSize::new(f64::from(bounds.size.width), f64::from(bounds.size.height)).into(),
            });
        }
    }

    /// Gives the page the keyboard, or gives it back to the window.
    pub fn set_focused(&self, focused: bool) {
        let _ = if focused { self.view.focus() } else { self.view.focus_parent() };
    }
}

/// The GPUI window as a parent for `wry`. On X11, GPUI hands out an XCB handle while wry takes
/// Xlib; both name the same X window, so the id is passed on as an Xlib handle.
struct ParentWindow(raw_window_handle::RawWindowHandle);

impl ParentWindow {
    fn of(window: &Window) -> Result<Self, String> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle, XlibWindowHandle};
        let handle = HasWindowHandle::window_handle(window).map_err(|error| error.to_string())?;
        Ok(Self(match handle.as_raw() {
            RawWindowHandle::Xcb(xcb) => {
                RawWindowHandle::Xlib(XlibWindowHandle::new(u32::from(xcb.window).into()))
            }
            other => other,
        }))
    }
}

impl raw_window_handle::HasWindowHandle for ParentWindow {
    fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        // SAFETY: the handle comes from a live GPUI window, which outlives the web view built here.
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(self.0) })
    }
}

/// WebKitGTK runs on GTK's loop, which nothing runs in a GPUI app.
#[cfg(target_os = "linux")]
mod toolkit {
    use gpui::App;
    use std::cell::Cell;
    use std::time::Duration;

    const FRAME: Duration = Duration::from_millis(16);

    /// Gives GTK a turn every frame on GPUI's main thread, from the first page on.
    pub fn start(cx: &mut App) -> Result<(), String> {
        thread_local!(static STARTED: Cell<bool> = const { Cell::new(false) });
        if STARTED.get() {
            return Ok(());
        }
        gtk::init().map_err(|error| error.to_string())?;
        STARTED.set(true);
        // Closing a window takes the pages in it along. GTK then finds their windows gone, which would
        // end the app; it has to let that pass.
        // SAFETY: GTK has just started on this thread.
        unsafe { gtk::gdk::ffi::gdk_error_trap_push() };
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(FRAME).await;
                while gtk::events_pending() {
                    gtk::main_iteration_do(false);
                }
            }
        })
        .detach();
        Ok(())
    }
}

#[cfg(not(target_os = "linux"))]
mod toolkit {
    pub fn start(_: &mut gpui::App) -> Result<(), String> {
        Ok(())
    }
}
