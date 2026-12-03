//! Page directory of multi-page TIFF files.
//!
//! The `image` crate only decodes the first page. Pages are a linked list of
//! directories, so any page can be decoded by pointing the header at its directory.

use std::collections::HashSet;

/// Longer directory chains are considered corrupt.
const MAX_DIRECTORIES: usize = 10_000;

/// A TIFF file opened for page-by-page access.
pub struct TiffPages {
    bytes: Vec<u8>,
    layout: Layout,
    offsets: Vec<u64>,
    /// The directory chain is broken: pages may be missing.
    pub damaged: bool,
}

#[derive(Clone, Copy)]
struct Layout {
    little_endian: bool,
    big_tiff: bool,
}

impl Layout {
    fn detect(bytes: &[u8]) -> Option<Self> {
        let (little_endian, big_tiff) = match bytes.get(..4)? {
            b"II\x2a\x00" => (true, false),
            b"MM\x00\x2a" => (false, false),
            b"II\x2b\x00" => (true, true),
            b"MM\x00\x2b" => (false, true),
            _ => return None,
        };
        Some(Self {
            little_endian,
            big_tiff,
        })
    }

    fn read(self, bytes: &[u8], at: u64, len: usize) -> Option<u64> {
        let start = usize::try_from(at).ok()?;
        let raw = bytes.get(start..start.checked_add(len)?)?;
        let fold = |acc: u64, b: &u8| (acc << 8) | u64::from(*b);
        Some(if self.little_endian {
            raw.iter().rev().fold(0, fold)
        } else {
            raw.iter().fold(0, fold)
        })
    }

    fn offset_len(self) -> usize {
        if self.big_tiff { 8 } else { 4 }
    }

    fn first_offset_at(self) -> u64 {
        if self.big_tiff { 8 } else { 4 }
    }

    /// Returns the byte lengths of the entry count and of one entry.
    fn directory_lens(self) -> (usize, u64) {
        if self.big_tiff { (8, 20) } else { (2, 12) }
    }

    /// Whether the directory holds a page, not a thumbnail or a transparency mask.
    fn is_page(self, bytes: &[u8], directory: u64) -> bool {
        const NEW_SUBFILE_TYPE: u64 = 254;
        const SUBFILE_TYPE: u64 = 255;
        const SHORT: u64 = 3;
        let (count_len, entry_len) = self.directory_lens();
        let Some(entries) = self.read(bytes, directory, count_len) else {
            return false;
        };
        // Entries are sorted by tag and these two tags are the lowest in use.
        for index in 0..entries.min(4) {
            let entry = directory + count_len as u64 + index * entry_len;
            let Some((tag, kind)) = self
                .read(bytes, entry, 2)
                .zip(self.read(bytes, entry + 2, 2))
            else {
                return false;
            };
            let value_at = entry + entry_len - self.offset_len() as u64;
            let value = self
                .read(bytes, value_at, if kind == SHORT { 2 } else { 4 })
                .unwrap_or(0);
            // NewSubfileType: bit 0 reduced copy, bit 2 mask. SubfileType: 2 reduced copy.
            if (tag == NEW_SUBFILE_TYPE && value & 0b101 != 0)
                || (tag == SUBFILE_TYPE && value == 2)
            {
                return false;
            }
        }
        true
    }

    /// Returns the offset of the directory following the one at `directory`.
    fn next_directory(self, bytes: &[u8], directory: u64) -> Option<u64> {
        let (count_len, entry_len) = self.directory_lens();
        let entries = self.read(bytes, directory, count_len)?;
        let next_at = entries
            .checked_mul(entry_len)?
            .checked_add(directory)?
            .checked_add(count_len as u64)?;
        self.read(bytes, next_at, self.offset_len())
    }
}

impl TiffPages {
    /// Returns `None` when `bytes` is not a readable TIFF file.
    pub fn parse(bytes: Vec<u8>) -> Option<Self> {
        let layout = Layout::detect(&bytes)?;
        let mut offsets = Vec::new();
        let mut visited = HashSet::new();
        let mut next = layout.read(&bytes, layout.first_offset_at(), layout.offset_len())?;
        // A repeated offset means a looping directory chain.
        while next != 0 && visited.len() < MAX_DIRECTORIES && visited.insert(next) {
            if layout.is_page(&bytes, next) {
                offsets.push(next);
            }
            match layout.next_directory(&bytes, next) {
                Some(following) => next = following,
                None => break,
            }
        }
        Some(Self {
            // A whole chain ends with a null offset.
            damaged: next != 0,
            bytes,
            layout,
            offsets,
        })
    }

    /// Whether decoding the file as a plain image would miss or mistake pages.
    pub fn needs_paging(&self) -> bool {
        let first = self.layout.read(
            &self.bytes,
            self.layout.first_offset_at(),
            self.layout.offset_len(),
        );
        self.offsets.len() > 1
            || (self.offsets.len() == 1 && self.offsets.first().copied() != first)
    }

    pub fn page_count(&self) -> usize {
        self.offsets.len()
    }

    /// Returns a TIFF file whose first page is the 1-based `page_num`.
    pub fn page_bytes(&mut self, page_num: usize) -> Option<&[u8]> {
        let offset = *self.offsets.get(page_num.checked_sub(1)?)?;
        let len = self.layout.offset_len();
        let encoded = if self.layout.little_endian {
            offset.to_le_bytes()[..len].to_vec()
        } else {
            offset.to_be_bytes()[8 - len..].to_vec()
        };
        let at = self.layout.first_offset_at() as usize;
        self.bytes.get_mut(at..at + len)?.copy_from_slice(&encoded);
        Some(&self.bytes)
    }
}
