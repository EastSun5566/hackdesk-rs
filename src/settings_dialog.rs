//! The settings dialog (Cmd-,): a search box and a list of pages on the left, the chosen page on the
//! right. A port of HackDesk's `SettingsDialog`; each page is a module below, built from [`parts`].
//!
//! As in HackDesk, each change saves at once; there is no Save button. The dialog does not save
//! itself: it emits a [`SettingsDialogEvent`], and the workbench saves the change and hands the saved
//! settings back with [`SettingsDialog::set_settings`].
//!
//! Tab moves between the controls, and Up and Down between the pages and the choices of a list.

mod ai;
mod appearance;
mod fonts;
mod pages;
mod parts;
mod search;
mod shortcuts;

use crate::ai::Ai;
use crate::assets::Icon;
use crate::dialog::{CloseDialog, tab_inside};
use crate::hackmd::TokenOrigin;
use crate::hints::{Control, Target, tab_stop_without_code};
use crate::menu::Menu;
use crate::note_dialogs::CommandForm;
use crate::preferences::Preferences;
use crate::scrollbar::{gutter, scrollbar};
use crate::settings::{AiCommand, EditorMode, SafeSettings, ThemeMode, Update, VaultChange};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme::{ActiveTheme, Theme};
use crate::ui::{self, ButtonKind};
pub use ai::AiQuestion;
pub use appearance::FontOf;
use gpui::{
    AnyElement, App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    IntoElement, KeyDownEvent, PathPromptOptions, Render, ScrollHandle, SharedString, Subscription, Window,
    div, prelude::*, px,
};
pub use pages::reset_question;
pub(crate) use parts::{Section, caption, field, label, segments, select_box, text_area};
use search::Found;

/// A page of the dialog, in HackDesk's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    General,
    Editor,
    Shortcuts,
    Appearance,
    Vault,
    Hackmd,
    Ai,
    Dictation,
    Plugins,
    Advanced,
}

impl Page {
    pub const ALL: [Page; 10] = [
        Page::General,
        Page::Editor,
        Page::Shortcuts,
        Page::Appearance,
        Page::Vault,
        Page::Hackmd,
        Page::Ai,
        Page::Dictation,
        Page::Plugins,
        Page::Advanced,
    ];

    /// The name in the page list.
    pub fn label(self) -> &'static str {
        match self {
            Page::General => "General",
            Page::Editor => "Editor",
            Page::Shortcuts => "Shortcuts",
            Page::Appearance => "Appearance",
            Page::Vault => "Vault",
            Page::Hackmd => "HackMD",
            Page::Ai => "AI (Experimental)",
            Page::Dictation => "Dictation (Experimental)",
            Page::Plugins => "Plugins",
            Page::Advanced => "Advanced",
        }
    }

    /// The page's heading, where it says more than the label.
    fn heading(self) -> &'static str {
        match self {
            Page::Vault => "Local Vault",
            page => page.label(),
        }
    }

    fn icon(self) -> Icon {
        match self {
            Page::General => Icon::Settings,
            Page::Editor => Icon::Keyboard,
            Page::Shortcuts => Icon::Command,
            Page::Appearance => Icon::Monitor,
            Page::Vault => Icon::FolderOpen,
            Page::Hackmd => Icon::Shield,
            Page::Ai => Icon::Sparkles,
            Page::Dictation => Icon::Mic,
            Page::Plugins => Icon::Blocks,
            Page::Advanced => Icon::Zap,
        }
    }

    /// The page a command such as `open-settings.editor` names.
    pub fn from_id(id: &str) -> Option<Page> {
        let ids = [
            "general",
            "editor",
            "shortcuts",
            "appearance",
            "vault",
            "hackmd",
            "ai",
            "dictation",
            "plugins",
            "advanced",
        ];
        ids.iter().position(|known| *known == id).map(|i| Page::ALL[i])
    }
}

/// What the dialog asks of the workbench.
#[derive(Clone, Debug)]
pub enum SettingsDialogEvent {
    /// Save this change.
    Update(Box<Update>),
    Prefer(Box<Preferences>),
    /// Remove the HackMD notes kept on this computer.
    ClearCopies,
    /// Ask first, then call [`SettingsDialog::reset`].
    AskReset(Reset),
    /// Ask first, then call [`SettingsDialog::agree`].
    Ask(AiQuestion),
    /// Show the form of an AI command, and save what was filled in.
    EditCommand(CommandForm, AiCommand),
    /// Read the open folder again.
    Refresh,
    Close,
}

/// Which settings go back to their defaults: one page's, or all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reset(pub Option<Page>);

pub struct SettingsDialog {
    focus_handle: FocusHandle,
    pub page: Page,
    settings: SafeSettings,
    preferences: Preferences,
    scroll: ScrollHandle,
    search: Entity<TextField>,
    /// What the search found, and which of it Enter opens.
    found: Vec<Found>,
    found_selected: usize,
    title: Entity<TextField>,
    shortcuts: shortcuts::Shortcuts,
    appearance: appearance::Fields,
    ai: ai::AiPage,
    /// The open list to choose from, by the name of its box.
    menu: Option<(&'static str, Entity<Menu>, Subscription)>,
    hackmd: Option<HackmdAccount>,
    /// How many notes the open folder has.
    note_count: Option<usize>,
    /// The HackMD notes kept on this computer.
    copies: Option<crate::search::Status>,
    _events: Vec<Subscription>,
}

/// What Settings › HackMD shows about the account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HackmdAccount {
    pub origin: TokenOrigin,
    /// The signed-in user's name and username, once read.
    pub user: Option<(String, String)>,
}

impl EventEmitter<SettingsDialogEvent> for SettingsDialog {}

impl SettingsDialog {
    pub fn new(
        settings: SafeSettings,
        preferences: Preferences,
        ai: Entity<Ai>,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| TextField::new("", "Search settings", cx).form_field());
        let title = cx.new(|cx| TextField::new(settings.title.clone(), "", cx).form_field());
        let mut events = vec![
            cx.subscribe(&search, |this, _, TextFieldEvent::Changed, cx| this.look_for(cx)),
            cx.subscribe(&title, |this, title, TextFieldEvent::Changed, cx| {
                // An empty title is not saved, as in HackDesk; the saved one stays.
                let text = title.read(cx).text().trim().to_owned();
                if !text.is_empty() {
                    this.save(Update { title: Some(text), ..Update::default() }, cx);
                }
                cx.notify();
            }),
        ];
        let shortcuts = shortcuts::Shortcuts::new(&mut events, cx);
        let appearance = appearance::Fields::new(&settings.appearance, &mut events, cx);
        Self {
            focus_handle: cx.focus_handle(),
            page: Page::General,
            settings,
            preferences,
            scroll: ScrollHandle::new(),
            search,
            found: Vec::new(),
            found_selected: 0,
            title,
            shortcuts,
            appearance,
            ai: ai::AiPage::new(ai),
            menu: None,
            hackmd: None,
            note_count: None,
            copies: None,
            _events: events,
        }
    }

    /// The settings as saved, after a change.
    pub fn set_settings(&mut self, settings: SafeSettings, cx: &mut Context<Self>) {
        self.settings = settings;
        self.follow_ai_settings(cx);
        cx.notify();
    }

    pub fn hackmd(&self) -> Option<&HackmdAccount> {
        self.hackmd.as_ref()
    }

    /// The HackMD account to show; `None` without a token.
    pub fn set_hackmd(&mut self, account: Option<HackmdAccount>, cx: &mut Context<Self>) {
        self.hackmd = account;
        cx.notify();
    }

    pub fn set_note_counts(
        &mut self,
        count: Option<usize>,
        copies: Option<crate::search::Status>,
        cx: &mut Context<Self>,
    ) {
        (self.note_count, self.copies) = (count, copies);
        cx.notify();
    }

    pub fn show(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        self.scroll = ScrollHandle::new();
        self.stop_recording(cx);
        cx.notify();
    }

    /// Whether a menu is open or keys are being recorded.
    pub(crate) fn is_busy(&self) -> bool {
        self.menu.is_some() || self.is_recording()
    }

    /// The dialog's own handle, which comes before its controls.
    pub(crate) fn panel_focus(&self) -> FocusHandle {
        self.focus_handle.clone()
    }

    pub fn page(&self) -> Page {
        self.page
    }

    /// The window title's text box.
    pub fn title_field(&self) -> &Entity<TextField> {
        &self.title
    }

    /// The box that searches the settings.
    pub fn search_field(&self) -> &Entity<TextField> {
        &self.search
    }

    pub fn preferences(&self) -> &Preferences {
        &self.preferences
    }

    /// Changes choices kept on this computer.
    pub fn prefer(&mut self, change: impl FnOnce(&mut Preferences), cx: &mut Context<Self>) {
        change(&mut self.preferences);
        cx.emit(SettingsDialogEvent::Prefer(Box::new(self.preferences.clone())));
        cx.notify();
    }

    pub fn set_editor_mode(&mut self, mode: EditorMode, cx: &mut Context<Self>) {
        self.save(Update { editor: Some(crate::settings::Editor { mode }), ..Update::default() }, cx);
    }

    pub fn set_theme_mode(&mut self, theme: ThemeMode, cx: &mut Context<Self>) {
        self.change_appearance(|appearance| appearance.theme = theme, cx);
    }

    /// Adds a folder to the Local Vault list and opens it; a known folder is only opened.
    pub fn choose_folder(&mut self, path: &str, cx: &mut Context<Self>) {
        self.save(Update { vault: Some(VaultChange::Choose(path.to_owned())), ..Update::default() }, cx);
    }

    pub fn open_vault(&mut self, id: &str, cx: &mut Context<Self>) {
        self.save(Update { vault: Some(VaultChange::Activate(id.to_owned())), ..Update::default() }, cx);
    }

    pub fn forget_vault(&mut self, id: &str, cx: &mut Context<Self>) {
        self.save(Update { vault: Some(VaultChange::Remove(id.to_owned())), ..Update::default() }, cx);
    }

    /// Asks before settings go back to their defaults: a page's, or all.
    pub fn ask_reset(&mut self, page: Option<Page>, cx: &mut Context<Self>) {
        cx.emit(SettingsDialogEvent::AskReset(Reset(page)));
    }

    fn save(&mut self, update: Update, cx: &mut Context<Self>) {
        cx.emit(SettingsDialogEvent::Update(Box::new(update)));
    }

    fn close(&mut self, _: &CloseDialog, _: &mut Window, cx: &mut Context<Self>) {
        if self.search.read(cx).text().is_empty() {
            cx.emit(SettingsDialogEvent::Close);
        } else {
            self.leave_search(cx);
        }
    }

    /// Asks the system for a folder to add.
    fn pick_folder(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open Folder".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(path) = paths.first().and_then(|p| p.to_str()).map(str::to_owned) else { return };
            this.update(cx, |this, cx| this.choose_folder(&path, cx)).ok();
        })
        .detach();
    }

    /// Opens the list of the box named `name`.
    fn open_list(
        &mut self,
        name: &'static str,
        entries: Vec<crate::menu::Entry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = window.focused(cx);
        let menu = Menu::open(entries, window, cx);
        let closed = cx.subscribe_in(&menu, window, move |this, _, _: &DismissEvent, window, cx| {
            this.menu = None;
            window.focus(before.as_ref().unwrap_or(&this.focus_handle), cx);
            cx.notify();
        });
        self.menu = Some((name, menu, closed));
        cx.notify();
    }

    /// The open list of the box named `name`, under it.
    fn list_of(&self, name: &str) -> Option<AnyElement> {
        let (open, menu, _) = self.menu.as_ref()?;
        (*open == name).then(|| Menu::below(menu, false))
    }

    /// The page's sections, top to bottom.
    fn sections(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        match self.page {
            Page::General => self.general(window, cx),
            Page::Editor => self.editor(window, cx),
            Page::Shortcuts => self.shortcuts(window, cx),
            Page::Appearance => self.appearance(window, cx),
            Page::Vault => self.vault(cx),
            Page::Hackmd => self.hackmd_page(cx),
            Page::Ai => self.ai_page(window, cx),
            Page::Dictation => self.not_ported("Speech to text", "Dictation is not in this version yet.", cx),
            Page::Plugins => self.plugins(cx),
            Page::Advanced => self.advanced(cx),
        }
    }

    /// Steps through the search results, or through the pages from the list of pages.
    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (key, control) = (event.keystroke.key.as_str(), event.keystroke.modifiers.control);
        let step = match key {
            "down" => 1,
            "up" => -1,
            "n" if control => 1,
            "p" if control => -1,
            "enter" => 0,
            _ => return,
        };
        if !self.search.focus_handle(cx).is_focused(window) || self.found.is_empty() {
            return;
        }
        cx.stop_propagation();
        match step {
            0 => self.go_to(self.found_selected, window, cx),
            _ => {
                let count = self.found.len() as isize;
                self.found_selected = (self.found_selected as isize + step).rem_euclid(count) as usize;
                cx.notify();
            }
        }
    }

    fn render_sidebar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.colors().clone();
        let searching = !self.search.read(cx).text().trim().is_empty();
        let list = if searching { self.render_found(cx) } else { self.render_pages(window, cx) };
        div()
            .w(px(224.))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(12.))
            .bg(colors.background_muted)
            .border_r_1()
            .border_color(colors.border_default)
            .rounded_l(px(Theme::RADIUS))
            .child(parts::field(&self.search, Some(Icon::Search), window, cx))
            .child(list)
    }

    fn render_pages(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.colors().clone();
        let focus =
            window.use_keyed_state("pages", cx, |_, cx| cx.focus_handle().tab_index(0).tab_stop(true));
        let focus = focus.read(cx).clone();
        let ringed = focus.is_focused(window) && window.last_input_was_keyboard();
        let pages = Page::ALL.iter().enumerate().map(|(i, &page)| {
            let current = page == self.page;
            let ink = if current { colors.text_emphasize } else { colors.text_subtle };
            let group = SharedString::from(page.label());
            let (this, list) = (cx.weak_entity(), focus.clone());
            let open = move |window: &mut Window, cx: &mut App| {
                window.focus(&list, cx);
                this.update(cx, |this, cx| this.show(page, cx)).ok();
            };
            let mark = Target::in_settings(format!("page:{}", page.label()), open).mark(cx);
            div()
                .id(("page", i))
                .group(group.clone())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .px(px(8.))
                .py(px(6.))
                .line_height(px(19.25))
                .rounded(px(Theme::RADIUS_SMALL))
                .text_color(ink)
                .when(current, |d| d.bg(colors.background_primary_subtler))
                .when(!current, |d| {
                    d.hover(|d| d.bg(colors.background_hover).text_color(colors.text_default))
                })
                .when(current && ringed, |d| d.shadow(ui::focus_ring(cx)))
                .child(
                    ui::icon(page.icon(), 16, ink)
                        .when(!current, |i| i.group_hover(group, |i| i.text_color(colors.text_default))),
                )
                .child(page.label())
                .children(mark)
                .on_click(cx.listener(move |this, _, _, cx| this.show(page, cx)))
        });
        let pages: Vec<_> = pages.collect();
        let at = Page::ALL.iter().position(|page| *page == self.page).unwrap_or(0);
        div()
            .id("pages")
            .track_focus(&focus)
            .flex()
            .flex_col()
            .gap(px(2.))
            .children(tab_stop_without_code(cx))
            .children(pages)
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                let count = Page::ALL.len();
                let next = match event.keystroke.key.as_str() {
                    "down" => (at + 1) % count,
                    "up" => (at + count - 1) % count,
                    "home" => 0,
                    "end" => count - 1,
                    _ => return,
                };
                cx.stop_propagation();
                this.show(Page::ALL[next], cx);
            }))
            .into_any_element()
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.colors().clone();
        let page = self.page;
        // Pages with nothing to reset yet have no button for it.
        let resets = !matches!(page, Page::Plugins | Page::Dictation | Page::Hackmd | Page::Advanced);
        let reset = resets.then(|| {
            ui::button_with_icon("reset-page", Icon::RotateCcw, "Reset", ButtonKind::Ghost, cx)
                .control(cx)
                .on_click(cx.listener(move |this, _, _, cx| this.ask_reset(Some(page), cx)))
        });
        // The line under the header shows once the page has scrolled under it.
        let scrolled = (f32::from(-self.scroll.offset().y) / 16.).clamp(0., 1.);
        div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .h(px(56.))
            .pl(px(32.))
            .pr(px(16.))
            .child(
                div()
                    .truncate()
                    .text_size(cx.theme().lg())
                    .line_height(px(28.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colors.text_emphasize)
                    .child(page.heading()),
            )
            .child(
                div().flex().flex_none().items_center().gap(px(4.)).children(reset).child(
                    ui::icon_button("close-settings", Icon::X, 24., 16, true, cx)
                        .control(cx)
                        .focus_visible(ui::ringed(cx))
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsDialogEvent::Close))),
                ),
            )
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(px(1.))
                    .bg(colors.border_subtle)
                    .opacity(scrolled),
            )
    }
}

impl Focusable for SettingsDialog {
    /// The search box, so typing looks for a setting.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.search.focus_handle(cx)
    }
}

impl Render for SettingsDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.keep_title(window, cx);
        let room = window.viewport_size();
        let sections = self.sections(window, cx);
        let bar = gutter(cx);
        ui::panel("settings", cx)
            .key_context("Dialog")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::close))
            .map(|panel| tab_inside(panel, &self.focus_handle))
            .on_key_down(cx.listener(Self::key_down))
            .w(px(960.).min(room.width - px(48.)))
            .h(px(640.).min(room.height - px(64.)))
            .line_height(px(20.))
            .flex()
            .child(self.render_sidebar(window, cx))
            .child(
                div().flex_1().min_w_0().flex().flex_col().child(self.render_header(cx)).child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .child(
                            div()
                                .id("page")
                                .size_full()
                                .overflow_y_scroll()
                                .track_scroll(&self.scroll)
                                .flex()
                                .flex_col()
                                .gap(px(28.))
                                .pt(px(4.))
                                .pb(px(32.))
                                .pl(px(32.))
                                .pr(px(32.) + bar)
                                .children(sections),
                        )
                        .child(scrollbar("settings-scrollbar", &self.scroll)),
                ),
            )
    }
}
