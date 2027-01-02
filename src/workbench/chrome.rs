//! The window around the notes: the title row, the footer, the line of key hints, the leader menu
//! and notifications.
//!
//! The app draws its own title row. On a Mac the system puts its buttons in it; on Windows, and on
//! Linux where the desktop lets it, the app draws those buttons too.

use super::{MenuPlace, ToastKind, Workbench};
use crate::assets::Icon;
use crate::keymap;
use crate::menu::Menu;
use crate::settings_dialog::Page;
use crate::theme::{ActiveTheme, Theme};
use crate::ui;
use gpui::{
    AnyElement, App, Context, CursorStyle, Decorations, FocusHandle, Focusable, FontWeight, IntoElement,
    KeyBinding, KeyDownEvent, MouseButton, ResizeEdge, SharedString, Stateful, Window, WindowControlArea,
    actions, div, prelude::*, px,
};
use hackdesk_commands::hints::{Options, Place, hints};
use hackdesk_commands::leader::{Level, level};

actions!(leader, [CloseLeader]);

pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", CloseLeader, Some("Leader")),
        KeyBinding::new("escape", crate::menu::Dismiss, Some("Switcher")),
    ]);
}

/// The leader menu: Space, then a letter or two, runs a command.
pub(super) struct Leader {
    focus_handle: FocusHandle,
    /// The letters typed so far.
    path: Vec<String>,
    notice: Option<String>,
    /// What had the keyboard before.
    before: Option<FocusHandle>,
}

impl Workbench {
    // The title row.

    /// Makes an element drag the window, and a double click on it zoom the window.
    pub(super) fn title_area(
        &self,
        element: Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        element
            .window_control_area(WindowControlArea::Drag)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, _| {
                    this.moving_window = event.click_count == 1;
                    if event.click_count == 2 {
                        match cfg!(target_os = "macos") {
                            true => window.titlebar_double_click(),
                            false => window.zoom_window(),
                        }
                    }
                }),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.moving_window = false))
            .on_mouse_move(cx.listener(|this, _, window, _| {
                if std::mem::take(&mut this.moving_window) {
                    window.start_window_move();
                }
            }))
    }

    /// The title row over the sidebar.
    pub(super) fn render_sidebar_title(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let row = div().id("title").flex().flex_none().items_center().h(px(40.)).w_full();
        let row = row
            .child(self.render_menu_and_toggle(window, cx))
            .child(div().flex_1())
            .child(div().pr(px(8.)).child(self.render_back_and_forward(cx)));
        self.title_area(row, cx)
    }

    /// The same buttons at the start of the tabs, while the sidebar is hidden.
    pub(super) fn render_navigation(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .pr(px(8.))
            .child(self.render_menu_and_toggle(window, cx))
            .child(div().w(px(1.)).h(px(16.)).mx(px(4.)).bg(cx.colors().border_default))
            .child(self.render_back_and_forward(cx))
            .into_any_element()
    }

    fn render_menu_and_toggle(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mac = Self::is_mac(cx);
        // Room for the Mac's own buttons, which go away in full screen.
        let left = if mac && !window.is_fullscreen() { 86. } else { 8. };
        let left = if self.sidebar.collapsed { left - 6. } else { left };
        let icon = if self.sidebar.collapsed { Icon::PanelLeftOpen } else { Icon::PanelLeftClose };
        let tip = if self.sidebar.collapsed { "Show sidebar" } else { "Hide sidebar" };
        let menu = self.menu.as_ref().filter(|m| m.place == MenuPlace::App);
        let app_menu = (!mac).then(|| {
            div()
                .relative()
                .child(
                    ui::icon_button("app-menu", Icon::Menu, 28., 18, true, cx)
                        .on_click(cx.listener(|this, _, window, cx| this.open_app_menu(window, cx))),
                )
                .children(menu.map(|m| Menu::below(&m.menu, false)))
        });
        let toggle = ui::icon_button("toggle-sidebar", icon, 28., 18, true, cx)
            .tooltip(ui::tooltip(tip, self.keys("toggle-navigator", cx).map(Into::into)))
            .on_click(cx.listener(|this, _, window, cx| this.run("toggle-navigator", window, cx)));
        div()
            .flex()
            .flex_none()
            .gap(px(4.))
            .pl(px(left))
            .children(app_menu)
            .child(self.reachable(toggle, "app:toggle-navigator", Some("toggle-navigator"), cx))
            .occlude()
    }

    fn render_back_and_forward(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let button = |id: &'static str, icon, tip: &'static str, on: bool, cx: &mut Context<Self>| {
            let button = ui::icon_button(id, icon, 28., 18, on, cx)
                .tooltip(ui::tooltip(tip, self.keys(id, cx).map(Into::into)));
            if !on {
                return button;
            }
            let button = button.on_click(cx.listener(move |this, _, window, cx| this.run(id, window, cx)));
            self.reachable(button, format!("app:{id}"), Some(id), cx)
        };
        div()
            .flex()
            .flex_none()
            .gap(px(4.))
            .occlude()
            .child(button("navigate-back", Icon::ArrowLeft, "Back", self.desk.tabs.can_go_back(), cx))
            .child(button(
                "navigate-forward",
                Icon::ArrowRight,
                "Forward",
                self.desk.tabs.can_go_forward(),
                cx,
            ))
    }

    /// Minimize, maximize and close, where the system does not draw them.
    pub(super) fn render_window_controls(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let own =
            cfg!(target_os = "windows") || matches!(window.window_decorations(), Decorations::Client { .. });
        if Self::is_mac(cx) || !own || window.is_fullscreen() {
            return None;
        }
        let colors = cx.colors().clone();
        let button = |id: &'static str, icon, area, danger: bool| {
            div()
                .id(id)
                .flex()
                .w(px(32.))
                .h(px(28.))
                .items_center()
                .justify_center()
                .rounded(px(Theme::RADIUS_SMALL))
                .hover(move |d| d.bg(if danger { colors.destructive_soft } else { colors.element_bg_hover }))
                .window_control_area(area)
                .child(ui::icon(icon, 10, colors.text_subtle))
        };
        Some(
            div()
                .flex()
                .flex_none()
                .ml(px(4.))
                .occlude()
                .child(
                    button("minimize", Icon::Minus, WindowControlArea::Min, false)
                        .on_click(|_, window, _| window.minimize_window()),
                )
                .child(
                    button("maximize", Icon::Square, WindowControlArea::Max, false)
                        .on_click(|_, window, _| window.zoom_window()),
                )
                .child(
                    button("close-window", Icon::X, WindowControlArea::Close, true)
                        .on_click(|_, window, _| window.remove_window()),
                )
                .into_any_element(),
        )
    }

    /// Strips along the window's border that resize it, where the system does not.
    pub(super) fn render_resize_edges(&self, window: &Window) -> Vec<AnyElement> {
        let Decorations::Client { tiling } = window.window_decorations() else { return Vec::new() };
        if window.is_fullscreen() || window.is_maximized() || tiling.is_tiled() {
            return Vec::new();
        }
        const EDGE: f32 = 5.;
        const CORNER: f32 = 12.;
        let strip = |edge: ResizeEdge, cursor| {
            div().absolute().occlude().cursor(cursor).on_mouse_down(MouseButton::Left, move |_, window, _| {
                window.start_window_resize(edge);
            })
        };
        let side = |edge, cursor| strip(edge, cursor).top_0().bottom_0().w(px(EDGE));
        let end = |edge, cursor| strip(edge, cursor).left_0().right_0().h(px(EDGE));
        let corner = |edge, cursor| strip(edge, cursor).size(px(CORNER));
        let (down, up) = (CursorStyle::ResizeUpLeftDownRight, CursorStyle::ResizeUpRightDownLeft);
        [
            side(ResizeEdge::Left, CursorStyle::ResizeLeftRight).left_0(),
            side(ResizeEdge::Right, CursorStyle::ResizeLeftRight).right_0(),
            end(ResizeEdge::Top, CursorStyle::ResizeUpDown).top_0(),
            end(ResizeEdge::Bottom, CursorStyle::ResizeUpDown).bottom_0(),
            corner(ResizeEdge::TopLeft, down).top_0().left_0(),
            corner(ResizeEdge::BottomRight, down).bottom_0().right_0(),
            corner(ResizeEdge::TopRight, up).top_0().right_0(),
            corner(ResizeEdge::BottomLeft, up).bottom_0().left_0(),
        ]
        .map(IntoElement::into_any_element)
        .into()
    }

    // The footer.

    /// The account and settings buttons under the sidebar.
    pub(super) fn render_footer(&self, _: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.colors().clone();
        let menu = self.menu.as_ref().filter(|m| m.place == MenuPlace::Account);
        let name = match &self.user {
            Some(user) => user.name.clone(),
            None => "Not signed in".into(),
        };
        let avatar = match &self.user {
            Some(user) => self.user_avatar(user).show(20., cx).into_any_element(),
            None => ui::icon(Icon::UserRound, 16, colors.text_subtle).into_any_element(),
        };
        let end = match &self.account_problem {
            Some(problem) => {
                let ink = if problem.cached { colors.primary_default } else { colors.destructive_default };
                ui::icon(Icon::CircleAlert, 14, ink).into_any_element()
            }
            None if self.user.is_none() && self.account_task.is_some() => div()
                .flex_none()
                .size(px(6.))
                .rounded_full()
                .bg(colors.text_subtle)
                .opacity(0.7)
                .into_any_element(),
            None => ui::icon(Icon::ChevronsUpDown, 14, colors.text_subtle).into_any_element(),
        };
        let account = div()
            .id("account")
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(8.))
            .h(px(32.))
            .px(px(6.))
            .rounded(px(Theme::RADIUS_SMALL))
            .when(menu.is_some(), |d| d.bg(colors.element_bg_hover))
            .hover(move |d| d.bg(colors.element_bg_hover))
            .child(avatar)
            .child(div().flex_1().min_w_0().truncate().child(SharedString::from(name)))
            .child(end)
            .on_click(cx.listener(|this, _, window, cx| this.open_account_menu(window, cx)));
        let settings = ui::icon_button("settings", Icon::Settings2, 32., 16, true, cx)
            .tooltip(ui::tooltip("Settings", self.keys("open-settings", cx).map(Into::into)))
            .on_click(cx.listener(|this, _, window, cx| this.open_settings(Page::General, window, cx)));
        div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .px(px(8.))
            .pt(px(6.))
            .pb(px(1.))
            .child(account)
            .child(settings)
            .children(menu.map(|m| Menu::above(&m.menu)))
    }

    /// Where the keyboard is, for the key hints.
    pub(super) fn place(&self, window: &Window, cx: &App) -> Place {
        let shows_outline = self.content_focus(cx).is_some_and(|focus| focus.contains_focused(window, cx));
        if self.editor_is_focused(window, cx) || shows_outline {
            Place::Editor
        } else if self.tabs_focus.is_focused(window) {
            Place::Tabs
        } else if self.finder.focus_handle(cx).is_focused(window) {
            Place::Finder
        } else if self.details.values().any(|d| d.focus.contains_focused(window, cx)) {
            Place::Inspector
        } else if let Some(place) = self.reached_place() {
            place
        } else {
            Place::Navigator
        }
    }

    /// The keys shown at the bottom of the window.
    pub fn key_hints(&self, window: &Window, cx: &App) -> Vec<(String, String)> {
        if let Some(level) = self.leader_level(cx) {
            let mut keys: Vec<_> =
                level.items.into_iter().take(6).map(|item| (item.key.to_uppercase(), item.label)).collect();
            if level.title.len() > 1 {
                keys.push(("⌫".into(), "Back".into()));
            }
            keys.push(("Esc".into(), "Close".into()));
            return keys;
        }
        let context = self.command_context(cx);
        let options = Options {
            context: &context,
            overrides: &self.shortcut_overrides(),
            platform: keymap::platform(cx),
            character_keys: self.keyboard_navigation().character_shortcuts_enabled,
            leader_space: self.preferences.leader_space,
        };
        let hints = hints(self.place(window, cx), &options);
        hints.into_iter().map(|hint| (hint.keys, hint.label.into())).collect()
    }

    pub(super) fn render_key_hints(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if !self.keyboard_navigation().key_hints_visible {
            return div().flex_none().h(px(6.)).into_any_element();
        }
        let colors = cx.colors();
        // While a note is typed in, only the room for the keys stays, so nothing moves.
        let keys = if self.typing.is_some() { Vec::new() } else { self.key_hints(window, cx) };
        let keys = keys.into_iter().map(|(keys, label)| {
            div().flex().flex_none().items_center().gap(px(6.)).child(ui::key_cap(keys, cx)).child(label)
        });
        let shortcuts = super::is_available("show-keyboard-shortcuts").then(|| {
            div()
                .id("shortcuts")
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .h(px(24.))
                .px(px(4.))
                .rounded(px(Theme::RADIUS_SMALL))
                .hover(|d| d.bg(cx.colors().element_bg_hover))
                .child(ui::key_cap("?", cx))
                .child("Shortcuts")
                .on_click(cx.listener(|this, _, window, cx| this.run("show-keyboard-shortcuts", window, cx)))
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(16.))
            .h(px(38.))
            .pl(px(16.))
            .pr(px(12.))
            .overflow_hidden()
            .text_size(cx.theme().xxs())
            .line_height(px(14.))
            .text_color(colors.text_subtle)
            .children(keys)
            .child(div().flex_1())
            .children(shortcuts)
            .into_any_element()
    }

    // The leader menu.

    pub(super) fn open_leader(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_popups();
        let before = window.focused(cx);
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        self.leader = Some(Leader { focus_handle, path: Vec::new(), notice: None, before });
        cx.notify();
    }

    fn close_leader(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(leader) = self.leader.take() {
            self.give_back_focus(leader.before, window, cx);
        }
    }

    /// The open leader menu, without the commands this port cannot run.
    pub fn leader_level(&self, cx: &App) -> Option<Level> {
        self.level_at(&self.leader.as_ref()?.path, cx)
    }

    fn level_at(&self, path: &[String], cx: &App) -> Option<Level> {
        let characters = self.keyboard_navigation().character_shortcuts_enabled;
        let (context, overrides) = (self.command_context(cx), self.shortcut_overrides());
        let mut level = level(path, &context, &overrides, characters, keymap::platform(cx))?;
        level.items.retain(|item| match item.command {
            Some(id) => super::is_available(id),
            None => {
                let inside = [path, &[item.key.to_owned()]].concat();
                self.level_at(&inside, cx).is_some_and(|level| !level.items.is_empty())
            }
        });
        Some(level)
    }

    fn leader_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if key.key == "backspace" {
            let Some(leader) = &mut self.leader else { return };
            leader.notice = None;
            if leader.path.pop().is_none() {
                self.close_leader(window, cx);
            }
            return cx.notify();
        }
        let typed = key.key_char.clone().unwrap_or_else(|| key.key.clone());
        if typed.chars().count() == 1 && typed != " " {
            self.leader_choose(&typed.to_lowercase(), window, cx);
        }
    }

    /// Opens a group or runs a command of the leader menu.
    fn leader_choose(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(level) = self.leader_level(cx) else { return };
        let item = level.items.into_iter().find(|item| item.key == key);
        let Some(leader) = &mut self.leader else { return };
        leader.notice = None;
        match item {
            None => leader.notice = Some(format!("{} is not a command here.", key.to_uppercase())),
            Some(item) => match (item.command, item.disabled_reason) {
                (None, _) => leader.path.push(key.to_owned()),
                (Some(_), Some(reason)) => leader.notice = Some(reason),
                (Some(id), None) => {
                    self.close_leader(window, cx);
                    self.run(id, window, cx);
                }
            },
        }
        cx.notify();
    }

    pub(super) fn render_leader(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let leader = self.leader.as_ref()?;
        let level = self.leader_level(cx)?;
        let colors = cx.colors().clone();
        let rows = level.items.into_iter().enumerate().map(|(i, item)| {
            let key = item.key;
            let end = match (item.command, item.shortcut) {
                (None, _) => Some(ui::icon(Icon::ChevronRight, 14, colors.text_subtle).into_any_element()),
                (_, keys) => keys.map(|keys| {
                    div()
                        .font_family(cx.theme().key_font())
                        .text_size(cx.theme().xxs())
                        .text_color(colors.text_subtle)
                        .child(keys)
                        .into_any_element()
                }),
            };
            div()
                .id(("leader", i))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .h(px(28.))
                .px(px(8.))
                .rounded(px(Theme::RADIUS))
                .when(item.disabled_reason.is_some(), |d| d.opacity(0.5))
                .hover(move |d| d.bg(colors.element_bg_hover))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .w(px(24.))
                        .justify_center()
                        .font_family(cx.theme().code_font.clone())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(colors.primary_default)
                        .child(key.to_uppercase()),
                )
                .child(div().flex_1().min_w_0().truncate().child(item.label))
                .children(end)
                .on_click(cx.listener(move |this, _, window, cx| this.leader_choose(key, window, cx)))
        });
        let rows: Vec<AnyElement> = rows.map(IntoElement::into_any_element).collect();
        let menu = div()
            .id("leader-menu")
            .key_context("Leader")
            .track_focus(&leader.focus_handle)
            .occlude()
            .on_action(cx.listener(|this, _: &CloseLeader, window, cx| this.close_leader(window, cx)))
            .on_key_down(cx.listener(|this, event, window, cx| this.leader_key(event, window, cx)))
            .on_mouse_down_out(cx.listener(|this, _, window, cx| this.close_leader(window, cx)))
            .absolute()
            .bottom(px(32.))
            .right(px(12.))
            .w(px(300.))
            .p(px(8.))
            .bg(colors.background_default)
            .border_1()
            .border_color(colors.border_default)
            .rounded(px(Theme::RADIUS_LARGE))
            .shadow_lg()
            .child(
                div()
                    .px(px(8.))
                    .pt(px(2.))
                    .pb(px(6.))
                    .text_size(cx.theme().xxs())
                    .line_height(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colors.text_subtle)
                    .child(level.title.join(" › ").to_uppercase()),
            )
            .children(rows)
            .children(
                leader
                    .notice
                    .clone()
                    .map(|notice| ui::subtle(notice, cx).px(px(8.)).pt(px(6.)).text_size(cx.theme().xs())),
            );
        Some(gpui::deferred(menu).with_priority(1).into_any_element())
    }

    // Notifications.

    pub(super) fn render_toasts(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.colors().clone();
        let toasts = self.toasts.iter().map(|toast| {
            let id = toast.id;
            let (border, soft, color, icon) = match toast.kind {
                ToastKind::Success => (
                    colors.state_success_border,
                    colors.state_success_background,
                    colors.state_success_text,
                    Icon::CircleCheck,
                ),
                ToastKind::Error => (
                    colors.state_danger_border,
                    colors.state_danger_background,
                    colors.state_danger_text,
                    Icon::CircleAlert,
                ),
                ToastKind::Info => (
                    colors.border_primary_subtler,
                    colors.background_primary_subtler,
                    colors.primary_default,
                    Icon::Info,
                ),
            };
            div()
                .id(("toast", id as usize))
                .occlude()
                .flex()
                .items_center()
                .gap(px(10.))
                .w_full()
                .p(px(10.))
                .bg(colors.background_raised)
                .border_1()
                .border_color(border)
                .rounded(px(Theme::RADIUS_LARGE))
                .shadow(ui::raised_shadow())
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .size(px(20.))
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(soft)
                        .child(ui::icon(icon, 14, color)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .child(SharedString::from(toast.text.clone())),
                        )
                        .children(
                            toast
                                .detail
                                .clone()
                                .map(|detail| ui::subtle(detail, cx).mt(px(2.)).text_size(cx.theme().xs())),
                        ),
                )
                .children(toast.action.as_ref().map(|(label, _)| {
                    ui::button(("toast-action", id as usize), *label, ui::ButtonKind::Primary, cx)
                        .flex_none()
                        .on_click(cx.listener(move |this, _, window, cx| this.press_toast(id, window, cx)))
                }))
                .child(
                    ui::icon_button(("dismiss-toast", id as usize), Icon::X, 32., 14, true, cx)
                        .mr(px(-4.))
                        .on_click(cx.listener(move |this, _, _, cx| this.dismiss_toast(id, cx))),
                )
        });
        let toasts: Vec<AnyElement> = toasts.map(IntoElement::into_any_element).collect();
        let stack = div()
            .absolute()
            .right(px(16.))
            .bottom(px(48.))
            .w(px(360.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(toasts);
        gpui::deferred(stack).with_priority(3)
    }
}
