//! How the sidebar lists a workspace's notes: the View options menu, the filters shown as chips, and
//! what stands in the list's place while it is empty.

use super::sidebar::tree_button_in;
use super::{MenuPlace, Workbench};
use crate::assets::Icon;
use crate::finder::{self, View};
use crate::hackmd::{Permission, Workspace};
use crate::menu::{Entry, Item, Menu};
use crate::preferences::Preferences;
use crate::scrollbar;
use crate::settings_dialog::Page;
use crate::theme::{ActiveTheme, Theme};
use crate::tree::{Sort, TagOrder};
use crate::ui::{self, ButtonKind};
use gpui::{
    Animation, AnimationExt, AnyElement, App, Context, Div, FontWeight, HighlightStyle, SharedString,
    Stateful, StyledText, Window, div, prelude::*, px, relative,
};
use std::time::Duration;

/// One of a view's two filters by permission.
type RoleFilter = fn(&mut View) -> &mut Vec<Permission>;

fn permission_label(role: Permission) -> &'static str {
    match role {
        Permission::Owner => "Owner",
        Permission::SignedIn => "Signed in",
        Permission::Guest => "Guest",
    }
}

impl Workbench {
    /// How the workspace shown is listed.
    pub fn view(&self) -> View {
        self.preferences.views.get(&self.scope()).cloned().unwrap_or_default()
    }

    /// The notes that match the search and the filters.
    pub fn finder_results(&self) -> &[finder::FinderResult] {
        &self.finder_results
    }

    /// The view that the View options show: the workspace's, or the history's.
    fn listed_view(&self) -> View {
        if self.shows_history() { self.sidebar.history_view.clone() } else { self.view() }
    }

    pub(super) fn change_view(&mut self, change: impl FnOnce(&mut View), cx: &mut Context<Self>) {
        if self.shows_history() {
            change(&mut self.sidebar.history_view);
            return self.refresh_view_options(cx);
        }
        let scope = self.scope();
        let mut view = self.view();
        change(&mut view);
        self.keep_preference(
            |p| {
                match view == View::default() {
                    true => p.views.remove(&scope),
                    false => p.views.insert(scope, view),
                };
            },
            cx,
        );
        self.refresh_finder(cx);
        self.refresh_view_options(cx);
    }

    /// Changes and saves something kept on this computer that no settings page shows.
    pub(super) fn keep_preference(&mut self, change: impl FnOnce(&mut Preferences), cx: &mut Context<Self>) {
        change(&mut self.preferences);
        if let Err(error) = self.preferences.save(&self.home) {
            self.error(format!("Settings not saved: {error}"), cx);
        }
        cx.notify();
    }

    /// Whether the sidebar shows a flat list of results instead of the tree.
    pub(super) fn lists_results(&self, cx: &App) -> bool {
        !self.finder.read(cx).text().trim().is_empty() || self.view().is_filtered()
    }

    /// The folder to search in: the selected one, or the top level when the open note is there.
    pub(super) fn current_folder(&self) -> Option<Option<String>> {
        let selected = self.desk.selected_folder.clone();
        if selected.is_some() || self.active_note_id().is_some() { Some(selected) } else { None }
    }

    /// Whether the notes outside any folder can be grouped by tag: on HackMD, in the tree.
    fn can_group(&self, cx: &App) -> bool {
        self.workspace.is_hackmd() && !self.lists_results(cx) && !self.shows_history()
    }

    fn view_changes(&self, cx: &App) -> usize {
        self.listed_view().changes() + usize::from(self.can_group(cx) && !self.preferences.tag_groups)
    }

    pub(super) fn open_view_options(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_sidebar();
        let entries = self.view_options(cx);
        self.open_menu(MenuPlace::ViewOptions, entries, window, cx);
        if let Some(menu) = &self.menu {
            menu.menu.update(cx, |menu, _| menu.limit_height(384.));
        }
    }

    /// Shows a choice in the menu, which stays open.
    fn refresh_view_options(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if let Some(open) = self.menu.as_ref().filter(|m| m.place == MenuPlace::ViewOptions) {
            let menu = open.menu.clone();
            let entries = self.view_options(cx);
            menu.update(cx, |menu, cx| menu.set_entries(entries, cx));
        }
    }

    fn view_options(&self, cx: &mut Context<Self>) -> Vec<Entry> {
        let view = self.listed_view();
        let mut entries = Vec::new();
        // One of a few choices closes the menu; one to turn on and off keeps it open.
        let choice = |label: &'static str, on: bool, change: fn(&mut View), cx: &mut Context<Self>| {
            Item::new(label, Self::handler(cx, move |this, _, cx| this.change_view(change, cx))).checked(on)
        };
        if self.workspace.is_hackmd() {
            if self.can_group(cx) {
                entries.push(Entry::Label("Group by Tag".into()));
                let on = self.preferences.tag_groups;
                let toggle = Self::handler(cx, move |this, _, cx| {
                    this.keep_preference(|p| p.tag_groups = !on, cx);
                    this.refresh_view_options(cx);
                });
                entries.push(Item::new("Group notes by first tag", toggle).toggles(on).into());
                for order in TagOrder::ALL.into_iter().filter(|_| on) {
                    let choose = Self::handler(cx, move |this, _, cx| {
                        this.keep_preference(|p| p.tag_order = order, cx)
                    });
                    let chosen = order == self.preferences.tag_order;
                    entries.push(Item::new(order.label(), choose).checked(chosen).into());
                }
                entries.push(Entry::Separator);
            }
        } else {
            entries.push(Entry::Label("Folders".into()));
            let on = self.preferences.hidden_files;
            let toggle = Self::handler(cx, move |this, _, cx| {
                this.keep_preference(|p| p.hidden_files = !on, cx);
                this.show_vault(cx);
                this.refresh_view_options(cx);
            });
            entries.push(Item::new("Show hidden files and folders", toggle).toggles(on).into());
            entries.push(Entry::Separator);
        }

        entries.push(Entry::Label("Search In".into()));
        entries.push(choice("Workspace", !view.folder_only, |v| v.folder_only = false, cx).into());
        let folder = choice("Current Folder", view.folder_only, |v| v.folder_only = true, cx);
        entries.push(folder.enabled(self.current_folder().is_some() && !self.shows_history()).into());

        entries.extend([Entry::Separator, Entry::Label("Sort".into())]);
        for sort in Sort::ALL {
            let choose = Self::handler(cx, move |this, _, cx| this.change_view(|v| v.sort = sort, cx));
            entries.push(Item::new(sort.label(), choose).checked(sort == view.sort).into());
        }

        let choices = finder::choices(self.listed());
        if self.workspace.is_hackmd() {
            let filters: [(_, _, RoleFilter); 2] = [
                ("Read Permission", choices.read, |v| &mut v.read),
                ("Write Permission", choices.write, |v| &mut v.write),
            ];
            for (heading, roles, filter) in filters {
                entries.extend([Entry::Separator, Entry::Label(heading.into())]);
                for role in roles {
                    let on = filter(&mut view.clone()).contains(&role);
                    let toggle = Self::handler(cx, move |this, _, cx| {
                        this.change_view(|v| finder::toggle(filter(v), role), cx)
                    });
                    entries.push(Item::new(permission_label(role), toggle).toggles(on).into());
                }
            }
        }
        if !choices.tags.is_empty() {
            entries.extend([Entry::Separator, Entry::Label("Tags".into())]);
        }
        for (tag, count) in choices.tags {
            let on = view.tags.contains(&tag);
            let label = tag.clone();
            let toggle = Self::handler(cx, move |this, _, cx| {
                this.change_view(
                    |v| {
                        v.folder_only = false;
                        finder::toggle(&mut v.tags, tag.clone());
                    },
                    cx,
                )
            });
            entries.push(Item::new(label, toggle).toggles(on).count(count).into());
        }

        if self.view_changes(cx) > 0 {
            entries.push(Entry::Separator);
            let reset = Self::handler(cx, |this, _, cx| this.change_view(|v| *v = View::default(), cx));
            entries.push(Item::new("Reset View", reset).into());
        }
        entries
    }

    /// The View options button, with how many options are changed, and its menu.
    pub(super) fn view_options_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.colors().clone();
        let menu = self.menu.as_ref().filter(|m| m.place == MenuPlace::ViewOptions);
        let changes = self.view_changes(cx);
        let color = if menu.is_some() || changes > 0 { colors.text_default } else { colors.icon_subtle };
        let tip: SharedString = match changes {
            0 => "View options".into(),
            n => format!("View options · {n} changed").into(),
        };
        let count = div()
            .absolute()
            .top(px(-4.))
            .right(px(-4.))
            .flex()
            .items_center()
            .justify_center()
            .h(px(16.))
            .min_w(px(16.))
            .px(px(4.))
            .rounded_full()
            .bg(colors.primary_solid)
            .text_color(colors.primary_solid_foreground)
            .text_size(cx.theme().xxs())
            .line_height(relative(1.))
            .child(changes.to_string());
        div()
            .relative()
            .child(
                tree_button_in("view-options", Icon::SlidersHorizontal, 28., color, cx)
                    .when(changes > 0, |d| d.bg(colors.background_selected).child(count))
                    .tooltip(ui::tooltip(tip, None))
                    .on_click(cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.open_view_options(window, cx)
                    })),
            )
            .children(menu.map(|m| Menu::below(&m.menu, true)))
    }

    /// What the row over the notes calls the workspace, with its icon.
    pub(super) fn root_label(&self) -> (Icon, SharedString) {
        match &self.workspace {
            Workspace::Local if self.root.is_none() => (Icon::FolderOpen, "Local Vault".into()),
            Workspace::Local => (Icon::FolderOpen, self.workspace_name().into()),
            Workspace::Hackmd { team: None, .. } => (Icon::Lock, "My Notes".into()),
            Workspace::Hackmd { .. } => (Icon::Users, "Team Notes".into()),
        }
    }

    /// The row over a list without a root row: results, or an empty folder.
    pub(super) fn render_list_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.colors().clone();
        let searches = !self.finder.read(cx).text().trim().is_empty();
        let (icon, label) = if searches { (Icon::Search, "Results".into()) } else { self.root_label() };
        let found = self.lists_results(cx).then(|| match self.finder_results.len() {
            1 => "1 result".to_owned(),
            n => format!("{n} results"),
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(32.))
            .mt(px(-8.))
            .pl(px(16.))
            .pr(px(10.))
            .text_color(colors.text_subtle)
            .child(ui::icon(icon, 14, colors.icon_subtle))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .children(found.map(|found| {
                div().flex_none().font_features(ui::even_digits()).text_size(cx.theme().xs()).child(found)
            }))
            .child(self.view_options_button(cx))
    }

    /// The filters in use, each with a way to remove it.
    pub(super) fn render_filters(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let view = self.view();
        if !view.is_filtered() {
            return None;
        }
        let mut chips: Vec<Stateful<gpui::Div>> = Vec::new();
        for tag in view.tags {
            let label = tag.clone();
            chips.push(chip(chips.len(), label, cx).on_click(cx.listener(move |this, _, _, cx| {
                this.change_view(|v| finder::toggle(&mut v.tags, tag.clone()), cx)
            })));
        }
        for role in view.read {
            let label = format!("Read: {}", permission_label(role));
            chips.push(chip(chips.len(), label, cx).on_click(cx.listener(move |this, _, _, cx| {
                this.change_view(|v| finder::toggle(&mut v.read, role), cx)
            })));
        }
        for role in view.write {
            let label = format!("Write: {}", permission_label(role));
            chips.push(chip(chips.len(), label, cx).on_click(cx.listener(move |this, _, _, cx| {
                this.change_view(|v| finder::toggle(&mut v.write, role), cx)
            })));
        }
        let clear = ui::button("clear-filters", "Clear", ButtonKind::Ghost, cx)
            .h(px(28.))
            .text_size(cx.theme().xs())
            .on_click(cx.listener(|this, _, _, cx| this.change_view(View::clear_filters, cx)));
        let chips = div().flex().flex_1().min_w_0().flex_wrap().gap(px(4.)).children(chips);
        let row = div().flex().flex_none().items_start().gap(px(6.)).px(px(8.)).pb(px(4.));
        Some(row.child(chips).child(clear).into_any_element())
    }

    /// Clears the search and every view option.
    pub(super) fn clear_search(&mut self, cx: &mut Context<Self>) {
        self.finder.update(cx, |field, cx| field.set_text("", cx));
        self.change_view(|v| *v = View::default(), cx);
    }

    /// A button over a HackMD workspace's list while no account is connected.
    pub(super) fn render_connect(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.workspace.is_hackmd() || self.account.is_some() {
            return None;
        }
        let colors = cx.colors().clone();
        let button = div()
            .id("connect-hackmd")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(32.))
            .mx(px(8.))
            .mt(px(-8.))
            .mb(px(8.))
            .px(px(8.))
            .border_1()
            .border_color(colors.border_default)
            .rounded(px(Theme::RADIUS_SMALL))
            .text_color(colors.text_subtle)
            .hover(|d| {
                d.bg(colors.element_bg_hover)
                    .border_color(colors.element_border_hover)
                    .text_color(colors.text_default)
            })
            .child(ui::icon(Icon::CircleAlert, 14, colors.text_subtle))
            .child(div().min_w_0().truncate().child("Configure HackMD API Token"))
            .on_click(cx.listener(|this, _, window, cx| this.open_settings(Page::Hackmd, window, cx)));
        Some(button.into_any_element())
    }

    /// What could not be read, above the notes.
    pub(super) fn render_problems(&self, cx: &App) -> Option<Div> {
        let colors = cx.colors();
        let notice = |ink, says: String| {
            div()
                .flex()
                .items_start()
                .gap(px(8.))
                .line_height(px(20.))
                .child(ui::icon(Icon::CircleAlert, 16, ink).flex_none().mt(px(2.)))
                .child(div().flex_1().min_w_0().child(says))
        };
        let problem = self.problem.as_ref().map(|problem| {
            let (ink, fill, says) = match problem.cached {
                true => {
                    (colors.primary_default, colors.primary_soft, format!("Cached data. {}", problem.says))
                }
                false => (colors.destructive_default, colors.destructive_soft, problem.says.clone()),
            };
            notice(ink, says).px(px(10.)).py(px(8.)).rounded(px(Theme::RADIUS_SMALL)).bg(fill).text_color(ink)
        });
        let skipped = match (&self.workspace, &self.snapshot) {
            (Workspace::Local, Some(snapshot)) => &snapshot.skipped_files[..],
            _ => &[],
        };
        let skipped = (!skipped.is_empty()).then(|| {
            let says = match skipped.len() {
                1 => "1 file was not loaded.".to_owned(),
                count => format!("{count} files were not loaded."),
            };
            let files = skipped.iter().map(|file| {
                let text = format!("{} — {}", file.relative_path, file.reason);
                let path = HighlightStyle { color: Some(colors.text_default), ..Default::default() };
                StyledText::new(text).with_highlights([(0..file.relative_path.len(), path)])
            });
            let files = div()
                .id("files-not-loaded")
                .flex()
                .flex_col()
                .gap(px(2.))
                .mt(px(4.))
                .max_h(px(96.))
                .overflow_y_scroll()
                .pl(px(24.))
                .text_size(cx.theme().xs())
                .line_height(px(16.))
                .text_color(colors.text_subtle)
                .children(files.map(|file| div().flex_none().child(file)));
            div()
                .px(px(12.))
                .py(px(8.))
                .rounded(px(Theme::RADIUS))
                .bg(colors.warning_soft)
                .child(notice(colors.warning_default, says))
                .child(files)
        });
        let shown = problem.is_some() || skipped.is_some();
        shown.then(|| {
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(4.))
                .mt(px(-8.))
                .px(px(8.))
                .pb(px(16.))
                .children(problem)
                .children(skipped)
        })
    }

    /// What stands in the list's place when it has no notes.
    pub(super) fn render_no_notes(&self, cx: &mut Context<Self>) -> AnyElement {
        let button = |label, kind, cx: &App| ui::dialog_button("no-notes", None, label, kind, cx);
        let (title, about, action) = if !self.workspace.is_hackmd() && self.root.is_none() {
            let open = button("Open Local Vault", ButtonKind::Primary, cx)
                .on_click(cx.listener(|this, _, _, cx| this.choose_vault(cx)));
            let about = "Choose a folder to store plain Markdown notes on this device.";
            ("Open a local folder", about, open)
        } else if self.workspace.is_hackmd() && self.account.is_none() {
            let connect = button("Configure Token", ButtonKind::Primary, cx)
                .on_click(cx.listener(|this, _, window, cx| this.open_settings(Page::Hackmd, window, cx)));
            ("Connect HackMD", "Add an API token to load your notes and teams.", connect)
        } else if self.not_loaded {
            let again = button("Refresh", ButtonKind::Default, cx)
                .on_click(cx.listener(|this, _, _, cx| this.load_notes(cx)));
            ("Could not load notes", "", again)
        } else if self.lists_results(cx) {
            let clear = button("Clear Filters", ButtonKind::Default, cx)
                .on_click(cx.listener(|this, _, _, cx| this.clear_search(cx)));
            ("No matching notes", "Try a different search, sort, or filter.", clear)
        } else {
            let create = button("Create Note", ButtonKind::Primary, cx)
                .on_click(cx.listener(|this, _, window, cx| this.run("new-note", window, cx)));
            let about = "Create a note or refresh after another client changes HackMD.";
            ("No notes in this workspace", about, create)
        };
        let colors = cx.colors().clone();
        let text = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.))
            .max_w(px(292.))
            .text_center()
            .child(ui::icon(Icon::FileText, 28, colors.text_subtle).my(px(2.)))
            .child(
                div()
                    .text_size(cx.theme().base())
                    .line_height(relative(1.5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(colors.text_emphasize)
                    .child(title),
            )
            .when(!about.is_empty(), |d| {
                d.child(div().line_height(px(20.)).text_color(colors.text_subtle).child(about))
            })
            .child(div().pt(px(2.)).child(action));
        let place = div().flex().flex_1().min_h_0().items_center().justify_center().px(px(32.));
        // In the middle of the list, which leaves room for its scrollbar.
        let place = place.pr(px(32.) + scrollbar::gutter(cx));
        place.child(text).into_any_element()
    }

    /// Rows without text while the notes load.
    pub(super) fn render_loading(&self, cx: &App) -> AnyElement {
        let color = cx.colors().background_hover;
        let bar = |height: f32| div().h(px(height)).rounded(px(2.)).bg(color);
        let widths = [0.75, 0.5, 0.8, 0.4, 2. / 3., 0.6, 0.75, 0.5];
        let rows = widths.map(|width| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(28.))
                .px(px(8.))
                .child(bar(14.).w(px(14.)).flex_none())
                .child(div().flex_1().child(bar(10.).w(relative(width))))
                .child(bar(8.).w(px(32.)).flex_none())
        });
        let rows = div().flex().flex_col().flex_1().mt(px(8.)).px(px(8.)).gap(px(2.)).children(rows);
        let pulse = Animation::new(Duration::from_secs(2)).repeat();
        rows.with_animation("loading-notes", pulse, |rows, t| {
            rows.opacity(0.75 + 0.25 * (t * std::f32::consts::TAU).cos())
        })
        .into_any_element()
    }
}

fn chip(index: usize, label: impl Into<SharedString>, cx: &App) -> Stateful<gpui::Div> {
    let colors = cx.colors().clone();
    div()
        .id(("filter", index))
        .flex()
        .items_center()
        .gap(px(4.))
        .h(px(24.))
        .max_w_full()
        .px(px(8.))
        .rounded(px(Theme::RADIUS))
        .border_1()
        .border_color(colors.border_default)
        .bg(colors.background_default)
        .text_size(cx.theme().xs())
        .text_color(colors.text_default)
        .hover(move |d| d.bg(colors.element_bg_hover))
        .tab_index(0)
        .focus_visible(ui::ringed(cx))
        .child(div().truncate().child(label.into()))
        .child(ui::icon(Icon::X, 12, colors.text_subtle))
}
