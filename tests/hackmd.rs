//! HackMD workspaces against a fake HackMD: switching, the note list, opening and saving.

mod common;

use common::workbench::{is_dirty, note_id, notices, read, rows, tabs, text, update};
use common::{
    click, drag, drop_files, hold_files, open_workbench, open_workbench_with, press, redraw, release,
};
use futures::channel::oneshot;
use gpui::{HeadlessAppContext, MouseButton, WindowHandle};
use hackdesk_rs::editor::{EditorEvent, Embed};
use hackdesk_rs::hackmd::{Account, Method, Request, Response, TokenOrigin, Transport, Workspace};
use hackdesk_rs::search::LinkKind;
use hackdesk_rs::settings::{Offline, Update};
use hackdesk_rs::settings_dialog::{Page, SettingsDialogEvent};
use hackdesk_rs::text_field::TextFieldEvent;
use hackdesk_rs::workbench::{NoteDialog, Status, Workbench};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::future::{Future, ready};
use std::pin::Pin;
use std::sync::{Arc, Mutex};

const SAVE: &str = if cfg!(target_os = "macos") { "cmd-s" } else { "ctrl-s" };
const NEW_NOTE: &str = if cfg!(target_os = "macos") { "cmd-n" } else { "ctrl-n" };

/// A note on the fake HackMD: its team (`None` for My Workspace), title, content and version.
#[derive(Clone, Default)]
struct Stored {
    team: Option<&'static str>,
    title: String,
    content: String,
    version: u32,
    folder: Option<String>,
    deleted: bool,
    /// The rest of what was changed about it, as HackMD names it.
    about: serde_json::Map<String, Value>,
}

/// A fake HackMD with one user, one team and a few notes. Notes answer with an ETag that changes
/// with every change, and a read with the current ETag answers 304, as HackMD does.
#[derive(Clone, Default)]
struct FakeHackmd {
    notes: Arc<Mutex<BTreeMap<String, Stored>>>,
    /// The folders of My Workspace, by id.
    folders: Arc<Mutex<BTreeMap<String, Value>>>,
    /// The ids of the folders in each folder, in order.
    order: Arc<Mutex<Value>>,
    /// The comments on the note `n1`.
    comments: Arc<Mutex<Vec<Value>>>,
    /// The saved versions of the note `n1`, newest first.
    versions: Arc<Mutex<Vec<Value>>>,
    requests: Arc<Mutex<Vec<String>>>,
    /// While set, changes are kept but their answers wait for [`FakeHackmd::release`].
    held: Arc<Mutex<Option<Vec<oneshot::Sender<()>>>>>,
    /// Whether every request is refused.
    refuses: Arc<Mutex<bool>>,
}

impl FakeHackmd {
    fn new() -> Self {
        let fake = Self::default();
        let note = |team, title: &str| Stored {
            team,
            title: title.into(),
            content: format!("# {title}\n"),
            version: 1,
            ..Default::default()
        };
        *fake.notes.lock().unwrap() = BTreeMap::from([
            ("n1".into(), note(None, "Plan")),
            ("n2".into(), note(None, "Diary")),
            ("t1".into(), note(Some("lab"), "Lab notes")),
        ]);
        fake
    }

    /// Adds a folder to My Workspace.
    fn with_folder(self, id: &str, name: &str) -> Self {
        let folder = json!({"id": id, "name": name, "parentId": null});
        self.folders.lock().unwrap().insert(id.into(), folder);
        self
    }

    fn note(&self, id: &str) -> Stored {
        self.notes.lock().unwrap()[id].clone()
    }

    fn content(&self, id: &str) -> String {
        self.note(id).content
    }

    /// Someone else changes the note on HackMD.
    fn change_elsewhere(&self, id: &str, change: impl FnOnce(&mut Stored)) {
        let mut notes = self.notes.lock().unwrap();
        let note = notes.get_mut(id).unwrap();
        change(note);
        note.version += 1;
    }

    /// Holds the answers to changes until [`FakeHackmd::release`].
    fn hold(&self) {
        *self.held.lock().unwrap() = Some(Vec::new());
    }

    fn release(&self) {
        for answer in self.held.lock().unwrap().take().unwrap_or_default() {
            // A cancelled request no longer waits.
            answer.send(()).ok();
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
        let body: Value = request
            .body
            .as_deref()
            .map(|b| serde_json::from_slice(b).unwrap_or_default())
            .unwrap_or_default();
        let (kind, id) = rest[1..].split_once('/').unwrap_or((&rest[1..], ""));
        let ok = |body| json_response(body, None);
        match (request.method, kind, id) {
            (Method::Get, "me", "") => ok(json!({"id": "u1", "name": "Ada", "userPath": "ada"})),
            (Method::Get, "teams", "") => ok(json!([{"id": "lab-id", "path": "lab", "name": "Lab"}])),
            (_, "folders", id) => ok(self.answer_folders(request.method, team, id, body)),
            (Method::Get, "notes", id) if id.ends_with("/comments") => {
                let comments = self.comments.lock().unwrap();
                ok(json!({"comments": *comments, "pagination": {"page": 1, "hasNext": false}}))
            }
            (_, "notes", id) if id.starts_with("n1/versions") => self.answer_versions(request, id, body),
            (method, "notes", id) if id.ends_with("/resolution") => {
                let id = id.split('/').nth(2).unwrap();
                let state = if method == Method::Put { "hidden" } else { "open" };
                let mut comments = self.comments.lock().unwrap();
                let thread = &mut comments.iter_mut().find(|c| c["id"] == id).unwrap()["threadState"];
                if thread["status"] == state {
                    return Response { status: 409, status_text: "Conflict".into(), ..Default::default() };
                }
                *thread = json!({"status": state, "reason": (state == "hidden").then_some("resolved")});
                ok(Value::Null)
            }
            (Method::Post, "notes", id) if id.ends_with("/images") => {
                ok(json!({"data": {"link": "https://hackmd.io/_uploads/a.png"}}))
            }
            (_, "notes", "") => ok(self.answer_notes(request.method, team, body)),
            (_, "notes", id) => self.answer_note(request, team, id, body),
            (Method::Get, "history", "") => {
                let notes = self.notes.lock().unwrap();
                let list = notes.iter().filter(|(_, n)| !n.deleted).map(|(id, n)| listed(id, n));
                ok(list.collect())
            }
            (Method::Get, "trash", "") => {
                let notes = self.notes.lock().unwrap();
                let list = notes.iter().filter(|(_, n)| n.team == team && n.deleted);
                ok(list.map(|(id, n)| listed(id, n)).collect())
            }
            (Method::Put, "trash", "batch-restore") => {
                let mut notes = self.notes.lock().unwrap();
                let mut restore = |id: &Value| {
                    let id = id.as_str().unwrap();
                    let known = notes.get_mut(id).filter(|n| n.deleted);
                    let result = match known {
                        Some(note) => {
                            note.deleted = false;
                            json!({"status": "success"})
                        }
                        None => json!({"status": "failure", "reason": "NOT_FOUND"}),
                    };
                    (id.to_owned(), result)
                };
                ok(Value::Object(body["noteIds"].as_array().unwrap().iter().map(&mut restore).collect()))
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    fn answer_versions(&self, request: &Request, path: &str, body: Value) -> Response {
        let mut versions = self.versions.lock().unwrap();
        let text = self.content("n1");
        let ok = |body| json_response(body, None);
        let base = body["base"].as_str().and_then(|base| base.strip_prefix("version:"));
        match (request.method, path.strip_prefix("n1/versions").unwrap()) {
            (Method::Get, "") => {
                let named = request.url.contains("named_only=true");
                let page = if request.url.contains("page=2") { 2 } else { 1 };
                let shown = versions.iter().filter(|v| !named || v["name_source"] == "user");
                let shown: Vec<_> = shown.collect();
                let (from, to) = ((page - 1) * 20, (page * 20).min(shown.len()));
                ok(json!({"data": shown[from..to],
                    "meta": {"page": page, "total_pages": shown.len().div_ceil(20), "total": shown.len()}}))
            }
            (Method::Get, "/compare") => {
                let old = versions[0]["content"].as_str().unwrap().trim_end();
                ok(json!({"unified_diff": format!("@@ -1 +1 @@\n-{old}\n+{}\n", text.trim_end())}))
            }
            (Method::Get, id) => ok(versions.iter().find(|v| v["id"] == id[1..]).unwrap().clone()),
            (Method::Post, _) if base.is_none() && versions[0]["content"] == text => Response {
                status: 409,
                status_text: "Conflict".into(),
                body: br#"{"error_code": "no_content_change"}"#.to_vec(),
                ..Default::default()
            },
            _ => {
                let at = base.and_then(|base| versions.iter().position(|v| v["id"] == base));
                let at = at.unwrap_or_else(|| {
                    let id = format!("v{}", versions.len() + 1);
                    versions.insert(0, json!({"id": id, "content": text, "content_available": true}));
                    0
                });
                versions[at]["name_source"] = json!("user");
                versions[at]["name"] = body["name"].clone();
                versions[at]["description"] = body["description"].clone();
                ok(versions[at].clone())
            }
        }
    }

    fn answer_folders(&self, method: Method, team: Option<&str>, id: &str, body: Value) -> Value {
        let mut folders = self.folders.lock().unwrap();
        match (method, id) {
            (Method::Get, "folder-order") => self.order.lock().unwrap().clone(),
            (Method::Get, "") if team.is_none() => folders.values().cloned().collect(),
            (Method::Get, "") => json!([]),
            (Method::Put, "folder-order") => {
                *self.order.lock().unwrap() = body["order"].clone();
                Value::Null
            }
            (Method::Delete, id) => {
                folders.remove(id).expect("a known folder");
                Value::Null
            }
            (Method::Post | Method::Patch, id) => {
                let id = if id.is_empty() { format!("f{}", folders.len() + 1) } else { id.to_owned() };
                let folder = folders.entry(id.clone()).or_insert_with(|| json!({"id": id, "parentId": null}));
                for (key, value) in body.as_object().unwrap() {
                    let key = if key == "parentFolderId" { "parentId" } else { key };
                    folder[key] = value.clone();
                }
                folder.clone()
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    fn answer_notes(&self, method: Method, team: Option<&'static str>, body: Value) -> Value {
        let mut notes = self.notes.lock().unwrap();
        if method == Method::Get {
            let list = notes.iter().filter(|(_, n)| n.team == team && !n.deleted);
            let list = list.map(|(id, n)| {
                let mut note = listed(id, n);
                if let Some(folder) = &n.folder {
                    note["folderPaths"] = json!([self.folders.lock().unwrap()[folder]]);
                }
                note
            });
            return list.collect();
        }
        let id = format!("n{}", notes.len() + 6);
        let mut note = Stored { team, title: "Draft".into(), version: 1, ..Default::default() };
        change_note(&mut note, &body);
        let answer = json!({"id": id, "title": note.title, "content": note.content});
        notes.insert(id, note);
        answer
    }

    fn answer_note(&self, request: &Request, team: Option<&str>, id: &str, body: Value) -> Response {
        let mut notes = self.notes.lock().unwrap();
        // A link is looked up as it is, and without its team.
        let id = id.rsplit("%2F").next().unwrap();
        let found = notes.get_mut(id).filter(|n| n.team == team || request.method == Method::Get);
        let Some(note) = found else {
            assert_eq!(request.method, Method::Get, "a known note");
            return Response { status: 404, status_text: "Not Found".into(), ..Default::default() };
        };
        let etag = format!("\"v{}\"", note.version);
        match request.method {
            Method::Get if request.header("If-None-Match") == Some(etag.as_str()) => {
                Response { status: 304, status_text: "Not Modified".into(), ..Default::default() }
            }
            Method::Get => {
                let (team, about) = (note.team, note.about.clone());
                let mut note =
                    json!({"id": id, "title": note.title, "content": note.content, "tags": ["work"]});
                note["teamPath"] = json!(team);
                note.as_object_mut().unwrap().extend(about);
                json_response(note, Some(etag))
            }
            Method::Patch => {
                change_note(note, &body);
                note.version += 1;
                Response { status: 202, status_text: "Accepted".into(), ..Default::default() }
            }
            Method::Delete => {
                note.deleted = true;
                Response { status: 204, status_text: "No Content".into(), ..Default::default() }
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}

/// A note as lists have it.
fn listed(id: &str, note: &Stored) -> Value {
    let tags: &[&str] = if note.title == "Plan" { &["work", "2026"] } else { &[] };
    let read = if note.title == "Diary" { "owner" } else { "guest" };
    let mut listed =
        json!({"id": id, "title": note.title, "tags": tags, "readPermission": read, "teamPath": note.team});
    listed.as_object_mut().unwrap().extend(note.about.clone());
    listed
}

fn change_note(note: &mut Stored, change: &Value) {
    let text = |key: &str| change[key].as_str().map(str::to_owned);
    note.title = text("title").unwrap_or_else(|| note.title.clone());
    note.content = text("content").unwrap_or_else(|| note.content.clone());
    if change.get("parentFolderId").is_some() {
        note.folder = text("parentFolderId");
    }
    for key in ["readPermission", "writePermission", "permalink", "tags", "description"] {
        if let Some(value) = change.get(key) {
            note.about.insert(key.into(), value.clone());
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
        if *self.refuses.lock().unwrap() {
            return Box::pin(ready(Ok(Response { status: 403, ..Default::default() })));
        }
        let response = self.answer(&request);
        match self.held.lock().unwrap().as_mut() {
            Some(held) if request.method == Method::Patch || request.url.ends_with("/images") => {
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
    signed_in_to(FakeHackmd::new())
}

fn signed_in_to(
    fake: FakeHackmd,
) -> (tempfile::TempDir, FakeHackmd, HeadlessAppContext, WindowHandle<Workbench>) {
    let dir = tempfile::tempdir().unwrap();
    let (mut cx, window) = open_workbench(dir.path());
    let account = Account::new(Arc::new(fake.clone()), "secret".into(), TokenOrigin::Env);
    update(&mut cx, window, |w, _, cx| w.set_account(Some(account), cx));
    (dir, fake, cx, window)
}

/// The notes the sidebar's search finds for `query`, by title.
fn find(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>, query: &str) -> Vec<String> {
    update(cx, window, |w, _, cx| {
        w.finder().update(cx, |finder, cx| {
            finder.set_text(query, cx);
            cx.emit(TextFieldEvent::Changed);
        })
    });
    read(cx, window, |w, _| w.finder_results().iter().map(|r| r.title.clone()).collect())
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

/// Opens the details of the active note.
fn open_details(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) {
    update(cx, window, |w, window, cx| w.run("toggle-inspector", window, cx));
    cx.advance_clock(std::time::Duration::from_millis(300));
    redraw(cx, window);
}

#[test]
fn comments_are_resolved_and_lead_to_their_text() {
    let comment = |id: &str, excerpt: &str| {
        json!({"id": id, "threadId": id, "isThreadHead": true, "threadState": {"status": "open"},
            "body": "Why?", "excerpt": excerpt, "actor": {"kind": "user", "displayName": "Grace"}})
    };
    let fake = FakeHackmd::new();
    *fake.comments.lock().unwrap() = vec![comment("c1", "Plan"), comment("c2", "gone from here")];
    let (_dir, fake, mut cx, window) = signed_in_to(fake);
    open_plan(&mut cx, window);
    open_details(&mut cx, window);
    let open = |cx: &mut HeadlessAppContext| {
        read(cx, window, |w, cx| {
            let pane = w.desk.tabs.active_pane().id;
            w.comments(pane).unwrap().read(cx).open_count()
        })
    };
    assert_eq!(open(&mut cx), Some(2));

    // The text of the first comment, then of one that was edited away.
    click(&mut cx, window, (800., 256.), MouseButton::Left, 1);
    let shown = read(&mut cx, window, |w, cx| w.active_editor().unwrap().read(cx).shown().map(str::to_owned));
    assert_eq!(shown.as_deref(), Some("Plan"));
    assert!(notices(&mut cx, window).is_empty());
    click(&mut cx, window, (800., 354.), MouseButton::Left, 1);
    assert_eq!(notices(&mut cx, window), ["Couldn't find the commented text in this note."]);

    let resolve = (1015., 234.);
    click(&mut cx, window, resolve, MouseButton::Left, 1);
    assert_eq!(open(&mut cx), Some(1));
    // Someone else has resolved the other one meanwhile.
    fake.comments.lock().unwrap()[1]["threadState"] = json!({"status": "hidden", "reason": "resolved"});
    click(&mut cx, window, resolve, MouseButton::Left, 1);
    assert_eq!(open(&mut cx), Some(0));
    assert_eq!(notices(&mut cx, window).last().unwrap(), "This thread was already updated on HackMD.");
    // Both can be shown and opened again.
    click(&mut cx, window, (960., 195.), MouseButton::Left, 1);
    click(&mut cx, window, (1015., 258.), MouseButton::Left, 1);
    assert_eq!(open(&mut cx), Some(1));
}

#[test]
fn a_note_is_shared_from_its_dialog() {
    let (_dir, fake, mut cx, window) = signed_in();
    open_plan(&mut cx, window);
    update(&mut cx, window, |w, window, cx| w.run("share-note", window, cx));
    click(&mut cx, window, (520., 266.), MouseButton::Left, 1);
    click(&mut cx, window, (690., 445.), MouseButton::Left, 1);
    press(&mut cx, window, "g o space");
    assert!(fake.note("n1").about.is_empty(), "nothing is saved until asked");
    press(&mut cx, window, "enter");
    let about = fake.note("n1").about;
    assert_eq!(Value::Object(about), json!({"readPermission": "owner", "permalink": "go"}));
    assert_eq!(notices(&mut cx, window), ["Sharing settings updated."]);

    // The dialog stays open, with nothing left to save.
    let changed = read(&mut cx, window, |w, cx| match w.note_dialog() {
        Some(NoteDialog::Share(dialog)) => dialog.read(cx).changes(cx).is_some(),
        _ => panic!("no dialog"),
    });
    assert!(!changed);
    press(&mut cx, window, "enter escape");
    assert_eq!(fake.note("n1").version, 2);
    assert!(read(&mut cx, window, |w, _| w.note_dialog().is_none()));
}

#[test]
fn tags_folder_and_description_change_in_the_note_settings() {
    let (_dir, fake, mut cx, window) = signed_in_to(FakeHackmd::new().with_folder("f1", "Trips"));
    open_plan(&mut cx, window);
    update(&mut cx, window, |w, window, cx| w.run("note-settings", window, cx));
    // The tags: one more, one that is there, and the last one removed.
    click(&mut cx, window, (750., 293.), MouseButton::Left, 1);
    press(&mut cx, window, "# n e w enter W o r k enter");
    assert_eq!(notices(&mut cx, window), ["Tag already exists."]);
    press(&mut cx, window, "a , b , backspace");
    // The folder.
    click(&mut cx, window, (630., 366.), MouseButton::Left, 1);
    press(&mut cx, window, "down enter");
    // The description, where Enter is a new line. Then the button to save.
    click(&mut cx, window, (630., 440.), MouseButton::Left, 1);
    press(&mut cx, window, "o n e enter t w o");
    assert_eq!((fake.note("n1").version, fake.note("n1").about), (1, Default::default()));
    click(&mut cx, window, (760., 608.), MouseButton::Left, 1);
    let note = fake.note("n1");
    assert_eq!(
        Value::Object(note.about),
        json!({"tags": ["work", "2026", "new", "a"], "description": "one\ntwo"})
    );
    assert_eq!(note.folder.as_deref(), Some("f1"));
}

/// A note with an older text that HackMD saved by itself, and its open version history.
fn open_versions(
    count: usize,
) -> (tempfile::TempDir, FakeHackmd, HeadlessAppContext, WindowHandle<Workbench>) {
    let fake = FakeHackmd::new();
    let saved = (1..=count).rev().map(|i| {
        json!({"id": format!("v{i}"), "name": "Nov 18", "name_source": "system", "content": "# Old plan\n",
            "content_available": true})
    });
    *fake.versions.lock().unwrap() = saved.collect();
    let (dir, fake, mut cx, window) = signed_in_to(fake);
    open_plan(&mut cx, window);
    update(&mut cx, window, |w, window, cx| w.run("show-note-versions", window, cx));
    (dir, fake, cx, window)
}

/// The version that the version history shows. `None` for the note as it is on HackMD.
fn shown_version(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) -> Option<String> {
    read(cx, window, |w, cx| match w.note_dialog() {
        Some(NoteDialog::Versions(dialog)) => dialog.read(cx).shown().map(|v| v.id.clone()),
        _ => panic!("no dialog"),
    })
}

const RESTORE: (f32, f32) = (970., 736.);

#[test]
fn a_version_is_restored_into_the_editor() {
    let (_dir, fake, mut cx, window) = open_versions(1);
    assert_eq!(shown_version(&mut cx, window).as_deref(), Some("v1"), "the newest one");
    click(&mut cx, window, RESTORE, MouseButton::Left, 1);
    assert_eq!(text(&mut cx, window), "# Old plan\n");
    assert!(is_dirty(&mut cx, window));
    assert_eq!(fake.content("n1"), "# Plan\n", "it is not saved yet");
    assert_eq!(notices(&mut cx, window), ["Loaded “Auto-saved” into the editor."]);
    assert!(read(&mut cx, window, |w, _| w.note_dialog().is_none()));

    // Edits are not lost without a question. The notification goes first: it is over the button.
    cx.advance_clock(std::time::Duration::from_secs(5));
    press(&mut cx, window, "end !");
    let edited = text(&mut cx, window);
    update(&mut cx, window, |w, window, cx| w.run("show-note-versions", window, cx));
    click(&mut cx, window, RESTORE, MouseButton::Left, 1);
    assert_eq!(text(&mut cx, window), edited);
    assert!(read(&mut cx, window, |w, _| w.dialog().is_some()));
    press(&mut cx, window, "enter");
    assert!(read(&mut cx, window, |w, _| w.dialog().is_none() && w.note_dialog().is_some()), "Cancel");
    click(&mut cx, window, RESTORE, MouseButton::Left, 1);
    press(&mut cx, window, "tab enter");
    assert_eq!(text(&mut cx, window), "# Old plan\n");
}

#[test]
fn a_version_opens_as_a_new_draft() {
    let (_dir, _fake, mut cx, window) = open_versions(1);
    click(&mut cx, window, (795., 736.), MouseButton::Left, 1);
    let title = read(&mut cx, window, |w, _| {
        let tabs = &w.desk.tabs;
        tabs.active_tab().and_then(|tab| tabs.draft(tab)).map(|draft| draft.title.clone())
    });
    assert_eq!(title.as_deref(), Some("Plan (Auto-saved)"));
    assert_eq!(text(&mut cx, window), "# Old plan\n");
}

#[test]
fn versions_are_saved_named_and_edited() {
    let (_dir, fake, mut cx, window) = open_versions(1);
    let name = |fake: &FakeHackmd, at: usize| fake.versions.lock().unwrap()[at]["name"].clone();
    // The note as it is now. A second time there is nothing new.
    let save = (950., 65.);
    click(&mut cx, window, save, MouseButton::Left, 1);
    press(&mut cx, window, "enter");
    assert_eq!(fake.versions.lock().unwrap().len(), 1, "a version needs a name");
    press(&mut cx, window, "o n e enter");
    assert_eq!(fake.versions.lock().unwrap().len(), 2);
    assert_eq!(name(&fake, 0), "one");
    assert_eq!(shown_version(&mut cx, window).as_deref(), Some("v2"));
    click(&mut cx, window, save, MouseButton::Left, 1);
    press(&mut cx, window, "t w o enter");
    assert_eq!(fake.versions.lock().unwrap().len(), 2);
    click(&mut cx, window, (930., 399.), MouseButton::Left, 1);

    // The one that HackMD saved gets a name, then another.
    let auto_saved = (150., 301.);
    let edit = (1010., 146.);
    click(&mut cx, window, auto_saved, MouseButton::Left, 1);
    assert_eq!(shown_version(&mut cx, window).as_deref(), Some("v1"));
    click(&mut cx, window, edit, MouseButton::Left, 1);
    press(&mut cx, window, "z enter");
    assert_eq!(name(&fake, 1), "z");
    click(&mut cx, window, edit, MouseButton::Left, 1);
    press(&mut cx, window, "end y enter");
    assert_eq!(name(&fake, 1), "zy");
    let said = ["Saved version “one”.", "Named version “z”.", "Updated version “zy”."];
    assert_eq!(notices(&mut cx, window), said);
}

#[test]
fn older_versions_are_read_when_asked_and_named_ones_alone() {
    let (_dir, fake, mut cx, window) = open_versions(25);
    fake.versions.lock().unwrap()[24]["name_source"] = json!("user");
    let count = |cx: &mut HeadlessAppContext| {
        read(cx, window, |w, cx| match w.note_dialog() {
            Some(NoteDialog::Versions(dialog)) => dialog.read(cx).versions().len(),
            _ => panic!("no dialog"),
        })
    };
    assert_eq!(count(&mut cx), 20);
    // The button under the list.
    click(&mut cx, window, (150., 676.), MouseButton::Left, 1);
    assert_eq!(count(&mut cx), 25);
    click(&mut cx, window, (80., 148.), MouseButton::Left, 1);
    assert_eq!((count(&mut cx), shown_version(&mut cx, window).as_deref()), (1, Some("v1")));
    click(&mut cx, window, (150., 197.), MouseButton::Left, 1);
    assert_eq!(shown_version(&mut cx, window), None, "the note as it is now");
}

#[test]
fn notes_group_by_tag_and_filter_by_tag_and_permission() {
    let (dir, _fake, mut cx, window) = signed_in();
    update(&mut cx, window, |w, _, cx| w.switch_workspace(Workspace::personal(), cx));
    let mut shown = rows(&mut cx, window);
    shown.sort();
    assert_eq!(shown, ["  Diary", "  Plan", "Untagged", "work"]);

    choose_view(&mut cx, window, 294., "Tag A-Z");
    assert_eq!(rows(&mut cx, window), ["Untagged", "  Diary", "work", "  Plan"]);
    press(&mut cx, window, "end left left");
    assert_eq!(
        rows(&mut cx, window),
        ["Untagged", "  Diary", "work"],
        "Left goes to the group and closes it"
    );
    choose_view(&mut cx, window, 294., "Group notes by first tag");
    assert_eq!(rows(&mut cx, window), ["Diary", "Plan"]);
    assert!(read(&mut cx, window, |w, _| w.menu().is_some()), "the menu stays open");
    press(&mut cx, window, "escape");

    let found = |cx: &mut HeadlessAppContext| {
        read(cx, window, |w, _| w.finder_results().iter().map(|r| r.title.clone()).collect::<Vec<_>>())
    };
    choose_view(&mut cx, window, 294., "2026");
    assert_eq!(found(&mut cx), ["Plan"]);
    press(&mut cx, window, "escape");
    let saved = hackdesk_rs::preferences::Preferences::load(dir.path());
    assert_eq!(saved.views["hackmd:"].tags, ["2026"]);
    choose_view(&mut cx, window, 376., "Reset View");
    assert_eq!(found(&mut cx), [""; 0]);
    choose_view(&mut cx, window, 294., "Owner");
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

    fake.change_elsewhere("n1", |note| note.content = "theirs".into());
    press(&mut cx, window, "z");
    press(&mut cx, window, SAVE);
    assert_eq!(fake.content("n1"), "theirs");
    assert!(is_dirty(&mut cx, window));
    assert_eq!(text(&mut cx, window), "xyz# Plan\n");
    let patches = fake.requests().iter().filter(|r| r.starts_with("Patch")).count();
    assert_eq!(patches, 2);
}

#[test]
fn edits_stay_until_hackmd_answers_with_the_latest_note() {
    let (_dir, fake, mut cx, window) = signed_in();
    open_plan(&mut cx, window);
    press(&mut cx, window, "x");
    fake.change_elsewhere("n1", |note| note.content = "theirs".into());
    press(&mut cx, window, SAVE);

    // The comparison says that it could not read the note, and can be tried again.
    let compared = |cx: &mut HeadlessAppContext| {
        read(cx, window, |w, cx| match w.note_dialog() {
            Some(NoteDialog::Compare(dialog)) => dialog.read(cx).comparison().is_some(),
            _ => panic!("no comparison"),
        })
    };
    *fake.refuses.lock().unwrap() = true;
    click(&mut cx, window, (700., 131.), MouseButton::Left, 1);
    assert!(!compared(&mut cx));
    *fake.refuses.lock().unwrap() = false;
    press(&mut cx, window, "tab enter");
    assert!(compared(&mut cx));
    press(&mut cx, window, "escape");

    let reload = (850., 131.);
    *fake.refuses.lock().unwrap() = true;
    click(&mut cx, window, reload, MouseButton::Left, 1);
    assert_eq!(text(&mut cx, window), "x# Plan\n");
    assert!(
        notices(&mut cx, window)[0].starts_with("Could not load the latest note, so your draft was kept.")
    );
    *fake.refuses.lock().unwrap() = false;

    // The edits as a new note. The note keeps them until it is read again.
    click(&mut cx, window, (1000., 131.), MouseButton::Left, 1);
    assert_eq!(tabs(&mut cx, window), ["Diary", "Plan", "Untitled"]);
    assert_eq!(text(&mut cx, window), "x# Plan\n");
    update(&mut cx, window, |w, window, cx| w.open_note("n1", window, cx));
    click(&mut cx, window, reload, MouseButton::Left, 1);
    assert_eq!(text(&mut cx, window), "theirs");
    assert!(!is_dirty(&mut cx, window));
}

#[test]
fn a_rename_on_hackmd_is_no_conflict() {
    let (_dir, fake, mut cx, window) = signed_in();
    open_plan(&mut cx, window);
    fake.change_elsewhere("n1", |note| note.title = "Goals".into());
    press(&mut cx, window, "x");
    press(&mut cx, window, SAVE);
    assert_eq!(fake.content("n1"), "x# Plan\n");
    assert!(!is_dirty(&mut cx, window));
    assert_eq!(tabs(&mut cx, window), ["Diary", "Goals"]);
}

#[test]
fn notes_are_renamed_moved_and_duplicated_on_hackmd() {
    let (_dir, fake, mut cx, window) = signed_in_to(FakeHackmd::new().with_folder("f1", "Trips"));
    open_plan(&mut cx, window);
    let rename = |w: &mut Workbench, window: &mut gpui::Window, cx: &mut gpui::Context<Workbench>| {
        w.run("rename-note", window, cx)
    };
    update(&mut cx, window, rename);
    press(&mut cx, window, "G o a l s enter");
    assert_eq!(fake.note("n1").title, "Goals");
    assert_eq!(tabs(&mut cx, window), ["Diary", "Goals"]);

    update(&mut cx, window, |w, window, cx| w.run("move-note-to-folder", window, cx));
    press(&mut cx, window, "T r i p s enter");
    assert_eq!(fake.note("n1").folder.as_deref(), Some("f1"));
    let shown = rows(&mut cx, window);
    let folder = shown.iter().position(|row| row == "Trips").unwrap();
    assert_eq!(shown[folder + 1], "  Goals");

    update(&mut cx, window, |w, window, cx| w.run("duplicate-note", window, cx));
    let copy = fake.note("n9");
    assert_eq!((copy.title.as_str(), copy.content.as_str()), ("Copy of Goals", "# Plan\n"));
    assert_eq!(copy.folder.as_deref(), Some("f1"));
    assert!(tabs(&mut cx, window).contains(&"Copy of Goals".to_owned()));
}

#[test]
fn a_deleted_personal_note_can_be_brought_back() {
    let (_dir, fake, mut cx, window) = signed_in();
    open_plan(&mut cx, window);
    update(&mut cx, window, |w, window, cx| w.run("delete-note", window, cx));
    press(&mut cx, window, "tab enter");
    assert!(fake.note("n1").deleted);
    assert_eq!(tabs(&mut cx, window), ["Diary"]);
    assert_eq!(notices(&mut cx, window), ["Note deleted."]);
    update(&mut cx, window, |w, window, cx| w.press_notice(window, cx));
    assert!(!fake.note("n1").deleted);
    assert!(notices(&mut cx, window).contains(&"Restored “Plan”.".to_owned()));
}

#[test]
fn folders_are_created_renamed_and_deleted_on_hackmd() {
    let (_dir, fake, mut cx, window) = signed_in();
    update(&mut cx, window, |w, _, cx| w.switch_workspace(Workspace::personal(), cx));
    update(&mut cx, window, |w, window, cx| w.run("new-folder", window, cx));
    press(&mut cx, window, "T r i p s enter");
    let name = |fake: &FakeHackmd| fake.folders.lock().unwrap().get("f1").map(|f| f["name"].clone());
    assert_eq!(name(&fake), Some(json!("Trips")));
    assert!(rows(&mut cx, window).contains(&"Trips".to_owned()));
    update(&mut cx, window, |w, window, cx| w.run("delete-folder", window, cx));
    press(&mut cx, window, "tab enter");
    assert_eq!(name(&fake), None);
}

/// Drags a row of the sidebar onto another; `at` is how far down the other row, from 0 to 1.
fn drag_row(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>, row: &str, onto: &str, at: f32) {
    let shown = rows(cx, window);
    let top = |name: &str| 132. + 34. * shown.iter().position(|r| r.trim() == name).unwrap() as f32;
    let (from, to) = ((150., top(row) + 17.), (150., top(onto) + 34. * at));
    drag(cx, window, from, &[(150., from.1 + 6.), (150., to.1 - 1.), to]);
    release(cx, window, to);
}

#[test]
fn notes_and_folders_are_dragged_to_other_places() {
    let fake = FakeHackmd::new().with_folder("f1", "Trips").with_folder("f2", "Home");
    let (_dir, fake, mut cx, window) = signed_in_to(fake);
    update(&mut cx, window, |w, _, cx| w.switch_workspace(Workspace::personal(), cx));
    let folders = |cx: &mut _| {
        let is_folder = |r: &String| ["Trips", "Home"].contains(&r.trim());
        rows(cx, window).into_iter().filter(is_folder).collect::<Vec<_>>()
    };
    assert_eq!(folders(&mut cx), ["Home", "Trips"]);

    drag_row(&mut cx, window, "Plan", "Trips", 0.5);
    assert_eq!(fake.note("n1").folder.as_deref(), Some("f1"));

    drag_row(&mut cx, window, "Trips", "Home", 0.1);
    assert_eq!(folders(&mut cx), ["Trips", "Home"], "above Home");
    assert_eq!(*fake.order.lock().unwrap(), json!({"root": ["f1", "f2"]}));

    update(&mut cx, window, |w, _, cx| w.toggle_folder("f1", cx));
    drag_row(&mut cx, window, "Home", "Trips", 0.5);
    assert_eq!(fake.folders.lock().unwrap()["f2"]["parentId"], "f1");
    assert_eq!(folders(&mut cx), ["Trips", "  Home"]);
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
fn an_opened_note_is_read_and_found_without_a_connection() {
    let fake = FakeHackmd::new();
    fake.change_elsewhere("n1", |note| note.content = "# Plan\nzebra".into());
    let (dir, fake, mut cx, window) = signed_in_to(fake);
    open_plan(&mut cx, window);
    assert_eq!(find(&mut cx, window, "zebra"), ["Plan"]);
    drop(cx);

    *fake.refuses.lock().unwrap() = true;
    let (mut cx, window) = open_workbench(dir.path());
    let account = Account::new(Arc::new(fake.clone()), "secret".into(), TokenOrigin::Env);
    update(&mut cx, window, |w, _, cx| w.set_account(Some(account), cx));
    open_plan(&mut cx, window);
    let status = |cx: &mut HeadlessAppContext| {
        read(cx, window, |w, _| w.desk.status(w.desk.tabs.active_tab().unwrap()))
    };
    assert_eq!(text(&mut cx, window), "# Plan\nzebra");
    assert_eq!(status(&mut cx), Status::Cached);
    let cached = |w: &Workbench, _: &gpui::App| w.problem().map(|problem| problem.cached);
    assert_eq!(read(&mut cx, window, cached), Some(true), "the sidebar says so");
    assert!(notices(&mut cx, window).is_empty());
    assert_eq!(find(&mut cx, window, "zebra"), ["Plan"]);
    find(&mut cx, window, "");

    // Once HackMD answers, the note is as it is there.
    *fake.refuses.lock().unwrap() = false;
    fake.change_elsewhere("n1", |note| note.content = "# Plan\ngiraffe".into());
    update(&mut cx, window, |w, _, cx| w.load_notes(cx));
    assert_eq!(text(&mut cx, window), "# Plan\ngiraffe");
    assert_eq!(status(&mut cx), Status::Saved);
    assert_eq!(read(&mut cx, window, cached), None);
}

#[test]
fn an_edit_of_a_kept_copy_does_not_replace_newer_text() {
    let (dir, fake, mut cx, window) = signed_in();
    open_plan(&mut cx, window);
    drop(cx);
    *fake.refuses.lock().unwrap() = true;
    let (mut cx, window) = open_workbench(dir.path());
    let account = Account::new(Arc::new(fake.clone()), "secret".into(), TokenOrigin::Env);
    update(&mut cx, window, |w, _, cx| w.set_account(Some(account), cx));
    open_plan(&mut cx, window);
    press(&mut cx, window, "x");

    *fake.refuses.lock().unwrap() = false;
    fake.change_elsewhere("n1", |note| note.content = "newer".into());
    press(&mut cx, window, SAVE);
    assert_eq!(fake.content("n1"), "newer");
    assert!(is_dirty(&mut cx, window));
}

#[test]
fn kept_copies_are_cleared_by_the_user() {
    let (_dir, fake, mut cx, window) = signed_in();
    let content = "# Plan\nzebra";
    fake.change_elsewhere("n1", |note| note.content = content.into());
    open_plan(&mut cx, window);
    update(&mut cx, window, |w, window, cx| w.run("clear-offline-copies", window, cx));
    press(&mut cx, window, "space"); // Cancel.
    assert_eq!(find(&mut cx, window, "zebra"), ["Plan"]);
    update(&mut cx, window, |w, window, cx| w.run("clear-offline-copies", window, cx));
    press(&mut cx, window, "tab space");
    assert!(find(&mut cx, window, "zebra").is_empty());
    assert_eq!(notices(&mut cx, window), ["Offline copies cleared."]);

    // With the setting off, nothing more is kept.
    update(&mut cx, window, |w, window, cx| w.open_settings(Page::General, window, cx));
    let off = Update { offline: Some(Offline { keep_hackmd_notes: false }), ..Update::default() };
    let settings = read(&mut cx, window, |w, _| w.settings_dialog().unwrap().clone());
    cx.update(|app| {
        settings.update(app, |_, cx| cx.emit(SettingsDialogEvent::Update(Box::new(off))));
    });
    press(&mut cx, window, "escape");
    update(&mut cx, window, |w, window, cx| w.open_note("n2", window, cx));
    assert!(find(&mut cx, window, "zebra").is_empty());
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

#[test]
fn the_history_lists_notes_of_every_workspace_until_they_are_removed() {
    let (dir, _fake, mut cx, window) = signed_in();
    update(&mut cx, window, |w, _, cx| w.switch_workspace(Workspace::personal(), cx));
    update(&mut cx, window, |w, window, cx| w.run("go-history", window, cx));
    let mut shown = rows(&mut cx, window);
    shown.sort();
    assert_eq!(shown, ["Diary", "Lab notes", "Plan"]);

    let lab = rows(&mut cx, window).iter().position(|r| r == "Lab notes").unwrap();
    let place = (150., 149. + 34. * lab as f32);
    click(&mut cx, window, place, MouseButton::Left, 1);
    assert_eq!(text(&mut cx, window), "# Lab notes\n", "it is read from its team");

    click(&mut cx, window, place, MouseButton::Right, 1);
    press(&mut cx, window, "up enter");
    assert!(!rows(&mut cx, window).contains(&"Lab notes".to_owned()));
    let saved = hackdesk_rs::preferences::Preferences::load(dir.path());
    assert!(saved.removed_from_history["u1"].contains("t1"));

    let diary = rows(&mut cx, window).iter().position(|r| r == "Diary").unwrap();
    click(&mut cx, window, (150., 149. + 34. * diary as f32), MouseButton::Left, 1);
    update(&mut cx, window, |w, window, cx| w.run("focus-previous-tab", window, cx));
    assert!(rows(&mut cx, window).contains(&"Lab notes".to_owned()), "opening it again lists it again");
}

#[test]
fn deleted_notes_are_restored_from_the_trash() {
    let (_dir, fake, mut cx, window) = signed_in();
    fake.change_elsewhere("n1", |note| note.deleted = true);
    fake.change_elsewhere("n2", |note| note.deleted = true);
    update(&mut cx, window, |w, _, cx| w.switch_workspace(Workspace::personal(), cx));
    update(&mut cx, window, |w, window, cx| w.run("show-trash", window, cx));
    let trashed = |cx: &mut HeadlessAppContext| {
        let owned = |(title, on): (&str, bool)| (title.to_owned(), on);
        read(cx, window, |w, _| w.trashed().into_iter().map(owned).collect::<Vec<_>>())
    };
    assert_eq!(trashed(&mut cx), [("Plan".into(), false), ("Diary".into(), false)]);

    // Restores the first with the button of its row.
    click(&mut cx, window, (360., 144.), MouseButton::Left, 1);
    assert!(!fake.note("n1").deleted);
    assert_eq!(trashed(&mut cx), [("Diary".into(), false)]);
    assert_eq!(notices(&mut cx, window), ["Restored “Plan”."]);
    click(&mut cx, window, (150., 144.), MouseButton::Left, 1);
    assert_eq!(trashed(&mut cx), [("Diary".into(), true)]);

    // "Open" in the notification.
    update(&mut cx, window, |w, window, cx| w.press_notice(window, cx));
    assert_eq!(text(&mut cx, window), "# Plan\n");
    assert_eq!(rows(&mut cx, window).last().unwrap(), "  Plan");
}

#[test]
fn an_embedded_note_opens_in_a_tab() {
    let (_dir, _fake, mut cx, window) = signed_in();
    open_plan(&mut cx, window);
    let open = |cx: &mut HeadlessAppContext, target: &str| {
        let editor = read(cx, window, |w, _| w.active_editor().unwrap().clone());
        let embed = Embed { kind: LinkKind::Embed, target: target.into() };
        cx.update(|app| editor.update(app, |_, cx| cx.emit(EditorEvent::OpenCard(embed))));
        redraw(cx, window);
        redraw(cx, window);
    };
    // HackMD knows it: a note of a team, while My Workspace is shown.
    open(&mut cx, "t1");
    assert_eq!(tabs(&mut cx, window), ["Diary", "Plan", "Lab notes"]);
    assert_eq!(text(&mut cx, window), "# Lab notes\n");
    open(&mut cx, "gone");
    assert_eq!(notices(&mut cx, window), ["Could not find the embedded note “gone”."]);
}

#[test]
fn a_note_published_as_a_book_opens_as_one() {
    let fake = FakeHackmd::new();
    let text = "- [Plan](/n1)\n- [Lab](https://hackmd.io/t1)\n";
    let about = [("publishType".to_owned(), json!("book"))].into_iter().collect();
    let book =
        Stored { title: "Handbook".into(), content: text.into(), version: 1, about, ..Default::default() };
    fake.notes.lock().unwrap().insert("b1".into(), book);
    let (_dir, _fake, mut cx, window) = signed_in_to(fake);
    open_plan(&mut cx, window);
    let place = |cx: &mut HeadlessAppContext| {
        redraw(cx, window);
        read(cx, window, |w, _| w.open_chapters().map(|(_, at)| at))
    };
    let run = |cx: &mut HeadlessAppContext, id: &str| {
        update(cx, window, |w, window, cx| w.run(id, window, cx));
        redraw(cx, window);
        redraw(cx, window);
    };
    assert_eq!(place(&mut cx), None);
    common::workbench::open_note(&mut cx, window, "Handbook");
    assert_eq!(place(&mut cx), Some(0));
    // Closed, it stays closed while it is shown.
    run(&mut cx, "close-book");
    assert_eq!(place(&mut cx), None);
    run(&mut cx, "focus-previous-tab");
    run(&mut cx, "focus-next-tab");
    assert_eq!(place(&mut cx), Some(0));

    // Its links are those of hackmd.io, to notes of any workspace.
    for (at, note) in [(1, "# Plan\n"), (2, "# Lab notes\n")] {
        run(&mut cx, "next-chapter");
        assert_eq!(place(&mut cx), Some(at));
        assert_eq!(common::workbench::text(&mut cx, window), note);
    }
}

#[test]
fn the_links_copied_are_those_of_hackmd() {
    let (_dir, _fake, mut cx, window) = signed_in();
    open_plan(&mut cx, window);
    let copied = |cx: &mut HeadlessAppContext, command: &str| {
        update(cx, window, |w, window, cx| w.run(command, window, cx));
        cx.update(|app| app.read_from_clipboard().and_then(|c| c.text()).unwrap())
    };
    assert_eq!(copied(&mut cx, "copy-note-link"), "https://hackmd.io/n1");
    assert_eq!(copied(&mut cx, "copy-markdown-link"), "[Plan](https://hackmd.io/n1)");
}

#[test]
fn a_note_saved_as_a_template_starts_new_notes_on_hackmd() {
    let (_dir, fake, mut cx, window) = signed_in();
    open_plan(&mut cx, window);
    let run = |cx: &mut HeadlessAppContext, id: &'static str| {
        update(cx, window, |w, window, cx| w.run(id, window, cx));
        redraw(cx, window);
    };
    run(&mut cx, "save-as-template");
    assert_eq!(notices(&mut cx, window), ["Saved “Plan” to Templates."]);
    let folder = fake.folders.lock().unwrap().values().next().cloned().unwrap();
    assert_eq!(folder["name"], "Templates");
    let in_folder = |fake: &FakeHackmd| {
        let notes = fake.notes.lock().unwrap();
        notes.values().filter(|n| n.folder.as_deref() == folder["id"].as_str()).count()
    };
    assert_eq!(in_folder(&fake), 1);
    // The folder is used again.
    run(&mut cx, "save-as-template");
    assert_eq!((in_folder(&fake), fake.folders.lock().unwrap().len()), (2, 1));

    run(&mut cx, "new-note-from-template");
    press(&mut cx, window, "enter");
    redraw(&mut cx, window);
    assert!(read(&mut cx, window, |w, _| w.note_dialog().is_none()));
    assert_eq!(text(&mut cx, window), "# Plan\n");
    assert!(is_dirty(&mut cx, window), "it is a draft");
}

/// Pastes a picture into the active editor.
fn paste_image(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) {
    let image = gpui::Image::from_bytes(gpui::ImageFormat::Png, vec![1, 2, 3]);
    cx.update(|cx| cx.write_to_clipboard(gpui::ClipboardItem::new_image(&image)));
    press(cx, window, if cfg!(target_os = "macos") { "cmd-v" } else { "ctrl-v" });
}

#[test]
fn an_uploaded_image_gets_to_its_place_in_the_note() {
    const LINK: &str = "![image.png](https://hackmd.io/_uploads/a.png)";
    let (_dir, fake, mut cx, window) = signed_in();
    open_plan(&mut cx, window);
    fake.hold();
    paste_image(&mut cx, window);
    let waiting = text(&mut cx, window);
    assert!(waiting.starts_with("![Uploading image ") && waiting.ends_with("...]()# Plan\n"), "{waiting}");
    // The note is edited and left meanwhile.
    press(&mut cx, window, "x");
    update(&mut cx, window, |w, window, cx| w.open_note("n2", window, cx));
    update(&mut cx, window, |w, _, cx| w.switch_workspace(Workspace::Local, cx));
    fake.release();
    redraw(&mut cx, window);
    update(&mut cx, window, |w, _, cx| w.switch_workspace(Workspace::personal(), cx));
    update(&mut cx, window, |w, window, cx| w.open_note("n1", window, cx));
    assert_eq!(text(&mut cx, window), format!("{LINK}x# Plan\n"));
    assert!(is_dirty(&mut cx, window));
    assert_eq!(notices(&mut cx, window).len(), 0);
}

#[test]
fn an_upload_is_cancelled_or_finds_its_place_changed() {
    let (_dir, fake, mut cx, window) = signed_in();
    open_plan(&mut cx, window);
    fake.hold();
    paste_image(&mut cx, window);
    let uploading = |cx: &mut HeadlessAppContext| {
        read(cx, window, |w, _| w.is_uploading(w.desk.tabs.active_tab().unwrap().id))
    };
    assert!(uploading(&mut cx));
    click(&mut cx, window, (1061., 66.), MouseButton::Left, 1);
    let menu = read(&mut cx, window, |w, _| w.menu().cloned()).expect("the menu of the note");
    let labels = read(&mut cx, window, |_, app| menu.read(app).labels());
    assert!(labels.contains(&"Cancel Image Upload".into()), "{labels:?}");
    let steps = labels.iter().position(|label| label == "Cancel Image Upload").unwrap();
    for _ in 0..=steps {
        press(&mut cx, window, "down");
    }
    press(&mut cx, window, "enter");
    assert!(!uploading(&mut cx));
    assert_eq!(text(&mut cx, window), "# Plan\n");
    assert_eq!(notices(&mut cx, window), ["Image upload cancelled. It may have reached HackMD."]);

    paste_image(&mut cx, window);
    press(&mut cx, window, "backspace");
    fake.release();
    redraw(&mut cx, window);
    let last = notices(&mut cx, window).pop().unwrap();
    assert_eq!(last, "The image was uploaded, but its placeholder was changed, so it was not inserted.");
}

const UNDO: &str = if cfg!(target_os = "macos") { "cmd-z" } else { "ctrl-z" };
const REDO: &str = if cfg!(target_os = "macos") { "cmd-shift-z" } else { "ctrl-shift-z" };

/// Right-clicks a row and closes its menu, which leaves the keyboard on it.
fn focus_row(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>, name: &str) {
    let row = rows(cx, window).iter().position(|r| r.trim() == name).unwrap();
    click(cx, window, (150., 149. + 34. * row as f32), MouseButton::Right, 1);
    press(cx, window, "escape");
}

// move-undo.spec.ts: "a move on HackMD is taken back"
#[test]
fn a_move_on_hackmd_is_taken_back_and_made_again() {
    let fake = FakeHackmd::new().with_folder("f1", "Trips").with_folder("f2", "Home");
    let (_dir, fake, mut cx, window) = signed_in_to(fake);
    update(&mut cx, window, |w, _, cx| w.switch_workspace(Workspace::personal(), cx));
    let folders = |cx: &mut _| {
        let is_folder = |r: &String| ["Trips", "Home"].contains(&r.trim());
        rows(cx, window).into_iter().filter(is_folder).collect::<Vec<_>>()
    };
    let before = folders(&mut cx);
    drag_row(&mut cx, window, "Plan", "Trips", 0.5);
    drag_row(&mut cx, window, &before[0].clone(), &before[1].clone(), 0.9);
    let after = folders(&mut cx);
    assert_eq!(after, [before[1].clone(), before[0].clone()]);

    press(&mut cx, window, UNDO);
    assert_eq!(folders(&mut cx), before, "folders go back to where they were among the others");
    assert_eq!(fake.note("n1").folder.as_deref(), Some("f1"));
    press(&mut cx, window, UNDO);
    assert_eq!(fake.note("n1").folder, None);
    press(&mut cx, window, REDO);
    press(&mut cx, window, REDO);
    assert_eq!(fake.note("n1").folder.as_deref(), Some("f1"));
    assert_eq!(folders(&mut cx), after);
}

// multi-select.spec.ts: "several notes on HackMD are moved and deleted together, and brought back"
#[test]
fn several_notes_on_hackmd_are_moved_and_deleted_together_and_brought_back() {
    let (_dir, fake, mut cx, window) = signed_in_to(FakeHackmd::new().with_folder("f1", "Trips"));
    update(&mut cx, window, |w, _, cx| w.switch_workspace(Workspace::personal(), cx));
    // Each is under its tag, which is not selected with them.
    let notes = ["Diary", "Plan"];
    let ids = ["n1", "n2"];

    focus_row(&mut cx, window, notes[0]);
    press(&mut cx, window, "shift-end");
    assert_eq!(read(&mut cx, window, |w, _| w.selected_rows()), notes);
    drag_row(&mut cx, window, notes[1], "Trips", 0.5);
    assert!(ids.iter().all(|id| fake.note(id).folder.as_deref() == Some("f1")));
    press(&mut cx, window, UNDO);
    assert!(ids.iter().all(|id| fake.note(id).folder.is_none()));

    focus_row(&mut cx, window, notes[0]);
    press(&mut cx, window, "shift-end");
    press(&mut cx, window, if cfg!(target_os = "macos") { "cmd-backspace" } else { "ctrl-backspace" });
    press(&mut cx, window, "tab enter");
    assert!(ids.iter().all(|id| fake.note(id).deleted));
    let count = ids.len();
    assert!(notices(&mut cx, window).contains(&format!("{count} notes deleted.")));
    update(&mut cx, window, |w, window, cx| w.press_notice(window, cx));
    assert!(ids.iter().all(|id| !fake.note(id).deleted));
    assert!(notices(&mut cx, window).contains(&format!("Restored {count} notes.")));
}

// file-drop.spec.ts: "Markdown files dropped on a HackMD workspace become notes there"
#[test]
fn markdown_files_dropped_on_hackmd_become_notes_there() {
    let (dir, fake, mut cx, window) = signed_in_to(FakeHackmd::new().with_folder("f1", "Trips"));
    update(&mut cx, window, |w, _, cx| w.switch_workspace(Workspace::personal(), cx));
    let other = dir.path().join("other");
    std::fs::create_dir_all(other.join("Album")).unwrap();
    std::fs::write(other.join("agenda.md"), "# Next week #\n").unwrap();
    std::fs::write(other.join("list.txt"), "milk\n").unwrap();
    let files = ["agenda.md", "list.txt", "Album"].map(|name| other.join(name));
    let row = rows(&mut cx, window).iter().position(|r| r == "Trips").unwrap();
    let at = (150., 149. + 34. * row as f32);
    hold_files(&mut cx, window, &files, at);
    drop_files(&mut cx, window, at);
    for title in ["Next week", "list"] {
        let id = note_id(&mut cx, window, title);
        assert_eq!(fake.note(&id).folder.as_deref(), Some("f1"), "{title}");
    }
    let notices = notices(&mut cx, window);
    let folders = "Folders can’t be added to HackMD. Add Markdown files instead.".to_owned();
    assert!(notices.contains(&folders) && notices.contains(&"Added 2 items.".to_owned()), "{notices:?}");
}
