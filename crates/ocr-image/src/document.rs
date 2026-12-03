//! An OCR input document: a single image, a PDF, or a multi-page TIFF.

use std::fs;
use std::path::{Path, PathBuf};

use image::DynamicImage;
use ocr_core::cancellation::CancellationToken;
use ocr_core::constants::is_pdf_path;
use ocr_core::errors::OcrError;

use crate::image_utils::{decode_image, load_image};
use crate::pdf::{inspect_pdf, render_pdf_page};
use crate::tiff::TiffPages;

pub struct Document {
    path: PathBuf,
    kind: Kind,
    warning: Option<&'static str>,
}

enum Kind {
    Image,
    Pdf { pages: usize },
    Tiff(TiffPages),
}

impl Document {
    pub fn open(path: &Path, cancel_token: Option<&CancellationToken>) -> Result<Self, OcrError> {
        let mut warning = None;
        let kind = if is_pdf_path(path) {
            Kind::Pdf {
                pages: inspect_pdf(path, cancel_token)?,
            }
        } else {
            match read_tiff(path)? {
                Some(pages) => {
                    if pages.damaged {
                        warning = Some("file TIFF danneggiato, alcune pagine potrebbero mancare");
                    }
                    if pages.needs_paging() {
                        Kind::Tiff(pages)
                    } else {
                        Kind::Image
                    }
                }
                None => Kind::Image,
            }
        };
        Ok(Self {
            path: path.to_path_buf(),
            kind,
            warning,
        })
    }

    /// Reason why some pages may be missing.
    pub fn warning(&self) -> Option<&'static str> {
        self.warning
    }

    /// Number of pages, or `None` for a single image.
    pub fn page_count(&self) -> Option<usize> {
        match &self.kind {
            Kind::Image => None,
            Kind::Pdf { pages } => Some(*pages),
            Kind::Tiff(pages) => Some(pages.page_count()).filter(|n| *n > 1),
        }
    }

    /// Loads the 1-based `page_num` (ignored for a single image).
    pub fn load_page(
        &mut self,
        page_num: usize,
        pdf_dpi: u32,
        cancel_token: Option<&CancellationToken>,
    ) -> Result<DynamicImage, OcrError> {
        match &mut self.kind {
            Kind::Image => load_image(&self.path),
            Kind::Pdf { .. } => render_pdf_page(&self.path, page_num, pdf_dpi, cancel_token),
            Kind::Tiff(pages) => {
                let bytes = pages.page_bytes(page_num).ok_or_else(|| {
                    OcrError::image_load(
                        self.path.to_string_lossy(),
                        format!("Pagina {page_num} non trovata"),
                    )
                })?;
                decode_image(bytes, &self.path)
            }
        }
    }
}

fn read_tiff(path: &Path) -> Result<Option<TiffPages>, OcrError> {
    let mut header = [0u8; 4];
    let is_tiff = fs::File::open(path)
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut header))
        .is_ok()
        && matches!(
            &header,
            b"II\x2a\x00" | b"MM\x00\x2a" | b"II\x2b\x00" | b"MM\x00\x2b"
        );
    if !is_tiff {
        return Ok(None);
    }
    let bytes = fs::read(path)?;
    Ok(TiffPages::parse(bytes))
}

#[cfg(test)]
mod tests {
    use image::{GrayImage, ImageFormat, Luma};

    use super::*;

    /// Joins single-page little-endian TIFFs by appending each file and relocating offsets.
    fn two_page_tiff(dir: &Path) -> PathBuf {
        let page = |value: u8, width: u32| {
            let mut out = std::io::Cursor::new(Vec::new());
            GrayImage::from_pixel(width, 8, Luma([value]))
                .write_to(&mut out, ImageFormat::Tiff)
                .unwrap();
            out.into_inner()
        };
        let mut first = page(10, 16);
        let second = page(200, 24);
        let u16_at = |b: &[u8], at: usize| u16::from_le_bytes([b[at], b[at + 1]]);
        let u32_at = |b: &[u8], at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());

        let base = first.len() as u32;
        let mut moved = second.clone();
        let ifd = u32_at(&second, 4) as usize;
        let entries = u16_at(&second, ifd) as usize;
        for i in 0..entries {
            let entry = ifd + 2 + i * 12;
            let size = match u16_at(&second, entry + 2) {
                1 | 2 => 1,
                3 => 2,
                4 => 4,
                _ => 8,
            } * u32_at(&second, entry + 4);
            // Out-of-line values and StripOffsets (273) hold file offsets.
            if size > 4 || u16_at(&second, entry) == 273 {
                let relocated = u32_at(&second, entry + 8) + base;
                moved[entry + 8..entry + 12].copy_from_slice(&relocated.to_le_bytes());
            }
        }
        let first_ifd = u32_at(&first, 4) as usize;
        let next_at = first_ifd + 2 + u16_at(&first, first_ifd) as usize * 12;
        first[next_at..next_at + 4].copy_from_slice(&(base + ifd as u32).to_le_bytes());
        first.extend(moved);

        let path = dir.join("scansione.tiff");
        fs::write(&path, first).unwrap();
        path
    }

    #[test]
    fn multi_page_tiff_exposes_every_page() {
        let dir = tempfile::tempdir().unwrap();
        let mut doc = Document::open(&two_page_tiff(dir.path()), None).unwrap();
        assert_eq!(doc.page_count(), Some(2));

        let second = doc.load_page(2, 150, None).unwrap().into_luma8();
        assert_eq!((second.width(), second.get_pixel(0, 0)[0]), (24, 200));
        let first = doc.load_page(1, 150, None).unwrap().into_luma8();
        assert_eq!((first.width(), first.get_pixel(0, 0)[0]), (16, 10));
        assert!(doc.load_page(3, 150, None).is_err());
    }

    #[test]
    fn thumbnails_are_not_pages() {
        let dir = tempfile::tempdir().unwrap();
        let path = two_page_tiff(dir.path());
        let mut bytes = fs::read(&path).unwrap();
        let first = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
        let entries = u16::from_le_bytes([bytes[first], bytes[first + 1]]) as usize;
        let next_at = first + 2 + entries * 12;
        let second = u32::from_le_bytes(bytes[next_at..next_at + 4].try_into().unwrap()) as usize;
        // Turn the first entry of the second page into NewSubfileType = 1 (reduced copy).
        let reduced = [254, 0, 4, 0, 1, 0, 0, 0, 1, 0, 0, 0];
        let original = bytes.clone();
        bytes[second + 2..second + 14].copy_from_slice(&reduced);
        fs::write(&path, &bytes).unwrap();
        let doc = Document::open(&path, None).unwrap();
        assert_eq!((doc.page_count(), doc.warning()), (None, None));

        // With the thumbnail stored first, the only page is the second directory.
        bytes = original;
        bytes[first + 2..first + 14].copy_from_slice(&reduced);
        fs::write(&path, &bytes).unwrap();
        let mut doc = Document::open(&path, None).unwrap();
        assert_eq!(doc.page_count(), None);
        assert_eq!(doc.load_page(1, 150, None).unwrap().width(), 24);
    }

    #[test]
    fn truncated_tiff_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let path = two_page_tiff(dir.path());
        assert_eq!(Document::open(&path, None).unwrap().warning(), None);
        let mut bytes = fs::read(&path).unwrap();
        let first = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
        let entries = u16::from_le_bytes([bytes[first], bytes[first + 1]]) as usize;
        bytes.truncate(first + 2 + entries * 12 + 4);
        fs::write(&path, bytes).unwrap();
        let doc = Document::open(&path, None).unwrap();
        assert!(doc.warning().is_some());
    }

    /// Two 1x1 grayscale pages, little-endian BigTIFF.
    #[test]
    fn big_tiff_pages_are_decoded() {
        let mut bytes = b"II\x2b\x00\x08\x00\x00\x00".to_vec();
        bytes.extend(16u64.to_le_bytes());
        for (value, last) in [(30u8, false), (90, true)] {
            let start = bytes.len() as u64;
            let tags: [(u16, u64); 8] = [
                (256, 1),
                (257, 1),
                (258, 8),
                (259, 1),
                (262, 1),
                (273, start + 8 + 8 * 20 + 8),
                (278, 1),
                (279, 1),
            ];
            bytes.extend((tags.len() as u64).to_le_bytes());
            for (tag, val) in tags {
                bytes.extend(tag.to_le_bytes());
                bytes.extend(16u16.to_le_bytes());
                bytes.extend(1u64.to_le_bytes());
                bytes.extend(val.to_le_bytes());
            }
            let next = bytes.len() as u64 + 8 + 8;
            bytes.extend(if last { 0 } else { next }.to_le_bytes());
            bytes.extend([value, 0, 0, 0, 0, 0, 0, 0]);
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("big.tif");
        fs::write(&path, bytes).unwrap();
        let mut doc = Document::open(&path, None).unwrap();
        assert_eq!(doc.page_count(), Some(2));
        for (page, value) in [(1, 30), (2, 90)] {
            let image = doc.load_page(page, 150, None).unwrap().into_luma8();
            assert_eq!(image.get_pixel(0, 0)[0], value);
        }
        assert!(load_image(&path).is_ok());
    }

    #[test]
    fn endless_tiff_directories_are_bounded() {
        let mut bytes = b"II\x2a\x00\x08\x00\x00\x00".to_vec();
        for i in 0..1_000_000u32 {
            bytes.extend(0u16.to_le_bytes());
            bytes.extend((8 + (i + 1) * 6).to_le_bytes());
        }
        let started = std::time::Instant::now();
        assert!(TiffPages::parse(bytes).unwrap().damaged);
        assert!(started.elapsed().as_secs() < 2);
    }

    #[test]
    fn single_page_images_have_no_page_count() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.png", "a.tiff"] {
            let path = dir.path().join(name);
            GrayImage::from_pixel(8, 8, Luma([7])).save(&path).unwrap();
            assert_eq!(Document::open(&path, None).unwrap().page_count(), None);
        }
    }

    #[test]
    fn looping_tiff_directories_terminate() {
        // One empty directory at offset 8 whose "next" points back to itself.
        let mut bytes = b"II\x2a\x00".to_vec();
        bytes.extend(8u32.to_le_bytes());
        bytes.extend(0u16.to_le_bytes());
        bytes.extend(8u32.to_le_bytes());
        let pages = TiffPages::parse(bytes).unwrap();
        assert_eq!((pages.page_count(), pages.damaged), (1, true));
    }
}
