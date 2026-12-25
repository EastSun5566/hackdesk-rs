//! A note as slides: in its tab, or in a window of its own to present them.
//!
//! The slides are reveal.js in a web page, made from HackDesk's own code (see `web/slides`). This
//! view gives the page the note's text and passes on what it answers: the slide it is on, links to
//! open, and keys that belong to the app.

use crate::theme::ActiveTheme;
use crate::web_page::WebPage;
use futures::StreamExt;
use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, IntoElement, KeyDownEvent, Keystroke, Modifiers,
    Pixels, Render, Rgba, Subscription, Task, Window, canvas, div, prelude::*, px,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const PAGE: &str = include_str!("../assets/slides.html");
/// The colour behind the slides until the page tells its own.
const BACKGROUND: u32 = 0x191919ff;

/// The slide shown, by its column and its place in the column.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub h: u32,
    pub v: u32,
}

pub enum SlidesEvent {
    /// Another slide is shown.
    Moved,
}

/// What the page sends. The names are those in `web/slides/src/main.ts`.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum Message {
    Ready,
    Place(Place),
    Open { url: String },
    Key(Key),
    Focus,
    Background { color: Vec<f32> },
    Title { title: String },
    ToggleFullScreen,
    Close,
}

/// A key as a web page names it.
#[derive(Debug, PartialEq, Deserialize)]
struct Key {
    key: String,
    ctrl: bool,
    alt: bool,
    shift: bool,
    meta: bool,
}

impl Key {
    fn keystroke(&self) -> Keystroke {
        let key = self.key.to_lowercase();
        let key = match key.as_str() {
            " " => "space",
            key => key.strip_prefix("arrow").unwrap_or(key),
        };
        let modifiers = Modifiers {
            control: self.ctrl,
            alt: self.alt,
            shift: self.shift,
            platform: self.meta,
            function: false,
        };
        Keystroke { modifiers, key: key.into(), key_char: None }
    }
}

pub struct Slides {
    text: String,
    place: Place,
    /// Whether it has a window of its own.
    presenting: bool,
    page: Page,
    background: Rgba,
    /// Something of the app's is drawn over the slides, which a web page would hide.
    covered: bool,
    /// What the note's details take of the width.
    inset: Pixels,
    /// The page has the keyboard.
    has_keyboard: bool,
    focus_handle: FocusHandle,
    _bounds: Option<Subscription>,
}

enum Page {
    /// It opens when the view is first drawn, for it needs the window.
    NotOpen,
    Open {
        page: Box<WebPage>,
        ready: bool,
        _messages: Task<()>,
    },
    Failed(String),
}

impl EventEmitter<SlidesEvent> for Slides {}

impl Focusable for Slides {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Slides {
    pub fn new(text: String, place: Place, presenting: bool, cx: &mut Context<Self>) -> Self {
        Self {
            text,
            place,
            presenting,
            page: Page::NotOpen,
            background: gpui::rgba(BACKGROUND),
            covered: false,
            inset: px(0.),
            has_keyboard: false,
            focus_handle: cx.focus_handle(),
            _bounds: None,
        }
    }

    pub fn place(&self) -> Place {
        self.place
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Shows a changed note, on the same slide.
    pub fn set_text(&mut self, text: &str) {
        if self.text != text {
            self.text = text.to_owned();
            self.show(false);
        }
    }

    /// Starts over with another note.
    pub fn restart(&mut self, text: String, cx: &mut Context<Self>) {
        self.text = text;
        self.place = Place::default();
        self.page = Page::NotOpen;
        self.has_keyboard = false;
        cx.notify();
    }

    /// What is drawn over the slides: something that hides them, and the details beside them.
    pub fn set_covered(&mut self, covered: bool, inset: Pixels, cx: &mut Context<Self>) {
        if (self.covered, self.inset) != (covered, inset) {
            (self.covered, self.inset) = (covered, inset);
            cx.notify();
        }
    }

    fn show(&self, full_screen: bool) {
        if let Page::Open { page, ready: true, .. } = &self.page {
            let shown = json!({
                "text": self.text,
                "place": self.place,
                "presenting": self.presenting,
                "fullScreen": full_screen,
            });
            page.call("slides.show", &shown);
        }
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.page = match WebPage::open(PAGE, window, cx) {
            Ok((page, mut messages)) => {
                let messages = cx.spawn_in(window, async move |this, cx| {
                    while let Some(message) = messages.next().await {
                        let Ok(message) = serde_json::from_value(message) else { continue };
                        // The key goes to whoever wants it, which may well be this view's owner.
                        let done = match message {
                            Message::Key(key) => cx
                                .update(|window, cx| window.dispatch_keystroke(key.keystroke(), cx))
                                .map(|_| ()),
                            message => {
                                this.update_in(cx, |this, window, cx| this.receive(message, window, cx))
                            }
                        };
                        if done.is_err() {
                            break;
                        }
                    }
                });
                Page::Open { page: Box::new(page), ready: false, _messages: messages }
            }
            Err(error) => Page::Failed(error),
        };
        if self.presenting {
            self._bounds = Some(cx.observe_window_bounds(window, |this, window, _| {
                if let Page::Open { page, .. } = &this.page {
                    page.call("slides.fullScreen", &Value::Bool(window.is_fullscreen()));
                }
            }));
        }
    }

    /// A key that did not go to the page, though the slides have the keyboard. On X11 none does until
    /// the page is clicked.
    fn press(&self, keystroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let Modifiers { control, alt, shift, platform, .. } = keystroke.modifiers;
        if control || alt || platform {
            return;
        }
        match &self.page {
            Page::Open { page, .. } => {
                page.call("slides.press", &json!({ "key": keystroke.key, "shift": shift }));
                cx.stop_propagation();
            }
            // Esc closes the window without a page, too.
            _ if self.presenting && keystroke.key == "escape" => window.remove_window(),
            _ => {}
        }
    }

    fn receive(&mut self, message: Message, window: &mut Window, cx: &mut Context<Self>) {
        match message {
            Message::Ready => {
                if let Page::Open { ready, .. } = &mut self.page {
                    *ready = true;
                }
                self.show(window.is_fullscreen());
            }
            Message::Place(place) => {
                self.place = place;
                cx.emit(SlidesEvent::Moved);
            }
            Message::Open { url } => {
                let web = ["http:", "https:", "mailto:"];
                if web.iter().any(|scheme| url.to_lowercase().starts_with(scheme)) {
                    cx.open_url(&url);
                }
            }
            Message::Focus => window.focus(&self.focus_handle, cx),
            Message::Background { color } => {
                if let [r, g, b, ..] = color[..] {
                    self.background = Rgba { r: r / 255., g: g / 255., b: b / 255., a: 1. };
                    cx.notify();
                }
            }
            Message::Title { title } => window.set_window_title(&title),
            Message::ToggleFullScreen => window.toggle_fullscreen(),
            Message::Close => window.remove_window(),
            Message::Key(_) => {}
        }
    }
}

impl Render for Slides {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if matches!(self.page, Page::NotOpen) {
            self.open(window, cx);
        }
        let focused = self.focus_handle.is_focused(window) && !self.covered;
        if let Page::Open { page, .. } = &self.page
            && focused != self.has_keyboard
        {
            page.set_focused(focused);
            self.has_keyboard = focused;
        }
        let problem = match &self.page {
            Page::Failed(error) => Some(format!("Slides cannot be shown here: {error}")),
            _ => None,
        };
        let (view, inset, covered) = (cx.entity(), self.inset, self.covered);
        // Where this is drawn is where the page goes.
        let place = canvas(
            move |mut bounds, _, cx| {
                bounds.size.width -= inset;
                if let Page::Open { page, .. } = &view.read(cx).page {
                    page.put((!covered).then_some(bounds));
                }
            },
            |_, _, _, _| {},
        );
        div()
            .id("slides")
            .track_focus(&self.focus_handle)
            .key_context("Slides")
            .relative()
            .size_full()
            .bg(self.background)
            .font_family(cx.theme().ui_font.clone())
            .child(place.absolute().size_full())
            .when_some(problem, |d, problem| {
                d.flex()
                    .items_center()
                    .justify_center()
                    .p(px(32.))
                    .text_color(gpui::white())
                    .child(div().text_center().child(problem))
            })
            .on_key_down(
                cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    this.press(&event.keystroke, window, cx)
                }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_the_page_sends() {
        let read = |text| serde_json::from_str::<Message>(text).unwrap();
        assert_eq!(read(r#"{"type":"place","h":2,"v":1}"#), Message::Place(Place { h: 2, v: 1 }));
        assert_eq!(read(r#"{"type":"toggleFullScreen"}"#), Message::ToggleFullScreen);
        let key = |text| match read(text) {
            Message::Key(key) => key.keystroke(),
            other => panic!("{other:?}"),
        };
        let k = r#"{"type":"key","key":"K","ctrl":true,"alt":false,"shift":true,"meta":false}"#;
        assert_eq!(key(k), Keystroke::parse("ctrl-shift-k").unwrap());
        let left = r#"{"type":"key","key":"ArrowLeft","ctrl":true,"alt":true,"shift":false,"meta":false}"#;
        assert_eq!(key(left), Keystroke::parse("ctrl-alt-left").unwrap());
    }
}
