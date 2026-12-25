//! Colours as HackDesk writes them, `#RRGGBB` or `rgb(r g b / a)`, and the arithmetic themes need.

use serde::{Deserialize, Deserializer, de::Error};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    /// From 0, clear, to 1, solid.
    pub a: f64,
}

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 1. }
    }

    /// A solid colour from `0xRRGGBB`.
    pub const fn hex(hex: u32) -> Self {
        Self::rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
    }

    /// Reads `#RRGGBB` or `rgb(r g b / a)`.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if let Some(hex) = text.strip_prefix('#') {
            let valid = hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit());
            return valid.then(|| Self::hex(u32::from_str_radix(hex, 16).expect("six hex digits")));
        }
        let (channels, a) = text.strip_prefix("rgb(")?.strip_suffix(')')?.split_once('/')?;
        let mut channels = channels.split_whitespace().map(str::parse);
        let mut next = || channels.next()?.ok();
        Some(Self { r: next()?, g: next()?, b: next()?, a: a.trim().parse().ok()? })
    }

    /// The same colour, this solid. Two decimals, as HackDesk writes it.
    pub fn alpha(self, a: f64) -> Self {
        Self { a: (a.clamp(0., 1.) * 100.).round() / 100., ..self }
    }

    /// The colour seen when this one is painted over `background`.
    pub fn over(self, background: Color) -> Self {
        let blend = |top: u8, under: u8| (top as f64 * self.a + under as f64 * (1. - self.a)).round() as u8;
        Self::rgb(blend(self.r, background.r), blend(self.g, background.g), blend(self.b, background.b))
    }

    /// CSS's `color-mix(in srgb, self <weight>, other)`: clear colours count for less.
    pub fn mix_srgb(self, other: Color, weight: f64) -> Self {
        let a = self.a * weight + other.a * (1. - weight);
        let channel = |x: u8, y: u8| {
            ((x as f64 * self.a * weight + y as f64 * other.a * (1. - weight)) / a).round() as u8
        };
        Self { r: channel(self.r, other.r), g: channel(self.g, other.g), b: channel(self.b, other.b), a }
    }

    /// CSS's `color-mix(in oklch, self <weight>, other)`, for solid colours or ones as clear as
    /// each other.
    pub fn mix_oklch(self, other: Color, weight: f64) -> Self {
        let ([l1, c1, h1], [l2, c2, h2]) = (self.oklch(), other.oklch());
        // A grey has no hue of its own, so the other colour's hue is kept; two greys have hue 0.
        // Chromium counts nearly grey colours, such as zinc and the palest red, as grey too.
        const GREY: f64 = 0.02;
        let (h1, h2) = match (c1 < GREY, c2 < GREY) {
            (true, true) => (0., 0.),
            (true, false) => (h2, h2),
            (false, true) => (h1, h1),
            (false, false) => (h1, h2),
        };
        let blend = |x: f64, y: f64| x * weight + y * (1. - weight);
        // The short way around the colour wheel.
        let turn = (h2 - h1 + 540.).rem_euclid(360.) - 180.;
        Self::from_oklch(blend(l1, l2), blend(c1, c2), h1 + turn * (1. - weight), blend(self.a, other.a))
    }

    /// Lightness, chroma and hue in degrees.
    fn oklch(self) -> [f64; 3] {
        let [r, g, b] = [self.r, self.g, self.b].map(linear);
        let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
        let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
        let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
        let lightness = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s;
        let a = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
        let b = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;
        [lightness, a.hypot(b), b.atan2(a).to_degrees()]
    }

    fn from_oklch(lightness: f64, chroma: f64, hue: f64, alpha: f64) -> Self {
        let (a, b) = (chroma * hue.to_radians().cos(), chroma * hue.to_radians().sin());
        let l = (lightness + 0.3963377774 * a + 0.2158037573 * b).powi(3);
        let m = (lightness - 0.1055613458 * a - 0.0638541728 * b).powi(3);
        let s = (lightness - 0.0894841775 * a - 1.291485548 * b).powi(3);
        let channel = |value: f64| {
            let value = value.clamp(0., 1.);
            let gamma = if value <= 0.0031308 { value * 12.92 } else { 1.055 * value.powf(1. / 2.4) - 0.055 };
            (gamma * 255.).round() as u8
        };
        Self {
            r: channel(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
            g: channel(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
            b: channel(-0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s),
            a: alpha,
        }
    }

    fn luminance(self) -> f64 {
        0.2126 * linear(self.r) + 0.7152 * linear(self.g) + 0.0722 * linear(self.b)
    }
}

/// An sRGB channel as a share of full light.
fn linear(value: u8) -> f64 {
    let channel = value as f64 / 255.;
    if channel <= 0.04045 { channel / 12.92 } else { ((channel + 0.055) / 1.055).powf(2.4) }
}

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { r, g, b, a } = self;
        if *a == 1. { write!(f, "#{r:02X}{g:02X}{b:02X}") } else { write!(f, "rgb({r} {g} {b} / {a})") }
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| D::Error::custom(format!("not a colour: {text}")))
    }
}

/// `weight` percent of `from`, the rest `to`.
pub(crate) fn mix(from: Color, to: Color, weight: f64) -> Color {
    let weight = weight.clamp(0., 100.) / 100.;
    let channel = |x: u8, y: u8| (x as f64 * weight + y as f64 * (1. - weight)).round() as u8;
    Color::rgb(channel(from.r, to.r), channel(from.g, to.g), channel(from.b, to.b))
}

pub(crate) fn contrast_ratio(a: Color, b: Color) -> f64 {
    let (a, b) = (a.luminance(), b.luminance());
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Black or white, whichever reads on `background`; white if it is good enough.
pub(crate) fn contrast_text(background: Color) -> Color {
    let (white, black) = (contrast_ratio(super::WHITE, background), contrast_ratio(super::BLACK, background));
    if white >= 4.5 || white >= black { super::WHITE } else { super::BLACK }
}

/// `preferred`, if it reads on `background`, or else black or white.
pub(crate) fn readable_text(background: Color, preferred: Color) -> Color {
    let reads = background.a == 1. && preferred.a == 1. && contrast_ratio(preferred, background) >= 4.5;
    if reads { preferred } else { contrast_text(background) }
}

/// `color`, moved towards black or white in steps until it stands out from `background` by
/// `ratio`. Colours that are not solid stay as they are.
pub(crate) fn ensure_contrast(color: Color, background: Color, ratio: f64) -> Color {
    if color.a != 1. || background.a != 1. || contrast_ratio(color, background) >= ratio {
        return color;
    }
    let towards_black = contrast_ratio(super::BLACK, background) >= contrast_ratio(super::WHITE, background);
    let target = if towards_black { super::BLACK } else { super::WHITE };
    (0..20)
        .map(|step| mix(color, target, 95. - 5. * step as f64))
        .find(|candidate| contrast_ratio(*candidate, background) >= ratio)
        .unwrap_or(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oklch_mixes_are_those_of_chromium() {
        let mix = |a: (u8, u8, u8), b: (u8, u8, u8), weight| {
            let mixed = Color::rgb(a.0, a.1, a.2).mix_oklch(Color::rgb(b.0, b.1, b.2), weight);
            (mixed.r, mixed.g, mixed.b)
        };
        let red = (0xdc, 0x26, 0x26);
        assert_eq!(mix((0xfe, 0xe2, 0xe2), red, 0.93), (254, 215, 214));
        assert_eq!(mix((0xfe, 0xee, 0xee), red, 0.93), (254, 226, 222));
        assert_eq!(mix((0xf4, 0xf4, 0xf5), (0x56, 0x4d, 0xff), 0.97), (238, 240, 246));
        assert_eq!(mix((0x18, 0x18, 0x1b), (0xd4, 0xd4, 0xd8), 0.92), (39, 36, 37));
    }
}
