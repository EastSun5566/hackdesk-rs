//! What the window shows while ⌘ (Ctrl elsewhere) is held: a code beside each thing the keyboard can
//! reach. Which codes and where is [`hackdesk_commands::navigation`]; when they show and what typing one
//! does is [`crate::workbench`].
//!
//! Views add a [`Target`] to what can be reached. It draws nothing: it tells the [`Layer`] where the
//! thing is, and the layer, which is drawn last, puts the codes there in the same frame.

use crate::theme::{ActiveTheme, Theme};
use gpui::{
    AnyElement, App, Bounds, FontWeight, Global, IntoElement, Pixels, SharedString, Stateful, Window, canvas,
    deferred, div, point, prelude::*, px, size,
};
use hackdesk_commands::navigation::{Rect, codes, places};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// The part of the window that hints are for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Workbench,
    Settings,
}

/// What gets to a thing.
type Run = Rc<dyn Fn(&mut Window, &mut App)>;

/// How to get to a thing.
#[derive(Clone)]
pub enum Reach {
    /// With Tab: it is a stop like the others in its dialog.
    Tab,
    Run(Run),
}

/// Something the keyboard can reach.
pub struct Target {
    scope: Scope,
    id: SharedString,
    keys: Option<SharedString>,
    /// How far its top and right edges are inside the element it is added to.
    inset: (f32, f32),
    reach: Reach,
}

impl Target {
    /// Something in the workbench. `id` stays the same between frames, and is no other thing's.
    pub fn new(id: impl Into<SharedString>, reach: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        let reach = Reach::Run(Rc::new(reach));
        Self { scope: Scope::Workbench, id: id.into(), keys: None, inset: (0., 0.), reach }
    }

    /// Something in the settings dialog.
    pub fn in_settings(id: impl Into<SharedString>, reach: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self { scope: Scope::Settings, ..Self::new(id, reach) }
    }

    /// The thing's own shortcut, which shows under its code.
    pub fn keys(mut self, keys: Option<String>) -> Self {
        self.keys = keys.map(Into::into);
        self
    }

    pub fn inset(mut self, top: f32, right: f32) -> Self {
        self.inset = (top, right);
        self
    }

    /// The element to add to the thing, while hints show.
    pub fn mark(self, cx: &App) -> Option<AnyElement> {
        let layer = cx.try_global::<Current>()?.0.clone();
        if layer.borrow().scope != self.scope {
            return None;
        }
        let (top, right) = self.inset;
        let note = move |bounds: Bounds<Pixels>, window: &mut Window, _: &mut App| {
            let seen = bounds.intersect(&window.content_mask().bounds);
            let (id, keys, reach) = (self.id.clone(), self.keys.clone(), self.reach.clone());
            layer.borrow_mut().things.push(Thing { id, keys, reach, seen });
        };
        let mark = canvas(note, |_, _, _, _| {}).absolute().left_0().bottom_0().top(px(top)).right(px(right));
        Some(mark.into_any_element())
    }
}

/// A control in the settings dialog that Tab reaches, and so do hints.
pub trait Control {
    fn control(self, cx: &App) -> Self;
}

impl Control for Stateful<gpui::Div> {
    fn control(mut self, cx: &App) -> Self {
        // A mark is inside the border, so it is moved out over it.
        let border = if self.style().border_widths.top.is_some() { -1. } else { 0. };
        self.tab_index(0).children(tab_stop(border, cx))
    }
}

/// The mark of a control in the settings dialog that Tab reaches.
pub fn tab_stop(inset: f32, cx: &App) -> Option<AnyElement> {
    let target = Target { reach: Reach::Tab, ..Target::in_settings("", |_, _| {}) };
    target.inset(inset, inset).mark(cx)
}

/// A control that Tab reaches, but that has no code: what is in it has.
pub fn tab_stop_without_code(cx: &App) -> Option<AnyElement> {
    let target = Target { reach: Reach::Tab, ..Target::in_settings("", |_, _| {}) };
    target.mark(cx).map(|mark| div().absolute().size_0().child(mark).into_any_element())
}

struct Thing {
    id: SharedString,
    keys: Option<SharedString>,
    reach: Reach,
    /// The part of it that is not scrolled away.
    seen: Bounds<Pixels>,
}

/// The layer that targets add themselves to: the one of the window where hints show.
struct Current(Rc<RefCell<Layer>>);

impl Global for Current {}

/// The hints that show.
pub struct Layer {
    scope: Scope,
    /// The letters codes are made of.
    pub letters: Vec<char>,
    /// The letters typed so far.
    pub typed: String,
    /// The code of each thing. None until the first frame, and with too few letters.
    pub codes: HashMap<String, String>,
    /// What the last frame had, and then what this one has.
    things: Vec<Thing>,
    /// The things that got codes.
    ids: Option<Vec<SharedString>>,
}

/// Where a typed code leads.
pub enum Destination {
    /// This many controls after the first one.
    Tab(usize),
    Run(Run),
}

impl Layer {
    /// Shows hints in a part of the window from the next frame. `before` are the codes things had.
    pub fn show(
        scope: Scope,
        letters: Vec<char>,
        before: HashMap<String, String>,
        cx: &mut App,
    ) -> Rc<RefCell<Self>> {
        let typed = String::new();
        let layer = Self { scope, letters, typed, codes: before, things: Vec::new(), ids: None };
        let layer = Rc::new(RefCell::new(layer));
        cx.set_global(Current(layer.clone()));
        layer
    }

    /// Shows no hints any more.
    pub fn hide(cx: &mut App) {
        if cx.has_global::<Current>() {
            cx.remove_global::<Current>();
        }
    }

    pub fn scope(&self) -> Scope {
        self.scope
    }

    /// Before a frame is drawn.
    pub fn start_frame(&mut self) {
        self.things.clear();
    }

    /// The ids, codes and shortcuts that show.
    pub fn hints(&self) -> Vec<(String, String, Option<String>)> {
        let shown = self.shown();
        shown
            .map(|(thing, code)| {
                (thing.id.to_string(), code.to_owned(), thing.keys.as_ref().map(|keys| keys.to_string()))
            })
            .collect()
    }

    /// Where the typed letters lead, once they are a whole code.
    pub fn destination(&self) -> Option<Destination> {
        let at = self.things.iter().position(|thing| {
            self.codes.get(thing.id.as_ref()).is_some_and(|code| !code.is_empty() && *code == self.typed)
        })?;
        Some(match &self.things[at].reach {
            Reach::Run(run) => Destination::Run(run.clone()),
            Reach::Tab => {
                let before = self.things[..at].iter().filter(|thing| matches!(thing.reach, Reach::Tab));
                Destination::Tab(before.count())
            }
        })
    }

    /// Whether a code goes on with `letter`.
    pub fn leads_on(&self, letter: char) -> bool {
        let typed = format!("{}{letter}", self.typed);
        self.shown().any(|(_, code)| code.starts_with(&typed))
    }

    fn shown(&self) -> impl Iterator<Item = (&Thing, &str)> {
        let code = |thing: &Thing| self.codes.get(thing.id.as_ref()).map_or("", String::as_str);
        self.things
            .iter()
            .filter(|thing| !thing.seen.is_empty())
            .map(move |thing| (thing, code(thing)))
            .filter(|(thing, code)| {
                code.starts_with(&self.typed) && !(code.is_empty() && thing.keys.is_none())
            })
    }

    /// Gives the things of the first frame their codes. Returns whether later ones still have them.
    fn settle(&mut self) -> bool {
        // The controls of a dialog have no names, only places.
        for (i, thing) in self.things.iter_mut().enumerate().filter(|(_, thing)| thing.id.is_empty()) {
            thing.id = format!("control:{i}").into();
        }
        let seen = self.things.iter().filter(|thing| !thing.seen.is_empty());
        let ids: Vec<SharedString> = seen.map(|thing| thing.id.clone()).collect();
        if let Some(before) = &self.ids {
            return *before == ids;
        }
        let names: Vec<String> = ids.iter().map(ToString::to_string).collect();
        self.codes = codes(&names, &self.letters, &self.codes).unwrap_or_default();
        self.ids = Some(ids);
        true
    }
}

/// Draws the hints over everything. `gone` runs when other things than at first can be reached.
pub fn overlay(layer: Rc<RefCell<Layer>>, gone: impl Fn(&mut Window, &mut App) + 'static) -> AnyElement {
    let prepaint = move |_: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
        if !layer.borrow_mut().settle() {
            window.defer(cx, gone);
            return Vec::new();
        }
        let layer = layer.borrow();
        let hints: Vec<_> = layer
            .shown()
            .map(|(thing, code)| {
                let keys = thing.keys.as_ref().filter(|_| layer.typed.is_empty());
                // The first of several.
                (thing.seen, code, keys.and_then(|keys| keys.split(", ").next()))
            })
            .collect();
        let room = window.viewport_size();
        let rects = hints.iter().map(|(seen, code, keys)| {
            let (at, size) = (seen.origin, seen.size);
            let rect = Rect {
                left: at.x.into(),
                top: at.y.into(),
                width: size.width.into(),
                height: size.height.into(),
            };
            (rect, *code, *keys)
        });
        let placed = places(rects, (room.width.into(), room.height.into()));
        let draw = |((_, code, keys), at): (&(_, &str, Option<&str>), Rect)| {
            let mut hint = hint(code, *keys, at.width, cx);
            let space = size(px(at.width).into(), px(at.height).into());
            hint.prepaint_as_root(point(px(at.left), px(at.top)), space, window, cx);
            hint
        };
        hints.iter().zip(placed).map(draw).collect()
    };
    let paint = |_: Bounds<Pixels>, hints: Vec<AnyElement>, window: &mut Window, cx: &mut App| {
        for mut hint in hints {
            hint.paint(window, cx);
        }
    };
    deferred(canvas(prepaint, paint).absolute().size_full()).with_priority(3).into_any_element()
}

fn hint(code: &str, keys: Option<&str>, width: f32, cx: &App) -> AnyElement {
    let colors = cx.colors();
    let code = (!code.is_empty())
        .then(|| div().line_height(px(16.)).font_weight(FontWeight::SEMIBOLD).child(code.to_uppercase()));
    div()
        .flex()
        .flex_col()
        .items_center()
        .w(px(width))
        .whitespace_nowrap()
        .border_1()
        .border_color(colors.border_default)
        .rounded(px(Theme::RADIUS_SMALL))
        .bg(colors.background_default)
        .shadow_sm()
        .text_size(cx.theme().xxs())
        .text_color(colors.text_default)
        .font_family(cx.theme().key_font())
        .children(code)
        .children(keys.map(|keys| div().line_height(px(12.)).child(keys.to_owned())))
        .into_any_element()
}
