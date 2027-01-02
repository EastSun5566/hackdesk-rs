//! The workspace switcher: the sidebar's title, and the list of workspaces it opens.
//!
//! - My Workspace is first, then the Local Vault folders, then the HackMD teams.
//! - Teams start under More. The user pins the ones they use, which get the numbers 2 to 9:
//!   ⌘2 opens the first. My Workspace is number 1. HackDesk and this app share the pins, in the
//!   settings.
//! - Up and Down move, Enter opens. With many workspaces there is a box to find one by name, and
//!   typing starts to fill it.

use super::{Workbench, folder_name};
use crate::assets::Icon;
use crate::hackmd::{Team, Visibility, Workspace};
use crate::settings::{Update, VaultChange, WorkspaceNavigation};
use crate::settings_dialog::Page;
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme::{ActiveTheme, Theme};
use crate::ui::{self, Avatar};
use gpui::{
    AnyElement, App, Context, Div, DragMoveEvent, Entity, FocusHandle, Focusable, FontWeight, IntoElement,
    KeyDownEvent, ScrollHandle, SharedString, Stateful, Subscription, Window, div, prelude::*, px,
};
use std::path::PathBuf;

/// With more folders and teams than this, there is a box to find one.
const FIND_ABOVE: usize = 6;

/// How many workspaces have a number: My Workspace and eight pinned teams.
const NUMBERED: usize = 9;

pub(super) struct Switcher {
    focus: FocusHandle,
    /// The row the keyboard is on. It is marked once keys move it.
    cursor: usize,
    cursor_shown: bool,
    /// Whether More was opened or closed. Until then it is open if it holds the open workspace.
    more: Option<bool>,
    find: Entity<TextField>,
    /// While a pinned team is dragged: that team, and the pinned teams as they would be.
    moving: Option<(String, Vec<String>)>,
    scroll: ScrollHandle,
    _events: Subscription,
}

/// What a row opens.
#[derive(Clone, Debug, PartialEq)]
enum Row {
    Personal,
    /// A Local Vault folder. The one this run was started with may not be in the settings.
    Folder {
        id: Option<String>,
        path: PathBuf,
    },
    ChooseFolder,
    Team {
        team: Team,
        pinned: bool,
        /// Its place among the pinned teams, from 0, outside a search.
        place: Option<usize>,
    },
    More,
}

/// A pinned team that is being dragged.
struct DraggedTeam(String);

/// The pinned teams in the user's order, and the others.
fn split_pinned<'a>(teams: &'a [Team], pinned: &[String]) -> (Vec<&'a Team>, Vec<&'a Team>) {
    let first = pinned.iter().filter_map(|id| teams.iter().find(|team| team.id == *id)).collect();
    let others = teams.iter().filter(|team| !pinned.contains(&team.id)).collect();
    (first, others)
}

/// `pinned` with `team` moved to where `target` is.
fn move_to(pinned: &[String], team: &str, target: &str) -> Vec<String> {
    let place = |id: &str| pinned.iter().position(|p| p == id);
    let mut moved = pinned.to_vec();
    if let (Some(from), Some(to)) = (place(team), place(target)) {
        let id = moved.remove(from);
        moved.insert(to, id);
    }
    moved
}

impl Workbench {
    pub(super) fn open_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.switcher.take().is_some() {
            return self.focus_content(window, cx);
        }
        self.close_popups();
        self.show_sidebar();
        self.sidebar.leave_search();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let find = cx.new(|cx| TextField::new("", "Find a workspace", cx));
        let _events = cx.subscribe(&find, |this, _, TextFieldEvent::Changed, cx| {
            if let Some(switcher) = &mut this.switcher {
                switcher.cursor_shown = false;
            }
            cx.notify();
        });
        self.switcher = Some(Switcher {
            focus,
            cursor: 0,
            cursor_shown: false,
            more: None,
            find,
            moving: None,
            scroll: ScrollHandle::new(),
            _events,
        });
        let open = self.switcher_rows(cx).iter().position(|row| self.is_shown(row));
        self.switcher.as_mut().expect("just opened").cursor = open.unwrap_or(0);
        self.load_pictures(self.teams.iter().filter_map(|t| t.logo.clone()).collect(), cx);
        cx.notify();
    }

    pub fn switcher_is_open(&self) -> bool {
        self.switcher.is_some()
    }

    fn close_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.switcher = None;
        self.focus_content(window, cx);
        cx.notify();
    }

    fn pinned_ids(&self) -> Vec<String> {
        let saved = self.settings.as_ref().map(|s| &s.saved().workspace_navigation);
        saved.and_then(|n| n.pinned_team_ids.clone()).unwrap_or_default()
    }

    fn save_pinned(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let workspace_navigation = Some(WorkspaceNavigation { pinned_team_ids: Some(ids) });
        self.save_settings(Update { workspace_navigation, ..Default::default() }, cx);
    }

    /// Pins a team after the others, or unpins it.
    fn toggle_pin(&mut self, team: &str, cx: &mut Context<Self>) {
        let mut pinned = self.pinned_ids();
        match pinned.iter().position(|id| id == team) {
            Some(at) => drop(pinned.remove(at)),
            None => pinned.push(team.to_owned()),
        }
        self.save_pinned(pinned, cx);
    }

    /// Opens the workspace with this number: 1 is My Workspace, then the pinned teams.
    pub(super) fn go_to_workspace(&mut self, number: usize, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = match number {
            1 => Workspace::personal(),
            _ => match split_pinned(&self.teams, &self.pinned_ids()).0.get(number.wrapping_sub(2)) {
                Some(team) => Workspace::team(team),
                None => return,
            },
        };
        self.switcher = None;
        self.switch_workspace(workspace, cx);
        self.focus_content(window, cx);
    }

    /// The pictures and names of the workspaces that [`Self::go_to_workspace`] opens, in order.
    pub(super) fn numbered_workspaces(&self, cx: &App) -> Vec<(AnyElement, SharedString)> {
        let personal = match &self.user {
            Some(user) => self.user_avatar(user).show(24., cx).into_any_element(),
            None => ui::icon(Icon::Folder, 18, cx.colors().icon_default).into_any_element(),
        };
        let teams = split_pinned(&self.teams, &self.pinned_ids()).0;
        let teams = teams
            .into_iter()
            .take(8)
            .map(|team| (self.team_avatar(team).show(24., cx).into_any_element(), team.name.clone().into()));
        std::iter::once((personal, "My Workspace".into())).chain(teams).collect()
    }

    /// The Local Vault folders: those in the settings, and the one this run was started with.
    fn folders(&self) -> Vec<(Option<String>, PathBuf)> {
        let saved = self.settings.iter().flat_map(|s| &s.saved().local_vault.vaults);
        let mut folders: Vec<(Option<String>, PathBuf)> =
            saved.map(|v| (Some(v.id.clone()), v.path.clone().into())).collect();
        if let Some(started) = &self.started_with
            && !folders.iter().any(|(_, path)| path == started)
        {
            folders.insert(0, (None, started.clone()));
        }
        folders
    }

    fn is_shown(&self, row: &Row) -> bool {
        match row {
            Row::Personal => self.workspace == Workspace::personal(),
            Row::Folder { path, .. } => !self.workspace.is_hackmd() && self.root.as_ref() == Some(path),
            Row::Team { team, .. } => {
                matches!(&self.workspace, Workspace::Hackmd { team: Some(shown), .. } if *shown == team.path)
            }
            Row::ChooseFolder | Row::More => false,
        }
    }

    fn can_find(&self) -> bool {
        self.folders().len() + self.teams.len() > FIND_ABOVE
    }

    fn more_is_open(&self) -> bool {
        let pinned = self.pinned_ids();
        self.switcher.as_ref().and_then(|s| s.more).unwrap_or_else(|| {
            let (_, others) = split_pinned(&self.teams, &pinned);
            others
                .into_iter()
                .any(|team| self.is_shown(&Row::Team { team: team.clone(), pinned: false, place: None }))
        })
    }

    /// The rows, top to bottom.
    fn switcher_rows(&self, cx: &App) -> Vec<Row> {
        let Some(switcher) = &self.switcher else { return Vec::new() };
        let query = switcher.find.read(cx).text().trim().to_lowercase();
        let pinned = self.shown_order();
        let finds = |name: &str| name.to_lowercase().contains(&query);
        let mut rows = vec![Row::Personal];
        let folders = self.folders();
        if folders.is_empty() && query.is_empty() {
            rows.push(Row::ChooseFolder);
        }
        let folders = folders.into_iter().filter(|(_, path)| finds(&folder_name(path)));
        rows.extend(folders.map(|(id, path)| Row::Folder { id, path }));
        if !query.is_empty() {
            let teams = self.teams.iter().filter(|team| finds(&team.name) || finds(&team.path));
            rows.extend(teams.map(|team| Row::Team {
                team: team.clone(),
                pinned: pinned.contains(&team.id),
                place: None,
            }));
            return rows;
        }
        let (first, others) = split_pinned(&self.teams, &pinned);
        rows.extend(first.into_iter().enumerate().map(|(place, team)| Row::Team {
            team: team.clone(),
            pinned: true,
            place: Some(place),
        }));
        if !others.is_empty() {
            rows.push(Row::More);
            if self.more_is_open() {
                rows.extend(others.into_iter().map(|team| Row::Team {
                    team: team.clone(),
                    pinned: false,
                    place: None,
                }));
            }
        }
        rows
    }

    /// The rows' names, for tests.
    pub fn switcher_labels(&self, cx: &App) -> Vec<String> {
        self.switcher_rows(cx).iter().map(Self::row_name).collect()
    }

    fn row_name(row: &Row) -> String {
        match row {
            Row::Personal => "My Workspace".into(),
            Row::Folder { path, .. } => folder_name(path),
            Row::ChooseFolder => "Open local folder".into(),
            Row::Team { team, .. } => team.name.clone(),
            Row::More => "More".into(),
        }
    }

    fn open_row(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        match row {
            Row::More => {
                let open = self.more_is_open();
                if let Some(switcher) = &mut self.switcher {
                    switcher.more = Some(!open);
                }
                return cx.notify();
            }
            Row::Personal => self.switch_workspace(Workspace::personal(), cx),
            Row::Team { team, .. } => self.switch_workspace(Workspace::team(team), cx),
            Row::Folder { id: Some(id), .. } => self.change_vault(VaultChange::Activate(id.clone()), cx),
            Row::Folder { id: None, .. } => self.switch_workspace(Workspace::Local, cx),
            Row::ChooseFolder => self.choose_vault(cx),
        }
        self.close_switcher(window, cx);
    }

    fn switcher_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.switcher_rows(cx);
        let can_find = self.can_find();
        let Some(switcher) = &mut self.switcher else { return };
        let finding = switcher.find.focus_handle(cx).is_focused(window);
        let query = !switcher.find.read(cx).text().trim().is_empty();
        let keys = &event.keystroke;
        let step = match keys.key.as_str() {
            _ if keys.modifiers.control || keys.modifiers.platform || keys.modifiers.alt => return,
            "enter" if finding => {
                // The first match, which is after My Workspace.
                if let Some(row) = rows.get(1).filter(|_| query) {
                    self.open_row(&row.clone(), window, cx);
                }
                return cx.stop_propagation();
            }
            "enter" | "space" if !finding => {
                if let Some(row) = rows.get(switcher.cursor) {
                    self.open_row(&row.clone(), window, cx);
                }
                return cx.stop_propagation();
            }
            "down" => 1,
            "up" if !finding => rows.len() - 1,
            _ => {
                // Typing on a row starts to find a workspace, with the letter typed.
                let typed = keys.key_char.as_deref().filter(|c| !c.trim().is_empty());
                if let Some(typed) = typed.filter(|_| can_find && !finding) {
                    window.focus(&switcher.find.focus_handle(cx), cx);
                    let text = format!("{}{typed}", switcher.find.read(cx).text());
                    switcher.find.update(cx, |find, cx| find.set_text(text, cx));
                    cx.stop_propagation();
                }
                return;
            }
        };
        switcher.cursor = match finding {
            // Below the box: the first match, or the first team.
            true => {
                let team = rows.iter().position(|r| matches!(r, Row::Team { .. } | Row::More));
                if query { 1.min(rows.len() - 1) } else { team.unwrap_or(0) }
            }
            false => (switcher.cursor + step) % rows.len(),
        };
        switcher.cursor_shown = true;
        window.focus(&switcher.focus, cx);
        cx.stop_propagation();
        cx.notify();
    }

    /// The button that names the open workspace.
    pub(super) fn render_switcher_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = cx.colors().clone();
        let icon = match &self.workspace {
            Workspace::Local => None,
            Workspace::Hackmd { team: None, .. } => self.user.as_ref().map(|user| self.user_avatar(user)),
            Workspace::Hackmd { team: Some(path), .. } => {
                self.teams.iter().find(|team| team.path == *path).map(|team| self.team_avatar(team))
            }
        };
        let icon = match icon {
            Some(avatar) => avatar.show(20., cx).into_any_element(),
            None => {
                let icon = if self.workspace.is_hackmd() { Icon::Folder } else { Icon::FolderOpen };
                let side = if self.workspace.is_hackmd() { 20 } else { 16 };
                ui::icon(icon, side, colors.text_subtle).into_any_element()
            }
        };
        let open =
            |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| this.open_switcher(window, cx);
        div()
            .id("workspace-switcher")
            .flex()
            .items_center()
            .h(px(32.))
            .max_w(px(self.sidebar.width - 56.))
            .px(px(6.))
            .rounded(px(Theme::RADIUS_SMALL))
            .hover(|d| d.bg(colors.element_bg_hover))
            .child(div().flex().flex_none().justify_center().w(px(20.)).child(icon))
            .child(
                div()
                    .mx(px(8.))
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(SharedString::from(self.workspace_name())),
            )
            .child(ui::icon(Icon::ChevronsUpDown, 14, colors.text_subtle))
            .children(self.target("workspace", open, cx).mark(cx))
            .on_click(cx.listener(move |this, _, window, cx| open(this, window, cx)))
    }

    pub(super) fn render_switcher(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        // A drag that ended elsewhere leaves the teams as they were.
        if let Some(switcher) = self.switcher.as_mut().filter(|_| !cx.has_active_drag()) {
            switcher.moving = None;
        }
        let rows = self.switcher_rows(cx);
        let switcher = self.switcher.as_ref()?;
        let colors = cx.colors().clone();
        let finding = !switcher.find.read(cx).text().trim().is_empty();
        let cursor = switcher.cursor_shown.then_some(switcher.cursor);

        let heading = |text: &'static str| {
            div()
                .text_size(cx.theme().xxs())
                .line_height(px(14.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(colors.text_subtle)
                .child(text)
        };
        let (pinned_heading, folders_heading) = (heading("PINNED"), heading("LOCAL FOLDERS"));
        let group = || div().flex().flex_col().gap(px(2.));
        let (mut personal, mut folders, mut pinned, mut more, mut others) =
            (None, group(), group(), None, group());
        let (mut found, mut found_any, mut any_folder, mut any_pinned) = (group(), false, false, false);
        for (index, row) in rows.iter().enumerate() {
            let shown = self.render_workspace(index, row, cursor == Some(index), cx);
            match row {
                Row::Personal => personal = Some(shown),
                _ if finding => {
                    found = found.child(shown);
                    found_any = true;
                }
                Row::Folder { .. } | Row::ChooseFolder => {
                    folders = folders.child(shown);
                    any_folder |= matches!(row, Row::Folder { .. });
                }
                Row::Team { pinned: true, .. } => {
                    pinned = pinned.child(shown);
                    any_pinned = true;
                }
                Row::Team { .. } => others = others.child(shown),
                Row::More => more = Some(shown),
            }
        }

        let manage = ui::icon_button("manage-folders", Icon::Settings2, 24., 14, true, cx)
            .tooltip(ui::tooltip("Manage local folders", None))
            .on_click(cx.listener(|this, _, window, cx| {
                this.close_switcher(window, cx);
                this.open_settings(Page::Vault, window, cx);
            }));
        let add = ui::icon_button("add-folder", Icon::FolderPlus, 24., 14, true, cx)
            .tooltip(ui::tooltip("Add local folder", None))
            .on_click(cx.listener(|this, _, window, cx| {
                this.close_switcher(window, cx);
                this.choose_vault(cx);
            }));
        let folders = match any_folder || finding {
            true => div()
                .mt(px(6.))
                .pt(px(4.))
                .border_t_1()
                .border_color(colors.border_subtle)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .pl(px(8.))
                        .pr(px(2.))
                        .child(folders_heading.flex_1())
                        .child(manage)
                        .child(add),
                )
                .when(!finding, |d| {
                    d.child(div().id("folders").max_h(px(256.)).overflow_y_scroll().child(folders))
                }),
            false => div().mt(px(6.)).child(folders),
        };

        let find = self.can_find().then(|| {
            let focused = switcher.find.focus_handle(cx).is_focused(window);
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .h(px(32.))
                .mx(px(6.))
                .mt(px(6.))
                .px(px(7.))
                .border_1()
                .border_color(if focused { colors.border_primary_subtler } else { colors.border_default })
                .rounded(px(Theme::RADIUS))
                .text_size(cx.theme().xs())
                .child(ui::icon(Icon::Search, 14, colors.icon_default))
                .child(div().flex_1().min_w_0().child(switcher.find.clone()))
        });
        let list = match finding {
            true if found_any => div().mt(px(6.)).child(found),
            true => {
                let none = div().px(px(8.)).py(px(12.)).text_size(cx.theme().xs()).line_height(px(16.));
                none.text_color(colors.text_subtle).child("No workspaces match.")
            }
            false => div()
                .when(any_pinned, |d| d.child(pinned_heading.mt(px(8.)).px(px(8.))).child(pinned.mt(px(4.))))
                .children(more.map(|more| div().mt(px(4.)).child(more)))
                .when(self.more_is_open(), |d| d.child(others.mt(px(4.)))),
        };
        let teams = (!self.teams.is_empty() || find.is_some()).then(|| {
            div()
                .flex()
                .flex_col()
                .min_h_0()
                .border_t_1()
                .border_color(colors.border_subtle)
                .children(find)
                .child(
                    div()
                        .id("teams")
                        .track_scroll(&switcher.scroll)
                        .min_h_0()
                        .overflow_y_scroll()
                        .px(px(6.))
                        .pb(px(6.))
                        .child(list),
                )
        });
        let popup = div()
            .id("switcher")
            .key_context("Switcher")
            .track_focus(&switcher.focus)
            .occlude()
            .on_action(cx.listener(|this, _: &crate::menu::Dismiss, window, cx| {
                let find = this.switcher.as_ref().map(|s| s.find.clone());
                match find.filter(|find| !find.read(cx).text().is_empty()) {
                    Some(find) => find.update(cx, |find, cx| find.set_text("", cx)),
                    None => this.close_switcher(window, cx),
                }
            }))
            .on_key_down(cx.listener(Self::switcher_key))
            .on_mouse_down_out(cx.listener(|this, _, window, cx| this.close_switcher(window, cx)))
            .on_drop(cx.listener(|this, _: &DraggedTeam, _, cx| {
                if let Some((_, order)) = this.switcher.as_mut().and_then(|s| s.moving.take()) {
                    this.save_pinned(order, cx);
                }
            }))
            .flex()
            .flex_col()
            .w(px(288.))
            .max_h(px(514.))
            .bg(colors.background_raised)
            .border_1()
            .border_color(colors.border_default)
            .rounded(px(Theme::RADIUS_SMALL))
            .shadow(ui::raised_shadow())
            .child(div().flex_none().p(px(6.)).children(personal).child(folders))
            .children(teams);
        let place = div().absolute().left(px(8.)).top(px(48.));
        Some(place.child(gpui::deferred(popup).with_priority(2)).into_any_element())
    }

    fn render_workspace(&self, index: usize, row: &Row, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.colors().clone();
        let shown = self.is_shown(row);
        let group: SharedString = format!("workspace-row-{index}").into();
        let icon = |icon| {
            let color = if shown { colors.primary_default } else { colors.icon_default };
            div()
                .flex()
                .flex_none()
                .size(px(18.))
                .items_center()
                .justify_center()
                .child(ui::icon(icon, 14, color))
        };
        let number = |number: usize| {
            let keys = if Self::is_mac(cx) { format!("⌘{number}") } else { format!("Ctrl+{number}") };
            div().text_size(cx.theme().xxs()).text_color(colors.text_subtle).opacity(0.7).child(keys)
        };
        let check = || shown.then(|| ui::icon(Icon::Check, 14, colors.text_subtle).opacity(0.7));
        let base = div()
            .id(("workspace-row", index))
            .group(group.clone())
            .relative()
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(32.))
            .px(px(10.))
            .rounded(px(Theme::RADIUS_SMALL))
            .text_size(cx.theme().xs())
            .when(shown, |d| d.bg(colors.background_selected_solid))
            .when(!shown && focused, |d| d.bg(colors.background_hover))
            .when(!shown, |d| d.hover(|d| d.bg(colors.background_hover).text_color(colors.text_emphasize)))
            .on_click({
                let row = row.clone();
                cx.listener(move |this, _, window, cx| this.open_row(&row, window, cx))
            });
        let name = div()
            .flex_1()
            .min_w_0()
            .truncate()
            .font_weight(FontWeight::MEDIUM)
            .child(SharedString::from(Self::row_name(row)));
        let base = match row {
            Row::Personal => {
                let avatar = match &self.user {
                    Some(user) => self.user_avatar(user).show(18., cx).into_any_element(),
                    None => ui::icon(Icon::Folder, 18, colors.icon_default).into_any_element(),
                };
                base.child(avatar).child(name).child(number(1))
            }
            Row::Folder { .. } => base.child(icon(Icon::FolderOpen)).child(name).children(check()),
            Row::ChooseFolder => base.child(icon(Icon::FolderOpen)).child(name),
            Row::More => {
                let chevron = if self.more_is_open() { Icon::ChevronDown } else { Icon::ChevronRight };
                base.px(px(8.))
                    .gap(px(8.))
                    .text_color(colors.text_subtle)
                    .child(ui::icon(chevron, 16, colors.text_subtle))
                    .child(name)
            }
            Row::Team { team, pinned, place } => {
                self.render_team(base, name, group, team, *pinned, *place, focused, cx)
            }
        };
        // Over the row, so it also shows on the open workspace's.
        let ring = div().absolute().inset_0().rounded(px(Theme::RADIUS_SMALL)).border_2();
        base.when(focused, |d| d.child(ring.border_color(colors.focus_ring))).into_any_element()
    }

    /// A team's row. Under the pointer it has a handle to move it, if it is pinned, and a pin.
    #[allow(clippy::too_many_arguments)]
    fn render_team(
        &self,
        base: Stateful<Div>,
        name: Div,
        group: SharedString,
        team: &Team,
        pinned: bool,
        place: Option<usize>,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = cx.colors().clone();
        let number = place
            .map(|place| place + 2)
            .filter(|number| *number <= NUMBERED)
            .map(|number| if Self::is_mac(cx) { format!("⌘{number}") } else { format!("Ctrl+{number}") });
        let marks = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .text_size(cx.theme().xxs())
            .text_color(colors.text_subtle)
            .children(
                (team.visibility == Visibility::Private)
                    .then(|| ui::icon(Icon::Lock, 14, colors.text_subtle).opacity(0.7)),
            )
            .children(number.map(|number| div().opacity(0.7).child(number)));
        let marks = marks.when(focused, |d| d.invisible()).group_hover(group.clone(), |d| d.invisible());
        let (label, icon) = if pinned { ("Unpin", Icon::PinOff) } else { ("Pin", Icon::Pin) };
        let id = team.id.clone();
        let pin = ui::icon_button(("pin", team_key(&team.id)), icon, 32., 14, true, cx)
            .tooltip(ui::tooltip(format!("{label} {}", team.name), None))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_pin(&id, cx);
            }));
        let pin = div()
            .absolute()
            .right(px(2.))
            .when(!focused, |d| d.invisible().group_hover(group.clone(), |d| d.visible()))
            .child(pin);
        let avatar = self.team_avatar(team).show(18., cx);
        let Some(place) = place else { return base.child(avatar).child(name).child(marks).child(pin) };

        let avatar = div()
            .when(focused, |d| d.invisible())
            .group_hover(group.clone(), |d| d.invisible())
            .child(avatar);
        let handle = div()
            .id(("move-team", place))
            .absolute()
            .left(px(4.))
            .size(px(32.))
            .flex()
            .items_center()
            .justify_center()
            .when(!focused, |d| d.invisible().group_hover(group, |d| d.visible()))
            .child(ui::icon(Icon::GripVertical, 14, colors.text_subtle))
            .tooltip(ui::tooltip(format!("Reorder {}", team.name), None))
            .on_click(|_, _, cx| cx.stop_propagation())
            .on_drag(DraggedTeam(team.id.clone()), |_, _, _, cx| cx.new(|_| gpui::Empty));
        let id = team.id.clone();
        let moving = self.switcher.as_ref().and_then(|s| s.moving.as_ref()).is_some_and(|m| m.0 == id);
        base.child(avatar)
            .child(name)
            .child(marks)
            .child(handle)
            .child(pin)
            .when(moving, |d| d.opacity(0.6))
            .on_drag_move::<DraggedTeam>(cx.listener(move |this, e: &DragMoveEvent<DraggedTeam>, _, cx| {
            let dragged = &e.drag(cx).0;
            if *dragged == id || !e.bounds.contains(&e.event.position) {
                return;
            }
            let moving = Some((dragged.clone(), move_to(&this.shown_order(), dragged, &id)));
            if let Some(switcher) = &mut this.switcher {
                switcher.moving = moving;
                cx.notify();
            }
        }))
    }

    /// The pinned teams' order as the switcher shows it.
    fn shown_order(&self) -> Vec<String> {
        let moving = self.switcher.as_ref().and_then(|s| s.moving.as_ref());
        moving.map_or_else(|| self.pinned_ids(), |(_, order)| order.clone())
    }

    // Pictures of people and teams.

    pub(super) fn user_avatar(&self, user: &crate::hackmd::User) -> Avatar {
        Avatar::person(&user.name, &user.username, self.picture(user.photo.as_deref()))
    }

    fn team_avatar(&self, team: &Team) -> Avatar {
        Avatar::team(&team.name, self.picture(team.logo.as_deref()))
    }

    fn picture(&self, url: Option<&str>) -> Option<std::sync::Arc<gpui::RenderImage>> {
        self.pictures.get(url?)?.clone()
    }

    /// Reads the pictures at these addresses, each one once. An avatar shows letters until then.
    pub(super) fn load_pictures(&mut self, urls: Vec<String>, cx: &mut Context<Self>) {
        for url in urls {
            if !url.starts_with("https://") || self.pictures.contains_key(&url) {
                continue;
            }
            self.pictures.insert(url.clone(), None);
            let svg = cx.svg_renderer();
            let fetched = crate::hackmd::fetch_image(url.clone());
            let picture =
                cx.background_spawn(async move { crate::editor::decode_image(fetched.await?, svg) });
            cx.spawn(async move |this, cx| {
                let picture = picture.await;
                this.update(cx, |this, cx| {
                    this.pictures.insert(url, picture);
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }
}

/// A number for a team's element ids that stays the same when its row moves.
fn team_key(id: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    id.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(teams: &[&Team]) -> Vec<String> {
        teams.iter().map(|team| team.id.clone()).collect()
    }

    // HackDesk's `workspace-navigation.test.ts`.
    #[test]
    fn teams_are_pinned_only_by_the_user() {
        let teams: Vec<Team> = ["a", "b", "c"].map(|id| Team { id: id.into(), ..Default::default() }).into();
        let (first, others) = split_pinned(&teams, &[]);
        assert!(first.is_empty());
        assert_eq!(ids(&others), ["a", "b", "c"]);
        // A team that is gone keeps its pin, and is not shown.
        let (first, others) = split_pinned(&teams, &["c".into(), "gone".into(), "a".into()]);
        assert_eq!((ids(&first), ids(&others)), (vec!["c".into(), "a".into()], vec!["b".into()]));
    }

    #[test]
    fn a_pinned_team_moves_to_anothers_place() {
        let pinned = ["a", "b", "gone", "c"].map(String::from);
        assert_eq!(move_to(&pinned, "a", "c"), ["b", "gone", "c", "a"]);
        assert_eq!(move_to(&pinned, "c", "a"), ["c", "a", "b", "gone"]);
        assert_eq!(move_to(&pinned, "x", "a"), pinned);
    }
}
