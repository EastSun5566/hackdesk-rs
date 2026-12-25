//! Dragging notes and folders in the sidebar's tree.
//!
//! A note goes into the folder it is dropped on or beside, or to the top level. A folder also takes a
//! place: dropped on the upper or lower quarter of another one it goes before or after it, and into it
//! between those. The tree works out the place from the pointer ([`Workbench::drag_over_tree`]) and
//! draws it; the drop then moves there.

use super::Workbench;
use super::sidebar::{Item, ROW};
use crate::theme::{ActiveTheme, Theme};
use crate::tree::{Folder, NoteKind, RowKind, Tree};
use crate::ui;
use gpui::{
    App, AppContext, Context, Entity, FontWeight, IntoElement, Render, SharedString, Window, div, prelude::*,
    px,
};

/// A note being dragged from the sidebar.
#[derive(Clone)]
pub(super) struct DraggedNote {
    pub id: String,
    pub title: SharedString,
    pub kind: NoteKind,
    /// The folder it is in, or its short id.
    pub about: SharedString,
}

/// A folder being dragged in the sidebar.
#[derive(Clone)]
pub(super) struct DraggedFolder(pub Folder);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    Before,
    After,
    Inside,
}

/// Where in the tree a drop goes: on a side of a folder, or into the top level (`None`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DropPlace {
    pub folder: Option<String>,
    pub side: Side,
}

impl DropPlace {
    fn inside(folder: Option<String>) -> Self {
        Self { folder, side: Side::Inside }
    }
}

impl Workbench {
    /// Where a drop `y` pixels below the top of the first row goes, or `None` where nothing can.
    fn drop_place(&self, item: &Item, y: f32) -> Option<DropPlace> {
        let rows = self.shown_rows();
        let row = (y >= 0.).then(|| rows.get((y / ROW) as usize));
        match (item, row) {
            // The row over the tree.
            (_, None) => Some(DropPlace::inside(None)),
            (Item::Note(_), Some(row)) => Some(DropPlace::inside(match &row?.kind {
                RowKind::Folder { id, .. } => Some(id.clone()),
                RowKind::Note { id, .. } => self.tree.note(id)?.folder.clone(),
                RowKind::Tag { .. } => None,
            })),
            (Item::Folder(dragged), Some(row)) => {
                let RowKind::Folder { id, open, empty } = &row?.kind else { return None };
                if self.tree.path(Some(id)).iter().any(|f| f.id == *dragged) {
                    return None;
                }
                let side = match y % ROW / (ROW - 2.) {
                    at if at < 0.25 => Side::Before,
                    // Under an open folder come the notes in it.
                    at if at > 0.75 && (*empty || !open) => Side::After,
                    _ => Side::Inside,
                };
                Some(DropPlace { folder: Some(id.clone()), side })
            }
            _ => None,
        }
        // Below the last row, a note goes to the top level.
    }

    /// Follows something dragged over the tree. `y` is from the top of the first row; `None` outside.
    pub(super) fn drag_over_tree(&mut self, item: Item, y: Option<f32>, cx: &mut Context<Self>) {
        let below = y.is_some_and(|y| y >= self.shown_rows().len() as f32 * ROW);
        let place = match item {
            Item::Note(_) if below => Some(DropPlace::inside(None)),
            _ => y.and_then(|y| self.drop_place(&item, y)),
        };
        if self.sidebar.drop != place {
            self.sidebar.drop = place;
            cx.notify();
        }
    }

    pub(super) fn drop_note(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(place) = self.sidebar.drop.take() {
            self.move_note(id, place.folder.as_deref(), cx);
        }
        cx.notify();
    }

    pub(super) fn drop_folder(&mut self, id: &str, cx: &mut Context<Self>) {
        cx.notify();
        let Some(place) = self.sidebar.drop.take() else { return };
        let Some((parent, siblings)) = place_among(&self.tree, id, &place) else { return };
        match self.hackmd_place() {
            Some(to) => self.move_hackmd_folder(to, id, parent.as_deref(), Some(siblings), cx),
            // A vault's folders are in order of name.
            None => self.move_folder(id, parent.as_deref(), cx),
        }
    }

    /// Whether this is what is being dragged.
    pub(super) fn is_dragged(&self, item: &Item, cx: &App) -> bool {
        cx.has_active_drag() && self.sidebar.dragged.as_ref() == Some(item)
    }

    /// Where the drag over the tree would go now.
    pub(super) fn drop_shown(&self, cx: &App) -> Option<&DropPlace> {
        self.sidebar.drop.as_ref().filter(|_| cx.has_active_drag())
    }
}

/// The folder that `id` goes into and the order of the folders in there, or `None` if it is there.
fn place_among(tree: &Tree, id: &str, place: &DropPlace) -> Option<(Option<String>, Vec<String>)> {
    let target = place.folder.as_deref();
    let parent = match place.side {
        Side::Inside => target.map(str::to_owned),
        Side::Before | Side::After => tree.folder(target?)?.parent.clone(),
    };
    let before = tree.folders_in(parent.as_deref());
    let mut order: Vec<_> = before.iter().filter(|other| *other != id).cloned().collect();
    let beside = order.iter().position(|other| Some(other.as_str()) == target);
    let at = match place.side {
        Side::Before => beside?,
        Side::After => beside? + 1,
        Side::Inside => order.len(),
    };
    order.insert(at, id.to_owned());
    (order != before).then_some((parent, order))
}

/// What follows the pointer while a note is dragged.
impl Render for DraggedNote {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let subtle = cx.colors().text_subtle;
        let about = div()
            .truncate()
            .text_size(cx.theme().xs())
            .line_height(px(16.))
            .text_color(subtle)
            .child(self.about.clone());
        let title = div().truncate().font_weight(FontWeight::MEDIUM).child(self.title.clone());
        card(cx)
            .min_w(px(224.))
            .px(px(12.))
            .py(px(8.))
            .child(ui::icon(ui::note_icon(self.kind), 16, subtle))
            .child(div().min_w_0().child(title).child(about))
    }
}

/// What follows the pointer while a folder is dragged.
impl Render for DraggedFolder {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let name = div().truncate().child(self.0.name.clone());
        card(cx)
            .h(px(32.))
            .min_w(px(192.))
            .px(px(8.))
            .child(ui::folder_icon(Some(&self.0), true, cx))
            .child(name)
    }
}

fn card(cx: &App) -> gpui::Div {
    let colors = cx.colors();
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .bg(colors.background_default)
        .border_1()
        .border_color(colors.border_default)
        .rounded(px(Theme::RADIUS))
        .shadow(ui::raised_shadow())
        .font_family(cx.theme().ui_font.clone())
        .text_size(cx.theme().sm())
        .line_height(px(20.))
        .text_color(colors.text_default)
}

/// Shows `dragged` under the pointer and remembers what it is.
pub(super) fn show<T: Render + Clone>(
    workbench: &Entity<Workbench>,
    item: Item,
    dragged: &T,
    cx: &mut App,
) -> Entity<T> {
    workbench.update(cx, |this, _| this.sidebar.dragged = Some(item));
    let dragged = dragged.clone();
    cx.new(|_| dragged)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dropped_folder_takes_the_place_shown() {
        let folder = |id: &str, parent: Option<&str>| Folder {
            id: id.into(),
            parent: parent.map(Into::into),
            ..Folder::default()
        };
        let folders = vec![folder("a", None), folder("b", None), folder("c", None), folder("x", Some("a"))];
        let tree = Tree { folders, notes: Vec::new() };
        let drop = |id: &str, target: Option<&str>, side| {
            let place = DropPlace { folder: target.map(Into::into), side };
            place_among(&tree, id, &place).map(|(parent, order)| (parent, order.join(" ")))
        };
        assert_eq!(drop("c", Some("a"), Side::Before), Some((None, "c a b".into())));
        assert_eq!(drop("a", Some("b"), Side::After), Some((None, "b a c".into())));
        assert_eq!(drop("c", Some("a"), Side::Inside), Some((Some("a".into()), "x c".into())));
        assert_eq!(drop("x", None, Side::Inside), Some((None, "a b c x".into())));
        // Where it is already.
        assert_eq!(drop("b", Some("a"), Side::After), None);
        assert_eq!(drop("x", Some("a"), Side::Inside), None);
    }
}
