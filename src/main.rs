//! hackdesk-rs: an experimental native port of HackDesk on GPUI.
//!
//! `cargo run` opens the workbench over the Local Vault folder HackDesk's settings open
//! (`~/.hackdesk/settings.json`, shared with HackDesk). `cargo run -- path/to/folder` opens that
//! folder instead, for this run only; `cargo run -- path/to/note.md` opens one note on its own.
//! Set `HACKDESK_RS_HOME` to use the settings in another folder than your home folder.
//! The modules are described in `lib.rs`.

use gpui::{
    App, AppContext, Bounds, Focusable, QuitMode, TitlebarOptions, WindowBounds, WindowDecorations,
    WindowOptions, point, px, size,
};
use hackdesk_rs::Quit;
use hackdesk_rs::assets::Assets;
use hackdesk_rs::editor::Editor;
use hackdesk_rs::hackmd::Account;
use hackdesk_rs::workbench::Workbench;
use std::path::PathBuf;

/// The workbench draws its own title row: over the system's traffic lights on a Mac, and with its own
/// buttons elsewhere.
fn workbench_frame(options: WindowOptions) -> WindowOptions {
    WindowOptions {
        titlebar: Some(TitlebarOptions {
            appears_transparent: true,
            traffic_light_position: Some(point(px(14.), px(12.))),
            ..Default::default()
        }),
        window_decorations: Some(WindowDecorations::Client),
        window_min_size: Some(size(px(360.), px(220.))),
        ..options
    }
}

fn main() {
    let path = std::env::args().nth(1).map(PathBuf::from);
    let home = std::env::var_os("HACKDESK_RS_HOME")
        .map(PathBuf::from)
        .or_else(std::env::home_dir)
        .expect("a home folder");

    gpui_platform::application().with_quit_mode(QuitMode::LastWindowClosed).with_assets(Assets).run(
        move |cx: &mut App| {
            hackdesk_rs::init(cx);
            cx.on_action(|_: &Quit, cx| cx.quit());

            let bounds = Bounds::centered(None, size(px(1180.), px(760.)), cx);
            let options =
                WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
            match path {
                Some(note) if !note.is_dir() => {
                    let text = std::fs::read_to_string(&note).unwrap_or_default();
                    cx.open_window(options, |window, cx| {
                        let editor = cx.new(|cx| Editor::new(text, Some(note), cx));
                        window.focus(&editor.focus_handle(cx), cx);
                        editor
                    })
                    .detach();
                }
                folder => {
                    cx.open_window(workbench_frame(options), move |window, cx| {
                        let workbench = cx.new(|cx| {
                            let mut workbench = Workbench::new(&home, folder, cx);
                            workbench.set_account(Account::connect(&home), cx);
                            workbench.watch_folder(cx);
                            workbench
                        });
                        workbench.update(cx, |workbench, cx| workbench.follow_appearance(window, cx));
                        window.focus(&workbench.focus_handle(cx), cx);
                        workbench
                    })
                    .detach();
                }
            }
            cx.activate(true);
        },
    );
}
