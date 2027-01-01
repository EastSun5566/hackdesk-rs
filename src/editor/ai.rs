//! AI in the text: the menu over a passage, the answer as it comes, and what it changes, which is
//! not in the note until it is accepted. Ported from HackDesk's `plugins/hackdesk.ai/inline`.
//!
//! A [`Session`] is about one [`Passage`]. It starts with the menu, then runs a request, and then
//! shows the answer or why there is none. Editing the passage ends it; edits elsewhere move it.

use super::layout::{ANSWER_BAR, Answer, Layout, Tint};
use super::style::Ink;
use super::{Editor, EditorEvent};
use crate::ai::{self, Ai, Question, Request, Said};
use crate::ai_menu::{AiMenu, AiMenuEvent};
use crate::assets::Icon;
use crate::display::DisplayLine;
use crate::document::rewrite::{self, Change, Passage};
use crate::keymap::{self, Platform};
use crate::settings::{AiDelivery, AiProvider};
use crate::theme::{ActiveTheme, Colors, Theme};
use crate::ui::{self, ButtonKind};
use futures::StreamExt;
use gpui::{
    Anchor, AnyElement, App, BorderStyle, Bounds, ClipboardItem, Context, Edges, Entity, Focusable, Hsla,
    IntoElement, KeyBinding, Keystroke, MouseButton, MouseDownEvent, Pixels, Subscription, Task, Window,
    actions, anchored, deferred, div, fill, point, prelude::*, px, quad, size,
};
use hackdesk_ai::prompts::{EDIT_INSTRUCTIONS, Edit, MAX_CONTEXT, MAX_INPUT};
use std::cell::Cell;
use std::ops::Range;

actions!(editor_ai, [AskAi, AcceptAnswer, DiscardAnswer]);

pub(super) fn bind_keys(cx: &mut App) {
    let (ask, accept) =
        if cfg!(target_os = "macos") { ("cmd-k", "cmd-enter") } else { ("ctrl-k", "ctrl-enter") };
    cx.bind_keys([
        KeyBinding::new(ask, AskAi, Some("Editor")),
        KeyBinding::new("enter", AcceptAnswer, Some("Editor && ai")),
        KeyBinding::new(accept, AcceptAnswer, Some("Editor && ai")),
        KeyBinding::new("escape", DiscardAnswer, Some("Editor && ai")),
    ]);
}

/// What the editor asks its owner to do with an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AiEvent {
    /// Tell the user that it was copied.
    Copied,
    /// Show the note before and after it.
    Compare,
    /// Save what was typed as a command.
    SaveCommand { prompt: String, delivery: AiDelivery },
}

/// An answer on the whole note, for comparing them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiResult {
    pub before: String,
    pub after: String,
    pub delivery: AiDelivery,
}

#[derive(Default)]
pub(super) struct AiState {
    ai: Option<Entity<Ai>>,
    session: Option<Session>,
    /// The button under text that was just selected with the mouse.
    chip: bool,
}

struct Session {
    passage: Passage,
    /// The menu is under the passage, where it has more room.
    below: bool,
    /// The note when the passage was last found in it.
    note: String,
    phase: Phase,
    request: Option<Request>,
    answer: String,
    changes: Changes,
    /// The height of the buttons, which a line in the text makes room for.
    status_height: Cell<Pixels>,
}

enum Phase {
    Menu(Entity<AiMenu>, #[allow(dead_code, reason = "kept for as long as the menu")] [Subscription; 2]),
    /// The answer is coming. Dropping it stops the provider.
    Running(#[allow(dead_code, reason = "dropping it stops the request")] Task<()>),
    /// The answer is there, to accept or discard.
    Preview,
    Failed(String),
}

/// How the passage looks while AI works on it, in its own offsets.
#[derive(Default)]
struct Changes {
    tints: Vec<(Range<usize>, Tint)>,
    inserted: Vec<(usize, String)>,
}

/// The [`Changes`] on one line, in the line's offsets.
#[derive(Default)]
pub(super) struct Marks<'a> {
    tints: Vec<(Range<usize>, Tint)>,
    inserted: Vec<(usize, &'a str)>,
}

impl<'a> Marks<'a> {
    /// The marks that are in `line`, a range of the text these are in.
    pub fn on(marks: &Marks<'a>, line: &Range<usize>) -> Marks<'a> {
        let within = |at: usize| at.clamp(line.start, line.end) - line.start;
        let tints = marks.tints.iter().map(|(range, tint)| (within(range.start)..within(range.end), *tint));
        let inserted = marks.inserted.iter().filter(|(at, _)| line.start <= *at && *at <= line.end);
        Marks {
            tints: tints.filter(|(range, _)| !range.is_empty()).collect(),
            inserted: inserted.map(|(at, text)| (at - line.start, *text)).collect(),
        }
    }

    pub fn inserted(&self) -> &[(usize, &'a str)] {
        &self.inserted
    }

    /// Adds the new text to a line, and says how to colour what changed.
    pub fn show(&self, line: &mut DisplayLine, colors: &Colors) -> (Vec<Ink>, Vec<(Range<usize>, Tint)>) {
        let inserted: Vec<_> = self.inserted.iter().map(|(at, text)| line.insert(*at, text)).collect();
        let mut tints: Vec<_> = self
            .tints
            .iter()
            .map(|(range, tint)| (line.to_display(range.start)..line.to_display(range.end), *tint))
            .collect();
        tints.extend(inserted.into_iter().map(|range| (range, Tint::Inserted)));
        let inks = tints.iter().filter_map(|(range, tint)| {
            let (color, struck) = match tint {
                Tint::Target => return None,
                Tint::Deleted => (colors.destructive_default, true),
                Tint::Inserted => (colors.success_default, false),
            };
            Some(Ink { range: range.clone(), color, slanted: false, struck })
        });
        (inks.collect(), tints)
    }
}

impl Tint {
    fn color(self, colors: &Colors) -> Hsla {
        match self {
            Self::Target => colors.primary_default.opacity(0.14),
            Self::Deleted => colors.destructive_default.opacity(0.12),
            Self::Inserted => colors.success_default.opacity(0.14),
        }
    }
}

impl Session {
    fn delivery(&self) -> AiDelivery {
        self.request.as_ref().map_or(AiDelivery::Replace, |request| request.delivery)
    }

    fn inserts(&self) -> bool {
        self.delivery() == AiDelivery::InsertBelow
    }

    /// Call after the phase or the answer changed.
    fn update_changes(&mut self) {
        let mut changes = Changes::default();
        let answer = rewrite::clean(&self.answer);
        if matches!(self.phase, Phase::Preview) && !self.inserts() && !answer.is_empty() {
            let mut at = 0;
            for (change, text) in rewrite::changed_words(&self.passage.text, &answer) {
                let end = at + text.len();
                match change {
                    Change::Inserted => {
                        changes.inserted.push((at, text));
                        continue;
                    }
                    Change::Deleted => changes.tints.push((at..end, Tint::Deleted)),
                    Change::Same => {}
                }
                at = end;
            }
        } else {
            changes.tints.push((0..self.passage.text.len(), Tint::Target));
        }
        self.changes = changes;
    }

    fn edit(&self, note: &str) -> Option<rewrite::Edit> {
        let ready = matches!(self.phase, Phase::Preview);
        ready.then(|| self.passage.edit(note, &self.answer, self.inserts())).flatten()
    }
}

// What the layout asks.
impl Editor {
    pub(super) fn ai_marks(&self) -> Marks<'_> {
        let Some(session) = &self.ai.session else { return Marks::default() };
        let start = session.passage.range.start;
        let tints = session.changes.tints.iter();
        let inserted = session.changes.inserted.iter();
        Marks {
            tints: tints.map(|(r, tint)| (start + r.start..start + r.end, *tint)).collect(),
            inserted: inserted.map(|(at, text)| (start + at, text.as_str())).collect(),
        }
    }

    /// Where the line ends that the answer and its buttons go under.
    pub(super) fn ai_below(&self) -> Option<usize> {
        let session = self.ai.session.as_ref().filter(|s| !matches!(s.phase, Phase::Menu(..)))?;
        Some(session.passage.below(&self.doc.text))
    }

    /// The text to show under the passage, if any, and the height of the buttons.
    pub(super) fn ai_answer(&self) -> Option<(Option<&str>, Pixels)> {
        let session = self.ai.session.as_ref()?;
        let answer = session.answer.trim();
        // While it comes the answer is not in its place yet.
        let apart = matches!(session.phase, Phase::Running(_)) || session.inserts();
        Some((Some(answer).filter(|a| apart && !a.is_empty()), session.status_height.get()))
    }

    pub(super) fn set_ai_status_height(&self, height: Pixels) {
        if let Some(session) = &self.ai.session {
            session.status_height.set(height);
        }
    }

    /// Draws the colours behind what changes, and the box of an answer below the passage.
    pub(super) fn paint_ai(&self, layout: &Layout, colors: &Colors, window: &mut Window) {
        if self.ai.session.is_none() {
            return;
        }
        for line in &layout.lines {
            for (shaped, (range, tint)) in
                line.shaped.iter().flat_map(|s| s.tints.iter().map(move |t| (s, t)))
            {
                let radius = if *tint == Tint::Target { px(2.) } else { px(0.) };
                for span in shaped.text.spans(range.clone()) {
                    let bounds = Bounds::new(shaped.origin + span.origin, span.size);
                    window.paint_quad(fill(bounds, tint.color(colors)).corner_radii(radius));
                }
            }
            if let Some(Answer { text: Some((_, bounds)), .. }) = &line.answer {
                let color = colors.success_default;
                let bar = Edges { left: ANSWER_BAR, ..Edges::default() };
                let solid = BorderStyle::Solid;
                window.paint_quad(quad(*bounds, px(4.), color.opacity(0.1), bar, color, solid));
            }
        }
    }
}

impl Editor {
    /// Lets the user ask AI about the note.
    pub fn use_ai(&mut self, ai: Entity<Ai>, cx: &mut Context<Self>) {
        cx.observe(&ai, |_, _, cx| cx.notify()).detach();
        self.ai.ai = Some(ai);
    }

    fn can_ask_ai(&self, cx: &App) -> bool {
        self.ai.ai.as_ref().is_some_and(|ai| ai.read(cx).provider().is_some())
    }

    /// Opens the menu for the selection, or for the whole note if nothing is selected. `false`: no
    /// provider is on.
    pub fn open_ai(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(ai) = self.ai.ai.clone().filter(|_| self.can_ask_ai(cx)) else { return false };
        self.menu = None;
        self.ai.chip = false;
        ai.read(cx).prepare();
        let passage = Passage::of(&self.doc);
        let whole = passage.range == (0..self.doc.text.len());
        let menu = cx.new(|cx| AiMenu::new(ai, whole, cx));
        let focus = menu.focus_handle(cx);
        let events = [
            cx.subscribe_in(&menu, window, |this, _, event, window, cx| match event {
                AiMenuEvent::Chose(request) => this.run_ai(request.clone(), window, cx),
                AiMenuEvent::Dismissed => this.close_ai(window, cx),
            }),
            // A click anywhere else closes it.
            cx.on_blur(&focus, window, |this, _, cx| {
                if this.ai.session.as_ref().is_some_and(|s| matches!(s.phase, Phase::Menu(..))) {
                    this.ai.session = None;
                    cx.notify();
                }
            }),
        ];
        let mut session = Session {
            passage,
            below: false,
            note: self.doc.text.clone(),
            phase: Phase::Menu(menu, events),
            request: None,
            answer: String::new(),
            changes: Changes::default(),
            status_height: Cell::default(),
        };
        session.update_changes();
        self.ai.session = Some(session);
        window.focus(&focus, cx);
        cx.notify();
        true
    }

    /// Without a selection, the keys are those of the command palette.
    pub(super) fn ask_ai(&mut self, _: &AskAi, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selects_for_ai() || !self.open_ai(window, cx) {
            cx.propagate();
        }
    }

    fn selects_for_ai(&self) -> bool {
        self.cell.is_none() && !self.doc.selected_text().trim().is_empty()
    }

    fn run_ai(&mut self, request: Request, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ai) = self.ai.ai.clone() else { return };
        let Some(provider) = ai.read(cx).provider() else { return };
        let title = (self.host)(cx).note_title().unwrap_or_default();
        let note = &self.doc.text;
        let Some(session) = self.ai.session.as_mut().filter(|s| !s.passage.text.trim().is_empty()) else {
            return;
        };
        let Range { start, end } = session.passage.range;
        let before = note[..start].char_indices().rev().take(MAX_CONTEXT).last().map_or(start, |(at, _)| at);
        let after = note[end..].char_indices().nth(MAX_CONTEXT).map_or(note.len(), |(at, _)| end + at);
        // Apple's model reads little, so it gets only the text itself.
        let apple = provider == AiProvider::Apple;
        let prompt = Edit {
            action: request.action,
            text: &session.passage.text,
            note_title: &title,
            language: &ai.read(cx).settings().translate_language,
            instruction: &request.instruction,
            delivery: request.delivery,
            before: if apple { "" } else { &note[before..start] },
            after: if apple { "" } else { &note[end..after] },
        };
        session.phase = if session.passage.text.chars().count() > MAX_INPUT {
            Phase::Failed("This text is too long for AI. Select a shorter part of the note.".into())
        } else {
            let prompt = prompt.prompt();
            let mut answer =
                ai.read(cx).ask(Question { provider, instructions: EDIT_INSTRUCTIONS.into(), prompt });
            Phase::Running(cx.spawn(async move |editor, cx| {
                while let Some(said) = answer.parts.next().await {
                    editor.update(cx, |editor, cx| editor.hear_ai(said, cx)).ok();
                }
            }))
        };
        session.request = Some(request);
        session.answer.clear();
        session.update_changes();
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn hear_ai(&mut self, said: Said, cx: &mut Context<Self>) {
        let Some(session) = &mut self.ai.session else { return };
        match said {
            Said::Part(text) => session.answer.push_str(&text),
            Said::Done(Ok(answer)) => {
                session.answer = answer;
                session.phase = Phase::Preview;
            }
            Said::Done(Err(ai::Error::Cancelled)) => self.ai.session = None,
            Said::Done(Err(error)) => session.phase = Phase::Failed(error.to_string()),
        }
        if let Some(session) = &mut self.ai.session {
            session.update_changes();
        }
        cx.notify();
    }

    fn retry_ai(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(request) = self.ai.session.as_ref().and_then(|s| s.request.clone()) {
            self.run_ai(request, window, cx);
        }
    }

    /// Ends the session, and its request if that still runs.
    pub fn close_ai(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ai.session = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Puts the answer in the note, as one step to undo, and selects it.
    pub fn accept_ai(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = &self.ai.session else { return };
        // An empty answer stays, so that nothing is lost by pressing Enter.
        if session.answer.trim().is_empty() {
            return;
        }
        let edit = session.edit(&self.doc.text);
        self.ai.session = None;
        if let Some(edit) = edit {
            self.doc.edit(&[(edit.range, edit.text)]);
            self.doc.selection = edit.selection;
            self.doc.reversed = false;
            self.changed(window, cx);
        }
        cx.notify();
    }

    pub(super) fn accept_answer(&mut self, _: &AcceptAnswer, window: &mut Window, cx: &mut Context<Self>) {
        match self.ai.session.as_ref().map(|s| &s.phase) {
            Some(Phase::Preview) => self.accept_ai(window, cx),
            _ => cx.propagate(),
        }
    }

    /// Whether a key is for AI, and not for an editor mode.
    pub(super) fn takes_for_ai(&self, key: &Keystroke, cx: &App) -> bool {
        let secondary = key.modifiers.secondary(cx) && key.modifiers.number_of_modifiers() == 1;
        let phase = self.ai.session.as_ref().map(|s| &s.phase);
        match key.key.as_str() {
            "k" => secondary && self.selects_for_ai() && self.can_ask_ai(cx),
            "escape" => phase.is_some() && !key.modifiers.modified(),
            "enter" => matches!(phase, Some(Phase::Preview)) && (secondary || !key.modifiers.modified()),
            _ => false,
        }
    }

    /// Call after the text changed.
    pub(super) fn follow_ai(&mut self) {
        self.ai.chip = false;
        if let Some(session) = &mut self.ai.session {
            if session.passage.follow(&session.note, &self.doc.text) {
                session.note.clone_from(&self.doc.text);
            } else {
                self.ai.session = None;
            }
        }
    }

    /// Shows the button under the selection the mouse has just made, or no more.
    pub(super) fn offer_ai(&mut self, offer: bool, cx: &App) {
        let wants = |ai: &Entity<Ai>| ai.read(cx).settings().selection_chip;
        self.ai.chip = offer
            && self.ai.session.is_none()
            && self.selects_for_ai()
            && self.can_ask_ai(cx)
            && self.ai.ai.as_ref().is_some_and(wants);
    }

    /// Whether the button under the selection shows.
    pub fn offers_ai(&self) -> bool {
        self.ai.chip
    }

    /// The menu, while it is open.
    pub fn ai_menu(&self) -> Option<&Entity<AiMenu>> {
        match &self.ai.session.as_ref()?.phase {
            Phase::Menu(menu, _) => Some(menu),
            _ => None,
        }
    }

    /// Whether AI is working on the note, or its answer waits to be accepted.
    pub fn has_ai_status(&self) -> bool {
        self.ai.session.is_some() && self.ai_menu().is_none()
    }

    /// What has come of an answer so far.
    pub fn ai_answer_text(&self) -> Option<&str> {
        let session = self.ai.session.as_ref()?;
        Some(session.answer.as_str()).filter(|answer| !answer.is_empty())
    }

    /// Why there is no answer.
    pub fn ai_error(&self) -> Option<&str> {
        match &self.ai.session.as_ref()?.phase {
            Phase::Failed(error) => Some(error),
            _ => None,
        }
    }

    /// The note with and without the answer, if there is one.
    pub fn ai_result(&self) -> Option<AiResult> {
        let session = self.ai.session.as_ref()?;
        let before = self.doc.text.clone();
        let edit = session.edit(&before)?;
        let mut after = before.clone();
        after.replace_range(edit.range, &edit.text);
        Some(AiResult { before, after, delivery: session.delivery() })
    }
}

// What floats, and the buttons in the text.
impl Editor {
    /// The menu over the passage, or the button under the selection.
    pub(super) fn render_ai(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let view = self.scroll.bounds();
        if let Some(menu) = self.ai_menu() {
            let passage = &self.ai.session.as_ref()?.passage;
            let beside = self.caret_position(passage.range.start);
            let (at, height) = beside.unwrap_or((view.origin + point(px(30.), px(24.)), px(0.)));
            // The start of a long passage can be out of view.
            let y = at.y.max(view.top()).min((view.bottom() - height).max(view.top()));
            let target = Bounds::new(point(at.x, y), size(px(0.), height));
            // It opens above when there is room, and then stays on its side as the list gets shorter.
            let (above, under) = (target.top(), window.viewport_size().height - target.bottom());
            let (short, longer) = (above < px(menu.read(cx).height()), under > above);
            let (menu, session) = (menu.clone(), self.ai.session.as_mut()?);
            session.below |= short && longer;
            let (corner, side) = match session.below {
                true => (Anchor::TopLeft, Anchor::BottomLeft),
                false => (Anchor::BottomLeft, Anchor::TopLeft),
            };
            let menu = anchored().anchor(corner).attach(target, side).child(menu);
            return Some(deferred(menu).into_any_element());
        }
        let (at, height) = self.caret_position(self.doc.selection.end).filter(|_| self.ai.chip)?;
        if at.y < view.top() || at.y + height > view.bottom() {
            return None;
        }
        let colors = cx.colors().clone();
        let keys = if keymap::platform(cx) == Platform::Mac { "⌘K" } else { "Ctrl+K" };
        let chip = div()
            .id("ai-chip")
            .occlude()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(8.))
            .py(px(2.))
            .rounded_full()
            .border_1()
            .border_color(colors.border_default)
            .bg(colors.background_default)
            .shadow(vec![gpui::BoxShadow {
                color: gpui::black().opacity(0.12),
                offset: point(px(0.), px(2.)),
                blur_radius: px(4.),
                spread_radius: px(0.),
                inset: false,
            }])
            .text_size(cx.theme().xs())
            .line_height(px(18.))
            .text_color(colors.text_default)
            .cursor_pointer()
            .hover(|style| style.bg(colors.background_selected_solid))
            // It keeps the selection, which a press on the text would change.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_ai(window, cx);
            }))
            .child("✦ AI")
            .child(div().text_color(colors.text_subtle).child(keys));
        let target = Bounds::new(at, size(px(0.), height));
        let chip = anchored()
            .anchor(Anchor::TopLeft)
            .attach(target, Anchor::BottomLeft)
            .offset(point(px(0.), px(4.)))
            .child(chip);
        Some(deferred(chip).into_any_element())
    }

    /// What goes on, and what can be done with the answer.
    pub(super) fn render_ai_status(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let session = self.ai.session.as_ref()?;
        let request = session.request.as_ref()?;
        let colors = cx.colors().clone();
        let hint = |keys: &'static str, color: Hsla| {
            div().font_family(cx.theme().key_font()).text_color(color).child(keys)
        };
        let button = |id: &'static str, icon: Option<Icon>, label: &'static str, kind: ButtonKind| {
            // A press leaves the keyboard in the text, whose keys accept and discard.
            ui::small_button(id, icon, label, 28., kind, cx)
                .on_mouse_down(MouseButton::Left, |_: &MouseDownEvent, window, _| window.prevent_default())
        };
        let close = |this: &mut Self, _: &gpui::ClickEvent, window: &mut Window, cx: &mut Context<Self>| {
            this.close_ai(window, cx)
        };
        let save = request.is_typed().then(|| {
            let event =
                AiEvent::SaveCommand { prompt: request.instruction.clone(), delivery: request.delivery };
            button("ai-save", Some(Icon::BookmarkPlus), "Save as command", ButtonKind::Ghost)
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(EditorEvent::Ai(event.clone()))))
        });
        let retry = |kind| {
            button("ai-retry", Some(Icon::RotateCcw), "Retry", kind)
                .on_click(cx.listener(|this, _, window, cx| this.retry_ai(window, cx)))
        };
        let status = div()
            .id("ai-status")
            .block_mouse_except_scroll()
            .flex()
            .items_center()
            .rounded(px(Theme::RADIUS_LARGE))
            .border_1()
            .border_color(colors.border_default)
            .bg(colors.background_default)
            .shadow(ui::large_shadow())
            .font_family(cx.theme().ui_font.clone())
            .text_size(cx.theme().xs())
            .line_height(px(16.))
            .text_color(colors.text_default)
            .cursor_default();
        let alert = || ui::icon(Icon::CircleAlert, 14, colors.destructive_default);
        let status = match &session.phase {
            Phase::Menu(..) => return None,
            Phase::Running(_) => status
                .gap(px(8.))
                .px(px(8.))
                .py(px(6.))
                .child(ui::spinner("ai-spinner", 14, colors.primary_default))
                .child(request.progress())
                .child(
                    button("ai-stop", Some(Icon::X), "Stop", ButtonKind::Ghost)
                        .child(hint("Esc", colors.text_subtle))
                        .on_click(cx.listener(close)),
                ),
            Phase::Failed(error) => status
                .max_w(px(448.))
                .gap(px(8.))
                .px(px(8.))
                .py(px(6.))
                .child(alert())
                .child(div().flex_1().min_w_0().child(error.clone()))
                .child(retry(ButtonKind::Default))
                .children(save)
                .child(button("ai-close", None, "Close", ButtonKind::Ghost).on_click(cx.listener(close))),
            Phase::Preview => {
                let accept = if session.inserts() { "Insert" } else { "Replace" };
                let enter = hint("⏎", colors.primary_solid_foreground.opacity(0.7));
                let warning =
                    request.action.looks_cut_off(&session.passage.text, &session.answer).then(|| {
                        let says = "Much shorter than the original. Check that the end is not missing.";
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .w_full()
                            .px(px(4.))
                            .py(px(2.))
                            .child(alert())
                            .child(says)
                    });
                status
                    .flex_wrap()
                    .gap(px(4.))
                    .px(px(6.))
                    .py(px(4.))
                    .child(
                        button("ai-accept", Some(Icon::Check), accept, ButtonKind::Primary)
                            .child(enter)
                            .on_click(cx.listener(|this, _, window, cx| this.accept_ai(window, cx))),
                    )
                    .child(
                        button(
                            "ai-compare",
                            Some(Icon::GitCompareArrows),
                            "Compare changes",
                            ButtonKind::Ghost,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.ai_result().is_some() {
                                cx.emit(EditorEvent::Ai(AiEvent::Compare));
                            }
                        })),
                    )
                    .child(
                        button("ai-discard", None, "Discard", ButtonKind::Ghost)
                            .child(hint("Esc", colors.text_subtle))
                            .on_click(cx.listener(close)),
                    )
                    .child(retry(ButtonKind::Ghost))
                    .child(button("ai-copy", Some(Icon::Copy), "Copy", ButtonKind::Ghost).on_click(
                        cx.listener(|this, _, _, cx| {
                            let Some(session) = &this.ai.session else { return };
                            let answer = session.answer.trim().to_owned();
                            cx.write_to_clipboard(ClipboardItem::new_string(answer));
                            cx.emit(EditorEvent::Ai(AiEvent::Copied));
                        }),
                    ))
                    .children(save)
                    .children(warning)
            }
        };
        // As wide as its buttons, but not wider than the text.
        Some(div().flex().child(status).into_any_element())
    }
}
