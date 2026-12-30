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
            ThemeId::LiquidGlass => "Live Glass",
            ThemeId::AlbumAura => "Album Aura",
            ThemeId::OledPure => "OLED",
        }
    }

    pub const fn uses_backdrop_blur(self) -> bool {
        !matches!(self, ThemeId::OledPure)
    }

    /// True for themes that display the reactive album-color aura wash (`Album Aura` and `OLED`).
    pub const fn supports_album_aura(self) -> bool {
        matches!(self, ThemeId::AlbumAura | ThemeId::OledPure)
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
    pub outer_rim: ColorRgba,
    pub border_top: ColorRgba,
    pub border_bottom: ColorRgba,
    pub specular_top: ColorRgba,
    pub text_primary: ColorRgba,
    pub text_secondary: ColorRgba,
    pub accent: ColorRgba,
    pub aura_glow: ColorRgba,
    pub card_bg: ColorRgba,
    pub chip_bg: ColorRgba,
    pub chip_hover_bg: ColorRgba,
    pub chip_active_bg: ColorRgba,
    pub shadow_alpha: f32,
}

/// Returns the visual tokens for the requested theme.
pub const fn theme_spec(id: ThemeId) -> ThemeSpec {
    match id {
        ThemeId::LiquidGlass => ThemeSpec {
            blur_sigma: 32.0,
            blur_saturation: 1.20,
            glass_tint: ColorRgba::from_hex(0x121316, 0.50),
            sheen_top: ColorRgba::from_hex(0xFFFFFF, 0.045),
            sheen_bottom: ColorRgba::from_hex(0x000000, 0.08),
            outer_rim: ColorRgba::from_hex(0x000000, 0.48),
            border_top: ColorRgba::from_hex(0xFFFFFF, 0.22),
            border_bottom: ColorRgba::from_hex(0xFFFFFF, 0.06),
            specular_top: ColorRgba::from_hex(0xFFFFFF, 0.14),
            text_primary: ColorRgba::from_hex(0xF6F7FA, 0.99),
            text_secondary: ColorRgba::from_hex(0xC8CDD6, 0.88),
            accent: ColorRgba::from_hex(0xE4E8F0, 1.0),
            aura_glow: ColorRgba::from_hex(0x000000, 0.0),
            card_bg: ColorRgba::from_hex(0xFFFFFF, 0.055),
            chip_bg: ColorRgba::from_hex(0xFFFFFF, 0.07),
            chip_hover_bg: ColorRgba::from_hex(0xFFFFFF, 0.12),
            chip_active_bg: ColorRgba::from_hex(0xFFFFFF, 0.18),
            shadow_alpha: 0.50,
        },
        ThemeId::AlbumAura => ThemeSpec {
            blur_sigma: 36.0,
            blur_saturation: 1.80,
            glass_tint: ColorRgba::from_hex(0x171022, 0.48),
            sheen_top: ColorRgba::from_hex(0xFFFFFF, 0.05),
            sheen_bottom: ColorRgba::from_hex(0x000000, 0.09),
            outer_rim: ColorRgba::from_hex(0x000000, 0.48),
            border_top: ColorRgba::from_hex(0xFFD6F3, 0.24),
            border_bottom: ColorRgba::from_hex(0xC084FC, 0.07),
            specular_top: ColorRgba::from_hex(0xFFE8F8, 0.15),
            text_primary: ColorRgba::from_hex(0xFCF5FF, 0.99),
            text_secondary: ColorRgba::from_hex(0xDFCAE8, 0.90),
            accent: ColorRgba::from_hex(0xFF5FA2, 1.0),
            aura_glow: ColorRgba::from_hex(0x000000, 0.0),
            card_bg: ColorRgba::from_hex(0xFFFFFF, 0.055),
            chip_bg: ColorRgba::from_hex(0xFFFFFF, 0.07),
            chip_hover_bg: ColorRgba::from_hex(0xFFFFFF, 0.13),
            chip_active_bg: ColorRgba::from_hex(0xFF5FA2, 0.28),
            shadow_alpha: 0.50,
        },
        ThemeId::OledPure => ThemeSpec {
            blur_sigma: 0.0,
            blur_saturation: 1.0,
            glass_tint: ColorRgba::from_hex(0x000000, 0.98),
            sheen_top: ColorRgba::from_hex(0xFFFFFF, 0.03),
            sheen_bottom: ColorRgba::from_hex(0xFFFFFF, 0.0),
            outer_rim: ColorRgba::from_hex(0x000000, 0.0),
            border_top: ColorRgba::from_hex(0xFFFFFF, 0.16),
            border_bottom: ColorRgba::from_hex(0xFFFFFF, 0.08),
            specular_top: ColorRgba::from_hex(0xFFFFFF, 0.08),
            text_primary: ColorRgba::from_hex(0xF2F4F8, 0.99),
            text_secondary: ColorRgba::from_hex(0x98A1B0, 0.92),
            accent: ColorRgba::from_hex(0x4ADE80, 1.0),
            aura_glow: ColorRgba::from_hex(0x000000, 0.0),
            card_bg: ColorRgba::from_hex(0x111317, 0.95),
            chip_bg: ColorRgba::from_hex(0x171A20, 0.95),
            chip_hover_bg: ColorRgba::from_hex(0x232730, 0.95),
            chip_active_bg: ColorRgba::from_hex(0x4ADE80, 0.24),
            shadow_alpha: 0.0,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_liquid_glass_theme_is_neutral_without_pink_cast() {
        assert_eq!(ThemeId::default(), ThemeId::LiquidGlass);
        let spec = theme_spec(ThemeId::LiquidGlass);
        let max_diff = |c: ColorRgba| (c.r - c.g).abs().max((c.g - c.b).abs()).max((c.r - c.b).abs());
        assert!(max_diff(spec.accent) < 0.08, "accent should be neutral, got {:?}", spec.accent);
        assert!(max_diff(spec.glass_tint) < 0.04, "tint should be neutral, got {:?}", spec.glass_tint);
        assert!(spec.blur_saturation <= 1.25);
    }
}
