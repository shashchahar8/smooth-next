//! Local on-device OCR using `Windows.Media.Ocr`.
//! Zero cloud uploads; invoked only on explicit user action from a worker thread.
use std::path::Path;
use windows::core::{Result, HSTRING};
use windows::Graphics::Imaging::BitmapDecoder;
use windows::Media::Ocr::OcrEngine;
use windows::Storage::{FileAccessMode, StorageFile};

/// Extracts text from an image file using the user's installed Windows OCR language packs.
pub fn recognize_file(path: &Path) -> Result<String> {
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?.join()?;
    let stream = file.OpenAsync(FileAccessMode::Read)?.join()?;
    let decoder = BitmapDecoder::CreateAsync(&stream)?.join()?;
    let bitmap = decoder.GetSoftwareBitmapAsync()?.join()?;
    let engine = OcrEngine::TryCreateFromUserProfileLanguages()?;
    let result = engine.RecognizeAsync(&bitmap)?.join()?;
    Ok(result.Text()?.to_string())
}
