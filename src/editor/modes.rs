//! Key modes such as Vim, in the editor. What the keys do is in `hackdesk_modes`; this hands them the
//! keys before anything else sees them, and draws the line at the bottom of the note.
//!
//! In a mode that takes commands, no input method is asked for, so keys do not compose text.

use super::Editor;
use super::layout::Layout;
use crate::settings::EditorMode;
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme::{ActiveTheme, Colors, Theme};
use gpui::{
    App, Bounds, BoxShadow, ClipboardItem, Context, Entity, Focusable, Hsla, IntoElement, KeyBinding,
    Keystroke, Pixels, ScrollHandle, SharedString, Subscription, Task, Window, actions, canvas, div, fill,
    outline, point, prelude::*, px, relative, rgb, size,
};
use hackdesk_document::Document;
use hackdesk_modes::{
    Command, CursorShape, Line, Mode, Panel, Screen, emacs::Emacs, helix::Helix, kakoune::Kakoune, text,
    vim::Vim,
};
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

actions!(mode_prompt, [Submit, Cancel, Older, Newer]);

/// How long a message stays.
const MESSAGE: Duration = Duration::from_secs(15);
/// The rows of a mode's menu that show at once.
const MENU_ROWS: usize = 10;

pub(super) fn bind_keys(cx: &mut App) {
    let prompt = Some("ModePrompt > TextField");
    cx.bind_keys([
        KeyBinding::new("enter", Submit, prompt),
        KeyBinding::new("escape", Cancel, prompt),
        KeyBinding::new("ctrl-c", Cancel, prompt),
        KeyBinding::new("ctrl-[", Cancel, prompt),
        KeyBinding::new("up", Older, prompt),
        KeyBinding::new("down", Newer, prompt),
    ]);
}

#[derive(Default)]
pub(super) struct Modes {
    kind: EditorMode,
    mode: Option<Box<dyn Mode>>,
    prompt: Option<PromptField>,
    /// A message, and which one it is.
    message: Option<(String, usize)>,
    messages: usize,
    /// Scroll the cursor to this part of the view's height in the next frame.
    align: Option<f32>,
    /// What to scroll to in the next frame, in place of the cursor: a match, while it is searched for.
    reveal: Option<usize>,
    /// Where the cursor of the mode's own line was drawn.
    caret: Rc<Cell<Bounds<Pixels>>>,
    _wake: Option<Task<()>>,
    _keys: Option<Subscription>,
}

struct PromptField {
    field: Entity<TextField>,
    _changed: Subscription,
}

/// The name of a key as Vim writes it. `None` for keys that are never a mode's.
fn key_name(keystroke: &Keystroke) -> Option<String> {
    let Keystroke { modifiers, key, key_char } = keystroke;
    if modifiers.platform || modifiers.function {
        return None;
    }
    let named = match key.as_str() {
        "enter" => "CR",
        "escape" => "Esc",
        "backspace" => "BS",
        "delete" => "Del",
        "tab" => "Tab",
        "left" => "Left",
        "right" => "Right",
        "up" => "Up",
        "down" => "Down",
        "home" => "Home",
        "end" => "End",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        "insert" => "Ins",
        "space" => "Space",
        key if key.chars().count() == 1 => "",
        _ => return None,
    };
    let plain = !modifiers.control && !modifiers.alt;
    if named.is_empty() || (named == "Space" && plain && !modifiers.shift) {
        let typed = key_char.clone().filter(|typed| typed.chars().count() == 1);
        let typed = typed.filter(|typed| !typed.starts_with(char::is_control));
        let shifted = || if modifiers.shift { key.to_uppercase() } else { key.clone() };
        if plain {
            return Some(if named.is_empty() { typed.unwrap_or_else(shifted) } else { " ".into() });
        }
    }
    let mut name = String::from("<");
    for (held, letter) in [(modifiers.control, "C-"), (modifiers.alt, "A-"), (modifiers.shift, "S-")] {
        if held {
            name += letter;
        }
    }
    name += if named.is_empty() { key } else { named };
    Some(name + ">")
}

/// Keys that find in the note, whatever the mode. But Emacs has all keys with Ctrl.
fn finds(keystroke: &Keystroke, mode: EditorMode) -> bool {
    let modifiers = &keystroke.modifiers;
    if mode == EditorMode::Emacs && modifiers.control {
        return false;
    }
    let secondary = if cfg!(target_os = "macos") { modifiers.platform } else { modifiers.control };
    keystroke.key == "f3"
        || secondary
            && !modifiers.alt
            && match keystroke.key.as_str() {
                "f" => !modifiers.shift,
                "g" => true,
                _ => false,
            }
}

/// The window, as a mode sees it.
struct View<'a> {
    layout: Option<Rc<Layout>>,
    scroll: ScrollHandle,
    align: Option<f32>,
    /// It scrolled, so the cursor does not have to be followed.
    scrolled: bool,
    /// What to do once the key is done.
    commands: Vec<Command>,
    cx: &'a mut App,
}

impl View<'_> {
    fn scroll_by(&mut self, by: Pixels) {
        let offset = self.scroll.offset();
        let y = (offset.y - by).clamp(-self.scroll.max_offset().y, px(0.));
        self.scroll.set_offset(point(offset.x, y));
        self.scrolled = true;
    }
}

impl Screen for View<'_> {
    fn move_rows(&mut self, doc: &Document, offset: usize, rows: isize) -> usize {
        let caret = self.layout.as_ref().and_then(|layout| Some((layout, layout.caret(offset)?.0)));
        let Some((layout, caret)) = caret else { return text::line_step(&doc.text, offset, rows) };
        (0..rows.unsigned_abs()).fold(offset, |at, _| layout.next_row(at, caret.x, rows > 0))
    }

    fn move_page(&mut self, doc: &Document, offset: usize, pages: f32) -> usize {
        let caret = self.layout.as_ref().and_then(|layout| Some((layout, layout.caret(offset)?)));
        let Some((layout, (caret, height))) = caret else { return offset };
        let by = self.scroll.bounds().size.height * pages;
        let y = caret.y + height / 2. + by;
        let to = if y < layout.bounds.top() {
            0
        } else if y > layout.bounds.bottom() {
            doc.text.len()
        } else {
            layout.offset_at(point(caret.x, y))
        };
        // Lines out of view are not laid out: there the column counts.
        let to = if text::line_start(&doc.text, to) == to {
            text::at_column(&doc.text, to, text::column(&doc.text, offset))
        } else {
            to
        };
        self.scroll_by(by);
        self.scrolled = false;
        to
    }

    fn row_at(&self, part: f32) -> usize {
        let view = self.scroll.bounds();
        let inside = view.size.height - px(24.);
        self.layout.as_ref().map_or(0, |layout| {
            layout.offset_at(point(layout.bounds.left(), view.top() + px(12.) + inside * part))
        })
    }

    fn scroll_to_cursor(&mut self, part: f32) {
        self.align = Some(part);
        self.scrolled = true;
    }

    fn scroll_rows(&mut self, rows: isize) {
        let row = self.cx.theme().editor_size * 1.6;
        self.scroll_by(px(row * rows as f32));
    }

    fn clipboard(&mut self) -> Option<String> {
        self.cx.read_from_clipboard()?.text()
    }

    fn copy(&mut self, text: &str) {
        self.cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
    }

    fn run(&mut self, command: Command) {
        self.commands.push(command);
    }
}

impl Editor {
    /// Chooses what the keys do.
    pub fn set_mode(&mut self, kind: EditorMode, cx: &mut Context<Self>) {
        if self.modes.kind == kind {
            return;
        }
        if let Some(mut mode) = self.modes.mode.take() {
            mode.leave(&mut self.doc);
        }
        let mode: Option<Box<dyn Mode>> = match kind {
            EditorMode::Vim => Some(Box::new(Vim::default())),
            EditorMode::Kakoune => Some(Box::new(Kakoune::default())),
            EditorMode::Helix => Some(Box::new(Helix::default())),
            EditorMode::Emacs => Some(Box::new(Emacs::default())),
            EditorMode::Standard => None,
        };
        let keys = mode.is_some().then(|| {
            let editor = cx.weak_entity();
            let focus = self.focus_handle.clone();
            cx.intercept_keystrokes(move |event, window, cx| {
                if !focus.is_focused(window) {
                    return;
                }
                let done = editor.update(cx, |editor, cx| editor.mode_key(&event.keystroke, window, cx));
                if done.unwrap_or(false) {
                    cx.stop_propagation();
                }
            })
        });
        self.modes = Modes { kind, mode, _keys: keys, ..Modes::default() };
        self.sync_mode();
        cx.notify();
    }

    /// Whether typed text goes into the note, rather than being commands.
    pub(super) fn types(&self) -> bool {
        self.cell.is_some() || self.modes.mode.as_ref().is_none_or(|mode| mode.types())
    }

    pub(super) fn before_typing(&mut self, text: &str) {
        if let Some(mode) = &mut self.modes.mode {
            mode.before_typing(&mut self.doc, text);
        }
    }

    /// Tells the mode that the selection changed. Not while the mouse still selects.
    pub(super) fn sync_mode(&mut self) {
        if !self.selecting
            && self.cell.is_none()
            && let Some(mode) = &mut self.modes.mode
        {
            mode.sync(&mut self.doc);
        }
    }

    /// The offset to bring into view in this frame, if there is one.
    pub(super) fn take_followed(&mut self) -> Option<usize> {
        let place = self.modes.reveal.take();
        std::mem::take(&mut self.follow_cursor).then(|| place.unwrap_or(self.drawn_cursor().0))
    }

    /// Where the cursor goes in this frame: a part of the view's height.
    pub(super) fn take_align(&mut self) -> Option<(usize, f32)> {
        self.modes.align.take().map(|part| (self.drawn_cursor().0, part))
    }

    /// Where the cursor is drawn, and how.
    pub(super) fn drawn_cursor(&self) -> (usize, CursorShape) {
        match &self.modes.mode {
            Some(mode) if self.cell.is_none() => mode.cursor(&self.doc),
            _ => (self.doc.cursor(), CursorShape::Bar),
        }
    }

    fn mode_key(&mut self, keystroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let finds =
            finds(keystroke, self.modes.kind) || (keystroke.key == "escape" && self.find_field().is_some());
        if self.cell.is_some() || finds || self.takes_for_ai(keystroke, cx) {
            return false;
        }
        let Some(key) = key_name(keystroke) else { return false };
        // The keys of the completion menu.
        if self.menu.is_some() && matches!(key.as_str(), "<Up>" | "<Down>" | "<CR>" | "<Tab>") {
            return false;
        }
        let menu = if key == "<BS>" { self.menu.take() } else { None };
        let done = self.with_mode(window, cx, |mode, doc, view| mode.key(doc, view, &key));
        match menu {
            Some(menu) if done => self.refresh_completions(menu, cx),
            Some(menu) => self.menu = Some(menu),
            None => {}
        }
        done
    }

    /// Gives text typed at `range` to the mode. `false`: it does not want it.
    pub(super) fn type_in_mode(
        &mut self,
        range: &Range<usize>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // The system can also put text elsewhere, such as a corrected word.
        let here = *range == self.doc.selection || Some(range) == self.doc.marked.as_ref();
        (here || self.mode_asks())
            && self.with_mode(window, cx, |mode, doc, view| mode.typed(doc, view, text))
    }

    /// Gives text that is still composed to the mode. `false`: it is for the note.
    pub(super) fn compose_in_mode(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let taken = self.cell.is_none() && self.modes.mode.as_mut().is_some_and(|mode| mode.composing(text));
        if taken {
            cx.notify();
        }
        taken
    }

    /// The line that the mode has the user type, unless it uses a text box.
    fn mode_input(&self) -> Option<Line> {
        self.modes.mode.as_ref()?.panel().line
    }

    pub(super) fn mode_asks(&self) -> bool {
        self.cell.is_none() && self.mode_input().is_some()
    }

    /// Gives pasted text to the mode. `false`: it does not want it.
    pub(super) fn paste_in_mode(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.with_mode(window, cx, |mode, doc, view| mode.pasted(doc, view, text))
    }

    pub(super) fn composed_in_mode(&self) -> Option<String> {
        self.mode_input().map(|line| line.composed).filter(|text| !text.is_empty())
    }

    /// Where the cursor of that line is.
    pub(super) fn mode_caret(&self) -> Bounds<Pixels> {
        self.modes.caret.get()
    }

    /// Lets the mode go on after a moment, if it has to.
    fn wake_mode_later(&mut self, window: &Window, cx: &mut Context<Self>) {
        let wait = self.modes.mode.as_ref().and_then(|mode| mode.wait());
        self.modes._wake = wait.map(|wait| {
            cx.spawn_in(window, async move |editor, cx| {
                cx.background_executor().timer(wait).await;
                let _ = editor.update_in(cx, |editor, window, cx| {
                    // Nothing moved, so the view stays as it is.
                    let (follow, align) = (editor.follow_cursor, editor.modes.align);
                    editor.with_mode(window, cx, |mode, doc, view| {
                        mode.wake(doc, view);
                        true
                    });
                    (editor.follow_cursor, editor.modes.align) = (follow, align);
                });
            })
        });
    }

    /// Lets the mode do something, and then what the editor has to do after it. `false`: it did
    /// nothing.
    fn with_mode(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut dyn Mode, &mut Document, &mut View) -> bool,
    ) -> bool {
        let Some(mut mode) = self.modes.mode.take() else { return false };
        let (text, from) = (self.doc.text.clone(), self.doc.cursor());
        let mut view = View {
            layout: self.layout.clone(),
            scroll: self.scroll.clone(),
            align: None,
            scrolled: false,
            commands: Vec::new(),
            cx,
        };
        let done = run(mode.as_mut(), &mut self.doc, &mut view);
        let View { align, scrolled, commands, .. } = view;
        let (error, asks) = (mode.status().error, mode.prompt().cloned());
        self.modes.mode = Some(mode);
        if !done {
            return false;
        }
        if text != self.doc.text {
            self.changed(window, cx);
        } else if from != self.doc.cursor() {
            self.goal_x = None;
            self.pass_table(from);
            self.moved(window, cx);
        }
        self.modes.align = align;
        self.follow_cursor = !scrolled;
        self.wake_mode_later(window, cx);
        if let Some(error) = error {
            self.show_message(error, cx);
        }
        match asks {
            Some(prompt) if self.modes.prompt.is_none() => self.open_prompt(&prompt.text, window, cx),
            None => self.close_prompt(window, cx),
            _ => {}
        }
        for command in commands {
            self.run_for_mode(command, window, cx);
        }
        cx.notify();
        true
    }

    fn run_for_mode(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::Save => self.save(&super::Save, window, cx),
            Command::Find => self.find(window, cx),
            Command::FindNext => self.find_step(true, window, cx),
            Command::FindPrevious => self.find_step(false, window, cx),
            Command::Enter => self.enter(&super::Enter, window, cx),
            Command::Comment => self.edit_lines(Document::toggle_comment, window, cx),
            Command::Complete => self.ask_completions(true, cx),
            Command::Rows { rows, extend } => {
                for _ in 0..rows.unsigned_abs() {
                    self.vertical(rows.signum() as i32, extend, window, cx);
                }
            }
        }
    }

    /// A table is drawn as a whole, so a cursor that steps into its source goes on to the other side.
    fn pass_table(&mut self, from: usize) {
        if !self.doc.selection.is_empty() {
            return;
        }
        let (line, was) = (self.line_of(self.doc.cursor()), self.line_of(from));
        if line.abs_diff(was) != 1 {
            return;
        }
        let Some(table) = self.analysis.tables.iter().find(|table| table.lines.contains(&line)) else {
            return;
        };
        let beyond = if line > was { Some(table.lines.end) } else { table.lines.start.checked_sub(1) };
        let beyond = beyond.and_then(|line| self.line_ranges.get(line));
        let to = beyond.map_or(from, |line| line.start);
        self.doc.move_to(to, false);
        self.sync_mode();
    }

    fn show_message(&mut self, message: String, cx: &mut Context<Self>) {
        self.modes.messages += 1;
        let which = self.modes.messages;
        self.modes.message = Some((message, which));
        cx.spawn(async move |editor, cx| {
            cx.background_executor().timer(MESSAGE).await;
            let _ = editor.update(cx, |editor, cx| {
                if editor.modes.message.as_ref().is_some_and(|(_, shown)| *shown == which) {
                    editor.modes.message = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // The prompt.

    fn open_prompt(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.modes.message = None;
        let field = cx.new(|cx| TextField::new(text, "", cx));
        let _changed = cx.subscribe(&field, |editor, field, _: &TextFieldEvent, cx| {
            let text = field.read(cx).text().to_owned();
            let Some(mode) = &mut editor.modes.mode else { return };
            if let Some(found) = mode.prompt_changed(&editor.doc, &text) {
                editor.modes.reveal = Some(found);
                editor.follow_cursor = true;
            }
            cx.notify();
        });
        window.focus(&field.focus_handle(cx), cx);
        self.modes.prompt = Some(PromptField { field, _changed });
    }

    fn close_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = self.modes.prompt.take() else { return };
        if prompt.field.focus_handle(cx).is_focused(window) {
            window.focus(&self.focus_handle, cx);
        }
    }

    fn submit_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self.modes.prompt.as_ref().map(|p| p.field.read(cx).text().to_owned()) else {
            return;
        };
        self.with_mode(window, cx, |mode, doc, view| {
            mode.submit(doc, view, &text);
            true
        });
    }

    fn cancel_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mode) = &mut self.modes.mode {
            mode.cancel_prompt();
        }
        self.follow_cursor = true;
        self.close_prompt(window, cx);
        cx.notify();
    }

    fn step_prompt(&mut self, older: bool, cx: &mut Context<Self>) {
        let (Some(prompt), Some(mode)) = (&self.modes.prompt, &mut self.modes.mode) else { return };
        let typed = prompt.field.read(cx).text().to_owned();
        if let Some(text) = mode.prompt_history(&typed, older) {
            prompt.field.update(cx, |field, cx| field.set_text(text, cx));
        }
    }

    /// What a mode shows besides the note.
    pub fn mode_panel(&self) -> Option<Panel> {
        Some(self.modes.mode.as_ref()?.panel())
    }

    /// What the line at the bottom of the note says first.
    pub fn mode_line(&self) -> Option<String> {
        let mode = self.modes.mode.as_ref()?;
        if let Some(line) = mode.panel().line {
            return Some(line.label + line.text.as_str());
        }
        let message = self.modes.message.as_ref().map(|(message, _)| message.clone());
        let message = message.or(mode.status().message.map(|(message, _)| message));
        Some(match mode.prompt() {
            Some(prompt) => prompt.label.clone(),
            None => message.unwrap_or(mode.status().state),
        })
    }

    /// The line at the bottom of the note: the mode, or what it asks for.
    pub(super) fn render_mode(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let mode = self.modes.mode.as_ref()?;
        let status = mode.status();
        // Emacs has nothing to say there.
        if self.modes.kind == EditorMode::Emacs {
            return None;
        }
        let colors = cx.colors().clone();
        let theme = cx.theme();
        let panel = div()
            .flex_none()
            .min_h(px(32.))
            .border_t_1()
            .border_color(colors.border_subtle)
            .bg(colors.background_default)
            .flex()
            .items_center()
            .font_family(theme.code_font.clone())
            .text_size(px(f32::from(theme.sm()) - 2.))
            .text_color(colors.text_subtle);
        let pending = SharedString::from(status.pending);
        let Some((asked, prompt)) = mode.prompt().zip(self.modes.prompt.as_ref()) else {
            let message = self.modes.message.as_ref().map(|(message, _)| SharedString::from(message));
            let state = match message {
                Some(message) => div().text_color(rgb(0xff0000)).child(message),
                None => div().child(SharedString::from(status.state)),
            };
            let row = || panel_row().px(px(16.)).justify_between();
            let has_place = !status.place.is_empty();
            let register = (!status.register.is_empty()).then(|| SharedString::from(status.register));
            let state = div().flex().gap(px(12.)).child(state).children(register);
            let pending = div().when(has_place, |keys| keys.text_color(colors.text_default)).child(pending);
            let place = has_place.then(|| SharedString::from(status.place));
            let state = row().child(state).child(div().flex().gap(px(12.)).child(pending).children(place));
            let shown = mode.panel();
            let message = status.message.map(|(message, error)| {
                row().when(error, |row| row.text_color(rgb(0xff0000))).child(SharedString::from(message))
            });
            let line = shown.line.map(|line| self.render_line(line, &colors)).or(message);
            let menu = (!shown.menu.is_empty()).then(|| {
                let menu = render_menu(&shown.menu, shown.selected, shown.about, &colors);
                div().px(px(16.)).py(px(6.)).border_b_1().border_color(colors.border_subtle).child(menu)
            });
            return Some(panel.flex_col().items_stretch().children(menu).child(state).children(line));
        };
        let focused = prompt.field.focus_handle(cx).is_focused(window);
        let field = div()
            .flex_1()
            .min_w_0()
            .h(px(26.))
            .px(px(9.))
            .flex()
            .items_center()
            .border_1()
            .border_color(if focused { colors.focus_ring } else { colors.border_default })
            .rounded(px(Theme::RADIUS))
            .bg(colors.background_default)
            .text_color(colors.text_default)
            .when(focused, |d| d.shadow(vec![ring(&colors)]))
            .child(prompt.field.clone());
        let label = SharedString::from(asked.label.clone());
        let panel = panel
            .key_context("ModePrompt")
            .on_action(cx.listener(|this, _: &Submit, window, cx| this.submit_prompt(window, cx)))
            .on_action(cx.listener(|this, _: &Cancel, window, cx| this.cancel_prompt(window, cx)))
            .on_action(cx.listener(|this, _: &Older, _, cx| this.step_prompt(true, cx)))
            .on_action(cx.listener(|this, _: &Newer, _, cx| this.step_prompt(false, cx)))
            .pt(px(4.))
            .px(px(16.))
            .pb(px(6.))
            .child(div().mr(px(8.)).child(label))
            .child(field)
            .child(pending);
        Some(panel)
    }

    /// The line that the user types for the mode, such as Kakoune's `:`. The mode has its text.
    fn render_line(&self, line: Line, colors: &Colors) -> gpui::Div {
        let caret = self.modes.caret.clone();
        let color = colors.primary_default;
        let caret = canvas(
            move |bounds, _, _| caret.set(bounds),
            move |bounds, _, window, _| window.paint_quad(fill(bounds, color)),
        );
        let (before, after) = line.text.split_at(line.cursor);
        let part = |text: &str| div().child(SharedString::from(text.replace(' ', "\u{a0}")));
        let field = div()
            .flex_1()
            .min_w_0()
            .h(px(26.))
            .flex()
            .items_center()
            .whitespace_nowrap()
            .overflow_hidden()
            .border_1()
            .border_color(colors.focus_ring)
            .rounded(px(Theme::RADIUS))
            .bg(colors.background_default)
            .text_color(colors.text_default)
            .shadow(vec![ring(colors)])
            .child(part(before))
            .child(part(&line.composed).underline())
            .child(div().flex_none().w(px(1.2)).h(px(16.)).child(caret.size_full()))
            .child(part(after))
            .when(line.text.is_empty() && line.composed.is_empty(), |field| {
                field.child(part(&line.hint).text_color(colors.text_subtler))
            });
        panel_row().px(px(16.)).pb(px(3.)).gap(px(6.)).child(part(&line.label)).child(field)
    }

    /// Help that a mode shows, such as the keys that can follow: over the end of the note.
    pub(super) fn render_mode_help(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (title, lines) = self.modes.mode.as_ref()?.panel().help?;
        let (colors, theme) = (cx.colors().clone(), cx.theme());
        let line = |text: &str| div().child(SharedString::from(text.replace(' ', "\u{a0}")));
        let help = div()
            .absolute()
            .right(px(16.))
            .bottom(px(8.))
            .max_w_full()
            .occlude()
            .px(px(12.))
            .py(px(8.))
            .bg(colors.background_raised)
            .border_1()
            .border_color(colors.border_default)
            .rounded(px(Theme::RADIUS_SMALL))
            .shadow(crate::ui::raised_shadow())
            .font_family(theme.code_font.clone())
            .text_size(px(f32::from(theme.sm()) - 2.))
            .line_height(px(18.))
            .text_color(colors.text_default)
            .when(!title.is_empty(), |help| {
                help.child(line(&title).text_color(colors.text_subtle).pb(px(4.)))
            })
            .children(lines.lines().map(line));
        Some(help)
    }

    /// The places a mode is at besides the document's selection.
    pub(super) fn mode_places(&self) -> Vec<std::ops::Range<usize>> {
        let Some(mode) = &self.modes.mode else { return Vec::new() };
        let cursors = mode.cursors(&self.doc).into_iter().map(|at| at..at);
        cursors.chain(mode.blocks(&self.doc)).collect()
    }

    /// The parts a mode selected, if there are more than one.
    fn mode_blocks(&self) -> Vec<std::ops::Range<usize>> {
        self.modes.mode.as_ref().map(|mode| mode.blocks(&self.doc)).unwrap_or_default()
    }

    /// The width of a block cursor where there is no character, and how strong cursors are. Both as in
    /// HackDesk, whose modes differ.
    fn cursor_look(&self) -> (Pixels, f32) {
        match self.modes.kind {
            EditorMode::Vim | EditorMode::Emacs => (px(4.), 0.55),
            EditorMode::Helix => (px(8.4), 0.55),
            _ => (px(8.4), 0.7),
        }
    }

    /// Draws the cursors of a mode, `behind` the text or over it. Helix's are behind it.
    pub(super) fn paint_mode(
        &self,
        layout: &Layout,
        behind: bool,
        focused: bool,
        colors: &Colors,
        window: &mut Window,
    ) {
        let now = self.cell.is_none() && behind == (self.modes.kind == EditorMode::Helix);
        let Some(mode) = self.modes.mode.as_ref().filter(|_| now) else { return };
        let (at, shape) = mode.cursor(&self.doc);
        let strength = self.cursor_look().1;
        // Helix draws them all alike.
        let others = if self.modes.kind == EditorMode::Helix { strength } else { strength / 2. };
        for other in mode.cursors(&self.doc) {
            self.paint_cursor(layout, other, shape, focused, colors.primary_default.opacity(others), window);
        }
        // A bar is drawn like the cursor without a mode.
        if shape != CursorShape::Bar {
            self.paint_cursor(layout, at, shape, focused, colors.primary_default.opacity(strength), window);
        }
    }

    fn paint_cursor(
        &self,
        layout: &Layout,
        at: usize,
        shape: CursorShape,
        focused: bool,
        color: Hsla,
        window: &mut Window,
    ) {
        let Some((corner, height)) = layout.caret(at) else { return };
        let over = layout.spans(&(at..text::after(&self.doc.text, at)));
        let width =
            over.first().map(|b| b.size.width).filter(|w| *w > px(0.)).unwrap_or(self.cursor_look().0);
        let width = if shape == CursorShape::Bar { px(1.2) } else { width };
        let mut bounds = Bounds::new(corner, size(width, height));
        if shape == CursorShape::HalfBlock {
            bounds.origin.y += height / 2.;
            bounds.size.height = height / 2.;
        }
        if focused {
            window.paint_quad(fill(bounds, color));
        } else {
            window.paint_quad(outline(bounds, color.opacity(1.), gpui::BorderStyle::Solid));
        }
    }

    /// Draws what a mode searched for and the parts of its selection, behind the text.
    pub(super) fn paint_mode_marks(&self, layout: &Layout, colors: &Colors, window: &mut Window) {
        let Some(mode) = &self.modes.mode else { return };
        for block in self.mode_blocks() {
            for bounds in layout.spans(&block) {
                window.paint_quad(fill(bounds, colors.selection()));
            }
        }
        let Some(view) = layout.source_in_view(window.content_mask().bounds) else { return };
        if let Some(query) = mode.searched() {
            for found in query.find_iter(&self.doc.text[view.clone()]).filter(|found| !found.is_empty()) {
                let range = found.start() + view.start..found.end() + view.start;
                super::find::paint(layout, &range, colors.primary_default.opacity(0.26), None, window);
            }
        }
    }
}

/// A row of the lines at the bottom of the note.
fn panel_row() -> gpui::Div {
    div().h(px(31.)).flex().items_center()
}

/// What a line can become, in columns, below what it would do.
fn render_menu(
    items: &[String],
    selected: Option<usize>,
    about: Option<String>,
    colors: &Colors,
) -> impl IntoElement + use<> {
    let longest = items.iter().map(|item| item.chars().count()).max().unwrap_or(0);
    // As many columns as fit in a narrow pane.
    let columns = (72 / (longest + 2)).clamp(1, 4);
    let row = selected.unwrap_or(0) / columns;
    let first = (row + 1).saturating_sub(MENU_ROWS) * columns;
    let shown = items.iter().enumerate().skip(first).take(MENU_ROWS * columns);
    let cells = shown.map(|(i, item)| {
        let cell = div().w(relative(1. / columns as f32)).truncate();
        let cell = cell.when(selected == Some(i), |cell| cell.bg(colors.element_bg_hover));
        cell.child(SharedString::from(item.clone()))
    });
    div()
        .flex()
        .flex_wrap()
        .line_height(px(17.))
        .text_color(colors.text_default)
        .border_1()
        .border_color(colors.border_default)
        .rounded(px(Theme::RADIUS))
        .overflow_hidden()
        .children(about.map(|about| {
            let lines = about.lines().map(|line| div().child(SharedString::from(line.to_owned())));
            let about = div().w_full().px(px(8.)).py(px(2.)).text_color(colors.text_subtle);
            about.border_b_1().border_color(colors.border_default).children(lines.collect::<Vec<_>>())
        }))
        .children(cells)
}

fn ring(colors: &Colors) -> BoxShadow {
    BoxShadow {
        color: colors.focus_ring.opacity(0.26),
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(2.),
        inset: false,
    }
}
