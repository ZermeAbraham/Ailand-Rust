//! Shared DirectWrite text formats and line-width measurement helpers.

use windows::core::Result;
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteTextFormat, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_TEXT_METRICS, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP,
};

#[derive(Clone)]
pub struct TextFormats {
    pub clock: IDWriteTextFormat,
    pub idle_clock: IDWriteTextFormat,
    pub lyric: IDWriteTextFormat,
    pub song_title: IDWriteTextFormat,
    pub label: IDWriteTextFormat,
    pub sub: IDWriteTextFormat,
    pub title: IDWriteTextFormat,
    pub weather_hero: IDWriteTextFormat,
    pub temp_big: IDWriteTextFormat,
    #[allow(dead_code)]
    pub metric_val: IDWriteTextFormat,
    pub metric_lbl: IDWriteTextFormat,
    pub tiny: IDWriteTextFormat,
    pub chip: IDWriteTextFormat,
    pub toast_title: IDWriteTextFormat,
    pub toast_sub: IDWriteTextFormat,
}

impl TextFormats {
    pub(crate) fn new(dwrite: &IDWriteFactory) -> Result<Self> {
        let make = |size: f32, weight| -> Result<IDWriteTextFormat> {
            unsafe {
                let fmt = dwrite.CreateTextFormat(
                    windows::core::w!("Segoe UI"),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    windows::core::w!("es-MX"),
                )?;
                fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                if let Ok(sign) = dwrite.CreateEllipsisTrimmingSign(&fmt) {
                    let trimming = DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        delimiter: 0,
                        delimiterCount: 0,
                    };
                    let _ = fmt.SetTrimming(&trimming, Some(&sign));
                }
                Ok(fmt)
            }
        };
        Ok(Self {
            clock: make(13.5, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
            idle_clock: make(26.0, DWRITE_FONT_WEIGHT_BOLD)?,
            lyric: make(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
            song_title: make(16.0, DWRITE_FONT_WEIGHT_BOLD)?,
            label: make(12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
            sub: make(11.0, DWRITE_FONT_WEIGHT_REGULAR)?,
            title: make(15.5, DWRITE_FONT_WEIGHT_BOLD)?,
            weather_hero: make(22.0, DWRITE_FONT_WEIGHT_REGULAR)?,
            temp_big: make(24.0, DWRITE_FONT_WEIGHT_BOLD)?,
            metric_val: make(14.5, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
            metric_lbl: make(10.5, DWRITE_FONT_WEIGHT_REGULAR)?,
            tiny: make(9.5, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
            chip: make(11.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
            toast_title: make(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
            toast_sub: make(11.0, DWRITE_FONT_WEIGHT_REGULAR)?,
        })
    }
}

pub(crate) fn measure_one_line(
    dwrite: &IDWriteFactory,
    scratch: &mut Vec<u16>,
    text: &str,
    format: &IDWriteTextFormat,
) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    scratch.clear();
    scratch.extend(text.encode_utf16());
    let Ok(layout) = (unsafe { dwrite.CreateTextLayout(scratch, format, 2000.0, 32.0) }) else {
        return 0.0;
    };
    let mut metrics = DWRITE_TEXT_METRICS::default();
    if unsafe { layout.GetMetrics(&mut metrics) }.is_ok() {
        metrics.widthIncludingTrailingWhitespace.max(0.0)
    } else {
        0.0
    }
}
