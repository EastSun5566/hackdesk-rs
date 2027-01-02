//! A headless GPUI app with real text shaping and, where available, a GPU renderer.

use gpui::{
    AppContext, ExternalPaths, FileDropEvent, Focusable, HeadlessAppContext, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, WindowHandle, point, px, size,
};
use hackdesk_rs::assets::Assets;
use hackdesk_rs::editor::Editor;
use hackdesk_rs::workbench::Workbench;
use std::sync::Arc;

pub fn text_system() -> Arc<dyn gpui::PlatformTextSystem> {
    #[cfg(target_os = "linux")]
    return Arc::new(gpui_renderer_wgpu::CosmicTextSystem::new("Inter"));
    #[cfg(not(target_os = "linux"))]
    return gpui_platform::current_platform(true).text_system();
}

/// Open `text` in an editor window with the cursor at `cursor`, and draw it.
#[allow(dead_code, reason = "each test binary compiles this module; not all of them use it")]
pub fn open(text: &str, cursor: usize) -> (HeadlessAppContext, WindowHandle<Editor>) {
    let mut cx = HeadlessAppContext::with_platform(
        text_system(),
        Arc::new(Assets),
        gpui_platform::current_headless_renderer,
    );
    cx.update(hackdesk_rs::init);
    let text = text.to_string();
    let window = cx
        .open_window(size(px(900.), px(1500.)), |window, cx| {
            let editor = cx.new(|cx| Editor::new(text, None, cx));
            editor.update(cx, |e, _| e.doc.move_to(cursor, false));
            window.focus(&editor.focus_handle(cx), cx);
            editor
        })
        .unwrap();
    redraw(&mut cx, window);
    (cx, window)
}

/// Draw again, so the frame reflects the latest state.
pub fn redraw<V: 'static>(cx: &mut HeadlessAppContext, window: WindowHandle<V>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, _| window.refresh()).unwrap();
    cx.run_until_parked();
}

/// Press keys, separated by spaces, as the keyboard would: `"enter"`, `"ctrl-space"`, `"a"`.
/// A key with no binding types its character.
#[allow(dead_code, reason = "each test binary compiles this module; not all of them press keys")]
pub fn press<V: 'static>(cx: &mut HeadlessAppContext, window: WindowHandle<V>, keys: &'static str) {
    for key in keys.split(' ') {
        let Ok(keystroke) = gpui::Keystroke::parse(key) else { panic!("not a key: {key}") };
        let up = PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke: keystroke.clone() });
        cx.update_window(window.into(), |_, window, cx| window.dispatch_keystroke(keystroke, cx)).unwrap();
        redraw(cx, window);
        // A focused button runs when the key goes up.
        cx.update_window(window.into(), |_, window, cx| window.dispatch_event(up, cx)).unwrap();
        redraw(cx, window);
    }
}

/// Change which keys like Command are down.
#[allow(dead_code, reason = "each test binary compiles this module; not all of them hold keys")]
pub fn hold<V: 'static>(cx: &mut HeadlessAppContext, window: WindowHandle<V>, modifiers: Modifiers) {
    let event = gpui::ModifiersChangedEvent { modifiers, ..Default::default() };
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(PlatformInput::ModifiersChanged(event), cx)
    })
    .unwrap();
    redraw(cx, window);
}

/// Click `count` times at a point in the window.
#[allow(dead_code, reason = "each test binary compiles this module; not all of them use the mouse")]
pub fn click<V: 'static>(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<V>,
    at: (f32, f32),
    button: MouseButton,
    count: usize,
) {
    click_with(cx, window, at, button, count, Modifiers::default());
}

/// [`click`] with keys held.
#[allow(dead_code, reason = "each test binary compiles this module; not all of them use the mouse")]
pub fn click_with<V: 'static>(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<V>,
    (x, y): (f32, f32),
    button: MouseButton,
    count: usize,
    modifiers: Modifiers,
) {
    let position = point(px(x), px(y));
    // Drawn before the press, and once more for the buttons that only appear under the pointer.
    hover(cx, window, (x, y));
    redraw(cx, window);
    let mut send = |event: PlatformInput| {
        cx.update_window(window.into(), |_, window, cx| window.dispatch_event(event, cx)).unwrap();
    };
    for click_count in 1..=count {
        let down = MouseDownEvent { button, position, modifiers, click_count, first_mouse: false };
        send(PlatformInput::MouseDown(down));
        send(PlatformInput::MouseUp(MouseUpEvent { button, position, modifiers, click_count }));
    }
    redraw(cx, window);
}

/// Hold the left button at a point and move to others, without letting go. [`release`] ends it.
#[allow(dead_code, reason = "each test binary compiles this module; not all of them use the mouse")]
pub fn drag<V: 'static>(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<V>,
    from: (f32, f32),
    through: &[(f32, f32)],
) {
    let at = |(x, y): (f32, f32)| point(px(x), px(y));
    let modifiers = Modifiers::default();
    let button = MouseButton::Left;
    let mut send = |event: PlatformInput| {
        cx.update_window(window.into(), |_, window, cx| window.dispatch_event(event, cx)).unwrap();
        redraw(cx, window);
    };
    let moved = |to, pressed_button| {
        PlatformInput::MouseMove(MouseMoveEvent { position: at(to), pressed_button, modifiers })
    };
    let down = MouseDownEvent { button, position: at(from), modifiers, click_count: 1, first_mouse: false };
    send(moved(from, None));
    send(PlatformInput::MouseDown(down));
    for to in through {
        send(moved(*to, Some(button)));
    }
}

/// Let go of the left button.
#[allow(dead_code, reason = "each test binary compiles this module; not all of them use the mouse")]
pub fn release<V: 'static>(cx: &mut HeadlessAppContext, window: WindowHandle<V>, (x, y): (f32, f32)) {
    let event = MouseUpEvent { position: point(px(x), px(y)), click_count: 1, ..Default::default() };
    cx.update_window(window.into(), |_, window, cx| window.dispatch_event(PlatformInput::MouseUp(event), cx))
        .unwrap();
    redraw(cx, window);
}

/// Holds files from another app at a point, as the system does for a drag. [`drop_files`] lets go.
#[allow(dead_code, reason = "each test binary compiles this module; not all of them use files")]
pub fn hold_files<V: 'static>(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<V>,
    files: &[std::path::PathBuf],
    (x, y): (f32, f32),
) {
    let (position, paths) = (point(px(x), px(y)), ExternalPaths(files.iter().cloned().collect()));
    for event in [FileDropEvent::Entered { position, paths }, FileDropEvent::Pending { position }] {
        cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_event(PlatformInput::FileDrop(event), cx)
        })
        .unwrap();
        redraw(cx, window);
    }
}

#[allow(dead_code, reason = "each test binary compiles this module; not all of them use files")]
pub fn drop_files<V: 'static>(cx: &mut HeadlessAppContext, window: WindowHandle<V>, (x, y): (f32, f32)) {
    let event = FileDropEvent::Submit { position: point(px(x), px(y)) };
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(PlatformInput::FileDrop(event), cx)
    })
    .unwrap();
    redraw(cx, window);
}

/// Move the pointer without pressing a button.
#[allow(dead_code, reason = "each test binary compiles this module; not all of them use the mouse")]
pub fn hover<V: 'static>(cx: &mut HeadlessAppContext, window: WindowHandle<V>, (x, y): (f32, f32)) {
    let position = point(px(x), px(y));
    let event = MouseMoveEvent { position, pressed_button: None, modifiers: Modifiers::default() };
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(PlatformInput::MouseMove(event), cx)
    })
    .unwrap();
    redraw(cx, window);
}

/// Open a workbench over the folder `root`, and draw it. Its settings are read from `root` too,
/// and are the defaults unless a test saves them.
#[allow(dead_code, reason = "each test binary compiles this module; not all of them use it")]
pub fn open_workbench(root: &std::path::Path) -> (HeadlessAppContext, WindowHandle<Workbench>) {
    open_workbench_with(root, Some(root))
}

/// Open a workbench with the settings in `home`, over `folder` if given, and draw it.
#[allow(dead_code, reason = "each test binary compiles this module; not all of them use it")]
pub fn open_workbench_with(
    home: &std::path::Path,
    folder: Option<&std::path::Path>,
) -> (HeadlessAppContext, WindowHandle<Workbench>) {
    open_workbench_on(None, home, folder)
}

/// [`open_workbench_with`] the keys and window frame of a platform.
#[allow(dead_code, reason = "each test binary compiles this module; not all of them use it")]
pub fn open_workbench_on(
    platform: Option<hackdesk_rs::keymap::Platform>,
    home: &std::path::Path,
    folder: Option<&std::path::Path>,
) -> (HeadlessAppContext, WindowHandle<Workbench>) {
    let mut cx = HeadlessAppContext::with_platform(
        text_system(),
        Arc::new(Assets),
        gpui_platform::current_headless_renderer,
    );
    if let Some(platform) = platform {
        cx.update(|cx| hackdesk_rs::keymap::set_platform(platform, cx));
    }
    cx.update(hackdesk_rs::init);
    let (home, folder) = (home.to_path_buf(), folder.map(|f| f.to_path_buf()));
    let window = cx
        .open_window(size(px(1100.), px(800.)), |window, cx| {
            let workbench = cx.new(|cx| Workbench::new(&home, folder, cx));
            window.focus(&workbench.focus_handle(cx), cx);
            workbench
        })
        .unwrap();
    redraw(&mut cx, window);
    (cx, window)
}

#[allow(dead_code, reason = "each test binary compiles this module; not all of them use it")]
pub mod ai;

/// Questions to ask, and things to do to, the workbench in a window.
#[allow(dead_code, reason = "each test binary compiles this module; not all of them use every one")]
pub mod workbench {
    use super::{HeadlessAppContext, WindowHandle, Workbench, redraw};
    use gpui::{App, Context, Window};

    pub fn read<R>(
        cx: &mut HeadlessAppContext,
        window: WindowHandle<Workbench>,
        f: impl FnOnce(&Workbench, &App) -> R,
    ) -> R {
        cx.update(|app| f(window.read(app).unwrap(), app))
    }

    pub fn update<R>(
        cx: &mut HeadlessAppContext,
        window: WindowHandle<Workbench>,
        f: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) -> R,
    ) -> R {
        let result = cx.update(|app| window.update(app, f).unwrap());
        redraw(cx, window);
        result
    }

    /// The titles of the open tabs, in order.
    pub fn tabs(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) -> Vec<String> {
        read(cx, window, |w, _| w.desk.titles())
    }

    /// The sidebar's rows, two spaces in for each level.
    pub fn rows(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) -> Vec<String> {
        read(cx, window, |w, _| {
            w.rows().into_iter().map(|r| format!("{}{}", "  ".repeat(r.depth), r.label)).collect()
        })
    }

    pub fn notices(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) -> Vec<String> {
        read(cx, window, |w, _| w.notices().into_iter().map(str::to_owned).collect())
    }

    /// The text in the active tab's editor.
    pub fn text(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) -> String {
        read(cx, window, |w, app| w.active_editor().expect("a note is open").read(app).doc.text.clone())
    }

    /// The active tab has unsaved text.
    pub fn is_dirty(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) -> bool {
        read(cx, window, |w, _| w.desk.is_dirty(w.desk.tabs.active_tab().expect("a tab is open")))
    }

    /// The id of the note called `title`.
    pub fn note_id(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>, title: &str) -> String {
        read(cx, window, |w, _| w.tree().notes.iter().find(|n| n.title == title).unwrap().id.clone())
    }

    /// Opens the note called `title` in a tab of its own, with the keyboard in it.
    pub fn open_note(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>, title: &str) {
        let id = note_id(cx, window, title);
        update(cx, window, |w, window, cx| w.open_note(&id, window, cx));
    }

    /// Closes every tab. A window over a folder starts with its first note open.
    pub fn close_tabs(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) {
        while let Some(tab) = read(cx, window, |w, _| w.desk.tabs.active_tab().map(|t| t.id)) {
            update(cx, window, |w, window, cx| w.close_tab(tab, window, cx));
        }
    }
}
