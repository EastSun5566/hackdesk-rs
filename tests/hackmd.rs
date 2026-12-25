//! HackMD workspaces against a fake HackMD: switching, the note list, opening and saving.

mod common;

use common::workbench::{is_dirty, notices, read, rows, tabs, text, update};
use common::{click, open_workbench, open_workbench_with, press, redraw};
use futures::channel::oneshot;
use gpui::{HeadlessAppContext, MouseButton, WindowHandle};
use hackdesk_rs::hackmd::{Account, Method, Request, Response, TokenOrigin, Transport, Workspace};
use hackdesk_rs::settings_dialog::Page;
use hackdesk_rs::workbench::Workbench;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::future::{Future, ready};
use std::pin::Pin;
use std::sync::{Arc, Mutex};

const SAVE: &str = if cfg!(target_os = "macos") { "cmd-s" } else { "ctrl-s" };
const NEW_NOTE: &str = if cfg!(target_os = "macos") { "cmd-n" } else { "ctrl-n" };

/// A note on the fake HackMD: its team (`None` for My Workspace), title, content and version.
#[derive(Clone)]
struct Stored {
    team: Option<&'static str>,
    title: &'static str,
    content: String,
    version: u32,
}

/// A fake HackMD with one user, one team and a few notes. Notes answer with an ETag that changes
/// with every change, and a read with the current ETag answers 304, as HackMD does.
#[derive(Clone, Default)]
struct FakeHackmd {
    notes: Arc<Mutex<BTreeMap<String, Stored>>>,
    requests: Arc<Mutex<Vec<String>>>,
    /// While set, changes are kept but their answers wait for [`FakeHackmd::release`].
    held: Arc<Mutex<Option<Vec<oneshot::Sender<()>>>>>,
}

impl FakeHackmd {
    fn new() -> Self {
        let fake = Self::default();
        let note = |team, title, content: &str| Stored { team, title, content: content.into(), version: 1 };
        let mut notes = fake.notes.lock().unwrap();
        notes.insert("n1".into(), note(None, "Plan", "# Plan\n"));
        notes.insert("n2".into(), note(None, "Diary", "# Diary\n"));
        notes.insert("t1".into(), note(Some("lab"), "Lab notes", "# Lab notes\n"));
        drop(notes);
        fake
    }

    fn content(&self, id: &str) -> String {
        self.notes.lock().unwrap()[id].content.clone()
    }

    /// Someone else changes the note on HackMD.
    fn edit_elsewhere(&self, id: &str, content: &str) {
        let mut notes = self.notes.lock().unwrap();
        let note = notes.get_mut(id).unwrap();
        note.content = content.into();
        note.version += 1;
    }

    /// Holds the answers to changes until [`FakeHackmd::release`].
    fn hold(&self) {
        *self.held.lock().unwrap() = Some(Vec::new());
    }

    fn release(&self) {
        for answer in self.held.lock().unwrap().take().unwrap_or_default() {
            answer.send(()).unwrap();
        }
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }

    fn answer(&self, request: &Request) -> Response {
        assert_eq!(request.header("Authorization"), Some("Bearer secret"));
        let path = request.url.strip_prefix("https://api.hackmd.io/v1").unwrap();
        let path = path.split('?').next().unwrap();
        self.requests.lock().unwrap().push(format!("{:?} {path}", request.method));
        let (team, rest) = match path.strip_prefix("/teams/lab") {
            Some(rest) => (Some("lab"), rest),
            None => (None, path),
        };
        let mut notes = self.notes.lock().unwrap();
        match (request.method, rest) {
            (Method::Get, "/me") => {
                json_response(json!({"id": "u1", "name": "Ada", "userPath": "ada"}), None)
            }
            (Method::Get, "/teams") => {
                json_response(json!([{"id": "lab-id", "path": "lab", "name": "Lab"}]), None)
            }
            (Method::Get, "/folders") => json_response(json!([]), None),
            (Method::Get, "/folders/folder-order") => json_response(json!({}), None),
            (Method::Post, "/notes") => {
                let body: Value = serde_json::from_slice(request.body.as_deref().unwrap()).unwrap();
                let content = body["content"].as_str().unwrap().to_owned();
                notes.insert(
                    "n9".into(),
                    Stored { team, title: "Draft", content: content.clone(), version: 1 },
                );
                json_response(json!({"id": "n9", "title": "Draft", "content": content}), None)
            }
            (Method::Get, "/notes") => {
                let list: Vec<Value> = notes
                    .iter()
                    .filter(|(_, n)| n.team == team)
                    .map(|(id, n)| {
                        let tags: &[&str] = if n.title == "Plan" { &["work", "2026"] } else { &[] };
                        let read = if n.title == "Diary" { "owner" } else { "guest" };
                        json!({"id": id, "title": n.title, "tags": tags, "readPermission": read})
                    })
                    .collect();
                json_response(Value::Array(list), None)
            }
            (method, rest) => {
                let id = rest.strip_prefix("/notes/").expect("a note path");
                let note = notes.get_mut(id).filter(|n| n.team == team).expect("a known note");
                let etag = format!("\"v{}\"", note.version);
                match method {
                    Method::Get if request.header("If-None-Match") == Some(etag.as_str()) => {
                        Response { status: 304, status_text: "Not Modified".into(), ..Default::default() }
                    }
                    Method::Get => json_response(
                        json!({"id": id, "title": note.title, "content": note.content}),
                        Some(etag),
                    ),
                    Method::Patch => {
                        let body: Value = serde_json::from_slice(request.body.as_deref().unwrap()).unwrap();
                        note.content = body["content"].as_str().unwrap().to_owned();
                        note.version += 1;
                        Response { status: 202, status_text: "Accepted".into(), ..Default::default() }
                    }
                    other => panic!("unexpected {other:?} {path}"),
                }
            }
        }
    }
}

fn json_response(body: Value, etag: Option<String>) -> Response {
    Response {
        status: 200,
        status_text: "OK".into(),
        headers: etag.into_iter().map(|e| ("ETag".to_owned(), e)).collect(),
        body: serde_json::to_vec(&body).unwrap(),
    }
}

impl Transport for FakeHackmd {
    fn send(&self, request: Request) -> Pin<Box<dyn Future<Output = Result<Response, String>> + Send>> {
        let response = self.answer(&request);
        match self.held.lock().unwrap().as_mut() {
            Some(held) if request.method == Method::Patch => {
                let (send, wait) = oneshot::channel();
                held.push(send);
                Box::pin(async move {
                    wait.await.ok();
                    Ok(response)
                })
            }
            _ => Box::pin(ready(Ok(response))),
        }
    }
}

/// A workbench over an empty folder, signed in to the fake HackMD.
fn signed_in() -> (tempfile::TempDir, FakeHackmd, HeadlessAppContext, WindowHandle<Workbench>) {
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeHackmd::new();
    let (mut cx, window) = open_workbench(dir.path());
    let account = Account::new(Arc::new(fake.clone()), "secret".into(), TokenOrigin::Env);
    update(&mut cx, window, |w, _, cx| w.set_account(Some(account), cx));
    (dir, fake, cx, window)
}

/// Switches to My Workspace and opens the note "Plan".
fn open_plan(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) {
    update(cx, window, |w, _, cx| w.switch_workspace(Workspace::personal(), cx));
    update(cx, window, |w, window, cx| w.open_note("n1", window, cx));
}

/// Opens the View options and chooses an item, by its label.
fn choose_view(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>, x: f32, label: &str) {
    if read(cx, window, |w, _| w.menu().is_none()) {
        click(cx, window, (x, 110.), MouseButton::Left, 1);
    }
    let labels = read(cx, window, |w, cx| w.menu().unwrap().read(cx).labels());
    let at = labels.iter().position(|l| l == label);
    for _ in 0..=at.unwrap_or_else(|| panic!("{label:?} is not in {labels:?}")) {
        press(cx, window, "down");
    }
    press(cx, window, "enter");
}

#[test]
fn notes_group_by_tag_and_filter_by_tag_and_permission() {
    let (dir, _fake, mut cx, window) = signed_in();
    update(&mut cx, window, |w, _, cx| w.switch_workspace(Workspace::personal(), cx));
    let mut shown = rows(&mut cx, window);
    shown.sort();
    assert_eq!(shown, ["  Diary", "  Plan", "Untagged", "work"]);

    choose_view(&mut cx, window, 330., "Tag A-Z");
    assert_eq!(rows(&mut cx, window), ["Untagged", "  Diary", "work", "  Plan"]);
    press(&mut cx, window, "end left left");
    assert_eq!(
        rows(&mut cx, window),
        ["Untagged", "  Diary", "work"],
        "Left goes to the group and closes it"
    );
    choose_view(&mut cx, window, 330., "Group notes by first tag");
    assert_eq!(rows(&mut cx, window), ["Diary", "Plan"]);
    assert!(read(&mut cx, window, |w, _| w.menu().is_some()), "the menu stays open");
    press(&mut cx, window, "escape");

    let found = |cx: &mut HeadlessAppContext| {
        read(cx, window, |w, _| w.finder_results().iter().map(|r| r.title.clone()).collect::<Vec<_>>())
    };
    choose_view(&mut cx, window, 330., "2026");
    assert_eq!(found(&mut cx), ["Plan"]);
    press(&mut cx, window, "escape");
    let saved = hackdesk_rs::preferences::Preferences::load(dir.path());
    assert_eq!(saved.views["hackmd:"].tags, ["2026"]);
    choose_view(&mut cx, window, 376., "Reset View");
    assert_eq!(found(&mut cx), [""; 0]);
    choose_view(&mut cx, window, 330., "Owner");
    assert_eq!(found(&mut cx), ["Diary"]);
}

#[test]
fn the_switcher_lists_the_hackmd_workspaces_and_shows_their_notes() {
    let (_dir, _fake, mut cx, window) = signed_in();
    let workspaces = read(&mut cx, window, |w, _| w.hackmd_workspaces());
    assert_eq!(workspaces.iter().map(Workspace::name).collect::<Vec<_>>(), ["My Workspace", "Lab"]);
    let lab = workspaces[1].clone();
    update(&mut cx, window, |w, _, cx| w.switch_workspace(lab, cx));
    assert_eq!(rows(&mut cx, window), ["Untagged", "  Lab notes"]);

    update(&mut cx, window, |w, _, cx| w.switch_workspace(Workspace::personal(), cx));
    let mut titles = rows(&mut cx, window);
    titles.sort();
    assert_eq!(titles, ["  Diary", "  Plan", "Untagged", "work"]);
    update(&mut cx, window, |w, window, cx| w.open_note("n2", window, cx));
    assert_eq!(text(&mut cx, window), "# Diary\n");

    update(&mut cx, window, |w, _, cx| w.switch_workspace(Workspace::Local, cx));
    assert!(tabs(&mut cx, window).is_empty(), "each workspace has its own tabs");
    assert!(rows(&mut cx, window).is_empty());
}

#[test]
fn without_a_token_only_the_local_vault_is_offered() {
    let dir = tempfile::tempdir().unwrap();
    let (mut cx, window) = open_workbench_with(dir.path(), None);
    assert!(read(&mut cx, window, |w, _| w.account().is_none()));
    let labels = |cx: &mut _| read(cx, window, |w, cx| w.switcher_labels(cx));
    // As in HackDesk, a first run without a folder shows My Workspace, which asks for a token.
    assert_eq!(read(&mut cx, window, |w, _| w.workspace().clone()), Workspace::personal());
    update(&mut cx, window, |w, window, cx| w.run("focus-workspace", window, cx));
    assert_eq!(labels(&mut cx), ["My Workspace", "Open local folder"]);
}

#[test]
fn pinned_teams_come_first_and_have_numbers() {
    let dir = tempfile::tempdir().unwrap();
    let account = || Account::new(Arc::new(FakeHackmd::new()), "secret".into(), TokenOrigin::Env);
    let (mut cx, window) = open_workbench_with(dir.path(), None);
    update(&mut cx, window, |w, _, cx| w.set_account(Some(account()), cx));
    let labels = |cx: &mut _| read(cx, window, |w, cx| w.switcher_labels(cx));
    let shown = |cx: &mut _| read(cx, window, |w, _| w.workspace().name().to_owned());
    let go_to_2 = if cfg!(target_os = "macos") { "cmd-2" } else { "ctrl-2" };
    press(&mut cx, window, go_to_2);
    assert_eq!(shown(&mut cx), "My Workspace", "no team is pinned");
    update(&mut cx, window, |w, window, cx| w.run("focus-workspace", window, cx));
    assert_eq!(labels(&mut cx), ["My Workspace", "Open local folder", "More"]);
    press(&mut cx, window, "down down enter");
    assert_eq!(labels(&mut cx), ["My Workspace", "Open local folder", "More", "Lab"]);
    drop(cx);

    let settings = r#"{"workspaceNavigation":{"pinnedTeamIds":["gone","lab-id"]}}"#;
    std::fs::write(dir.path().join(".hackdesk/settings.json"), settings).unwrap();
    let (mut cx, window) = open_workbench_with(dir.path(), None);
    update(&mut cx, window, |w, _, cx| w.set_account(Some(account()), cx));
    press(&mut cx, window, go_to_2);
    assert_eq!(read(&mut cx, window, |w, _| w.workspace().name().to_owned()), "Lab");
}

#[test]
fn a_save_sends_the_text_unless_the_note_changed_on_hackmd() {
    let (_dir, fake, mut cx, window) = signed_in();
    open_plan(&mut cx, window);
    press(&mut cx, window, "x");
    press(&mut cx, window, SAVE);
    assert_eq!(fake.content("n1"), "x# Plan\n");
    assert!(!is_dirty(&mut cx, window));
    assert!(notices(&mut cx, window).is_empty());

    // The save read the note again for its new ETag, so a second save sends again.
    press(&mut cx, window, "y");
    press(&mut cx, window, SAVE);
    assert_eq!(fake.content("n1"), "xy# Plan\n");

    fake.edit_elsewhere("n1", "theirs");
    press(&mut cx, window, "z");
    press(&mut cx, window, SAVE);
    assert_eq!(fake.content("n1"), "theirs");
    assert!(is_dirty(&mut cx, window));
    assert_eq!(text(&mut cx, window), "xyz# Plan\n");
    let patches = fake.requests().iter().filter(|r| r.starts_with("Patch")).count();
    assert_eq!(patches, 2);
}

#[test]
fn unsaved_text_waits_in_its_workspace_while_another_is_open() {
    let (_dir, fake, mut cx, window) = signed_in();
    open_plan(&mut cx, window);
    press(&mut cx, window, "x");
    update(&mut cx, window, |w, _, cx| w.switch_workspace(Workspace::Local, cx));
    assert_eq!(fake.content("n1"), "# Plan\n");
    update(&mut cx, window, |w, _, cx| w.switch_workspace(Workspace::personal(), cx));
    assert_eq!(text(&mut cx, window), "x# Plan\n");
    assert!(is_dirty(&mut cx, window));
}

#[test]
fn a_new_note_is_created_on_hackmd_when_it_is_saved() {
    let (_dir, fake, mut cx, window) = signed_in();
    open_plan(&mut cx, window);
    press(&mut cx, window, NEW_NOTE);
    press(&mut cx, window, "h i");
    assert!(!fake.requests().iter().any(|r| r.starts_with("Post")));
    press(&mut cx, window, SAVE);
    assert_eq!(fake.content("n9"), "hi");
    assert!(!is_dirty(&mut cx, window));
}

#[test]
fn settings_show_where_the_token_came_from_and_who_it_signs_in() {
    let (_dir, _fake, mut cx, window) = signed_in();
    update(&mut cx, window, |w, window, cx| w.open_settings(Page::Hackmd, window, cx));
    let account = read(&mut cx, window, |w, app| w.settings_dialog().unwrap().read(app).hackmd().cloned());
    let account = account.unwrap();
    assert_eq!(account.origin, TokenOrigin::Env);
    assert_eq!(account.user, Some(("Ada".into(), "ada".into())));
}

#[test]
fn edits_made_while_saving_stay_unsaved() {
    let (_dir, fake, mut cx, window) = signed_in();
    open_plan(&mut cx, window);
    fake.hold();
    press(&mut cx, window, "x");
    press(&mut cx, window, SAVE);
    assert!(read(&mut cx, window, |w, _| w.desk.is_saving(w.desk.tabs.active_tab().unwrap())));
    press(&mut cx, window, "y");
    fake.release();
    redraw(&mut cx, window);
    assert_eq!(fake.content("n1"), "x# Plan\n");
    assert!(is_dirty(&mut cx, window));
    assert!(notices(&mut cx, window).is_empty());
}

/// Writes `.local/shots/hackmd-workspace.png` and `settings-hackmd.png`.
#[test]
fn hackmd_screenshots() {
    let (_dir, _fake, mut cx, window) = signed_in();
    open_plan(&mut cx, window);
    press(&mut cx, window, "x");
    let shoot = |cx: &mut HeadlessAppContext, name: &str| {
        let image = cx.capture_screenshot(window.into()).expect("headless renderer available");
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".local/shots");
        std::fs::create_dir_all(&dir).unwrap();
        image.save(dir.join(format!("{name}.png"))).unwrap();
    };
    shoot(&mut cx, "hackmd-workspace");
    update(&mut cx, window, |w, window, cx| w.open_settings(Page::Hackmd, window, cx));
    cx.update(|app| {
        let dialog = window.read(app).unwrap().settings_dialog().unwrap().clone();
        dialog.update(app, |d, cx| d.show(Page::Hackmd, cx));
    });
    redraw(&mut cx, window);
    shoot(&mut cx, "settings-hackmd");
}
