# hackdesk-rs

An experimental port of [HackDesk](https://github.com/EastSun5566/hackdesk), the desktop app for
HackMD, from Electron + React + CodeMirror to native Rust on
[GPUI](https://github.com/zed-industries/gpui).

![The workbench: the sidebar, tabs and a note in the live preview](docs/workbench.png)

The Markdown source is the only truth: the document is one `String`, saving writes it back
unchanged, and the preview is decoration on top. The line with the cursor shows its source; every
other line hides its Markdown punctuation (`**`, `# `, `](url)`), as HackDesk does today.

![Cursor in the first paragraph](docs/cursor-in-paragraph.png)

![The workbench in the dark theme](docs/workbench-dark.png)

**Status: an early preview.** It opens a Local Vault folder or a HackMD workspace, and edits, saves
and organizes notes with tabs, panes, Quick Open, the command palette, full-text search, an outline,
backlinks and HackDesk's themes. Text that is not saved yet is kept on disk. Slides play in a
note's tab or in a window of their own. The editor also takes the keys of Vim, Emacs, Helix and
Kakoune. Files and folders go in and out of the sidebar
as in Finder: dragged, copied or pasted, one or several, and moves can be undone. Cmd-K on a selection asks an AI tool that is set up on this computer, such as Claude or Codex, and its answer shows in the text until you accept it. Dictation and more than one window are not ported yet. [MIGRATION.md](MIGRATION.md) tracks every HackDesk test and the known differences.

## Run

```sh
git submodule update --init    # once: Kakoune's source
cargo run                      # the workbench, over HackDesk's Local Vault folder
cargo run -- path/to/folder    # the workbench, over this folder for this run
cargo run -- path/to/note.md   # one note in an editor
```

Needs a recent stable Rust (GPUI tracks the latest), a C++23 compiler (Clang 18 and GCC 13 work) and
`patch`. On Linux, install `libxkbcommon-dev`,
`libxkbcommon-x11-dev`, `libwayland-dev`, `libgtk-3-dev`, `libwebkit2gtk-4.1-dev` and a Vulkan
driver. Slides need X11 there.

Keys: arrows (with Shift to select), Home/End, Cmd/Ctrl + A, C, X, V, Z, Shift+Z, S, Q.

## Download a build

Download the macOS app (Apple silicon and Intel) or the Linux binary from
[Releases](https://github.com/EastSun5566/hackdesk-rs/releases). The
[Package workflow](.github/workflows/package.yml) builds them when a version tag is pushed, and
publishes the release. To release, bump `version` in `Cargo.toml`, then push a matching tag:
`git tag v0.1.4 && git push origin v0.1.4`. To
build the app on a Mac yourself, run `scripts/bundle-macos.sh`; it writes
`dist/HackDesk Preview.app`.

The app is called HackDesk Preview, so it sits next to HackDesk rather than replacing it. It is
not signed with a Developer ID, so macOS blocks it after a download. To open it, either:

- open it once, then choose Open Anyway in System Settings › Privacy & Security; or
- remove the download mark: `xattr -dr com.apple.quarantine "/Applications/HackDesk Preview.app"`.

It reads and saves HackDesk's settings file (`~/.hackdesk/settings.json`), but never its tokens.
To keep HackDesk's settings apart, start it from a terminal with another folder:
`HACKDESK_RS_HOME=/tmp/hd-try "/Applications/HackDesk Preview.app/Contents/MacOS/hackdesk-rs"`.

## Test

```sh
cargo test                                        # logic, layout and input method tests
cargo test --test screenshot -- --nocapture       # PNGs in .local/shots/, no screen needed
cargo test --release --test perf -- --ignored --nocapture
```

## How it works

A Cargo workspace. Everything under `crates/` works without a window and is tested on its own;
each module starts with a comment that explains it.

| Path | What it does |
|---|---|
| `crates/document` | The source text, the selection, undo and completions. |
| `crates/markdown` | Markdown and HackMD-flavoured syntax per line, and the map between source and display offsets (`display.rs`). |
| `crates/settings` | HackDesk's settings file, its defaults and recovery from a damaged file. |
| `crates/vault` | Local Vault notes and folders on disk. |
| `crates/hackmd` | The HackMD API client and its offline cache. |
| `crates/ai` | Asks the AI tools on this computer: Claude, Codex, and agents that speak the [Agent Client Protocol](https://agentclientprotocol.com). |
| `crates/search` | Fuzzy ranking, the full-text note index (SQLite FTS5) and links between notes. |
| `crates/modes` | The editor's key modes: Vim, Emacs, Helix on its own `helix-core`, and Kakoune with its own engine. |
| `crates/kakoune` | [Kakoune](https://kakoune.org) itself as a library: its source, a small patch, and an interface for Rust. |
| `src/editor.rs` | The GPUI editor: keys, mouse, the input method (IME), and an element that shapes each line at its own size. |
| `src/workbench.rs` | A window: the sidebar, tabs, status line, and the dialogs over them. |
| `src/rich.rs` | Mermaid (pele-rs) and display math (katex-native) drawn to images. |

An edit goes: key or IME → `Document::replace` → `markdown::analyze` (whole document) → next
frame, for each line in view and the cursor's line, `DisplayLine::build` → `shape_text` → paint.

## References

- gpui's `crates/gpui/examples/input.rs`: the input handler, UTF-16 offsets and IME marked text.
- [Quiet](https://github.com/s1dashu/quiet-md) `src/editor/text.rs`: one custom element per block
  of rich text, with a layout cache for hit-testing; the undo-by-snapshot approach.
- Zed `crates/markdown/src/parser.rs`: pulldown-cmark events with source offsets.
- HackDesk `src/components/hackmd-live-preview/inline-preview.ts`: which syntax hides on inactive
  lines.

See [FINDINGS.md](FINDINGS.md) for what this prototype answers and what it does not, and
[MIGRATION.md](MIGRATION.md) for the plan and the ledger of HackDesk tests to port
(`cargo xtask ledger ../hackdesk` refreshes it).

## License

AGPL-3.0, the same as HackDesk. See [LICENSE](LICENSE). The app icon (`assets/icon.icns`) is
HackDesk's.

The icons in `assets/icons/` are [Lucide](https://lucide.dev)'s (ISC). The fonts in `assets/fonts/`
are Inter, Source Code Pro and Font Awesome 4.7 (all SIL OFL 1.1). Each folder has the licence.

`crates/kakoune/kakoune` is a submodule with Kakoune's source (public domain). How it is embedded comes
from [kakoune-wasm](https://github.com/Yukaii/codemirror-kakoune) (MIT, see
`crates/kakoune/LICENSE-kakoune-wasm`).

Helix mode uses [Helix](https://github.com/helix-editor/helix)'s `helix-core` (MPL-2.0). The files in
`crates/modes/src/helix/` that say so follow Helix's own commands and are under the MPL-2.0 too.
