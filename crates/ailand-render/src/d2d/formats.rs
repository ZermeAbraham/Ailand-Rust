//! Shared immutable DirectWrite text formats (`locale = w!("")`) and measurement helpers.
//! Alignments are baked into separate format handles at creation time so shared formats
//! are NEVER mutated mid-frame.

use windows::core::Result;
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteTextFormat, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_REGULAR,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWRITE_WORD_WRAPPING_WRAP,
};

#[derive(Clone)]
pub struct AlignedFormat {
    pub leading: IDWriteTextFormat,
    pub center: IDWriteTextFormat,
    pub trailing: IDWriteTextFormat,
}

impl AlignedFormat {
    #[inline]
    pub fn for_align(&self, align: DWRITE_TEXT_ALIGNMENT) -> &IDWriteTextFormat {
        if align == DWRITE_TEXT_ALIGNMENT_CENTER {
            &self.center
        } else if align == DWRITE_TEXT_ALIGNMENT_TRAILING {
            &self.trailing
        } else {
            &self.leading
        }
    }
}

#[derive(Clone)]
pub struct TextFormats {
    pub clock: AlignedFormat,
    pub idle_clock: AlignedFormat,
    pub lyric: AlignedFormat,
    pub song_title: AlignedFormat,
    pub label: AlignedFormat,
    pub label_wrap: IDWriteTextFormat,
    pub sub: AlignedFormat,
    pub sub_wrap_center: IDWriteTextFormat,
    pub title: AlignedFormat,
    pub weather_hero: AlignedFormat,
    pub temp_big: AlignedFormat,
    pub metric_lbl: AlignedFormat,
    pub tiny: AlignedFormat,
    pub tiny_untrimmed: IDWriteTextFormat,
    pub chip: AlignedFormat,
    pub toast_title: AlignedFormat,
    pub toast_sub: AlignedFormat,
}

fn make_single(
    dwrite: &IDWriteFactory,
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
    align: DWRITE_TEXT_ALIGNMENT,
    para: DWRITE_PARAGRAPH_ALIGNMENT,
    wrap: bool,
    ellipsis: bool,
) -> Result<IDWriteTextFormat> {
    unsafe {
        let fmt = dwrite.CreateTextFormat(
            windows::core::w!("Segoe UI"),
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            windows::core::w!(""),
        )?;
        fmt.SetWordWrapping(if wrap {
            DWRITE_WORD_WRAPPING_WRAP
        } else {
            DWRITE_WORD_WRAPPING_NO_WRAP
        })?;
        fmt.SetTextAlignment(align)?;
        fmt.SetParagraphAlignment(para)?;
        if ellipsis {
            if let Ok(sign) = dwrite.CreateEllipsisTrimmingSign(&fmt) {
                let trimming = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                };
                let _ = fmt.SetTrimming(&trimming, Some(&sign));
            }
        }
        Ok(fmt)
    }
}

fn make_aligned(
    dwrite: &IDWriteFactory,
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
) -> Result<AlignedFormat> {
    Ok(AlignedFormat {
        leading: make_single(
            dwrite,
            size,
            weight,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
            true,
        )?,
        center: make_single(
            dwrite,
            size,
            weight,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
            true,
        )?,
        trailing: make_single(
            dwrite,
            size,
            weight,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
            true,
        )?,
    })
}

impl TextFormats {
    pub(crate) fn new(dwrite: &IDWriteFactory) -> Result<Self> {
        Ok(Self {
            clock: make_aligned(dwrite, 13.5, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
            idle_clock: make_aligned(dwrite, 26.0, DWRITE_FONT_WEIGHT_BOLD)?,
            lyric: make_aligned(dwrite, 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
            song_title: make_aligned(dwrite, 16.0, DWRITE_FONT_WEIGHT_BOLD)?,
            label: make_aligned(dwrite, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
            label_wrap: make_single(
                dwrite,
                12.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
                true,
                false,
            )?,
            sub: make_aligned(dwrite, 11.0, DWRITE_FONT_WEIGHT_REGULAR)?,
            sub_wrap_center: make_single(
                dwrite,
                11.0,
                DWRITE_FONT_WEIGHT_REGULAR,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
                true,
                false,
            )?,
            title: make_aligned(dwrite, 15.5, DWRITE_FONT_WEIGHT_BOLD)?,
            weather_hero: make_aligned(dwrite, 22.0, DWRITE_FONT_WEIGHT_REGULAR)?,
            temp_big: make_aligned(dwrite, 24.0, DWRITE_FONT_WEIGHT_BOLD)?,
            metric_lbl: make_aligned(dwrite, 10.5, DWRITE_FONT_WEIGHT_REGULAR)?,
            tiny: make_aligned(dwrite, 9.5, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
            tiny_untrimmed: make_single(
                dwrite,
                9.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
                false,
            )?,
            chip: make_aligned(dwrite, 11.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
            toast_title: make_aligned(dwrite, 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
            toast_sub: make_aligned(dwrite, 11.0, DWRITE_FONT_WEIGHT_REGULAR)?,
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
