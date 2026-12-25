//! What is open where: panes, their tabs, Back and Forward, recently closed tabs, and unsaved
//! text. A port of HackDesk's `note-workspace.ts`. No GUI here.
//!
//! A [`Workspace`] belongs to one place notes come from, such as a Local Vault folder or a HackMD
//! team. Unsaved text ([`Draft`]) is kept per note, not per tab: two tabs that show the same note
//! show the same text.
//!
//! ```
//! use hackdesk_workspace::{Direction, Identity, Note, Workspace};
//!
//! let mut workspace = Workspace::default();
//! workspace.open_note(&Note::new(Identity::new("local", None, "a"), "Plan"), None);
//! workspace.split(Direction::Right, None);
//! assert_eq!(workspace.panes().len(), 2);
//! assert_eq!(workspace.active_tab().unwrap().title, "Plan");
//! ```

mod layout;
mod saved;

pub use layout::{Direction, Node, Orientation, Rect, normalize_sizes};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

pub const MAX_PANES: usize = 6;
const MAX_CLOSED: usize = 10;
const MAX_HISTORY: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TabId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PaneId(pub u64);

/// Names one note: who keeps it, where that has it, and its id there.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Identity {
    pub provider: String,
    pub workspace: Option<String>,
    pub id: String,
}

impl Identity {
    pub fn new(provider: &str, workspace: Option<&str>, id: &str) -> Self {
        Self { provider: provider.into(), workspace: workspace.map(Into::into), id: id.into() }
    }

    /// The key of the note's unsaved text, the same as HackDesk's.
    pub fn draft_key(&self) -> String {
        let key = serde_json::json!([self.provider, self.workspace, self.id]);
        format!("note:{key}")
    }

    /// The note a draft key names, or `None` for a new note's (`draft:…`).
    pub fn from_draft_key(key: &str) -> Option<Self> {
        let (provider, workspace, id) = serde_json::from_str(key.strip_prefix("note:")?).ok()?;
        Some(Self { provider, workspace, id })
    }
}

/// What a tab needs to know of a saved note.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub identity: Identity,
    pub title: String,
    pub updated_at: Option<i64>,
    /// The revision of the note's file, for a note in a Local Vault.
    pub revision: Option<String>,
}

impl Note {
    pub fn new(identity: Identity, title: &str) -> Self {
        Self { identity, title: title.into(), updated_at: None, revision: None }
    }

    fn tab_title(&self) -> String {
        match self.title.trim() {
            "" => UNTITLED.into(),
            title => title.into(),
        }
    }
}

const UNTITLED: &str = "Untitled";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tab {
    pub id: TabId,
    pub title: String,
    #[serde(flatten)]
    pub kind: TabKind,
    /// The view the tab shows its note in; without one, the editor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
    /// What each view keeps, such as the folded sections of the outline, by the view's id.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub view_states: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum TabKind {
    Note {
        note: Identity,
        updated_at: Option<i64>,
        revision: Option<String>,
        /// Shown in italics: the next note picked in the sidebar takes this tab. Editing the note
        /// or double-clicking the tab keeps it.
        #[serde(default)]
        preview: bool,
        /// The draft the note was saved from. The tab keeps that draft's editor.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        created_from: Option<String>,
    },
    /// A note that was never saved.
    Draft { draft: String },
    /// A New Tab page.
    Blank,
}

impl Tab {
    pub fn note(&self) -> Option<&Identity> {
        match &self.kind {
            TabKind::Note { note, .. } => Some(note),
            _ => None,
        }
    }

    pub fn is_blank(&self) -> bool {
        self.kind == TabKind::Blank
    }

    pub fn is_draft(&self) -> bool {
        matches!(self.kind, TabKind::Draft { .. })
    }

    pub fn is_preview(&self) -> bool {
        matches!(self.kind, TabKind::Note { preview: true, .. })
    }

    /// The key of the unsaved text the tab shows. Tabs that show the same note share it.
    pub fn draft_key(&self) -> Option<String> {
        match &self.kind {
            TabKind::Note { note, .. } => Some(note.draft_key()),
            TabKind::Draft { draft } => Some(format!("draft:{draft}")),
            TabKind::Blank => None,
        }
    }

    /// Names the editor the tab shows. It changes when the tab turns to another note, but not when
    /// the tab's draft is saved: the text stays in its editor, with its cursor and undo history.
    pub fn editor_key(&self) -> String {
        let shown = match &self.kind {
            TabKind::Note { created_from: Some(draft), .. } => format!("draft:{draft}"),
            _ => self.draft_key().unwrap_or_default(),
        };
        format!("{}:{shown}", self.id.0)
    }

    fn set_preview(&mut self, to: bool) {
        if let TabKind::Note { preview, .. } = &mut self.kind {
            *preview = to;
        }
    }

    fn of_note(note: &Note, id: TabId) -> Self {
        Self {
            id,
            title: note.tab_title(),
            kind: TabKind::Note {
                note: note.identity.clone(),
                updated_at: note.updated_at,
                revision: note.revision.clone(),
                preview: false,
                created_from: None,
            },
            view: None,
            view_states: Map::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pane {
    pub id: PaneId,
    pub tabs: Vec<TabId>,
    pub active: Option<TabId>,
}

impl Pane {
    fn new(id: PaneId, tab: TabId) -> Self {
        Self { id, tabs: vec![tab], active: Some(tab) }
    }

    /// Takes a tab out; if it was the active one, the tab that moves into its place becomes active.
    fn take(&mut self, tab: TabId) {
        let Some(at) = self.tabs.iter().position(|t| *t == tab) else { return };
        self.tabs.remove(at);
        if self.active == Some(tab) {
            self.active = self.tabs.get(at).or(self.tabs.last()).copied();
        }
    }

    /// Puts a tab before `over`, or last, and makes it active.
    fn put(&mut self, tab: TabId, over: Option<TabId>) {
        let at = over.and_then(|over| self.tabs.iter().position(|t| *t == over));
        self.tabs.insert(at.unwrap_or(self.tabs.len()), tab);
        self.active = Some(tab);
    }

    fn put_after_active(&mut self, tab: TabId) {
        let at = self.active.and_then(|active| self.tabs.iter().position(|t| *t == active));
        self.tabs.insert(at.map_or(self.tabs.len(), |at| at + 1), tab);
        self.active = Some(tab);
    }
}

/// Unsaved text, and the saved text it is based on.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    pub title: String,
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_revision: Option<String>,
}

impl Draft {
    /// A new note's draft is worth keeping once it has text or a title of its own.
    pub fn is_meaningful(&self) -> bool {
        let title = self.title.trim();
        !self.content.trim().is_empty() || !(title.is_empty() || title == UNTITLED)
    }

    /// Whether it differs from the saved text.
    pub fn is_edited(&self) -> bool {
        self.base_content.as_ref() != Some(&self.content) || self.base_title.as_ref() != Some(&self.title)
    }

    /// The same text. The editor joins lines with `\n`, and a note keeps the line endings it had.
    fn same_as(&self, other: &Self) -> bool {
        self.title == other.title && same_lines(&self.content, &other.content)
    }
}

fn same_lines(a: &str, b: &str) -> bool {
    let lines = |text: &str| text.replace("\r\n", "\n").replace('\r', "\n");
    a == b || lines(a) == lines(b)
}

/// Where Back and Forward go.
#[derive(Clone, Debug, PartialEq)]
struct Target {
    pane: PaneId,
    tab: TabId,
    /// The tab as it was then, if it showed a note: a tab can turn to another note.
    shown: Option<Tab>,
}

impl Target {
    fn is(&self, other: &Self) -> bool {
        let note = |t: &Self| t.shown.as_ref().and_then(Tab::note).cloned();
        self.pane == other.pane && self.tab == other.tab && note(self) == note(other)
    }
}

/// Where a note or a tab dragged onto the panes lands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drop {
    /// Into a pane, before the tab `over` if given.
    Pane { pane: PaneId, over: Option<TabId> },
    /// Beside a pane, in a new one.
    Beside { pane: PaneId, direction: Direction },
    /// Along an outer edge of all panes, in a new one.
    Edge { direction: Direction },
}

#[derive(Clone, Debug)]
pub struct Workspace {
    /// Every open tab, in the order they were opened.
    tabs: Vec<Tab>,
    panes: Vec<Pane>,
    layout: Node,
    /// The pane that fills the editor area while the others wait hidden.
    zoomed: Option<PaneId>,
    active: PaneId,
    /// Unsaved text by [`Tab::draft_key`].
    drafts: BTreeMap<String, Draft>,
    closed: Vec<Tab>,
    back: Vec<Target>,
    forward: Vec<Target>,
    last_id: u64,
}

impl Default for Workspace {
    fn default() -> Self {
        let pane = PaneId(0);
        Self {
            tabs: Vec::new(),
            panes: vec![Pane { id: pane, tabs: Vec::new(), active: None }],
            layout: Node::pane(pane),
            zoomed: None,
            active: pane,
            drafts: BTreeMap::new(),
            closed: Vec::new(),
            back: Vec::new(),
            forward: Vec::new(),
            last_id: 0,
        }
    }
}

// Reading.
impl Workspace {
    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    pub fn tab(&self, id: TabId) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == id)
    }

    /// In no order; [`Node::panes`] of [`Workspace::layout`] gives the reading order.
    pub fn panes(&self) -> &[Pane] {
        &self.panes
    }

    pub fn pane(&self, id: PaneId) -> Option<&Pane> {
        self.panes.iter().find(|p| p.id == id)
    }

    pub fn active_pane(&self) -> &Pane {
        self.pane(self.active).unwrap_or(&self.panes[0])
    }

    /// The pane named, or else the active one.
    fn pane_or_active(&self, id: Option<PaneId>) -> PaneId {
        id.filter(|id| self.pane(*id).is_some()).unwrap_or(self.active_pane().id)
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        self.active_pane().active.and_then(|id| self.tab(id))
    }

    pub fn pane_tab(&self, pane: PaneId) -> Option<&Tab> {
        self.pane(pane)?.active.and_then(|id| self.tab(id))
    }

    pub fn pane_of(&self, tab: TabId) -> Option<&Pane> {
        self.panes.iter().find(|p| p.tabs.contains(&tab))
    }

    /// The first tab that shows a note.
    pub fn tab_of(&self, note: &Identity) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.note() == Some(note))
    }

    pub fn layout(&self) -> &Node {
        &self.layout
    }

    pub fn zoomed(&self) -> Option<PaneId> {
        self.zoomed
    }

    pub fn drafts(&self) -> &BTreeMap<String, Draft> {
        &self.drafts
    }

    /// The unsaved text a tab shows.
    pub fn draft(&self, tab: &Tab) -> Option<&Draft> {
        self.drafts.get(&tab.draft_key()?)
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    pub fn recently_closed(&self) -> &[Tab] {
        &self.closed
    }

    fn target(&self) -> Option<Target> {
        let tab = self.active_tab()?;
        let shown = tab.note().is_some().then(|| tab.clone());
        Some(Target { pane: self.active_pane().id, tab: tab.id, shown })
    }
}

// Opening and turning tabs.
impl Workspace {
    fn new_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }

    fn new_tab_id(&mut self) -> TabId {
        TabId(self.new_id())
    }

    fn pane_mut(&mut self, id: PaneId) -> &mut Pane {
        self.panes.iter_mut().find(|p| p.id == id).expect("the pane is open")
    }

    fn tab_mut(&mut self, id: TabId) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    /// Adds a copy of a tab, to be put into a pane.
    fn copy_tab(&mut self, id: TabId) -> TabId {
        let copy = Tab { id: self.new_tab_id(), ..self.tab(id).expect("the tab is open").clone() };
        let id = copy.id;
        self.tabs.push(copy);
        id
    }

    /// Restores the rules after a change: every tab is in a pane once, a pane goes with its last
    /// tab (the last pane stays), the layout holds exactly the panes, and unsaved text goes with
    /// the last tab that shows it.
    fn normalize(&mut self) {
        let open: Vec<TabId> = self.tabs.iter().map(|t| t.id).collect();
        self.panes.truncate(MAX_PANES);
        for pane in &mut self.panes {
            pane.tabs.retain(|t| open.contains(t));
            if pane.active.is_none_or(|t| !pane.tabs.contains(&t)) {
                pane.active = pane.tabs.first().copied();
            }
        }
        if self.panes.iter().any(|p| !p.tabs.is_empty()) {
            self.panes.retain(|p| !p.tabs.is_empty());
        } else {
            self.panes.truncate(1);
        }

        let before = self.layout.panes();
        let panes: Vec<PaneId> = self.panes.iter().map(|p| p.id).collect();
        let layout = std::mem::replace(&mut self.layout, Node::pane(self.active));
        self.layout = layout.reconcile(&panes, &mut self.last_id);
        if !panes.contains(&self.active) {
            // As with tabs, the focus goes to the pane before the one that closed.
            let closed = before.iter().position(|p| *p == self.active).unwrap_or(0);
            let nearest = before[..closed].iter().rev().find(|p| panes.contains(p)).copied();
            self.active = nearest.unwrap_or(self.layout.panes()[0]);
        }
        self.zoomed = self.zoomed.filter(|z| panes.len() > 1 && *z == self.active);

        let shown: Vec<String> = self.tabs.iter().filter_map(Tab::draft_key).collect();
        self.drafts.retain(|key, _| shown.contains(key));
        self.back = self.valid(&self.back);
        self.forward = self.valid(&self.forward);
    }

    /// The targets that can still be shown, each once.
    fn valid(&self, stack: &[Target]) -> Vec<Target> {
        let mut valid: Vec<Target> = Vec::new();
        for target in stack {
            let open = self.pane(target.pane).is_some_and(|p| p.tabs.contains(&target.tab));
            if open && !valid.iter().any(|t| t.is(target)) {
                valid.push(target.clone());
            }
        }
        valid.truncate(MAX_HISTORY);
        valid
    }

    /// Remembers where the user was before a change, for Back.
    fn remember(&mut self, before: Option<Target>) {
        if let (Some(before), Some(now)) = (before, self.target())
            && !before.is(&now)
        {
            push_target(&mut self.back, before);
            self.forward.clear();
        }
    }

    /// Puts a tab into a pane: in place of the New Tab page if that is what the pane shows, else
    /// after the active tab. Returns the tab's id, which is the page's in the first case.
    fn insert(&mut self, pane: PaneId, mut tab: Tab, replace_blank: bool) -> TabId {
        let blank = self.pane_tab(pane).filter(|t| t.is_blank() && replace_blank).map(|t| t.id);
        if let Some(id) = blank {
            tab.id = id;
            *self.tab_mut(id).expect("the tab is open") = tab;
            self.active = pane;
            self.normalize();
            return id;
        }
        let id = tab.id;
        self.tabs.push(tab);
        self.pane_mut(pane).put_after_active(id);
        self.active = pane;
        self.normalize();
        id
    }

    /// Opens a note in a tab of its own, or shows the tab that has it.
    pub fn open_note(&mut self, note: &Note, pane: Option<PaneId>) {
        let pane = self.pane_or_active(pane);
        if let Some(open) = self.tab_of(&note.identity).map(|t| t.id) {
            // A New Tab page that only led to an open note has done its job, as in a browser.
            if let Some(blank) = self.pane_tab(pane).filter(|t| t.is_blank()).map(|t| t.id) {
                self.close(blank);
            }
            let pane = self.pane_of(open).map_or(self.active, |p| p.id);
            return self.select(pane, open);
        }
        let before = self.target();
        let tab = Tab::of_note(note, self.new_tab_id());
        self.insert(pane, tab, true);
        self.remember(before);
    }

    /// Opens a note from the sidebar in the pane's preview tab, in place of the note that tab
    /// showed, so browsing does not leave a tab behind for every note looked at.
    pub fn open_preview(&mut self, note: &Note, pane: Option<PaneId>) {
        if self.tab_of(&note.identity).is_some() {
            return self.open_note(note, pane);
        }
        let pane = self.pane_or_active(pane);
        let before = self.target();
        let preview = self.pane(pane).and_then(|p| {
            let tabs = p.tabs.iter().filter_map(|id| self.tab(*id));
            tabs.filter(|t| t.is_preview() && self.draft(t).is_none()).map(|t| t.id).next()
        });
        let id = preview.unwrap_or_else(|| self.new_tab_id());
        let mut tab = Tab::of_note(note, id);
        tab.set_preview(true);
        if preview.is_some() {
            *self.tab_mut(id).expect("the tab is open") = tab;
            self.pane_mut(pane).active = Some(id);
            self.active = pane;
            self.normalize();
        } else {
            self.insert(pane, tab, true);
        }
        self.remember(before);
    }

    /// Keeps a preview tab: the next note picked in the sidebar no longer takes it.
    pub fn keep(&mut self, tab: TabId) {
        if let Some(tab) = self.tab_mut(tab) {
            tab.set_preview(false);
        }
    }

    /// Shows a note in the tab `tab`, or in the pane's active tab, instead of a new one: how a
    /// book's tab turns to a chapter. Unsaved text stays with its note: a note with edits moves to
    /// a tab of its own first, and a note open in another tab is taken over from it.
    pub fn open_in_place(&mut self, note: &Note, pane: Option<PaneId>, tab: Option<TabId>) {
        let of_tab = tab.and_then(|t| self.pane_of(t)).map(|p| p.id);
        if tab.is_some() && of_tab.is_none() {
            // The tab closed while the note was being found.
            return self.open_note(note, None);
        }
        let pane = of_tab.unwrap_or_else(|| self.pane_or_active(pane));
        let id = tab.or(self.pane(pane).and_then(|p| p.active));
        let Some(shown) = id.and_then(|id| self.tab(id)).filter(|t| t.note().is_some()).cloned() else {
            return self.open_note(note, Some(pane));
        };
        if shown.note() == Some(&note.identity) {
            return;
        }
        let before = self.target();
        let elsewhere = self.tabs.iter().any(|t| t.id != shown.id && t.draft_key() == shown.draft_key());
        if self.draft(&shown).is_some() && !elsewhere {
            let kept = self.copy_tab(shown.id);
            let tabs = &mut self.pane_mut(pane).tabs;
            let at = tabs.iter().position(|t| *t == shown.id).map_or(tabs.len(), |at| at + 1);
            tabs.insert(at, kept);
        }
        let other = self.tabs.iter().find(|t| t.id != shown.id && t.note() == Some(&note.identity)).cloned();
        let mut turned = match other {
            Some(other) => {
                self.tabs.retain(|t| t.id != other.id);
                self.panes.iter_mut().for_each(|p| p.take(other.id));
                Tab { id: shown.id, ..other }
            }
            None => Tab::of_note(note, shown.id),
        };
        turned.set_preview(false);
        *self.tab_mut(shown.id).expect("the tab is open") = turned;
        self.pane_mut(pane).active = Some(shown.id);
        self.active = pane;
        self.normalize();
        self.remember(before);
    }

    /// Opens a new note that is not saved yet, and returns its draft's key.
    pub fn open_draft(&mut self, title: Option<&str>, content: &str, pane: Option<PaneId>) -> String {
        let pane = self.pane_or_active(pane);
        let before = self.target();
        let draft = format!("draft-note-{}", uuid::Uuid::new_v4());
        let key = format!("draft:{draft}");
        let tab = Tab {
            id: self.new_tab_id(),
            title: UNTITLED.into(),
            kind: TabKind::Draft { draft },
            view: None,
            view_states: Map::new(),
        };
        self.insert(pane, tab, true);
        let title = title.map(str::trim).filter(|t| !t.is_empty()).unwrap_or(UNTITLED);
        let draft = Draft { title: title.into(), content: content.into(), ..Default::default() };
        self.drafts.insert(key.clone(), draft);
        self.remember(before);
        key
    }

    /// Opens a New Tab page.
    pub fn open_blank(&mut self, pane: Option<PaneId>) {
        let pane = self.pane_or_active(pane);
        let before = self.target();
        let tab = Tab {
            id: self.new_tab_id(),
            title: "New Tab".into(),
            kind: TabKind::Blank,
            view: None,
            view_states: Map::new(),
        };
        self.insert(pane, tab, false);
        self.remember(before);
    }

    /// Shows a tab's note in another view, or with `None` in the editor.
    pub fn show_view(&mut self, tab: TabId, view: Option<&str>) {
        if let Some(tab) = self.tab_mut(tab).filter(|t| !t.is_blank()) {
            tab.view = view.map(Into::into);
        }
    }

    /// Keeps what a view of a tab wants to find again.
    pub fn set_view_state(&mut self, tab: TabId, view: &str, state: Value) {
        if let Some(tab) = self.tab_mut(tab).filter(|t| !t.is_blank()) {
            tab.view_states.insert(view.into(), state);
        }
    }

    pub fn select(&mut self, pane: PaneId, tab: TabId) {
        if self.tab(tab).is_none() || self.pane(pane).is_none() {
            return;
        }
        let before = self.target();
        if self.pane(pane).is_some_and(|p| p.tabs.contains(&tab)) {
            self.pane_mut(pane).active = Some(tab);
        }
        self.active = pane;
        self.normalize();
        self.remember(before);
    }

    /// Goes to the next or previous tab, pane by pane in reading order, around the ends.
    pub fn step_tab(&mut self, step: isize) {
        let all: Vec<(PaneId, TabId)> = self
            .layout
            .panes()
            .into_iter()
            .filter_map(|id| self.pane(id))
            .flat_map(|p| p.tabs.iter().map(|t| (p.id, *t)))
            .collect();
        if all.len() <= 1 {
            return;
        }
        let pane = self.active_pane();
        let at = all.iter().position(|(p, t)| *p == pane.id && Some(*t) == pane.active).unwrap_or(0);
        let (pane, tab) = all[(at as isize + step).rem_euclid(all.len() as isize) as usize];
        self.select(pane, tab);
    }

    pub fn go_back(&mut self) {
        self.travel(true);
    }

    pub fn go_forward(&mut self) {
        self.travel(false);
    }

    fn travel(&mut self, back: bool) {
        let Some(now) = self.target() else { return };
        let source = if back { &self.back } else { &self.forward };
        let mut rest = self.valid(source);
        rest.retain(|t| !t.is(&now));
        if rest.is_empty() {
            *(if back { &mut self.back } else { &mut self.forward }) = Vec::new();
            return;
        }
        let target = rest.remove(0);
        let before = self.clone();
        self.show(target);
        if self.target().is_some_and(|t| t.is(&now)) {
            // The tab kept its note, which has unsaved text there: nothing moved.
            *self = before;
            return;
        }
        let mut other = if back { before.forward } else { before.back };
        push_target(&mut other, now);
        (self.back, self.forward) = if back { (rest, other) } else { (other, rest) };
    }

    fn show(&mut self, target: Target) {
        // A tab that turned to another note goes back to the note it showed, unless it has unsaved
        // text now or that note is open in another tab.
        let tab = self.tab(target.tab).cloned();
        let shown = tab.as_ref().and_then(Tab::note);
        let wanted = target.shown.as_ref().and_then(Tab::note);
        if let (Some(tab), Some(shown), Some(wanted)) = (&tab, shown, wanted)
            && shown != wanted
        {
            if let Some(tab) = self.tab_of(wanted).map(|t| t.id)
                && let Some(pane) = self.pane_of(tab).map(|p| p.id)
            {
                return self.show(Target { pane, tab, shown: None });
            }
            if self.draft(tab).is_none() {
                let mut turned = Tab { id: target.tab, ..target.shown.clone().expect("it shows a note") };
                turned.set_preview(false);
                *self.tab_mut(target.tab).expect("the tab is open") = turned;
            }
        }
        self.active = target.pane;
        if let Some(pane) = self.panes.iter_mut().find(|p| p.id == target.pane) {
            pane.active = Some(target.tab);
        }
        self.normalize();
    }
}

fn push_target(stack: &mut Vec<Target>, target: Target) {
    stack.retain(|t| !t.is(&target));
    stack.insert(0, target);
    stack.truncate(MAX_HISTORY);
}

// Closing.
impl Workspace {
    fn remember_closed(&mut self, tab: Tab) {
        if let Some(note) = tab.note().cloned() {
            self.closed.retain(|t| t.note() != Some(&note));
            self.closed.insert(0, tab);
            self.closed.truncate(MAX_CLOSED);
        }
    }

    pub fn close(&mut self, tab: TabId) {
        let Some(at) = self.tabs.iter().position(|t| t.id == tab) else { return };
        let closed = self.tabs.remove(at);
        self.panes.iter_mut().for_each(|p| p.take(tab));
        self.remember_closed(closed);
        self.normalize();
    }

    /// Closes the other tabs of a tab's pane.
    pub fn close_others(&mut self, tab: TabId) {
        let Some(pane) = self.pane_of(tab).cloned() else { return };
        for other in pane.tabs.iter().filter(|t| **t != tab) {
            self.drop_tab(*other);
        }
        self.pane_mut(pane.id).active = Some(tab);
        self.active = pane.id;
        self.normalize();
    }

    /// Closes the tabs to the right of a tab, in its pane.
    pub fn close_to_right(&mut self, tab: TabId) {
        let Some(pane) = self.pane_of(tab).cloned() else { return };
        let at = pane.tabs.iter().position(|t| *t == tab).unwrap_or(0);
        for other in &pane.tabs[at + 1..] {
            self.drop_tab(*other);
        }
        self.normalize();
    }

    /// Closes a tab without choosing the next one.
    fn drop_tab(&mut self, tab: TabId) {
        if let Some(at) = self.tabs.iter().position(|t| t.id == tab) {
            let closed = self.tabs.remove(at);
            self.remember_closed(closed);
        }
    }

    /// Closes every tab of a note that is gone, for good: it cannot be reopened.
    pub fn close_note(&mut self, note: &Identity) {
        let tabs: Vec<TabId> = self.tabs.iter().filter(|t| t.note() == Some(note)).map(|t| t.id).collect();
        tabs.into_iter().for_each(|t| self.close(t));
        self.closed.retain(|t| t.note() != Some(note));
    }

    /// Opens the tab closed last again, at the end of the active pane.
    pub fn reopen_closed(&mut self) {
        if self.closed.is_empty() {
            return;
        }
        let before = self.target();
        let tab = Tab { id: self.new_tab_id(), ..self.closed.remove(0) };
        let pane = self.active_pane().id;
        self.pane_mut(pane).put(tab.id, None);
        self.tabs.push(tab);
        self.active = pane;
        self.normalize();
        self.remember(before);
    }
}

// Panes.
impl Workspace {
    pub fn duplicate_tab(&mut self, pane: Option<PaneId>) {
        let pane = self.pane_or_active(pane);
        let Some(tab) = self.pane_tab(pane) else { return };
        if tab.is_blank() {
            return self.open_blank(Some(pane));
        }
        let before = self.target();
        let copy = self.copy_tab(tab.id);
        self.pane_mut(pane).put_after_active(copy);
        self.active = pane;
        self.normalize();
        self.remember(before);
    }

    /// Opens the active tab in a new pane beside its own. A tab alone in its pane is copied, so
    /// neither pane is left empty; otherwise it moves.
    pub fn split(&mut self, direction: Direction, pane: Option<PaneId>) {
        let pane = self.pane_or_active(pane);
        let panes = self.panes.len();
        if let Some(tab) = self.pane(pane).and_then(|p| p.active) {
            self.split_with(tab, Drop::Beside { pane, direction }, false);
        }
        // The pane split goes to its first tab, as in HackDesk.
        if self.panes.len() > panes
            && let Some(pane) = self.panes.iter_mut().find(|p| p.id == pane)
        {
            pane.active = pane.tabs.first().copied();
        }
    }

    /// Puts a tab into a new pane at `to`, by moving it, or with `copy` by copying it.
    fn split_with(&mut self, tab: TabId, to: Drop, copy: bool) {
        let Some(source) = self.pane_of(tab).cloned() else { return };
        if self.panes.len() >= MAX_PANES {
            return;
        }
        let alone = source.tabs.len() == 1
            && match to {
                Drop::Beside { pane, .. } => pane == source.id,
                _ => self.panes.len() == 1,
            };
        let before = self.target();
        let tab = if copy || alone {
            self.copy_tab(tab)
        } else {
            self.pane_mut(source.id).take(tab);
            tab
        };
        self.add_pane(tab, to);
        self.remember(before);
    }

    /// Opens a pane with one tab, `to` a side of a pane or an edge.
    fn add_pane(&mut self, tab: TabId, to: Drop) {
        let pane = PaneId(self.new_id());
        let layout = std::mem::replace(&mut self.layout, Node::pane(pane));
        self.layout = match to {
            Drop::Beside { pane: beside, direction } => {
                layout.split_pane(beside, pane, direction, &mut self.last_id)
            }
            Drop::Edge { direction } => layout.split_edge(pane, direction, &mut self.last_id),
            Drop::Pane { .. } => unreachable!("a drop into a pane opens none"),
        };
        self.panes.push(Pane::new(pane, tab));
        self.zoomed = None;
        self.active = pane;
        self.normalize();
    }

    /// Moves a tab where it was dropped; with `copy`, puts a copy there.
    pub fn drop_open_tab(&mut self, tab: TabId, to: Drop, copy: bool) {
        let Some(source) = self.pane_of(tab).map(|p| p.id) else { return };
        let (pane, over) = match to {
            Drop::Pane { pane, over } => (pane, over),
            Drop::Beside { pane, .. } if self.pane(pane).is_none() => return,
            _ => return self.split_with(tab, to, copy),
        };
        if self.pane(pane).is_none() {
            return;
        }
        if !copy && source == pane {
            // In its own pane the tab takes the place of the one it was dropped on.
            let tabs = &mut self.pane_mut(pane).tabs;
            let from = tabs.iter().position(|t| *t == tab).unwrap_or(0);
            let to = match over {
                Some(over) => tabs.iter().position(|t| *t == over),
                None => Some(tabs.len() - 1),
            };
            if let Some(to) = to {
                let tab = tabs.remove(from);
                tabs.insert(to, tab);
            }
            return;
        }
        let before = self.target();
        let tab = if copy {
            self.copy_tab(tab)
        } else {
            self.pane_mut(source).take(tab);
            tab
        };
        self.pane_mut(pane).put(tab, over);
        self.active = pane;
        self.zoomed = self.zoomed.filter(|z| *z == pane);
        self.normalize();
        self.remember(before);
    }

    /// Opens a note where it was dropped, to stay rather than as a preview. A pane that shows the
    /// note already selects its tab. The note may be open in another pane too.
    pub fn drop_note(&mut self, note: &Note, to: Drop) {
        let (pane, over) = match to {
            Drop::Pane { pane, over } => (pane, over),
            Drop::Beside { pane, .. } if self.pane(pane).is_none() => return,
            _ if self.panes.len() >= MAX_PANES => return,
            _ => {
                let before = self.target();
                let tab = Tab::of_note(note, self.new_tab_id());
                let id = tab.id;
                self.tabs.push(tab);
                self.add_pane(id, to);
                return self.remember(before);
            }
        };
        let Some(target) = self.pane(pane) else { return };
        let open = target.tabs.iter().find(|t| self.tab(**t).and_then(Tab::note) == Some(&note.identity));
        if let Some(&open) = open {
            self.keep(open);
            return self.select(pane, open);
        }
        let before = self.target();
        let tab = Tab::of_note(note, self.new_tab_id());
        if over.is_some() {
            self.pane_mut(pane).put(tab.id, over);
            self.tabs.push(tab);
            self.active = pane;
            self.normalize();
        } else {
            self.insert(pane, tab, true);
        }
        self.zoomed = self.zoomed.filter(|z| *z == pane);
        self.remember(before);
    }

    /// Moves a pane's active tab to the next pane in reading order, around the end.
    pub fn move_to_next_pane(&mut self, pane: Option<PaneId>) {
        let source = self.pane_or_active(pane);
        let order = self.layout.panes();
        let at = order.iter().position(|p| *p == source).unwrap_or(0);
        let to = order[(at + 1) % order.len()];
        if let Some(tab) = self.pane(source).and_then(|p| p.active).filter(|_| to != source) {
            self.drop_open_tab(tab, Drop::Pane { pane: to, over: None }, false);
        }
    }

    /// Focuses a pane. Moving to another pane leaves zoom, so that pane can be seen.
    pub fn focus_pane(&mut self, pane: PaneId) {
        if self.pane(pane).is_some() {
            let before = self.target();
            self.active = pane;
            self.zoomed = self.zoomed.filter(|z| *z == pane);
            self.remember(before);
        }
    }

    pub fn focus_next_pane(&mut self, step: isize) {
        let order = self.layout.panes();
        let at = order.iter().position(|p| *p == self.active).unwrap_or(0) as isize;
        if order.len() > 1 {
            self.focus_pane(order[(at + step).rem_euclid(order.len() as isize) as usize]);
        }
    }

    pub fn focus_towards(&mut self, direction: Direction) {
        if let Some(pane) = self.layout.neighbour(self.active, direction) {
            self.focus_pane(pane);
        }
    }

    /// Lets a pane fill the editor area, or brings the others back.
    pub fn toggle_zoom(&mut self, pane: Option<PaneId>) {
        if self.panes.len() <= 1 {
            return;
        }
        if self.zoomed.take().is_none() {
            self.active = self.pane_or_active(pane);
            self.zoomed = Some(self.active);
        }
    }

    pub fn resize_split(&mut self, split: u64, sizes: &[f64]) {
        self.layout.resize(split, sizes);
    }

    /// Makes panes the same size: those of every split, or of one.
    pub fn equalize(&mut self, split: Option<u64>) {
        self.layout.equalize(split);
    }
}

// Unsaved text and saving.
impl Workspace {
    /// Keeps what was typed in a tab. Editing a preview tab's note keeps the tab.
    pub fn set_draft(&mut self, tab: TabId, draft: Draft) {
        let Some(key) = self.tab(tab).and_then(Tab::draft_key) else { return };
        if draft.is_edited() {
            self.keep(tab);
        }
        self.drafts.insert(key, draft);
    }

    pub fn clear_draft(&mut self, tab: TabId) {
        if let Some(key) = self.tab(tab).and_then(Tab::draft_key) {
            self.drafts.remove(&key);
        }
    }

    /// Turns every tab that shows a draft into a tab of the note it was saved as. Text typed since
    /// `submitted` stays unsaved, now based on what was saved.
    pub fn draft_saved(&mut self, draft_id: &str, note: &Note, submitted: &Draft) {
        let is_it = |t: &Tab| matches!(&t.kind, TabKind::Draft { draft } if draft == draft_id);
        let mut found = false;
        for tab in self.tabs.iter_mut().filter(|t| is_it(t)) {
            found = true;
            let mut saved = Tab::of_note(note, tab.id);
            saved.view = tab.view.take();
            saved.view_states = std::mem::take(&mut tab.view_states);
            if let TabKind::Note { created_from, .. } = &mut saved.kind {
                *created_from = Some(draft_id.into());
            }
            *tab = saved;
        }
        if !found {
            return;
        }
        let current = self.drafts.remove(&format!("draft:{draft_id}"));
        if let Some(current) = current.filter(|c| !c.same_as(submitted)) {
            let title = if current.title == submitted.title { note.tab_title() } else { current.title };
            let draft = Draft {
                title,
                content: current.content,
                base_title: Some(note.tab_title()),
                base_content: Some(submitted.content.clone()),
                base_revision: note.revision.clone(),
            };
            self.drafts.insert(note.identity.draft_key(), draft);
        }
        self.normalize();
    }

    /// Takes a finished save into the note's unsaved text and tabs. The text goes if it is what
    /// was saved; text typed since stays, now based on the saved text.
    pub fn note_saved(&mut self, saved: &Identity, submitted: &Draft, note: &Note) {
        if self.tab_of(saved).is_none() {
            return;
        }
        let key = saved.draft_key();
        if self.drafts.get(&key).is_some_and(|d| d.same_as(submitted)) {
            self.drafts.remove(&key);
        } else if let Some(draft) = self.drafts.get_mut(&key) {
            draft.base_title = Some(submitted.title.clone());
            draft.base_content = Some(submitted.content.clone());
            draft.base_revision = note.revision.clone().or(draft.base_revision.take());
        }
        self.update_tabs(saved, note);
    }

    /// Shows a note's new title and state in its tabs, for example after a rename.
    pub fn note_changed(&mut self, note: &Note) {
        let title = note.tab_title();
        if let Some(draft) = self.drafts.get_mut(&note.identity.draft_key())
            && let Some(base) = &mut draft.base_title
        {
            if draft.title == *base {
                draft.title = title.clone();
            }
            *base = title;
        }
        self.update_tabs(&note.identity.clone(), note);
    }

    fn update_tabs(&mut self, of: &Identity, note: &Note) {
        for tab in self.tabs.iter_mut().filter(|t| t.note() == Some(of)) {
            tab.title = note.tab_title();
            if let TabKind::Note { updated_at, revision, .. } = &mut tab.kind {
                *updated_at = note.updated_at;
                *revision = note.revision.clone().or(revision.take());
            }
        }
    }
}
