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
    pub glass_tint: ColorRgba,
    pub border: ColorRgba,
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
            blur_sigma: 22.0,
            glass_tint: ColorRgba::from_hex(0x0E121B, 0.56),
            border: ColorRgba::from_hex(0xFFFFFF, 0.20),
            specular_top: ColorRgba::from_hex(0xFFFFFF, 0.34),
            text_primary: ColorRgba::from_hex(0xF5F7FC, 0.98),
            text_secondary: ColorRgba::from_hex(0xB8C2D6, 0.86),
            accent: ColorRgba::from_hex(0x63B3FF, 1.0),
            aura_glow: ColorRgba::from_hex(0x5B9BFF, 0.14),
            card_bg: ColorRgba::from_hex(0xFFFFFF, 0.08),
            chip_bg: ColorRgba::from_hex(0xFFFFFF, 0.09),
            chip_active_bg: ColorRgba::from_hex(0x63B3FF, 0.28),
            shadow_alpha: 0.30,
        },
        ThemeId::AlbumAura => ThemeSpec {
            blur_sigma: 26.0,
            glass_tint: ColorRgba::from_hex(0x160E1F, 0.60),
            border: ColorRgba::from_hex(0xF5B8FF, 0.26),
            specular_top: ColorRgba::from_hex(0xFFE1F7, 0.36),
            text_primary: ColorRgba::from_hex(0xFCF5FF, 0.98),
            text_secondary: ColorRgba::from_hex(0xD8C2E6, 0.88),
            accent: ColorRgba::from_hex(0xFF6B9E, 1.0),
            aura_glow: ColorRgba::from_hex(0xFF4D8D, 0.32),
            card_bg: ColorRgba::from_hex(0xFFFFFF, 0.08),
            chip_bg: ColorRgba::from_hex(0xFFFFFF, 0.09),
            chip_active_bg: ColorRgba::from_hex(0xFF6B9E, 0.30),
            shadow_alpha: 0.34,
        },
        ThemeId::OledPure => ThemeSpec {
            blur_sigma: 0.0,
            glass_tint: ColorRgba::from_hex(0x000000, 0.98),
            border: ColorRgba::from_hex(0xFFFFFF, 0.14),
            specular_top: ColorRgba::from_hex(0xFFFFFF, 0.12),
            text_primary: ColorRgba::from_hex(0xF2F4F8, 0.98),
            text_secondary: ColorRgba::from_hex(0x8E96A4, 0.90),
            accent: ColorRgba::from_hex(0x4ADE80, 1.0),
            aura_glow: ColorRgba::from_hex(0x000000, 0.0),
            card_bg: ColorRgba::from_hex(0x111317, 0.95),
            chip_bg: ColorRgba::from_hex(0x171A20, 0.95),
            chip_active_bg: ColorRgba::from_hex(0x4ADE80, 0.24),
            shadow_alpha: 0.0,
        },
    }
}
