//! The app icons a user can pick. Settings files written by HackDesk name them, so the list must
//! match HackDesk's (`src/lib/app-icons.ts`).

/// Every app icon a user can pick. `system` follows the system's light or dark appearance.
pub const APP_ICON_IDS: [&str; 33] = [
    "system",
    "color-light",
    "color-dark",
    "solid-light",
    "solid-dark",
    "brand",
    "color-light-single",
    "color-dark-single",
    "solid-light-single",
    "solid-dark-single",
    "nightly",
    "glass",
    "blueprint",
    "neon",
    "terminal",
    "spectrum",
    "sketch",
    "sunset",
    "mint",
    "paper",
    "dracula",
    "solarized",
    "nord",
    "pixel",
    "pixel-purple",
    "crt",
    "matcha",
    "garden",
    "blocks",
    "gold",
    "sushi",
    "pancake",
    "mooncake",
];

pub const DEFAULT_APP_ICON: &str = "system";
