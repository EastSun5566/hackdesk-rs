//! The images of a note: loading them, and laying them out with a caption as HackDesk's
//! `hfm-blocks.ts` does.
//!
//! The editor does not know where images are. Its owner gives it an [`ImageLoader`], which reads
//! the bytes behind an image's address. Only images near the view are loaded.

use super::inline::{Lines, Tools};
use super::style::LineStyle;
use crate::display::{DisplayLine, Style};
use crate::markdown::hfm::{Image, ImageSize, SizeUnit, image_caption};
use crate::rich;
use crate::theme::Theme;
use futures::future::BoxFuture;
use gpui::{
    App, Bounds, Corners, ImageFormat, Pixels, Point, RenderImage, Size, SvgRenderer, Window, fill, point,
    px, size,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Finds the image a note names, or `None` for one that is not to be loaded. The future gives its
/// bytes, or nothing if it cannot be read. It runs in the background.
pub type ImageLoader = Rc<dyn Fn(&str, &App) -> Option<BoxFuture<'static, Option<Vec<u8>>>>>;

/// A loaded image and its size in logical pixels.
#[derive(Clone)]
pub(super) struct Loaded {
    image: Arc<RenderImage>,
    natural: Size<Pixels>,
    /// When an animation started.
    since: Instant,
}

pub(super) enum State {
    Loading,
    Ready(Loaded),
    Unavailable,
}

/// The images of one editor, by address.
#[derive(Default)]
pub(super) struct Images {
    pub loader: Option<ImageLoader>,
    by_src: HashMap<String, State>,
    /// Images that came near the view and are not loaded yet.
    wanted: RefCell<Vec<String>>,
}

impl Images {
    /// What is known of the image at `src`. One not known yet is asked for, if it is `near` the view.
    fn get(&self, src: &str, near: bool) -> &State {
        self.by_src.get(src).unwrap_or_else(|| {
            if near {
                self.wanted.borrow_mut().push(src.to_owned());
            }
            &State::Loading
        })
    }

    pub fn take_wanted(&mut self) -> Vec<String> {
        let mut wanted = std::mem::take(self.wanted.get_mut());
        wanted.sort_unstable();
        wanted.dedup();
        wanted.retain(|src| !self.by_src.contains_key(src));
        wanted
    }

    pub fn set(&mut self, src: String, state: State) {
        self.by_src.insert(src, state);
    }

    /// Forgets every image, for the caller to free with `App::drop_image`.
    pub fn take_all(&mut self) -> Vec<Arc<RenderImage>> {
        let images = self.by_src.drain().filter_map(|(_, state)| match state {
            State::Ready(loaded) => Some(loaded.image),
            _ => None,
        });
        images.collect()
    }
}

/// Reads the bytes of an image file.
pub(super) fn decode(bytes: Vec<u8>, svg: SvgRenderer) -> Option<Loaded> {
    let since = Instant::now();
    let format = match image::guess_format(&bytes) {
        Ok(image::ImageFormat::Png) => ImageFormat::Png,
        Ok(image::ImageFormat::Jpeg) => ImageFormat::Jpeg,
        Ok(image::ImageFormat::WebP) => ImageFormat::Webp,
        Ok(image::ImageFormat::Gif) => ImageFormat::Gif,
        Ok(image::ImageFormat::Bmp) => ImageFormat::Bmp,
        Ok(image::ImageFormat::Tiff) => ImageFormat::Tiff,
        Ok(image::ImageFormat::Ico) => ImageFormat::Ico,
        Ok(_) => return None,
        // An SVG is text, with nothing certain to know it by.
        Err(_) => {
            let picture = rich::draw_svg(&bytes, f32::MAX).ok()?;
            let natural = size(px(picture.width), px(picture.height));
            return Some(Loaded { image: picture.image, natural, since });
        }
    };
    let image = gpui::Image::from_bytes(format, bytes).to_image_data(svg).ok()?;
    let natural = image.size(0).map(|side| px(i32::from(side) as f32));
    Some(Loaded { image, natural, since })
}

/// Reads an image file for use outside an editor.
pub fn decode_image(bytes: Vec<u8>, svg: SvgRenderer) -> Option<Arc<RenderImage>> {
    Some(decode(bytes, svg)?.image)
}

/// An image as it is laid out, with its caption.
pub(super) struct Figure {
    /// Nothing while it loads.
    image: Option<(Loaded, Bounds<Pixels>)>,
    /// The caption, or what says that there is no image, and the box behind the latter.
    texts: Vec<(Lines, Point<Pixels>, Option<Bounds<Pixels>>)>,
    pub bounds: Bounds<Pixels>,
}

/// One side of an image as its note gives it.
fn side(given: Option<ImageSize>, column: Pixels) -> Option<Pixels> {
    given.map(|s| match s.unit {
        SizeUnit::Px => px(s.value as f32),
        SizeUnit::Percent => column * (s.value as f32 / 100.),
    })
}

/// How large an image is drawn. A side that is not given keeps the image's proportions; no image is
/// wider than the column. `None` if that needs an image that is not there yet.
fn drawn_size(image: &Image, natural: Option<Size<Pixels>>, column: Pixels) -> Option<Size<Pixels>> {
    let width = side(image.width, column);
    // A percentage of a height nobody gave is no height, in CSS too.
    let height = side(image.height.filter(|h| h.unit == SizeUnit::Px), column);
    let ratio = natural.filter(|n| n.width > px(0.) && n.height > px(0.)).map(|n| n.width / n.height);
    let whole = match (width, height) {
        (Some(w), _) => w,
        (None, Some(h)) => h * ratio?,
        (None, None) => natural?.width,
    };
    let width = whole.min(column);
    Some(size(width, height.map_or_else(|| ratio.map(|r| width / r), Some)?))
}

impl Figure {
    /// Lays out `image` with its top-left at `origin`, in a column `width` wide.
    pub fn new(
        image: &Image,
        images: &Images,
        near: bool,
        origin: Point<Pixels>,
        width: Pixels,
        tools: Tools,
        window: &mut Window,
    ) -> Self {
        let theme = tools.theme;
        let body = LineStyle::body(theme);
        let em = body.size;
        let mut small = LineStyle { size: em * 0.875, ink: theme.colors.text_subtle, ..body };
        let mut text = |text: &str, style: &LineStyle, room: Pixels| {
            let runs = vec![(text.len(), Style::default())];
            let line = DisplayLine { text: text.to_owned(), runs, ..Default::default() };
            Lines::new(&line, style, room, None, &[], tools, window)
        };

        let mut y = origin.y + em * 0.5;
        let mut texts = Vec::new();
        let state = images.get(&image.src, near);
        let loaded = match state {
            State::Ready(loaded) => Some(loaded.clone()),
            _ => None,
        };
        let mut shown = None;
        if let State::Unavailable = state {
            let pad = point(small.size * 0.65, small.size * 0.35);
            let line = text("Image unavailable", &small, px(1e6));
            let chip = size(line.natural_width() + pad.x * 2., line.height + pad.y * 2.);
            let at = point(origin.x, y);
            y += chip.height;
            texts.push((line, at + pad, Some(Bounds::new(at, chip))));
        } else if let Some(size) = drawn_size(image, loaded.as_ref().map(|l| l.natural), width) {
            shown = loaded.map(|l| (l, Bounds::new(point(origin.x, y), size)));
            y += size.height;
        }
        let caption = image_caption(&image.alt, image.title.as_deref());
        if !caption.is_empty() {
            small.line_height = 1.45;
            y += small.size * 0.5;
            let line = text(&caption, &small, width);
            let height = line.height;
            texts.push((line, point(origin.x, y), None));
            y += height;
        }
        let bounds = Bounds::new(origin, size(width, y + em * 0.5 - origin.y));
        Self { image: shown, texts, bounds }
    }

    pub fn paint(&self, theme: &Theme, window: &mut Window, cx: &mut App) {
        const RADIUS: Pixels = px(6.);
        if let Some((loaded, bounds)) = &self.image {
            let frame = loaded.frame();
            let image = loaded.image.clone();
            let _ = window.paint_image(*bounds, *bounds, Corners::all(RADIUS), image, frame, false);
            if loaded.image.frame_count() > 1 {
                window.request_animation_frame();
            }
        }
        for (line, at, chip) in &self.texts {
            if let Some(chip) = chip {
                window.paint_quad(fill(*chip, theme.colors.background_muted).corner_radii(RADIUS));
            }
            line.paint(*at, window, cx);
        }
    }
}

impl Loaded {
    /// The frame of an animation to show now.
    fn frame(&self) -> usize {
        let count = self.image.frame_count();
        if count < 2 {
            return 0;
        }
        // Browsers slow down frames shorter than 20 ms to 100 ms.
        let delay = |frame| {
            let delay = Duration::from(self.image.delay(frame));
            if delay < Duration::from_millis(20) { Duration::from_millis(100) } else { delay }
        };
        let total: Duration = (0..count).map(delay).sum();
        let mut left = Duration::from_nanos((self.since.elapsed().as_nanos() % total.as_nanos()) as u64);
        for frame in 0..count {
            match left.checked_sub(delay(frame)) {
                Some(rest) => left = rest,
                None => return frame,
            }
        }
        count - 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::hfm::parse_image_line;

    #[test]
    fn an_image_takes_the_size_its_note_gives() {
        let natural = Some(size(px(400.), px(200.)));
        let drawn = |line: &str, natural| {
            let image = parse_image_line(line).expect("an image");
            drawn_size(&image, natural, px(600.)).map(|s| (f32::from(s.width), f32::from(s.height)))
        };
        assert_eq!(drawn("![](a.png)", natural), Some((400., 200.)));
        assert_eq!(drawn("![](a.png =200x)", natural), Some((200., 100.)));
        assert_eq!(drawn("![](a.png =x100)", natural), Some((200., 100.)));
        assert_eq!(drawn("![](a.png =50%x)", natural), Some((300., 150.)));
        assert_eq!(drawn("![](a.png =200x50)", natural), Some((200., 50.)));
        // Never wider than the column.
        assert_eq!(drawn("![](a.png)", Some(size(px(1200.), px(600.)))), Some((600., 300.)));
        // Before it is loaded, only one with both sides has a size.
        assert_eq!(drawn("![](a.png =200x50)", None), Some((200., 50.)));
        assert_eq!(drawn("![](a.png =200x)", None), None);
    }
}
