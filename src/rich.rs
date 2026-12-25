//! Mermaid diagrams, math and SVG images, drawn as pictures.
//!
//! All are drawn natively, without a web view:
//!
//! - Mermaid: [pele-rs](https://github.com/nexmoe/pele-rs), a Rust port of Obsidian's Pele, the
//!   same renderer HackDesk uses in JavaScript. With a `Palette` it writes plain colours instead
//!   of CSS variables, so resvg can draw the SVG.
//! - Math: [katex-native](https://crates.io/crates/katex-native) lays out katex-rs (KaTeX in
//!   Rust) with KaTeX's own fonts.
//!
//! Both give an SVG, which resvg draws. The result is a `Picture`: pixels for GPUI and the size to
//! draw them at. Pictures are drawn at `SCALE` times their size so they stay sharp on high-density
//! screens. [`Pictures`] keeps them between frames.

use crate::assets::{FONT_AWESOME, FONTS};
use crate::theme::Theme;
use gpui::{
    Font, FontStyle, FontWeight, Hsla, RenderImage, SharedString, TextRun, WindowTextSystem, font, px,
};
use image::{Frame, RgbaImage};
use katex_native::katex::KatexContext;
use pele_rs::MathMarkup;
use resvg::{tiny_skia, usvg};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

/// Device pixels per logical pixel for pictures.
const SCALE: f32 = 2.;
/// The most device pixels a picture's side may have. A larger one is drawn less sharp.
const MAX_SIDE: f32 = 8192.;
/// The widest a diagram gets, in logical pixels.
const MAX_DIAGRAM: f32 = 820.;
/// KaTeX's text size, against the text around it.
const MATH_EM: f32 = 1.21;

/// Pixels and the logical size to draw them at.
#[derive(Clone)]
pub struct Picture {
    pub image: Arc<RenderImage>,
    pub width: f32,
    pub height: f32,
    /// From the top down to a formula's baseline; the whole height of any other picture.
    pub baseline: f32,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({}x{})", self.width, self.height)
    }
}

/// What a kept picture shows.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    Mermaid { source: String, max_width: u32 },
    Icon { glyph: char, em: u32 },
    Math { tex: String, display: bool, em: u32, max_width: u32 },
}

/// Diagrams and formulas drawn earlier, in the theme they were drawn for: drawing one is too slow
/// for every frame. An error is a message to show in its place.
#[derive(Default)]
pub struct Pictures {
    theme: Option<Theme>,
    kept: HashMap<Key, (Result<Picture, String>, bool)>,
    dropped: Vec<Arc<RenderImage>>,
}

impl Pictures {
    /// Starts a frame in `theme`. Pictures of another theme are forgotten.
    pub fn use_theme(&mut self, theme: &Theme) {
        if self.theme.as_ref() != Some(theme) {
            self.theme = Some(theme.clone());
            self.forget_all();
        }
    }

    pub fn forget_all(&mut self) {
        self.forget(|_| false);
    }

    /// Forgets the pictures not asked for since the last call.
    pub fn forget_unused(&mut self) {
        self.forget(std::mem::take);
    }

    fn forget(&mut self, mut keep: impl FnMut(&mut bool) -> bool) {
        let dropped = &mut self.dropped;
        self.kept.retain(|_, (picture, used)| {
            let keep = keep(used);
            if !keep && let Ok(picture) = picture {
                dropped.push(picture.image.clone());
            }
            keep
        });
    }

    /// The images no longer in use, for the caller to free with `App::drop_image`.
    pub fn take_dropped(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.dropped)
    }

    /// The diagram `source` describes, at most `max_width` wide.
    pub fn mermaid(
        &mut self,
        source: &str,
        max_width: f32,
        text: &Rc<WindowTextSystem>,
    ) -> Result<Picture, String> {
        let key = Key::Mermaid { source: source.to_owned(), max_width: max_width as u32 };
        self.keep(key, |theme| mermaid(source, max_width, theme, text))
    }

    /// The formula `tex` beside text of size `em`. With a `max_width`, it is display math; one with
    /// a tag fills that width, the tag at its right edge.
    pub fn math(&mut self, tex: &str, em: f32, max_width: Option<f32>) -> Result<Picture, String> {
        let key = Key::Math {
            tex: tex.to_owned(),
            display: max_width.is_some(),
            em: (em * 64.) as u32,
            max_width: max_width.unwrap_or_default() as u32,
        };
        self.keep(key, |theme| math(tex, em, max_width, theme.colors.text_default))
    }

    /// A Font Awesome icon in the accent colour. GPUI draws no text in a font without an "m", and
    /// this one has only icons.
    pub fn icon(&mut self, glyph: char, em: f32) -> Result<Picture, String> {
        self.keep(Key::Icon { glyph, em: (em * 64.) as u32 }, |theme| {
            let ink = css(theme.colors.primary_default);
            // Room for the widest icon, and for what reaches below the baseline.
            let (width, height, baseline) = (em * 2., em * 1.5, em * 1.1);
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}"><text x="{em}" y="{baseline}" text-anchor="middle" font-family="FontAwesome" font-size="{em}" fill="{ink}">{glyph}</text></svg>"#
            );
            Ok(Picture { baseline, ..draw_svg(svg.as_bytes(), f32::MAX)? })
        })
    }

    fn keep(
        &mut self,
        key: Key,
        draw: impl FnOnce(&Theme) -> Result<Picture, String>,
    ) -> Result<Picture, String> {
        let theme = self.theme.as_ref().expect("a frame has started");
        let (picture, used) = self.kept.entry(key).or_insert_with(|| (draw(theme), true));
        *used = true;
        picture.clone()
    }
}

/// How far a line of KaTeX's text reaches above and below its baseline, however low the formula:
/// its line height is 1.2 times its size.
pub fn math_room(em: f32) -> (f32, f32) {
    let size = em * MATH_EM;
    (size * 0.9, size * 0.35)
}

fn css(color: Hsla) -> String {
    let c = color.to_rgb();
    let byte = |v: f32| (v * 255.).round() as u8;
    format!("rgba({},{},{},{})", byte(c.r), byte(c.g), byte(c.b), c.a)
}

fn mermaid(
    source: &str,
    max_width: f32,
    theme: &Theme,
    text: &Rc<WindowTextSystem>,
) -> Result<Picture, String> {
    let colors = &theme.colors;
    let ink = css(colors.text_default);
    let measurer = Measurer { text: text.clone(), ui: theme.ui_font.clone(), mono: theme.code_font.clone() };
    let options = pele_rs::RenderOptions {
        font_family: Some(theme.ui_font.to_string()),
        font_family_mono: Some(theme.code_font.to_string()),
        palette: Some(pele_rs::Palette {
            bg: css(colors.background_default),
            fg: ink.clone(),
            muted: css(colors.text_subtle),
            line: css(colors.border_bold),
            surface: css(colors.background_muted),
            surface_alt: css(colors.element_bg_hover),
            border: css(colors.border_default),
            accent: css(colors.primary_default),
            series: colors.chart_series.map(css),
            ..if colors.dark { pele_rs::Palette::dark() } else { pele_rs::Palette::light() }
        }),
        measurer: Some(Box::new(measurer)),
        // `$$…$$` in a label, in display style without display math's margins.
        math: Some(Box::new(move |tex, size| {
            let layout = layout_math(&format!("\\displaystyle {tex}"), false).ok()?;
            let em = size * f64::from(MATH_EM);
            Some(MathMarkup::Svg {
                svg: katex_native::svg::to_svg(&layout, em, &ink),
                width: (layout.width * em).ceil(),
                height: ((layout.height + layout.depth) * em).ceil(),
            })
        })),
        links: false,
        ..Default::default()
    };
    let rendered = pele_rs::render(source, &options).map_err(|e| e.to_string())?;
    draw_svg(rendered.svg.as_bytes(), max_width.min(MAX_DIAGRAM))
}

/// Measures a diagram's labels in the fonts they are drawn with.
struct Measurer {
    text: Rc<WindowTextSystem>,
    ui: SharedString,
    mono: SharedString,
}

impl pele_rs::TextMeasurer for Measurer {
    fn width(&self, text: &str, size: f64, style: pele_rs::Style) -> f64 {
        let has = |flag| style.has(flag);
        let family = if has(pele_rs::Style::MONO) { &self.mono } else { &self.ui };
        let font = Font {
            weight: if has(pele_rs::Style::BOLD) { FontWeight::BOLD } else { FontWeight::NORMAL },
            style: if has(pele_rs::Style::ITALIC) { FontStyle::Italic } else { FontStyle::Normal },
            ..font(family.clone())
        };
        let run = TextRun {
            len: text.len(),
            font,
            color: Hsla::default(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        // Measured large, so rounding stays small.
        let line = self.text.layout_line(text, px(100.), &[run], None);
        f64::from(f32::from(line.width)) * size / 100.
    }
}

fn layout_math(tex: &str, display: bool) -> Result<katex_native::Layout, String> {
    static CONTEXT: OnceLock<KatexContext> = OnceLock::new();
    let context = CONTEXT.get_or_init(Default::default);
    katex_native::layout(context, tex, display).map_err(|e| e.to_string())
}

fn math(tex: &str, em: f32, max_width: Option<f32>, color: Hsla) -> Result<Picture, String> {
    let layout = layout_math(tex, max_width.is_some())?;
    let em = f64::from(em * MATH_EM);
    let svg = match max_width.filter(|_| layout.tag.is_some()) {
        Some(width) => katex_native::svg::to_svg_display(&layout, em, &css(color), f64::from(width) / em),
        None => katex_native::svg::to_svg(&layout, em, &css(color)),
    };
    let mut picture = draw_svg(svg.as_bytes(), max_width.unwrap_or(f32::MAX))?;
    // A formula wider than the column was scaled down.
    let whole = ((layout.height + layout.depth) * em) as f32;
    picture.baseline = (layout.height * em) as f32 * picture.height / whole;
    Ok(picture)
}

/// Draws an SVG at its own size, or scaled down to `max_width`.
pub fn draw_svg(svg: &[u8], max_width: f32) -> Result<Picture, String> {
    let tree = usvg::Tree::from_data(svg, svg_options()).map_err(|e| e.to_string())?;
    let size = tree.size();
    let fit = (max_width / size.width()).min(1.);
    let (width, height) = (size.width() * fit, size.height() * fit);
    let scale = SCALE.min(MAX_SIDE / width).min(MAX_SIDE / height);
    let mut pixmap = tiny_skia::Pixmap::new((width * scale).ceil() as u32, (height * scale).ceil() as u32)
        .ok_or("empty picture")?;
    // Exactly as many pixels as the picture has, so it is not blurred when it is drawn.
    let (x, y) = (pixmap.width() as f32 / size.width(), pixmap.height() as f32 / size.height());
    resvg::render(&tree, tiny_skia::Transform::from_scale(x, y), &mut pixmap.as_mut());
    // tiny-skia keeps premultiplied alpha; GPUI wants it straight, and blue first.
    let bgra = pixmap.pixels().iter().flat_map(|p| {
        let c = p.demultiply();
        [c.blue(), c.green(), c.red(), c.alpha()]
    });
    let buffer = RgbaImage::from_raw(pixmap.width(), pixmap.height(), bgra.collect())
        .expect("width × height × 4 bytes");
    let image = Arc::new(RenderImage::new([Frame::new(buffer)]));
    Ok(Picture { image, width, height, baseline: height })
}

/// resvg options with the built-in, KaTeX's and the system's fonts, loaded once.
fn svg_options() -> &'static usvg::Options<'static> {
    static OPTIONS: OnceLock<usvg::Options<'static>> = OnceLock::new();
    OPTIONS.get_or_init(|| {
        let mut options = usvg::Options { font_family: "Inter".into(), ..Default::default() };
        let fonts = options.fontdb_mut();
        fonts.load_system_fonts();
        for font in FONTS.iter().chain([&FONT_AWESOME]) {
            fonts.load_font_data(font.to_vec());
        }
        for face in katex_native::raster::svg_options().fontdb.faces() {
            fonts.push_face_info(face.clone());
        }
        // An image from a note must not read files of this computer.
        options.image_href_resolver.resolve_string = Box::new(|_, _| None);
        options
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn math_has_its_baseline_inside() {
        let ink = gpui::black();
        let inline = math(r"\frac{a}{b}", 15., None, ink).unwrap();
        assert!(0. < inline.baseline && inline.baseline < inline.height, "{inline:?}");
        let display = math(r"\frac{a}{b}", 15., Some(600.), ink).unwrap();
        assert!(display.height > inline.height);
        let tagged = math(r"x \tag{1}", 15., Some(600.), ink).unwrap();
        assert!((tagged.width - 600.).abs() < 1., "{tagged:?}");
        assert!(math(r"\frac{", 15., None, ink).is_err());
    }

    #[test]
    fn a_picture_wider_than_the_column_is_scaled_to_fit() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="100"/>"#;
        let picture = draw_svg(svg, 500.).unwrap();
        assert_eq!((picture.width, picture.height), (500., 50.));
        assert!(draw_svg(b"<svg", 500.).is_err());
    }
}
