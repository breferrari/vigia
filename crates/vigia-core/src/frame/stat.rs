//! A file's length and times on Windows, read through one handle that `std`
//! opens and closes. Stable `std` does not expose the change time.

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

/// The fingerprint of `path`, the link itself unless `follow`: the open's error,
/// or `None` when a read on the handle failed.
pub(super) fn fingerprint(path: &Path, follow: bool) -> std::io::Result<Option<Fingerprint>> {
    let flags = if follow {
        FILE_FLAG_BACKUP_SEMANTICS
    } else {
        FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT
    };
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(flags)
        .open(path)?;
    Ok(read(&file))
}

#[expect(unsafe_code, reason = "a Win32 call")]
fn read(file: &File) -> Option<Fingerprint> {
    // SAFETY: `FileBasicInfo` writes a `FILE_BASIC_INFO`, all integers.
    let basic: FILE_BASIC_INFO = unsafe { info(file, FileBasicInfo) }?;
    // SAFETY: `FileStandardInfo` writes a `FILE_STANDARD_INFO`, integers and two
    // `bool`s the kernel writes as 0 or 1.
    let standard: FILE_STANDARD_INFO = unsafe { info(file, FileStandardInfo) }?;
    let mtime = time(basic.LastWriteTime)?;
    Some(Fingerprint {
        len: u64::try_from(standard.EndOfFile).ok()?,
        mtime,
        changed: time(basic.ChangeTime).unwrap_or(mtime),
        linked: standard.NumberOfLinks > 1,
    })
}

/// One `GetFileInformationByHandleEx` read of `class` into a `T`.
///
/// # Safety
///
/// `T` is the struct `class` documents as its output, and every bit pattern the
/// call can write into it is a valid `T`.
#[expect(unsafe_code, reason = "a Win32 call")]
unsafe fn info<T: Copy>(file: &File, class: FILE_INFO_BY_HANDLE_CLASS) -> Option<T> {
    let mut out = std::mem::MaybeUninit::<T>::zeroed();
    let size = u32::try_from(size_of::<T>()).ok()?;
    // SAFETY:
    // - The handle is `file`'s, borrowed for the call, and `std` closes it only
    //   when `file` drops, after the call, on every path.
    // - `out` is a local `T`, so the buffer has `T`'s size and alignment, and
    //   `size` is that size.
    // - `class` is the class whose documented output is a `T`, per this
    //   function's contract.
    // - `&mut out` is the only reference to the buffer during the call.
    // - A zero return is a failure and nothing in `out` is read.
    let read = unsafe {
        GetFileInformationByHandleEx(file.as_raw_handle(), class, out.as_mut_ptr().cast(), size)
    };
    // SAFETY: a non-zero return means the call wrote a whole `T`, and the
    // contract makes whatever it wrote a valid `T`.
    (read != 0).then(|| unsafe { out.assume_init() })
}

/// A Windows file time, in 100 ns ticks since 1601, or `None` for zero, which a
/// file system without that time reports.
fn time(ticks: i64) -> Option<SystemTime> {
    const UNIX_FROM_1601: u64 = 116_444_736_000_000_000;
    let ticks = u64::try_from(ticks).ok().filter(|&t| t != 0)?;
    if ticks >= UNIX_FROM_1601 {
        SystemTime::UNIX_EPOCH.checked_add(span(ticks - UNIX_FROM_1601))
    } else {
        SystemTime::UNIX_EPOCH.checked_sub(span(UNIX_FROM_1601 - ticks))
    }
}

/// `ticks` of 100 ns as a duration.
fn span(ticks: u64) -> Duration {
    let nanos = u32::try_from(ticks % 10_000_000).unwrap_or(0) * 100;
    Duration::new(ticks / 10_000_000, nanos)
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
        assert_eq!(time(-1), None);
        assert_eq!(time(116_444_736_000_000_000), Some(SystemTime::UNIX_EPOCH));
        assert_eq!(
            time(116_444_736_000_000_001),
            SystemTime::UNIX_EPOCH.checked_add(Duration::from_nanos(100))
        );
        assert_eq!(
            time(116_444_735_999_999_999),
            SystemTime::UNIX_EPOCH.checked_sub(Duration::from_nanos(100)),
            "a time before 1970 did not convert"
        );
    }

    /// The handle and `std` agree on length and mtime, so a file that moves
    /// between the two paths, locked and then not, is read again at most once.
    #[test]
    fn matches_std() {
        let dir = std::env::temp_dir().join(format!(
            "vigia-stat-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |since| since.as_nanos())
        ));
        std::fs::create_dir_all(dir.join("sub")).expect("mkdir");
        std::fs::write(dir.join("file.rs"), "fn main() {}\n").expect("write");
        let (file_link, dir_link) = (dir.join("file-link"), dir.join("dir-link"));
        let linked = std::os::windows::fs::symlink_file(dir.join("file.rs"), &file_link).is_ok()
            && std::os::windows::fs::symlink_dir(dir.join("sub"), &dir_link).is_ok();
        let same = |print: Option<Fingerprint>, meta: std::io::Result<std::fs::Metadata>| {
            let std = super::super::print_of(&meta.expect("stat")).expect("std's fingerprint");
            let print = print.expect("the handle path");
            (print.len, print.mtime) == (std.len, std.mtime)
        };
        let mut paths = vec![dir.join("file.rs"), dir.join("sub")];
        if linked {
            paths.extend([file_link, dir_link]);
        } else {
            eprintln!("note: no symlinks here, so links are not compared");
        }
        for path in &paths {
            let print = fingerprint(path, false).expect("open");
            assert!(
                same(print, std::fs::symlink_metadata(path)),
                "{} reads differently through the handle",
                path.display()
            );
            let followed = fingerprint(path, true).expect("open");
            assert!(
                same(followed, std::fs::metadata(path)),
                "{} reads differently through the handle when followed",
                path.display()
            );
        }
        assert!(
            fingerprint(&dir.join("gone.rs"), false)
                .is_err_and(|gone| gone.kind() == std::io::ErrorKind::NotFound),
            "a missing file did not report not found"
        );

        let held = dir.join("held.rs");
        std::fs::write(&held, "x").expect("write");
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(&held)
            .expect("hold");
        assert!(
            fingerprint(&held, false).is_ok_and(|print| print.is_some()),
            "a file held with no sharing did not open"
        );
        drop(lock);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
