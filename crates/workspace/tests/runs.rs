//! Runs the same operations as HackDesk's `note-workspace.ts` and compares every state with the one
//! HackDesk had. `runs.json` was written by HackDesk's own code.
//!
//! `WORKSPACE_RUNS=<file>` compares another, longer file.

use hackdesk_workspace::*;
use serde_json::{Value, json};
use std::path::PathBuf;

fn note(n: u64, title: Option<String>, revision: u64) -> Note {
    Note {
        updated_at: Some(n as i64),
        revision: Some(format!("r{revision}")),
        ..Note::new(
            Identity::new("local", None, &format!("n{n}")),
            &title.unwrap_or_else(|| format!("Note {n}")),
        )
    }
}

/// The state in HackDesk's terms, with panes and tabs named by where they are.
fn state(w: &Workspace) -> Value {
    let order = w.layout().panes();
    let at = |pane: PaneId| order.iter().position(|p| *p == pane);
    let name = |tab: &Tab| match &tab.kind {
        TabKind::Note { note, .. } => note.id.clone(),
        TabKind::Draft { .. } => "draft".into(),
        TabKind::Blank => "blank".into(),
    };
    fn node(n: &Node, order: &[PaneId]) -> Value {
        match n {
            Node::Pane { pane } => json!(order.iter().position(|p| p == pane)),
            Node::Split { orientation, children, sizes, .. } => {
                let run = if *orientation == Orientation::Horizontal { "h" } else { "v" };
                let children: Vec<_> = children.iter().map(|c| node(c, order)).collect();
                json!([run, children, sizes])
            }
        }
    }
    let panes: Vec<_> = order
        .iter()
        .map(|id| {
            let pane = w.pane(*id).unwrap();
            let tabs: Vec<_> = pane
                .tabs
                .iter()
                .map(|t| {
                    let tab = w.tab(*t).unwrap();
                    let draft = w
                        .draft(tab)
                        .map(|d| json!([d.title, d.content, d.base_title, d.base_content, d.base_revision]));
                    let revision = match &tab.kind {
                        TabKind::Note { revision, .. } => revision.clone(),
                        _ => None,
                    };
                    json!([name(tab), tab.title, tab.is_preview(), draft, revision])
                })
                .collect();
            let active = pane.active.and_then(|a| pane.tabs.iter().position(|t| *t == a));
            json!({ "active": active, "tabs": tabs })
        })
        .collect();
    json!({
        "layout": node(w.layout(), &order),
        "active": at(w.active_pane().id),
        "zoomed": w.zoomed().and_then(at),
        "top": w.layout().top_row().into_iter().map(at).collect::<Vec<_>>(),
        "trailing": at(w.layout().trailing()),
        "panes": panes,
        "closed": w.recently_closed().iter().map(name).collect::<Vec<_>>(),
        "tabs": w.tabs().len(),
        "drafts": w.drafts().len(),
        "canGoBack": w.can_go_back(),
        "canGoForward": w.can_go_forward(),
    })
}

/// Equal, with numbers compared to three places.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => (a.as_f64().unwrap() - b.as_f64().unwrap()).abs() < 0.002,
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b)),
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len() && a.iter().all(|(k, a)| b.get(k).is_some_and(|b| same(a, b)))
        }
        _ => a == b,
    }
}

fn run(w: &mut Workspace, step: &Value) {
    let number = |key: &str| step[key].as_u64().unwrap();
    let text = |key: &str| step[key].as_str().map(str::to_owned);
    let order = w.layout().panes();
    let pane = order[number("p") as usize];
    let tab_at = |pane: PaneId, at: usize| w.pane(pane).unwrap().tabs.get(at).copied();
    let tab = tab_at(pane, number("t") as usize);
    let dropped = tab_at(order[number("sp") as usize], number("st") as usize);
    let (n, i, by) = (number("n"), number("i"), step["step"].as_i64().unwrap() as isize);
    let direction = match step["dir"].as_str().unwrap() {
        "left" => Direction::Left,
        "right" => Direction::Right,
        "up" => Direction::Up,
        _ => Direction::Down,
    };
    let to = match step["to"].as_str().unwrap() {
        "pane" => {
            let over = usize::try_from(step["over"].as_i64().unwrap()).ok();
            Drop::Pane { pane, over: over.and_then(|at| tab_at(pane, at)) }
        }
        "beside" => Drop::Beside { pane, direction },
        _ => Drop::Edge { direction },
    };
    let submitted = |w: &Workspace| {
        let mut draft = w.draft(w.tab(tab.unwrap()).unwrap()).cloned().unwrap_or_default();
        if by == 1 {
            draft.content = "older".into();
        }
        draft
    };
    match step["op"].as_str().unwrap() {
        "open" => w.open_note(&note(n, None, 0), Some(pane)),
        "preview" => w.open_preview(&note(n, None, 0), Some(pane)),
        "inPlace" => w.open_in_place(&note(n, None, 0), Some(pane), None),
        "inPlaceTab" => w.open_in_place(&note(n, None, 0), None, tab),
        "draft" => {
            w.open_draft(text("title").as_deref(), "", Some(pane));
        }
        "blank" => w.open_blank(Some(pane)),
        "select" => w.select(pane, tab.unwrap()),
        "step" => w.step_tab(by),
        "back" => w.go_back(),
        "forward" => w.go_forward(),
        "close" => w.close(tab.unwrap()),
        "closeOthers" => w.close_others(tab.unwrap()),
        "closeRight" => w.close_to_right(tab.unwrap()),
        "closeNote" => w.close_note(&note(n, None, 0).identity),
        "reopen" => w.reopen_closed(),
        "duplicate" => w.duplicate_tab(Some(pane)),
        "split" => w.split(direction, Some(pane)),
        "dropTab" => w.drop_open_tab(dropped.unwrap(), to, step["copy"].as_bool().unwrap()),
        "dropNote" => w.drop_note(&note(n, None, 0), to),
        "moveNext" => w.move_to_next_pane(Some(pane)),
        "focus" => w.focus_pane(pane),
        "focusNext" => w.focus_next_pane(by),
        "towards" => w.focus_towards(direction),
        "zoom" => w.toggle_zoom(Some(pane)),
        "equalize" => w.equalize(None),
        "edit" => {
            // On a New Tab page there is nothing to edit.
            let draft = Draft {
                title: format!("E{i}"),
                content: format!("text {i}"),
                base_title: Some("B".into()),
                base_content: text("base"),
                base_revision: None,
            };
            w.set_draft(tab.unwrap(), draft);
        }
        "clear" => w.clear_draft(tab.unwrap()),
        "saveDraft" => {
            let TabKind::Draft { draft } = w.tab(tab.unwrap()).unwrap().kind.clone() else { panic!() };
            let submitted = submitted(w);
            w.draft_saved(&draft, &note(n, Some(format!("Saved {i}")), number("rev")), &submitted);
        }
        "saved" => {
            let identity = w.tab(tab.unwrap()).unwrap().note().unwrap().clone();
            let saved =
                Note { identity: identity.clone(), ..note(0, Some(format!("Saved {i}")), number("rev")) };
            let submitted = submitted(w);
            w.note_saved(&identity, &submitted, &saved);
        }
        op => panic!("unknown operation {op}"),
    }
}

#[test]
fn every_state_is_the_one_hackdesk_has() {
    let own = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/runs.json");
    let file = std::env::var_os("WORKSPACE_RUNS").map_or(own, PathBuf::from);
    let runs: Vec<Vec<Value>> = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    let mut steps = 0;
    for (r, log) in runs.iter().enumerate() {
        let mut w = Workspace::default();
        for (s, step) in log.iter().enumerate() {
            let before = state(&w);
            run(&mut w, step);
            let mut expected = step["state"].clone();
            let fields = expected.as_object_mut().unwrap();
            for (stack, can) in [("back", "canGoBack"), ("forward", "canGoForward")] {
                let stack = fields.remove(stack).unwrap();
                fields.insert(can.into(), json!(!stack.as_array().unwrap().is_empty()));
            }
            let got = state(&w);
            let mut shown = step.clone();
            shown.as_object_mut().unwrap().remove("state");
            assert!(
                same(&got, &expected),
                "run {r}, step {s}: {shown}\nbefore {before}\n   got {got}\nwanted {expected}"
            );
            steps += 1;

            // The layout survives being saved, except New Tab pages and untouched drafts.
            let plain = w.tabs().iter().all(|t| match &t.kind {
                TabKind::Note { .. } => true,
                TabKind::Draft { .. } => w.draft(t).is_some_and(Draft::is_meaningful),
                TabKind::Blank => false,
            });
            if plain {
                let read = state(&Workspace::from_json(&w.to_json(), w.drafts().clone()));
                for key in ["layout", "active", "panes"] {
                    assert!(same(&read[key], &got[key]), "run {r}, step {s}: {read}\n{got}");
                }
            }
        }
    }
    assert!(steps > 300, "only {steps} steps");
}

#[test]
fn unsaved_text_without_a_tab_gets_one() {
    let note = Identity::new("local", None, "a");
    let draft = Draft { title: "Plan".into(), content: "new".into(), ..Default::default() };
    let unsaved = [(note.draft_key(), draft.clone()), ("draft:d1".into(), draft)].into();
    let w = Workspace::from_json("not JSON", unsaved);
    assert_eq!(w.tabs().len(), 2);
    assert_eq!(w.active_tab().unwrap().title, "Plan");
    assert_eq!(w.drafts().len(), 2);
}
