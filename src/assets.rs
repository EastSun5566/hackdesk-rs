//! Files built into the app: Lucide icons, and the fonts HackDesk ships (Inter and Source Code
//! Pro), so text looks the same on every machine.
//!
//! Draw an icon with [`crate::ui::icon`]. To add one, put Lucide's SVG in `assets/icons/` and
//! list it below.

use gpui::{App, AssetSource, SharedString};
use std::borrow::Cow;

macro_rules! icons {
    ($($variant:ident => $name:literal,)*) => {
        /// A Lucide icon.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Icon { $($variant),* }

        impl Icon {
            pub const ALL: &[Icon] = &[$(Icon::$variant),*];

            /// Lucide's name for it.
            pub fn name(self) -> &'static str {
                match self { $(Icon::$variant => $name),* }
            }

            fn svg(self) -> &'static [u8] {
                match self {
                    $(Icon::$variant => include_bytes!(concat!("../assets/icons/", $name, ".svg"))),*
                }
            }
        }
    };
}

icons! {
    AppWindow => "app-window",
    ArrowBigLeftDash => "arrow-big-left-dash",
    ArrowBigRightDash => "arrow-big-right-dash",
    ArrowDown => "arrow-down",
    ArrowLeft => "arrow-left",
    ArrowLeftRight => "arrow-left-right",
    ArrowRight => "arrow-right",
    ArrowUp => "arrow-up",
    ArrowUpRight => "arrow-up-right",
    Blocks => "blocks",
    BookOpen => "book-open",
    BookX => "book-x",
    BookmarkPlus => "bookmark-plus",
    Check => "check",
    ChevronDown => "chevron-down",
    ChevronLeft => "chevron-left",
    ChevronRight => "chevron-right",
    ChevronUp => "chevron-up",
    ChevronsDownUp => "chevrons-down-up",
    ChevronsUpDown => "chevrons-up-down",
    CircleAlert => "circle-alert",
    CircleCheck => "circle-check",
    CircleQuestionMark => "circle-question-mark",
    ClipboardCopy => "clipboard-copy",
    Cloud => "cloud",
    CloudOff => "cloud-off",
    Columns2 => "columns-2",
    Command => "command",
    Copy => "copy",
    CopyPlus => "copy-plus",
    CornerUpLeft => "corner-up-left",
    DatabaseZap => "database-zap",
    Download => "download",
    Ellipsis => "ellipsis",
    EllipsisVertical => "ellipsis-vertical",
    Equal => "equal",
    ExternalLink => "external-link",
    FileArchive => "file-archive",
    FilePen => "file-pen",
    FilePlus => "file-plus",
    FileText => "file-text",
    Focus => "focus",
    Folder => "folder",
    FolderInput => "folder-input",
    FolderOpen => "folder-open",
    FolderPen => "folder-pen",
    FolderPlus => "folder-plus",
    FolderSearch => "folder-search",
    FolderTree => "folder-tree",
    GalleryHorizontalEnd => "gallery-horizontal-end",
    GitCompareArrows => "git-compare-arrows",
    Globe => "globe",
    GripVertical => "grip-vertical",
    HardDrive => "hard-drive",
    History => "history",
    House => "house",
    ImagePlus => "image-plus",
    Info => "info",
    Keyboard => "keyboard",
    Laptop => "laptop",
    Layers => "layers",
    LayoutTemplate => "layout-template",
    Link => "link",
    List => "list",
    ListTree => "list-tree",
    ListX => "list-x",
    LoaderCircle => "loader-circle",
    Lock => "lock",
    LogIn => "log-in",
    LogOut => "log-out",
    Maximize2 => "maximize-2",
    Menu => "menu",
    MessagesSquare => "messages-square",
    Mic => "mic",
    Minimize2 => "minimize-2",
    Minus => "minus",
    Monitor => "monitor",
    Moon => "moon",
    Palette => "palette",
    PanelLeft => "panel-left",
    PanelLeftClose => "panel-left-close",
    PanelLeftDashed => "panel-left-dashed",
    PanelLeftOpen => "panel-left-open",
    PanelRight => "panel-right",
    PanelRightClose => "panel-right-close",
    PanelRightOpen => "panel-right-open",
    Pencil => "pencil",
    PencilLine => "pencil-line",
    Pin => "pin",
    PinOff => "pin-off",
    Plus => "plus",
    Presentation => "presentation",
    Puzzle => "puzzle",
    RefreshCcw => "refresh-ccw",
    RefreshCw => "refresh-cw",
    RotateCcw => "rotate-ccw",
    Rows2 => "rows-2",
    Save => "save",
    Search => "search",
    Settings => "settings",
    Settings2 => "settings-2",
    Share2 => "share-2",
    Shield => "shield",
    SlidersHorizontal => "sliders-horizontal",
    Sparkles => "sparkles",
    Square => "square",
    StepBack => "step-back",
    StepForward => "step-forward",
    Sun => "sun",
    Tag => "tag",
    Trash2 => "trash-2",
    Undo2 => "undo-2",
    Upload => "upload",
    UserCog => "user-cog",
    UserRound => "user-round",
    Users => "users",
    X => "x",
    Zap => "zap",
}

impl Icon {
    /// The icon with Lucide's name `name`, as the command table writes it.
    pub fn named(name: &str) -> Option<Icon> {
        Icon::ALL.iter().copied().find(|icon| icon.name() == name)
    }

    /// Where [`Assets`] finds the icon drawn for `size` pixels.
    pub fn path(self, size: u32) -> SharedString {
        format!("icons/{size}/{}", self.name()).into()
    }
}

/// How thick an icon's lines are, in pixels, whatever its size.
const LINE: f32 = 1.25;

/// The app's icons, for GPUI's `svg` element. An icon at `icons/<size>/<name>` is Lucide's, with
/// its line width set so the lines come out [`LINE`] thick at that size.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let Some((size, name)) = path.strip_prefix("icons/").and_then(|rest| rest.split_once('/')) else {
            return Ok(None);
        };
        let (Ok(size), Some(icon)) = (size.parse::<f32>(), Icon::named(name)) else { return Ok(None) };
        let svg = String::from_utf8_lossy(icon.svg());
        // Lucide draws on a 24 by 24 grid with lines 2 wide.
        let line = format!("stroke-width=\"{}\"", LINE * 24. / size);
        Ok(Some(Cow::Owned(svg.replace("stroke-width=\"2\"", &line).into_bytes())))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

macro_rules! fonts {
    ($($file:literal),* $(,)?) => {
        &[$(include_bytes!(concat!("../assets/fonts/", $file))),*]
    };
}

/// The fonts built in: "Inter" and "Source Code Pro".
pub const FONTS: &[&[u8]] = fonts![
    "Inter-Regular.otf",
    "Inter-Italic.otf",
    "Inter-Medium.otf",
    "Inter-SemiBold.otf",
    "Inter-SemiBoldItalic.otf",
    "Inter-Bold.otf",
    "Inter-BoldItalic.otf",
    "SourceCodePro-Regular.ttf",
    "SourceCodePro-It.ttf",
    "SourceCodePro-Semibold.ttf",
    "SourceCodePro-Bold.ttf",
];

/// Font Awesome 4.7, for the icons of HackMD notes. Only [`crate::rich`] draws with it.
pub const FONT_AWESOME: &[u8] = include_bytes!("../assets/fonts/FontAwesome.otf");

/// Makes [`FONTS`] available to the app's text.
pub fn load_fonts(cx: &App) {
    let fonts = FONTS.iter().map(|font| Cow::Borrowed(*font)).collect();
    if let Err(error) = cx.text_system().add_fonts(fonts) {
        eprintln!("cannot load the built-in fonts: {error}");
    }
}
