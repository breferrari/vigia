//! What the fuzz targets call in this crate.

use std::io::Cursor;
use std::path::Path;

use crate::picture::{self, Format, ImageSide};

pub fn side(path: &str, bytes: &[u8]) -> Option<ImageSide> {
    let length = bytes.len() as u64;
    if picture::pdf_named(path) {
        picture::pdf_side(bytes.to_vec())
            .or_else(|| picture::pdf_headed(bytes).then(|| picture::pdf_unsized(length)))
    } else if picture::svg_named(path) {
        picture::svg_side(bytes, length)
    } else {
        picture::side_of(Cursor::new(bytes), length, Format::named(path)).flatten()
    }
}

pub fn pointer(bytes: &[u8]) -> Option<(String, u64)> {
    let (oid, size) = picture::lfs_pointer(bytes)?;
    let _ = picture::lfs_object(Path::new("store"), oid);
    Some((oid.to_owned(), size))
}

pub fn pointer_text(oid: &str, size: u64) -> String {
    picture::lfs_pointer_text(oid, size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_round_trips() {
        let (oid, size) = ("ab".repeat(32), u64::MAX);
        let text = pointer_text(&oid, size);
        assert_eq!(pointer(text.as_bytes()), Some((oid, size)));
    }
}
