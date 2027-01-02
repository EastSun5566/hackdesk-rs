//! Panes and their tabs, drawn from the layout `hackdesk-workspace` keeps.
//!
//! - Each pane is a bar of tabs over a card. The bars of the panes at the top are the window's title
//!   row.
//! - A line between two panes can be dragged to resize them; a double click makes them equal.
//! - A tab, or a note from the sidebar, can be dropped on a tab to go before it, near a pane's edge
//!   to split it, near the outer edge to split all panes, or in a pane's middle to go into it.
//!   Dropping a tab with Alt held leaves a copy behind.

use super::book::BookPlace;
use super::documents::Status;
use super::dragging::DraggedNote;
use super::{MenuPlace, Workbench, tab_key};
use crate::assets::Icon;
use crate::menu::Menu;
use crate::scrollbar::edge_fades;
use crate::theme::{ActiveTheme, Theme};
use crate::tree::NoteKind;
use crate::ui;
use gpui::{
    AnyElement, App, Axis, Bounds, Context, Div, DragMoveEvent, Entity, IntoElement, KeyBinding, MouseButton,
    MouseDownEvent, PathBuilder, Pixels, Point, Render, ScrollHandle, SharedString, Window, actions, canvas,
    div, point, prelude::*, px, relative,
};
use hackdesk_workspace::{Direction, Node, Orientation};
use hackdesk_workspace::{Drop, PaneId, Tab, TabId};
use std::collections::HashMap;

actions!(tabs, [TabNext, TabPrevious, TabFirst, TabLast, TabChoose]);

pub(super) fn bind_keys(cx: &mut App) {
    let tabs = Some("Tabs && !Button");
    cx.bind_keys([
        KeyBinding::new("right", TabNext, tabs),
        KeyBinding::new("left", TabPrevious, tabs),
        KeyBinding::new("home", TabFirst, tabs),
        KeyBinding::new("end", TabLast, tabs),
        KeyBinding::new("enter", TabChoose, tabs),
    ]);
}

/// The space between two panes, and right of the last one.
const GAP: f32 = 6.;
/// Panes stay at least this large when a line between them is dragged.
const MIN_WIDTH: f32 = 384.;
const MIN_HEIGHT: f32 = 160.;
/// This close to the outer edge, a drop splits all panes.
const OUTER_EDGE: f32 = 18.;

/// A tab being dragged.
#[derive(Clone)]
pub(super) struct DraggedTab {
    id: TabId,
    title: SharedString,
}

/// A line between two panes being dragged: the one after child `after` of a split.
#[derive(Clone)]
struct DraggedLine {
    split: u64,
    after: usize,
}

/// What follows the pointer while something is dragged.
pub(super) struct DragLabel(SharedString);

impl DragLabel {
    pub fn show(title: SharedString, cx: &mut App) -> Entity<Self> {
        cx.new(|_| Self(title))
    }
}

impl Render for DragLabel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.colors();
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(32.))
            .max_w(px(224.))
            .px(px(8.))
            .bg(colors.background_raised)
            .border_1()
            .border_color(colors.border_default)
            .rounded(px(Theme::RADIUS))
            .shadow(ui::raised_shadow())
            .font_family(cx.theme().ui_font.clone())
            .text_size(cx.theme().sm())
            .text_color(colors.text_default)
            .child(ui::icon(Icon::FileText, 14, colors.icon_default))
            .child(div().truncate().child(self.0.clone()))
    }
}

/// How the tab bars look between draws.
#[derive(Default)]
pub(super) struct TabBars {
    scroll: HashMap<PaneId, ScrollHandle>,
    /// The tab the keyboard is on, while the tab bar has it.
    cursor: Option<TabId>,
}

/// The side of a pane a drop at `at` splits, or `None` for its middle.
fn split_side(bounds: Bounds<Pixels>, at: Point<Pixels>) -> Option<Direction> {
    let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    let (x, y) = (f32::from(at.x - bounds.left()), f32::from(at.y - bounds.top()));
    let (near_x, near_y) = ((width * 0.25).clamp(36., 84.), (height * 0.25).clamp(36., 84.));
    [
        (Direction::Left, x, near_x, width),
        (Direction::Right, width - x, near_x, width),
        (Direction::Up, y, near_y, height),
        (Direction::Down, height - y, near_y, height),
    ]
    .into_iter()
    .filter(|(_, distance, near, _)| distance <= near)
    .min_by(|a, b| (a.1 / a.3).total_cmp(&(b.1 / b.3)))
    .map(|(side, ..)| side)
}

/// The outer edge `at` is on, if any.
fn outer_edge(bounds: Bounds<Pixels>, at: Point<Pixels>) -> Option<Direction> {
    [
        (Direction::Left, at.x - bounds.left()),
        (Direction::Right, bounds.right() - at.x),
        (Direction::Up, at.y - bounds.top()),
        (Direction::Down, bounds.bottom() - at.y),
    ]
    .into_iter()
    .min_by_key(|edge| edge.1)
    .filter(|(_, distance)| *distance <= px(OUTER_EDGE))
    .map(|(side, _)| side)
}

impl Workbench {
    // Tabs.

    /// Moves a tab one place left or right in its pane.
    pub(super) fn shift_tab(&mut self, tab: TabId, step: isize, cx: &mut Context<Self>) {
        let Some(pane) = self.desk.tabs.pane_of(tab) else { return };
        let Some(at) = pane.tabs.iter().position(|t| *t == tab) else { return };
        // A dropped tab goes before the one it is dropped on; moving right is moving the next left.
        let (moved, over) = match step {
            -1 if at > 0 => (tab, pane.tabs[at - 1]),
            1 if at + 1 < pane.tabs.len() => (pane.tabs[at + 1], tab),
            _ => return,
        };
        let pane = pane.id;
        self.desk.tabs.drop_open_tab(moved, Drop::Pane { pane, over: Some(over) }, false);
        self.desk.tabs.select(pane, tab);
        self.settle(cx);
    }

    fn select_tab(&mut self, pane: PaneId, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.desk.tabs.select(pane, tab);
        self.settle(cx);
        self.focus_content(window, cx);
    }

    /// Scrolls the active tab into view. Called when it changes.
    pub(super) fn show_active_tab(&mut self) {
        let pane = self.desk.tabs.active_pane();
        self.tab_bars.cursor = pane.active;
        if let (Some(scroll), Some(at)) =
            (self.tab_bars.scroll.get(&pane.id), pane.tabs.iter().position(|t| Some(*t) == pane.active))
        {
            scroll.scroll_to_item(at);
        }
    }

    fn move_tab_cursor(&mut self, to: impl Fn(usize, usize) -> usize, cx: &mut Context<Self>) {
        let tabs = &self.desk.tabs.active_pane().tabs;
        if tabs.is_empty() {
            return;
        }
        let at = tabs.iter().position(|t| Some(*t) == self.tab_bars.cursor).unwrap_or(0);
        self.tab_bars.cursor = Some(tabs[to(at, tabs.len())]);
        cx.notify();
    }

    // Dropping.

    fn drop_here(&mut self, target: Option<Drop>, cx: &mut Context<Self>) {
        if self.drop_target != target {
            self.drop_target = target;
            cx.notify();
        }
    }

    /// Something is dragged over the panes: finds an outer edge, and else lets each pane look.
    fn drag_over_panes(&mut self, bounds: Bounds<Pixels>, at: Point<Pixels>, cx: &mut Context<Self>) {
        let panes = self.desk.tabs.panes().len();
        let edge =
            (panes > 1 && self.can_split() && bounds.contains(&at)).then(|| outer_edge(bounds, at)).flatten();
        self.drop_here(edge.map(|direction| Drop::Edge { direction }), cx);
    }

    fn drag_over_pane(
        &mut self,
        pane: PaneId,
        bounds: Bounds<Pixels>,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.drop_target.is_some() || !bounds.contains(&at) {
            return;
        }
        let side = split_side(bounds, at).filter(|_| self.can_split());
        let target = match side {
            Some(direction) => Drop::Beside { pane, direction },
            None => Drop::Pane { pane, over: None },
        };
        self.drop_here(Some(target), cx);
    }

    fn drag_over_tab(
        &mut self,
        pane: PaneId,
        over: Option<TabId>,
        bounds: Bounds<Pixels>,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if bounds.contains(&at) {
            self.drop_here(Some(Drop::Pane { pane, over }), cx);
        }
    }

    fn can_split(&self) -> bool {
        self.desk.tabs.panes().len() < hackdesk_commands::MAX_PANES && self.desk.tabs.zoomed().is_none()
    }

    fn drop_tab(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.drop_target.take() else { return cx.notify() };
        self.desk.tabs.drop_open_tab(tab, target, window.modifiers().alt);
        self.settle(cx);
        self.focus_content(window, cx);
    }

    fn drop_sidebar_note(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.drop_target.take() else { return cx.notify() };
        if let Some(note) = self.note(id) {
            self.desk.tabs.drop_note(&note, target);
            self.settle(cx);
            self.focus_content(window, cx);
        }
    }

    // Drawing.

    pub(super) fn render_panes(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if !cx.has_active_drag() {
            self.drop_target = None;
        }
        // Hack Mode leaves one pane, up to the window's edges.
        let hack_mode = self.hack_mode;
        let alone = self.desk.tabs.zoomed().or_else(|| hack_mode.then(|| self.desk.tabs.active_pane().id));
        let layout = match alone {
            Some(pane) => Node::Pane { pane },
            None => self.desk.tabs.layout().clone(),
        };
        let top = layout.top_row();
        let edge = match self.drop_target {
            Some(Drop::Edge { direction }) => Some(preview(Some(direction), 0.28, cx)),
            _ => None,
        };
        let panes = self.render_node(&layout, &top, window, cx);
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .when(!hack_mode, |d| d.pr(px(GAP)).when(self.sidebar.collapsed, |d| d.pl(px(GAP))))
            .on_drag_move::<DraggedTab>(cx.listener(|this, e: &DragMoveEvent<DraggedTab>, _, cx| {
                this.drag_over_panes(e.bounds, e.event.position, cx)
            }))
            .on_drag_move::<DraggedNote>(cx.listener(|this, e: &DragMoveEvent<DraggedNote>, _, cx| {
                this.drag_over_panes(e.bounds, e.event.position, cx)
            }))
            .child(panes)
            .children(edge)
            .into_any_element()
    }

    fn render_node(
        &mut self,
        node: &Node,
        top: &[PaneId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (id, orientation, children, sizes) = match node {
            Node::Pane { pane } => return self.render_pane(*pane, top, window, cx),
            Node::Split { id, orientation, children, sizes } => (*id, *orientation, children, sizes),
        };
        let row = orientation == Orientation::Horizontal;
        let mut parts: Vec<AnyElement> = Vec::new();
        for (i, (child, size)) in children.iter().zip(sizes).enumerate() {
            if i > 0 {
                parts.push(self.render_line(id, i - 1, row, cx));
            }
            let mut part = div().min_w_0().min_h_0().flex_basis(px(0.));
            part.style().flex_grow = Some(*size as f32);
            parts.push(part.child(self.render_node(child, top, window, cx)).into_any_element());
        }
        div()
            .id(("split", id as usize))
            .flex()
            .when(!row, |d| d.flex_col())
            .size_full()
            .on_drag_move::<DraggedLine>(cx.listener(move |this, e: &DragMoveEvent<DraggedLine>, _, cx| {
                let line = e.drag(cx).clone();
                if line.split == id {
                    this.drag_line(&line, row, e.bounds, e.event.position, cx);
                }
            }))
            .children(parts)
            .into_any_element()
    }

    /// Gives the two panes beside a dragged line their new sizes, in percent.
    fn drag_line(
        &mut self,
        line: &DraggedLine,
        row: bool,
        bounds: Bounds<Pixels>,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(sizes) = split_sizes(self.desk.tabs.layout(), line.split) else { return };
        let (length, position, min) = match row {
            true => (bounds.size.width, at.x - bounds.left(), MIN_WIDTH),
            false => (bounds.size.height, at.y - bounds.top(), MIN_HEIGHT),
        };
        let percent = |pixels: f32| f64::from(pixels / f32::from(length) * 100.);
        let before: f64 = sizes[..line.after].iter().sum();
        let both = sizes[line.after] + sizes[line.after + 1];
        let min = percent(min).min(both / 2.);
        let first = (percent(position.into()) - before).clamp(min, both - min);
        let mut sizes = sizes;
        sizes[line.after] = first;
        sizes[line.after + 1] = both - first;
        self.desk.tabs.resize_split(line.split, &sizes);
        cx.notify();
    }

    fn render_line(&self, split: u64, after: usize, row: bool, cx: &mut Context<Self>) -> AnyElement {
        let color = cx.colors().primary_solid;
        let group: SharedString = format!("line-{split}-{after}").into();
        let line = div().absolute().group_hover(group.clone(), move |d| d.bg(color));
        let line = match row {
            true => line.left(px(GAP / 2. - 1.)).w(px(2.)).top_0().h_full(),
            false => line.top(px(GAP / 2. - 1.)).h(px(2.)).left_0().w_full(),
        };
        div()
            .id(group.clone())
            .group(group)
            .relative()
            .flex_none()
            .when(row, |d| d.w(px(GAP)).h_full().cursor_col_resize())
            .when(!row, |d| d.h(px(GAP)).w_full().cursor_row_resize())
            .child(line)
            .on_drag(DraggedLine { split, after }, |_, _, _, cx| cx.new(|_| gpui::Empty))
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.desk.tabs.equalize(Some(split));
                    cx.notify();
                }
            }))
            .into_any_element()
    }

    fn render_pane(
        &mut self,
        pane: PaneId,
        top: &[PaneId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.colors().clone();
        let split = self.desk.tabs.panes().len() > 1;
        let active = self.desk.tabs.active_pane().id == pane;
        let hack_mode = self.hack_mode;
        let bar = match hack_mode {
            true => self.render_blank_bar(window, cx),
            false => self.render_tab_bar(pane, top, window, cx),
        };
        let page = self.render_page(pane, window, cx);
        let dropped = match self.drop_target {
            Some(Drop::Beside { pane: over, direction }) if over == pane => {
                Some(preview(Some(direction), 0.5, cx))
            }
            Some(Drop::Pane { pane: over, over: None }) if over == pane => Some(preview(None, 1., cx)),
            _ => None,
        };
        let border = match split && active {
            _ if hack_mode => gpui::transparent_black(),
            true => colors.primary_default.opacity(0.5),
            false => colors.border_subtle,
        };
        let card = div()
            .id(("card", pane.0 as usize))
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .bg(colors.background_default)
            .border_1()
            .border_color(border)
            .when(!hack_mode, |d| d.rounded(px(Theme::RADIUS_LARGE)))
            .on_drag_move::<DraggedTab>(cx.listener(move |this, e: &DragMoveEvent<DraggedTab>, _, cx| {
                this.drag_over_pane(pane, e.bounds, e.event.position, cx)
            }))
            .on_drag_move::<DraggedNote>(cx.listener(move |this, e: &DragMoveEvent<DraggedNote>, _, cx| {
                this.drag_over_pane(pane, e.bounds, e.event.position, cx)
            }))
            .on_drop(cx.listener(|this, tab: &DraggedTab, window, cx| this.drop_tab(tab.id, window, cx)))
            .on_drop(cx.listener(|this, note: &DraggedNote, window, cx| {
                this.drop_sidebar_note(&note.id, window, cx)
            }))
            // Any press in a pane makes it the active one.
            .capture_any_mouse_down(cx.listener(move |this, _, _, cx| {
                if this.desk.tabs.active_pane().id != pane {
                    this.desk.tabs.focus_pane(pane);
                    this.settle(cx);
                }
            }))
            .child(page)
            .children(dropped);
        div().flex().flex_col().size_full().child(bar).child(card).into_any_element()
    }

    /// What Hack Mode leaves of the tabs: a strip that still drags the window, with its own buttons. It
    /// has the keyboard while no note does.
    fn render_blank_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let bar = div()
            .id("blank-bar")
            .key_context("Tabs")
            .track_focus(&self.tabs_focus)
            .flex()
            .flex_none()
            .items_center()
            .justify_end()
            .h(px(40.))
            .w_full()
            .bg(cx.colors().background_default)
            .children(self.render_window_controls(window, cx));
        self.title_area(bar, cx).into_any_element()
    }

    /// A pane's tabs, and what to do with the pane.
    fn render_tab_bar(
        &mut self,
        pane: PaneId,
        top: &[PaneId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_top = top.contains(&pane);
        let panes = self.desk.tabs.panes().len();
        let active_pane = self.desk.tabs.active_pane().id == pane;
        let last = self.desk.tabs.layout().trailing() == pane || self.desk.tabs.zoomed().is_some();
        let tabs: Vec<Tab> = self
            .desk
            .tabs
            .pane(pane)
            .iter()
            .flat_map(|p| &p.tabs)
            .filter_map(|id| self.desk.tabs.tab(*id).cloned())
            .collect();
        let selected = self.desk.tabs.pane(pane).and_then(|p| p.active);
        let height = if is_top { 32. } else { 28. };
        let scroll = self.tab_bars.scroll.entry(pane).or_default().clone();
        let items: Vec<AnyElement> = tabs
            .iter()
            .map(|tab| self.render_tab(pane, tab, selected == Some(tab.id), height, window, cx))
            .collect();
        let strip = div()
            .id(("tab-strip", pane.0 as usize))
            .track_scroll(&scroll)
            .overflow_x_scroll()
            .flex()
            .min_w_0()
            .gap(px(4.))
            .occlude()
            .children(items);
        let new_tab = ui::icon_button(("new-tab", pane.0 as usize), Icon::Plus, 28., 14, true, cx)
            .occlude()
            .tooltip(ui::tooltip("New Tab", self.keys("new-tab", cx).map(Into::into)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.desk.tabs.focus_pane(pane);
                this.run("new-tab", window, cx);
            }));
        let zoomed = self.desk.tabs.zoomed().is_some();
        let zoom = ui::icon_button(
            ("zoom", pane.0 as usize),
            if zoomed { Icon::Minimize2 } else { Icon::Maximize2 },
            28.,
            14,
            true,
            cx,
        )
        .tooltip(ui::tooltip(if zoomed { "Restore Panes" } else { "Zoom Pane" }, None))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.desk.tabs.toggle_zoom(Some(pane));
            this.settle(cx);
        }));
        let equal = ui::icon_button(("equalize", pane.0 as usize), Icon::Equal, 28., 14, true, cx)
            .tooltip(ui::tooltip("Equalize Pane Sizes", None))
            .on_click(cx.listener(|this, _, _, cx| {
                this.desk.tabs.equalize(None);
                cx.notify();
            }));
        let menu = self.menu.as_ref().filter(|m| m.place == MenuPlace::Pane(pane));
        let actions = ui::icon_button(("pane-actions", pane.0 as usize), Icon::Ellipsis, 28., 14, true, cx)
            .tooltip(ui::tooltip("Pane actions", None))
            .on_click(cx.listener(move |this, _, window, cx| this.open_pane_menu(pane, window, cx)));
        let actions = div()
            .relative()
            .child(self.reachable(actions, format!("pane:{}:actions", pane.0), None, cx))
            .children(menu.map(|m| Menu::below(&m.menu, true)));
        let (first, end) = (is_top && top.first() == Some(&pane), is_top && top.last() == Some(&pane));
        let leading = (first && self.sidebar.collapsed).then(|| self.render_navigation(window, cx));
        let controls = end.then(|| self.render_window_controls(window, cx)).flatten();
        let bar = div()
            .id(("tab-bar", pane.0 as usize))
            .flex()
            .flex_none()
            .items_center()
            .h(px(if is_top { 40. } else { 36. }))
            .w_full()
            .when(panes > 1 && !active_pane, |d| d.opacity(0.75))
            .when(active_pane, |d| {
                d.key_context("Tabs")
                    .track_focus(&self.tabs_focus)
                    .on_action(cx.listener(|this, _: &TabNext, _, cx| {
                        this.move_tab_cursor(|at, len| (at + 1) % len, cx)
                    }))
                    .on_action(cx.listener(|this, _: &TabPrevious, _, cx| {
                        this.move_tab_cursor(|at, len| (at + len - 1) % len, cx)
                    }))
                    .on_action(cx.listener(|this, _: &TabFirst, _, cx| this.move_tab_cursor(|_, _| 0, cx)))
                    .on_action(
                        cx.listener(|this, _: &TabLast, _, cx| this.move_tab_cursor(|_, len| len - 1, cx)),
                    )
                    .on_action(cx.listener(|this, _: &TabChoose, window, cx| {
                        if let Some(tab) = this.tab_bars.cursor {
                            let pane = this.desk.tabs.active_pane().id;
                            this.select_tab(pane, tab, window, cx);
                        }
                    }))
            })
            .on_drag_move::<DraggedTab>(cx.listener(move |this, e: &DragMoveEvent<DraggedTab>, _, cx| {
                this.drag_over_tab(pane, None, e.bounds, e.event.position, cx)
            }))
            .on_drag_move::<DraggedNote>(cx.listener(move |this, e: &DragMoveEvent<DraggedNote>, _, cx| {
                this.drag_over_tab(pane, None, e.bounds, e.event.position, cx)
            }))
            .on_drop(cx.listener(|this, tab: &DraggedTab, window, cx| this.drop_tab(tab.id, window, cx)))
            .on_drop(cx.listener(|this, note: &DraggedNote, window, cx| {
                this.drop_sidebar_note(&note.id, window, cx)
            }))
            .children(leading)
            .child(div().relative().flex().min_w_0().child(strip).child(edge_fades(
                &scroll,
                Axis::Horizontal,
                40.,
                cx.colors().background_muted,
            )))
            .child(div().flex_none().pl(px(10.)).pr(px(8.)).child(new_tab))
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(4.))
                    .pl(px(4.))
                    .pr(px(4.))
                    .occlude()
                    .when(panes > 1, |d| {
                        d.child(self.reachable(zoom, format!("pane:{}:zoom", pane.0), None, cx))
                    })
                    .when(panes > 1 && last && !zoomed, |d| {
                        d.child(self.reachable(equal, format!("pane:{}:equalize", pane.0), None, cx))
                    })
                    .child(actions),
            )
            .children(controls);
        if is_top { self.title_area(bar, cx).into_any_element() } else { bar.into_any_element() }
    }

    fn render_tab(
        &self,
        pane: PaneId,
        tab: &Tab,
        selected: bool,
        height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.colors().clone();
        let id = tab.id;
        let key = tab_key(id);
        let group: SharedString = format!("tab-{key}").into();
        let title: SharedString = tab.title.clone().into();
        let split = self.desk.tabs.panes().len() > 1;
        let over = self.drop_target == Some(Drop::Pane { pane, over: Some(id) });
        let ringed = selected_by_keyboard(self, id, pane, window);
        let close = ui::icon_button(("close-tab", key), Icon::X, 24., 14, true, cx)
            .when(!selected, |d| d.invisible().group_hover(group.clone(), |d| d.visible()))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.close_tab(id, window, cx);
            }));
        let place = self.book_place(tab);
        let kind = tab.note().map_or(NoteKind::Note, |n| self.tree.kind(&n.id));
        let kind = if place.is_some() { NoteKind::Book } else { kind };
        // The tab of a chapter begins with the book's name.
        let book = matches!(place, Some(BookPlace::Chapter(_))).then(|| self.book()).flatten();
        let book = book.map(|book| {
            let title = div().max_w(px(96.)).truncate().text_color(colors.text_subtle);
            title.child(SharedString::from(format!("{} ›", book.title)))
        });
        let choose = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            this.select_tab(pane, id, window, cx)
        };
        let mark = self.target(format!("tab:{key}"), choose, cx).inset(5., 39.5).mark(cx);
        let (min, max) = if split { (112., 208.) } else { (160., 224.) };
        div()
            .id(("tab", key))
            .group(group)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(height))
            .min_w(px(min))
            .max_w(px(max))
            .px(px(8.))
            .border_1()
            .rounded(px(Theme::RADIUS))
            .map(|d| match selected {
                true => d
                    .bg(colors.background_default)
                    .border_color(colors.border_subtle)
                    .text_color(colors.text_default),
                false => d
                    .border_color(gpui::transparent_black())
                    .text_color(colors.text_subtle)
                    .hover(move |d| d.bg(colors.element_bg_hover)),
            })
            .when(over, |d| {
                d.child(div().absolute().left(px(-3.)).top_0().w(px(2.)).h_full().bg(colors.primary_default))
            })
            .when(ringed, |d| d.border_color(colors.focus_ring))
            .child(ui::icon(
                ui::note_icon(kind),
                14,
                if selected { colors.text_default } else { colors.text_subtle },
            ))
            .child(div().flex().flex_1().min_w_0().gap(px(8.)).children(book).child(
                div().min_w_0().truncate().when(tab.is_preview(), |d| d.italic()).child(title.clone()),
            ))
            .child(status_mark(self.desk.status(tab), cx))
            .child(close)
            .children(mark)
            .tooltip(ui::tooltip(title.clone(), None))
            .on_drag(DraggedTab { id, title }, |tab, _, _, cx| DragLabel::show(tab.title.clone(), cx))
            .on_drag_move::<DraggedTab>(cx.listener(move |this, e: &DragMoveEvent<DraggedTab>, _, cx| {
                this.drag_over_tab(pane, Some(id), e.bounds, e.event.position, cx)
            }))
            .on_drag_move::<DraggedNote>(cx.listener(move |this, e: &DragMoveEvent<DraggedNote>, _, cx| {
                this.drag_over_tab(pane, Some(id), e.bounds, e.event.position, cx)
            }))
            // Like a browser, a tab is chosen as the button goes down, and closed by the middle one.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if event.click_count == 2 {
                        this.desk.tabs.keep(id);
                    }
                    this.select_tab(pane, id, window, cx);
                    window.prevent_default();
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| this.close_tab(id, window, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_tab_menu(id, event.position, window, cx)
                }),
            )
            .into_any_element()
    }
}

/// A tab's mark for text that is not saved, or a note that has a problem. A saved note has none.
fn status_mark(status: Status, cx: &App) -> Div {
    let colors = cx.colors();
    let mark = div().relative().flex_none().size(px(10.));
    let (ink, fill) = match status {
        Status::Saved => return mark,
        Status::Loading => (colors.text_subtle, colors.background_default),
        Status::Unsaved => (colors.warning_default, colors.warning_soft),
        Status::Saving | Status::Cached => (colors.primary_default, colors.primary_soft),
        Status::SaveFailed | Status::Conflict => (colors.destructive_default, colors.destructive_soft),
    };
    let dot = |size: f32| div().absolute().top(px(4. - size / 2.)).left(px(4. - size / 2.)).size(px(size));
    let mark = mark.rounded_full().border_1().border_color(ink).bg(fill);
    match status {
        Status::Loading => mark.child(dot(4.).rounded_full().border_1().border_color(ink)),
        Status::Unsaved => mark.child(dot(4.).rounded_full().bg(ink)),
        Status::Cached => mark.child(dot(6.).child(div().absolute().top(px(2.5)).w_full().h(px(1.)).bg(ink))),
        Status::Saving => mark
            .child(dot(4.).rounded_full().bg(ink))
            .child(dot(12.).rounded_full().border_1().border_color(ink.opacity(0.4))),
        // A cross.
        _ => mark.child(
            dot(8.).child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        let center = bounds.center();
                        let arm = px(3. * std::f32::consts::FRAC_1_SQRT_2);
                        for slope in [arm, -arm] {
                            let mut line = PathBuilder::stroke(px(1.));
                            line.move_to(center - point(arm, slope));
                            line.line_to(center + point(arm, slope));
                            if let Ok(line) = line.build() {
                                window.paint_path(line, ink);
                            }
                        }
                    },
                )
                .size_full(),
            ),
        ),
    }
}

fn selected_by_keyboard(this: &Workbench, tab: TabId, pane: PaneId, window: &Window) -> bool {
    this.tabs_focus.is_focused(window)
        && this.tab_bars.cursor == Some(tab)
        && this.desk.tabs.active_pane().id == pane
}

/// The sizes of a split's children, in percent.
fn split_sizes(node: &Node, split: u64) -> Option<Vec<f64>> {
    match node {
        Node::Pane { .. } => None,
        Node::Split { id, sizes, .. } if *id == split => Some(sizes.clone()),
        Node::Split { children, .. } => children.iter().find_map(|c| split_sizes(c, split)),
    }
}

/// Where a dragged tab would go: part of what is under it, by `share`, on one side or all of it.
fn preview(side: Option<Direction>, share: f32, cx: &App) -> impl IntoElement + use<> {
    let colors = cx.colors();
    let zone = div()
        .absolute()
        .border_2()
        .border_color(colors.primary_default)
        .rounded(px(Theme::RADIUS_LARGE))
        .bg(colors.primary_soft.opacity(0.35));
    match side {
        None => zone.top_0().left_0().size_full(),
        Some(Direction::Left) => zone.top_0().left_0().h_full().w(relative(share)),
        Some(Direction::Right) => zone.top_0().right_0().h_full().w(relative(share)),
        Some(Direction::Up) => zone.top_0().left_0().w_full().h(relative(share)),
        Some(Direction::Down) => zone.bottom_0().left_0().w_full().h(relative(share)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};

    #[test]
    fn a_drop_near_an_edge_splits_that_side() {
        let pane = Bounds::new(point(px(100.), px(40.)), size(px(800.), px(600.)));
        let side = |x: f32, y: f32| split_side(pane, point(px(x), px(y)));
        assert_eq!(side(500., 340.), None);
        assert_eq!(side(150., 340.), Some(Direction::Left));
        assert_eq!(side(880., 340.), Some(Direction::Right));
        assert_eq!(side(500., 60.), Some(Direction::Up));
        assert_eq!(side(500., 630.), Some(Direction::Down));
        // In a corner, the side nearer in proportion wins.
        assert_eq!(side(110., 100.), Some(Direction::Left));
        assert_eq!(side(180., 45.), Some(Direction::Up));
        assert_eq!(outer_edge(pane, point(px(110.), px(300.))), Some(Direction::Left));
        assert_eq!(outer_edge(pane, point(px(130.), px(300.))), None);
    }
}
