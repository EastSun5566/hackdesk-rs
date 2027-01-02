# Migration

The goal is a native HackDesk that does everything the Electron app does, written as idiomatic
Rust. HackDesk's tests describe what the app does, so they are the checklist: every test is listed
in the ledger, [`migration/tests.csv`](migration/tests.csv), with the area it belongs to and
whether its behaviour has been ported.

## The ledger

Each row is one HackDesk test:

| Column | Meaning |
|---|---|
| `area` | The feature area, from [`migration/areas.txt`](migration/areas.txt) |
| `kind` | `e2e` (Playwright, `electron/e2e/`) or `unit` (Vitest) |
| `file`, `test` | Where the test is, and its full name (`describe > test`) |
| `status` | `todo`, `done` or `dropped` |
| `note` | For `done`, the Rust test that covers the behaviour; for `dropped`, why |

A test is **done** when a Rust test checks the same behaviour. The Rust test does not have to
match the HackDesk test one to one; one Rust test may cover several rows. Put its name in `note`,
for example `crates/vault: renaming_keeps_the_note_id`.

A test is **dropped** when it checks something the native app does not have, such as Electron
IPC or a React hook. Whole areas can be dropped in `areas.txt`; single tests by hand, with a reason.

### Updating it

Edit `status` and `note` by hand as behaviour is ported. To pick up tests added to HackDesk since
the last run, point the script at a HackDesk checkout:

```sh
cargo xtask ledger ../hackdesk
```

It adds new tests, removes deleted ones, keeps your `status` and `note` for the rest, and refreshes
the table below. It fails if a test file matches no area, so add a pattern to `areas.txt` first.

## Status

<!-- ledger:start -->
From HackDesk `cc9cf25`.

| Area | E2E tests | Unit tests | Done | Dropped | To do |
|---|--:|--:|--:|--:|--:|
| plugins | 19 | 194 | 0 | 0 | 213 |
| editor-input | 4 | 53 | 42 | 0 | 15 |
| editor-ai | 5 | 86 | 0 | 0 | 91 |
| dictation | 3 | 17 | 0 | 0 | 20 |
| editor-preview | 3 | 143 | 65 | 3 | 78 |
| slides-and-books | 6 | 68 | 0 | 0 | 74 |
| hackmd-account-and-api | 7 | 150 | 68 | 6 | 83 |
| saving-and-recovery | 44 | 214 | 0 | 0 | 258 |
| local-vault | 27 | 161 | 51 | 0 | 137 |
| search | 2 | 42 | 39 | 0 | 5 |
| note-actions | 2 | 138 | 0 | 0 | 140 |
| trash-and-versions | 5 | 37 | 0 | 0 | 42 |
| links-templates-comments | 5 | 37 | 7 | 0 | 35 |
| agent-bridge | 2 | 100 | 0 | 0 | 102 |
| quick-capture | 3 | 31 | 0 | 0 | 34 |
| settings-and-appearance | 3 | 213 | 78 | 1 | 137 |
| app-and-os | 30 | 179 | 0 | 0 | 209 |
| navigation-and-shortcuts | 2 | 328 | 0 | 0 | 330 |
| tabs-panes-windows | 55 | 887 | 2 | 0 | 940 |
| electron-plumbing | 1 | 99 | 0 | 100 | 0 |
| react-primitives | 0 | 36 | 0 | 36 | 0 |
| js-build-and-release | 0 | 68 | 0 | 68 | 0 |
| **Total** | 228 | 3281 | 352 | 214 | 2943 |
<!-- ledger:end -->

The count is behind for the workbench. Its behaviour was ported by comparing both apps, and has
tests of its own in `tests/` and `crates/workspace`, but most of those are not matched to their
rows yet.

## Where each area goes

The app becomes a Cargo workspace of small crates. Everything except `app` works without a window,
so most behaviour can be ported and tested before there is any UI for it.

| Crate | What it holds | Areas |
|---|---|---|
| `markdown` | Markdown analysis, HackMD syntax, the source↔display map | editor-preview, slides-and-books (parsing) |
| `document` | Text, selection, undo, completions, editor modes | editor-input |
| `settings` | The settings file, defaults, recovery from a damaged file | settings-and-appearance |
| `vault` | Local Vault notes and folders on disk, drafts and their recovery | local-vault, saving-and-recovery, note-actions, trash-and-versions, links-templates-comments |
| `hackmd` | The HackMD API, accounts, token storage, offline cache, conflict checks | hackmd-account-and-api, saving-and-recovery |
| `search` | The note index, text search, links between notes, the HackMD disk cache, fuzzy matching | search, links-templates-comments (note links) |
| `ai` | The AI tools on this computer (Claude, Codex, ACP agents) and the prompts for them | editor-ai |
| `agent-bridge` | The local server agents use to read notes and propose edits | agent-bridge |
| `workspace` | Tabs, panes, open documents, unsaved text on disk, the save queue | tabs-panes-windows, saving-and-recovery |
| `theme` | Colour tokens and the theme presets | settings-and-appearance |
| `commands` | The commands, their keys and shortcuts | navigation-and-shortcuts |
| `app` (the root crate) | GPUI views, windows, menus, shortcuts, OS integration | tabs-panes-windows, navigation-and-shortcuts, quick-capture, app-and-os, dictation, and the UI side of every other area |

The prototype's document, Markdown analysis and display map now live in `crates/document` and
`crates/markdown`; the root crate keeps the GPUI editor.

## Order

1. **`settings`, `vault`, `hackmd`, `search`.** They hold the user's data, have the most
   unit tests that port directly, and need no UI. Saving and recovery (`saving-and-recovery`) are
   the riskiest behaviour in the app, so they come early.
2. **`markdown` and `document`**, growing the prototype editor to cover `editor-preview` and
   `editor-input`, including the editor modes (see FINDINGS.md, D).
3. **`app`**: the workbench (sidebar, tabs, panes, dialogs, shortcuts), then quick capture and
   OS integration. Most E2E tests land here, as headless GPUI tests where possible.
4. **`ai`, `agent-bridge`, dictation, slides.** Slides are done, in a web view.

Within an area, port the E2E tests' behaviour first: they describe what a user sees, and the
unit tests under them often test one way of building it.

## Known differences

Checked against HackDesk `cc9cf25` (2.0.0-beta.16) by drawing the same screens in both apps, in
light and dark mode (`tests/parity.rs`).

- **Not ported yet**
  - Quick capture, dictation, Apple Intelligence, and what lets coding agents use HackDesk.
  - More than one window. So there is no "Open in a new window" and no Cmd-click for it.
  - The tray, open at login, opening Markdown files from the file manager, and updates.
  - Settings with nothing behind them are left out: app icon, quick capture,
    startup, text smoothing, translucency and workspaces.
- **Plugins**
  - What HackDesk's built-in plugins do, such as HackMD and AI, is part of the app here. User plugins
    are not supported: they are TypeScript and React, which this app cannot run.
- **AI**
  - The AI settings are in `settings.json`, where HackDesk kept them before AI became a plugin. What
    was changed in HackDesk since (`~/.hackdesk/plugin-data/hackdesk.ai.json`) is not read.
  - Only stand-ins for the tools were tested here, not the tools themselves.
- **Tokens**
  - The HackMD token comes from `HACKMD_API_TOKEN` or hackmd-cli's `~/.hackmd/config.json`. It is
    read at start and never saved. HackDesk's own token is encrypted with the system keyring, which
    is not ported, so it is not read.
- **Files**
  - The note index is `~/.hackdesk/cache/notes-rs.sqlite`, not HackDesk's `notes.sqlite`, and what
    HackDesk keeps in the browser's storage (views, pins, open folders) is in
    `~/.hackdesk/native/`.
- **Keyboard**
  - In the settings, a held Cmd key gives one code to a whole list of choices, where HackDesk gives
    one to each choice. The arrow keys move in it.
  - Pinned teams and rows of the sidebar move with the pointer only.
  - Undo in the sidebar's tree knows the moves of this window only, as in HackDesk, but not those of a
    workspace's other windows: there are none yet. On X11, files cannot be dragged out of the window;
    copy and paste them.
  - Kakoune mode is Kakoune itself, so its keys do what they do in Kakoune, not in the JavaScript copy
    that HackDesk uses. For example, `w` selects up to the space before the next word. Shell commands
    and commands about files and buffers are off; `:w` saves the note.
  - Helix mode follows Helix itself in the same way. Keys that need a syntax tree, a language server,
    a shell, windows, buffers or pickers are not there, and `gw` has no labels.
  - Emacs mode has HackDesk's keys but `C-x r` (rectangles) and `M-g`. Kills go to the clipboard and
    `C-y` takes what was copied elsewhere, as in Emacs. Keys that do nothing or something else in
    HackDesk, such as `M-@` and `C-x C-l`, do what they do in Emacs.
  - Vim's `:s` has no `c` flag, and there are no `:map`, `:set`, `:marks` and `:registers`.
  - Outside Helix and Kakoune mode there is one cursor, so find has no "select all matches", and no "Go to line".
- **Slides**
  - They are a web page made from HackDesk's own code (`web/slides`), in the system's web view. A web
    view lies above everything the app draws, so the slides hide while a menu, a dialog or the palette
    is open, and tooltips, note cards and notifications go behind them. The note's details push them
    aside.
  - On Linux they need an X11 window. On Wayland the tab says that they cannot be shown.
- **Drawing**
  - No letter spacing, which GPUI does not have. A line can wrap one word earlier.
  - Pie charts and commit labels in git graphs look different: pele-rs follows pele 1.9, and
    HackDesk uses 1.13.
  - A table that is too wide gets narrower columns instead of scrolling.
  - On Linux, emoji have one colour.

Places where a ported crate does not do exactly what HackDesk does, and why.

- **`vault`**
  - Folder names sort with a lowercase compare. HackDesk uses `localeCompare`, so a few
    accented or non-Latin names may sort differently.
  - The folder walk runs on one thread; note reads still run 16 at a time, as in HackDesk.
  - The crate does not log failed background scans. The watcher passes each scan result to its
    caller, which decides what to show or log.
- **`hackmd`**
  - The client is async and tied to no runtime. A request is cancelled by dropping its future,
    which replaces `AbortSignal` and the per-window request ids.
  - Every transport failure counts as a network failure, so reads retry it. HackDesk retries only
    `fetch`'s `TypeError` and passes other errors through; `fetch` throws `TypeError` for network
    failures, so the two match in practice.
  - Personal and team calls share one method that takes `team: Option<&str>`. Team paths are
    trimmed for writes as well as reads.
  - An ISO time without a zone reads as UTC; JavaScript reads it as local time. HackMD sends `Z`.
  - Not ported yet: the OpenAPI contract check (an xtask later). The disk cache under the
    fallback values is `search`'s `HackmdOfflineCache`, given to the service through `Durable`.
- **`search`**
  - The note store is SQLite with an FTS5 trigram index, as in HackDesk, through `rusqlite` with
    SQLite built in. The schema is the same, so the file format matches.
  - Vault updates run in order on the index's own thread instead of a promise queue. Reads lock
    the store, and a vault is indexed in batches of 200 so searches can run between them.
  - A read that fails is logged and answers empty, as when there is no store. HackDesk passes
    the error to the window.
  - Snippet, passage and chunk lengths count characters; JavaScript counts UTF-16 units, so text
    with emoji may cut a little later.
  - Fuzzy matching computes Fuse.js's score with an edit distance instead of Fuse's Bitap search.
    Both find the query inside a field with up to 35% typos and weigh fields the same way. Fuse's
    rule that a fuzzy match needs two matching letters in a row is not copied.
  - In note links, code fences and the "not an image" check are plain code. HackDesk uses a
    back-reference and a look-behind there, which Rust's `regex` crate does not support.
  - The search runs as you type. HackDesk waits for a pause of 150 ms, as its index is in another
    process.
- **`markdown`**
  - HackMD's syntax rules (`hfm`) use `fancy-regex`, which supports the look-behind and
    back-references they need. JavaScript's `\b` and `\w` are written as ASCII classes, which is
    what they mean in JavaScript.
  - Ranges are byte offsets into the line, not UTF-16 offsets.
  - CodeMirror class names are enums: `MarkKind`, `LineKind` and `BlockKind`. Block line numbers
    count from 1, as before.
  - An image is only its source, alt, title and size. Where it sits on the line belongs to the
    editor, which knows the line.
  - Emoji shortcodes come from the `emojis` crate, which uses GitHub's gemoji list like the
    `gemoji` package in HackDesk. The two versions may differ by a few recent names.
  - Code fences, quotes and code lines come from pulldown-cmark instead of CodeMirror's syntax
    tree. Both follow CommonMark.
  - Code language names come from a table generated from `@codemirror/language-data`
    (`xtask/scripts/code-languages.mjs`), so labels match.
  - Image sizes are computed by `image_box` instead of being set on an `<img>` element.
  - The editor draws HackMD's inline marks with HackDesk's theme, except what a run of one
    size cannot show: sub- and superscript and `<small>` are plain text, and `||spoiler||` is
    blacked out rather than blurred. Emoji shortcodes show the emoji away from the cursor.
  - Alerts get a coloured edge and their title; containers get HackDesk's tints, and their
    markers hide away from the block. The alert title takes the accent colour, not the alert's
    own, and the icon before it is not drawn yet.
  - Tables come from pulldown-cmark's GFM tables, as HackDesk's come from the parser's `Table`
    node. The grid draws cells with HackDesk's cell rules (`tables::cell_line`). Columns start
    at their widest cell, at least 8rem, and scale together to the width instead of scrolling
    sideways. Not yet: editing in the grid (a click puts the cursor in the source instead),
    and a link's open button.
  - `analyze_cached` keeps each line's HackMD decorations by line text, like
    `hfm-document-index.ts`, so an edit recognizes only the lines it changed.
- **`document`**
  - Completions are plain data: a source returns options, and each option works out its edit
    from the document when it is chosen. The editor draws the list and calls `apply`.
  - Filtering ranks a prefix, then a substring, then the letters in order, and keeps a source's
    listed order among equal matches. CodeMirror's fuzzy score is not copied, so the order of
    looser matches can differ.
  - The host gives the local time for `[time=]`; the colour for `[color=]` is picked with the
    standard library's random hash keys.
  - A pasted URL's formats come from `paste_formats`. Watching for the paste and reading the page
    title belong to the editor.
  - Bracket pairing follows CodeMirror's `closeBrackets` with HackDesk's brackets, except the two
    rules that read the syntax tree: pairing a mark typed where a syntax node starts, and not
    pairing a quote inside a string. A same-character mark pairs between non-word characters.
  - Undo forgets which closers were added; CodeMirror maps them through the undo.
  - The GPUI editor's menu (`src/completion.rs`) uses CodeMirror's default keys: Ctrl-Space
    (and Alt-` on macOS) opens it, Up and Down move, Enter applies, Escape closes. Page Up and
    Page Down go through the note. The menu shows eight rows around the pick instead of scrolling.
  - Enter and Backspace in lists and quotes (`markup.rs`) follow CodeMirror's Markdown mode, on
    blocks from pulldown-cmark. The keys for whole lines (`lines.rs`) follow its default keys,
    without the ones that select by syntax or add cursors.
  - The editor asks the app through `Host` at the moment it needs something: the notes to link,
    the workspace's tags, the user's name, the title of a pasted address (`TabHost` in
    `workbench/links.rs`).
  - A web address pasted over text makes it a link (`paste.rs`), as CodeMirror does; pasted alone,
    it offers its formats. HackDesk drops the offer after a second; here it stays until a key is
    pressed.
  - The cards under `{%hackmd %}` and `{%preview %}` lines are `editor/cards.rs`. A link to a note
    this computer does not have is looked up on HackMD when it is opened. A HackMD note opened from a
    Local Vault note switches to its workspace; HackDesk keeps both in one window. A link into
    another Local Vault folder is not followed.
