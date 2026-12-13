//! A file's length and times on Windows, read through one handle that `std`
//! opens and closes. `std` does not expose the change time (rust-lang/rust#121478).

use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::time::{Duration, SystemTime};

use windows_sys::Win32::Storage::FileSystem::{
    FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_INFO_BY_HANDLE_CLASS, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FILE_STANDARD_INFO, FileBasicInfo, FileStandardInfo,
    GetFileInformationByHandleEx,
};

use super::Fingerprint;

/// The fingerprint of `path`, the link itself unless `follow`, or `None` when the
/// file cannot be opened for its attributes.
pub(super) fn fingerprint(path: &Path, follow: bool) -> Option<Fingerprint> {
    let flags = if follow {
        FILE_FLAG_BACKUP_SEMANTICS
    } else {
        FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT
    };
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(flags)
        .open(path)
        .ok()?;
    let basic: FILE_BASIC_INFO = info(&file, FileBasicInfo)?;
    let standard: FILE_STANDARD_INFO = info(&file, FileStandardInfo)?;
    let mtime = time(basic.LastWriteTime)?;
    Some(Fingerprint {
        len: u64::try_from(standard.EndOfFile).ok()?,
        mtime,
        changed: time(basic.ChangeTime).unwrap_or(mtime),
    })
}

/// One `GetFileInformationByHandleEx` read of `class` into a `T`.
///
/// Callers pass the `T` that `class` documents: `FILE_BASIC_INFO` for
/// `FileBasicInfo`, `FILE_STANDARD_INFO` for `FileStandardInfo`.
fn info<T: Copy>(file: &File, class: FILE_INFO_BY_HANDLE_CLASS) -> Option<T> {
    let mut out = std::mem::MaybeUninit::<T>::zeroed();
    let size = u32::try_from(size_of::<T>()).ok()?;
    // SAFETY:
    // - The handle is `file`'s, borrowed for the call, and `std` closes it only
    //   when `file` drops, after the call, on every path.
    // - `out` is a local `T`, so the buffer has `T`'s size and alignment, and
    //   `size` is that size.
    // - `class` is the class whose documented output is a `T`, per the caller.
    // - `&mut out` is the only reference to the buffer during the call.
    // - A zero return is a failure and nothing in `out` is read.
    let read = unsafe {
        GetFileInformationByHandleEx(file.as_raw_handle(), class, out.as_mut_ptr().cast(), size)
    };
    // SAFETY: a non-zero return means the call wrote a whole `T`, and every bit
    // pattern is valid for these plain integer structs.
    (read != 0).then(|| unsafe { out.assume_init() })
}

/// A Windows file time, in 100 ns ticks since 1601, or `None` for zero, which a
/// file system without that time reports, and for a time before 1970.
pub(super) fn time(ticks: i64) -> Option<SystemTime> {
    const UNIX_FROM_1601: u64 = 116_444_736_000_000_000;
    let since = u64::try_from(ticks)
        .ok()
        .filter(|&t| t != 0)?
        .checked_sub(UNIX_FROM_1601)?;
    let nanos = u32::try_from(since % 10_000_000).ok()? * 100;
    SystemTime::UNIX_EPOCH.checked_add(Duration::new(since / 10_000_000, nanos))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_time() {
        assert_eq!(
            time(0),
            None,
            "a file system with no such time reads as 1601"
        );
        assert_eq!(time(116_444_736_000_000_000), Some(SystemTime::UNIX_EPOCH));
        assert_eq!(
            time(116_444_736_000_000_001),
            SystemTime::UNIX_EPOCH.checked_add(Duration::from_nanos(100))
        );
        assert_eq!(time(1), None, "a time before 1970 converted");
        assert_eq!(time(-1), None);
    }

    /// The handle and `std` agree on length and mtime, so a file that moves
    /// between the two paths, locked and then not, reads as unchanged.
    #[test]
    fn matches_std() {
        let dir = std::env::temp_dir().join(format!("vigia-stat-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).expect("mkdir");
        std::fs::write(dir.join("file.rs"), "fn main() {}\n").expect("write");
        let link = dir.join("link");
        let mut paths = vec![dir.join("file.rs"), dir.join("sub")];
        if std::os::windows::fs::symlink_file(dir.join("file.rs"), &link).is_ok() {
            paths.push(link.clone());
        }
        let same = |print: Fingerprint, meta: std::fs::Metadata| {
            let std = super::super::print_of(&meta).expect("std's fingerprint");
            (print.len, print.mtime) == (std.len, std.mtime)
        };
        for path in &paths {
            let print = fingerprint(path, false).expect("the handle path");
            let meta = std::fs::symlink_metadata(path).expect("stat");
            assert!(
                same(print, meta),
                "{} reads differently through the handle",
                path.display()
            );
        }
        if paths.contains(&link) {
            let print = fingerprint(&link, true).expect("the followed handle path");
            let meta = std::fs::metadata(&link).expect("stat");
            assert!(
                same(print, meta),
                "a followed link reads differently through the handle"
            );
        }

        let held = dir.join("held.rs");
        std::fs::write(&held, "x").expect("write");
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(&held)
            .expect("hold");
        assert!(
            fingerprint(&held, false).is_some(),
            "a file held with no sharing did not open"
        );
        drop(lock);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
