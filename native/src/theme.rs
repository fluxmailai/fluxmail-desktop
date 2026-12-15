//! Colors from the Electron renderer's `styles.css`, so the two shells look alike.

use gpui::{Hsla, Rgba, WindowAppearance, rgb, rgba};

#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub ink: Rgba,
    pub ink_soft: Rgba,
    pub muted: Rgba,
    pub sidebar: Rgba,
    pub panel: Rgba,
    pub paper: Rgba,
    pub field: Rgba,
    pub field_strong: Rgba,
    pub muted_faint: Rgba,
    pub accent_faint: Rgba,
    pub hairline: Rgba,
    pub hairline_soft: Rgba,
    pub accent: Rgba,
    pub accent_deep: Rgba,
    /// A filled accent button under the pointer: the Electron app's `.primary-button:hover`.
    pub accent_hover: Rgba,
    pub row_selected: Rgba,
    pub row_hover: Rgba,
    /// A sidebar row under the pointer: the ink at 5%, as the Electron app's `.nav-item:hover`.
    pub nav_hover: Rgba,
    pub gold: Rgba,
    pub danger: Rgba,
}

impl Theme {
    pub fn light() -> Self {
        Self {
            dark: false,
            ink: rgb(0x232323),
            ink_soft: rgb(0x505050),
            muted: rgb(0x777777),
            sidebar: rgb(0xf2f2f1),
            panel: rgb(0xfafafa),
            paper: rgb(0xffffff),
            field: rgb(0xf0f0ef),
            field_strong: rgb(0xe9e9e8),
            muted_faint: rgb(0x999999),
            accent_faint: rgb(0xf0f3fc),
            hairline: rgba(0x1818181c),
            hairline_soft: rgba(0x18181811),
            accent: rgb(0x315ece),
            accent_deep: rgb(0x24469f),
            accent_hover: rgb(0x294fb4),
            row_selected: rgb(0xebebea),
            row_hover: rgb(0xf3f3f2),
            nav_hover: rgba(0x2323230d),
            gold: rgb(0xd69318),
            danger: rgb(0xb33f36),
        }
    }

    pub fn dark() -> Self {
        Self {
            dark: true,
            ink: rgb(0xeeefeb),
            ink_soft: rgb(0xc3c5bf),
            muted: rgb(0x92958e),
            sidebar: rgb(0x202124),
            panel: rgb(0x242528),
            paper: rgb(0x28292c),
            field: rgb(0x303135),
            field_strong: rgb(0x36373b),
            muted_faint: rgb(0x747770),
            accent_faint: rgb(0x2b3246),
            hairline: rgba(0xffffff1a),
            hairline_soft: rgba(0xffffff11),
            accent: rgb(0x6f91ed),
            accent_deep: rgb(0xaec0f5),
            // Darker than the accent, as the Electron app's dark `.primary-button:hover`, so
            // white text stays readable.
            accent_hover: rgb(0x5b7bd4),
            row_selected: rgb(0x34363a),
            row_hover: rgb(0x2c2d31),
            nav_hover: rgba(0xeeefeb0d),
            gold: rgb(0xe3a631),
            danger: rgb(0xed8b83),
        }
    }

    /// Picks the palette from the saved preference, falling back to the system's appearance.
    pub fn resolve(preference: &str, appearance: WindowAppearance) -> Self {
        let dark = match preference {
            "dark" => true,
            "light" => false,
            _ => matches!(
                appearance,
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
        };
        if dark { Self::dark() } else { Self::light() }
    }

    pub fn reader_background(&self) -> Hsla {
        self.paper.into()
    }
}
