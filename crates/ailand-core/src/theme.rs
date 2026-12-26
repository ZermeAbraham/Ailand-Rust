//! Theme definitions and RGBA color helpers for Ailand Native.

/// Linear/sRGB floating-point RGBA color in `[0.0, 1.0]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorRgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl ColorRgba {
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub const fn from_hex(hex: u32, a: f32) -> Self {
        let r = ((hex >> 16) & 0xFF) as f32 / 255.0;
        let g = ((hex >> 8) & 0xFF) as f32 / 255.0;
        let b = (hex & 0xFF) as f32 / 255.0;
        Self { r, g, b, a }
    }

    pub const fn with_alpha(self, a: f32) -> Self {
        Self { a, ..self }
    }
}

/// Available visual themes in Milestone 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ThemeId {
    #[default]
    LiquidGlass,
    AlbumAura,
    OledPure,
}

impl ThemeId {
    pub const ALL: [ThemeId; 3] = [ThemeId::LiquidGlass, ThemeId::AlbumAura, ThemeId::OledPure];

    pub const fn next(self) -> Self {
        match self {
            ThemeId::LiquidGlass => ThemeId::AlbumAura,
            ThemeId::AlbumAura => ThemeId::OledPure,
            ThemeId::OledPure => ThemeId::LiquidGlass,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            ThemeId::LiquidGlass => "Liquid Glass",
            ThemeId::AlbumAura => "Album Aura",
            ThemeId::OledPure => "OLED",
        }
    }

    pub const fn uses_backdrop_blur(self) -> bool {
        !matches!(self, ThemeId::OledPure)
    }
}

/// Resolved visual tokens consumed by the GPU renderer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeSpec {
    pub blur_sigma: f32,
    pub blur_saturation: f32,
    pub glass_tint: ColorRgba,
    pub sheen_top: ColorRgba,
    pub sheen_bottom: ColorRgba,
    pub border_top: ColorRgba,
    pub border_bottom: ColorRgba,
    pub specular_top: ColorRgba,
    pub text_primary: ColorRgba,
    pub text_secondary: ColorRgba,
    pub accent: ColorRgba,
    pub aura_glow: ColorRgba,
    pub card_bg: ColorRgba,
    pub chip_bg: ColorRgba,
    pub chip_active_bg: ColorRgba,
    pub shadow_alpha: f32,
}

/// Returns the visual tokens for the requested theme.
pub const fn theme_spec(id: ThemeId) -> ThemeSpec {
    match id {
        ThemeId::LiquidGlass => ThemeSpec {
            blur_sigma: 18.0,
            blur_saturation: 1.50,
            glass_tint: ColorRgba::from_hex(0x101622, 0.20),
            sheen_top: ColorRgba::from_hex(0xFFFFFF, 0.20),
            sheen_bottom: ColorRgba::from_hex(0xFFFFFF, 0.06),
            border_top: ColorRgba::from_hex(0xFFFFFF, 0.58),
            border_bottom: ColorRgba::from_hex(0xFFFFFF, 0.22),
            specular_top: ColorRgba::from_hex(0xFFFFFF, 0.42),
            text_primary: ColorRgba::from_hex(0xF8FAFF, 0.99),
            text_secondary: ColorRgba::from_hex(0xDCE4F5, 0.92),
            accent: ColorRgba::from_hex(0x63B3FF, 1.0),
            aura_glow: ColorRgba::from_hex(0x88C8FF, 0.0),
            card_bg: ColorRgba::from_hex(0x0B101A, 0.22),
            chip_bg: ColorRgba::from_hex(0xFFFFFF, 0.12),
            chip_active_bg: ColorRgba::from_hex(0x63B3FF, 0.34),
            shadow_alpha: 0.32,
        },
        ThemeId::AlbumAura => ThemeSpec {
            blur_sigma: 22.0,
            blur_saturation: 1.65,
            glass_tint: ColorRgba::from_hex(0x190E26, 0.28),
            sheen_top: ColorRgba::from_hex(0xFFE4F4, 0.18),
            sheen_bottom: ColorRgba::from_hex(0xD8B4FE, 0.07),
            border_top: ColorRgba::from_hex(0xFFD6F3, 0.56),
            border_bottom: ColorRgba::from_hex(0xC084FC, 0.24),
            specular_top: ColorRgba::from_hex(0xFFE8F8, 0.44),
            text_primary: ColorRgba::from_hex(0xFCF5FF, 0.99),
            text_secondary: ColorRgba::from_hex(0xE8D4F5, 0.92),
            accent: ColorRgba::from_hex(0xFF6B9E, 1.0),
            aura_glow: ColorRgba::from_hex(0xFF5FA2, 0.22),
            card_bg: ColorRgba::from_hex(0x12091E, 0.26),
            chip_bg: ColorRgba::from_hex(0xFFFFFF, 0.12),
            chip_active_bg: ColorRgba::from_hex(0xFF6B9E, 0.36),
            shadow_alpha: 0.34,
        },
        ThemeId::OledPure => ThemeSpec {
            blur_sigma: 0.0,
            blur_saturation: 1.0,
            glass_tint: ColorRgba::from_hex(0x000000, 0.98),
            sheen_top: ColorRgba::from_hex(0xFFFFFF, 0.05),
            sheen_bottom: ColorRgba::from_hex(0xFFFFFF, 0.0),
            border_top: ColorRgba::from_hex(0xFFFFFF, 0.18),
            border_bottom: ColorRgba::from_hex(0xFFFFFF, 0.10),
            specular_top: ColorRgba::from_hex(0xFFFFFF, 0.12),
            text_primary: ColorRgba::from_hex(0xF2F4F8, 0.99),
            text_secondary: ColorRgba::from_hex(0x98A1B0, 0.92),
            accent: ColorRgba::from_hex(0x4ADE80, 1.0),
            aura_glow: ColorRgba::from_hex(0x000000, 0.0),
            card_bg: ColorRgba::from_hex(0x111317, 0.95),
            chip_bg: ColorRgba::from_hex(0x171A20, 0.95),
            chip_active_bg: ColorRgba::from_hex(0x4ADE80, 0.24),
            shadow_alpha: 0.0,
        },
    }
}
