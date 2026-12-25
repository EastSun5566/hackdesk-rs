//! The layout kept between runs: the panes and tabs, without New Tab pages and untouched drafts.
//! Unsaved text is kept apart, one file per note, and given back when the layout is read.

use crate::*;

#[derive(Serialize, Deserialize)]
struct Saved {
    version: u32,
    tabs: Vec<Tab>,
    panes: Vec<Pane>,
    layout: Node,
    active: PaneId,
}

const VERSION: u32 = 1;

impl Workspace {
    /// The layout as JSON.
    pub fn to_json(&self) -> String {
        let kept = |tab: &&Tab| match tab.kind {
            TabKind::Note { .. } => true,
            TabKind::Draft { .. } => self.draft(tab).is_some_and(Draft::is_meaningful),
            TabKind::Blank => false,
        };
        let tabs: Vec<Tab> = self.tabs.iter().filter(kept).cloned().collect();
        let open: Vec<TabId> = tabs.iter().map(|t| t.id).collect();
        let mut panes = self.panes.clone();
        for pane in &mut panes {
            pane.tabs.retain(|t| open.contains(t));
            pane.active = pane.active.filter(|t| open.contains(t)).or(pane.tabs.first().copied());
        }
        let saved = Saved { version: VERSION, tabs, panes, layout: self.layout.clone(), active: self.active };
        serde_json::to_string(&saved).expect("a layout is JSON")
    }

    /// Reads a layout, with the unsaved text kept of its notes. Text with no tab gets one, so none
    /// is lost. Anything unreadable gives an empty workspace.
    pub fn from_json(json: &str, unsaved: BTreeMap<String, Draft>) -> Self {
        let mut workspace = Self::read(json, &unsaved).unwrap_or_default();
        for (key, draft) in unsaved {
            if !workspace.tabs.iter().any(|t| t.draft_key().as_ref() == Some(&key)) {
                workspace.add_unsaved(&key, &draft);
            }
            workspace.drafts.insert(key, draft);
        }
        workspace.normalize();
        workspace
    }

    fn read(json: &str, unsaved: &BTreeMap<String, Draft>) -> Option<Self> {
        let saved: Saved = serde_json::from_str(json).ok().filter(|s: &Saved| s.version == VERSION)?;
        let mut tabs: Vec<Tab> = Vec::new();
        for tab in saved.tabs {
            let has_text = !tab.is_draft() || tab.draft_key().is_some_and(|key| unsaved.contains_key(&key));
            if has_text && !tab.is_blank() && !tabs.iter().any(|t| t.id == tab.id) {
                tabs.push(tab);
            }
        }
        let mut panes: Vec<Pane> = Vec::new();
        let mut placed: Vec<TabId> = Vec::new();
        for mut pane in saved.panes {
            pane.tabs.retain(|t| {
                let first = !placed.contains(t);
                placed.push(*t);
                first
            });
            if !panes.iter().any(|p| p.id == pane.id) {
                panes.push(pane);
            }
        }
        // A tab in no pane could not be reached.
        tabs.retain(|t| panes.iter().any(|p| p.tabs.contains(&t.id)));
        let first = panes.first()?.id;
        let layout = saved.layout.checked().unwrap_or(Node::pane(first));
        let ids = tabs.iter().map(|t| t.id.0).chain(panes.iter().map(|p| p.id.0));
        let last_id = ids.max().unwrap_or(0).max(layout.max_id());
        Some(Self { tabs, panes, layout, active: saved.active, last_id, ..Default::default() })
    }

    fn add_unsaved(&mut self, key: &str, draft: &Draft) {
        let kind = match Identity::from_draft_key(key) {
            Some(note) => TabKind::Note {
                note,
                updated_at: None,
                revision: draft.base_revision.clone(),
                preview: false,
                created_from: None,
            },
            None => TabKind::Draft { draft: key.trim_start_matches("draft:").into() },
        };
        let title = draft.base_title.clone().unwrap_or(draft.title.clone());
        let tab = Tab { id: self.new_tab_id(), title, kind, view: None, view_states: Default::default() };
        let pane = self.active_pane().id;
        self.pane_mut(pane).tabs.push(tab.id);
        self.tabs.push(tab);
    }
}
