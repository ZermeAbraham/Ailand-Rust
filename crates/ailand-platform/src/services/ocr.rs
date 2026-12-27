//! Zero-dependency native Windows OCR engine (`Windows.Media.Ocr`).
//! Loaded strictly on demand when the user clicks OCR in the screenshot editor (0 MB idle).

use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

/// Recognizes text from a 32bpp premultiplied BGRA buffer using the user's installed OCR language.
pub fn recognize_pbgra_ocr(width: u32, height: u32, pbgra: &[u8]) -> Result<String, String> {
    if width == 0 || height == 0 || pbgra.len() < (width * height * 4) as usize {
        return Err("Imagen inválida para OCR".into());
    }
    let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
    let res = run_ocr_inner(width, height, pbgra);
    if com_ok {
        unsafe { CoUninitialize() };
    }
    res
}

fn run_ocr_inner(width: u32, height: u32, pbgra: &[u8]) -> Result<String, String> {
    let writer = DataWriter::new().map_err(|e| format!("DataWriter: {e}"))?;
    writer
        .WriteBytes(&pbgra[..(width * height * 4) as usize])
        .map_err(|e| format!("WriteBytes: {e}"))?;
    let buf = writer
        .DetachBuffer()
        .map_err(|e| format!("DetachBuffer: {e}"))?;

    let bmp = SoftwareBitmap::CreateCopyFromBuffer(
        &buf,
        BitmapPixelFormat::Bgra8,
        width as i32,
        height as i32,
    )
    .map_err(|e| format!("SoftwareBitmap: {e}"))?;

    let engine = OcrEngine::TryCreateFromUserProfileLanguages()
        .map_err(|_| "No hay idioma OCR instalado en Windows".to_string())?;
    let op = engine
        .RecognizeAsync(&bmp)
        .map_err(|e| format!("RecognizeAsync: {e}"))?;
    let ocr_res = op.join().map_err(|e| format!("OCR join: {e}"))?;
    let text = ocr_res
        .Text()
        .map_err(|e| format!("OCR Text: {e}"))?
        .to_string();
    Ok(text.trim().to_string())
}
