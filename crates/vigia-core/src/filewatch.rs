//! Watching a single file through the folder that holds it, or one folder.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use notify::{EventKind, RecursiveMode, Watcher as _};

use crate::error::{Error, Result};
use crate::watch::{leaves, roots_of};

/// An armed watch over one file, alive for as long as it is held.
pub struct FileWatch {
    _backend: notify::RecommendedWatcher,
    waiting: bool,
    lost: Arc<AtomicBool>,
}

impl FileWatch {
    /// Whether this watch is on the folder above, so the caller arms again when it fires.
    pub fn waiting(&self) -> bool {
        self.waiting
    }

    /// Whether the watched folder was removed or renamed away. A folder made
    /// again at the same path is not the one watched, so the caller arms again.
    pub fn lost(&self) -> bool {
        self.lost.load(Ordering::Relaxed)
    }
}

/// Call `changed` from the platform's watch thread whenever `path` is written,
/// replaced by a rename, made or removed. A file reached through a link is also
/// watched where the link points, since an editor saving through the link
/// writes there.
///
/// The folder is watched rather than the file, so a save that renames a new
/// file over the old one is still seen, and so is the folder's own removal. A
/// folder that does not exist yet is watched for from the folder above it, and
/// that watch is [`FileWatch::waiting`]. With neither folder there it is
/// `Ok(None)`: the caller asks again once something has made one.
///
/// # Errors
///
/// The platform's watcher cannot be created or cannot watch a folder.
pub fn watch_file(path: &Path, changed: impl Fn() + Send + 'static) -> Result<Option<FileWatch>> {
    let mut files = vec![path.to_path_buf()];
    if let Ok(target) = path.canonicalize()
        && !files.contains(&target)
    {
        files.push(target);
    }
    let mut folders: Vec<PathBuf> = Vec::new();
    // By where each folder resolves to, so one reached by two spellings is one watch.
    let mut resolved: Vec<PathBuf> = Vec::new();
    let mut spellings = Vec::new();
    let mut spelled_folders = Vec::new();
    for file in &files {
        let Some((folder, name)) = split(file) else {
            continue;
        };
        if !folder.is_dir() {
            continue;
        }
        for spelled in roots_of(folder) {
            let file = spelled.join(name);
            if !spellings.contains(&file) {
                spellings.push(file);
            }
            if !spelled_folders.contains(&spelled) {
                spelled_folders.push(spelled);
            }
        }
        let real = folder
            .canonicalize()
            .unwrap_or_else(|_| folder.to_path_buf());
        if !resolved.contains(&real) {
            resolved.push(real);
            folders.push(folder.to_path_buf());
        }
    }
    if folders.is_empty() {
        return watch_above(path, changed);
    }
    let ours = move |path: &Path| spellings.iter().any(|file| file == path);
    let within = Within {
        above: &[],
        folders: &folders,
        mode: RecursiveMode::NonRecursive,
    };
    watch_in(&within, spelled_folders, ours, changed).map(Some)
}

/// Call `changed` from the platform's watch thread whenever something directly
/// in the folder `path` is made, written or removed, or the folder itself goes.
///
/// # Errors
///
/// The platform's watcher cannot be created or cannot watch the folder.
pub fn watch_folder(path: &Path, changed: impl Fn() + Send + 'static) -> Result<FileWatch> {
    let within = Within {
        above: &[],
        folders: &[path.to_path_buf()],
        mode: RecursiveMode::NonRecursive,
    };
    watch_in(&within, roots_of(path), |_| true, changed)
}

/// The folders one watch listens in.
pub(crate) struct Within<'a> {
    /// Those above, which hear one of the rest go when its own watch does not.
    /// One that cannot be watched is left out.
    pub above: &'a [PathBuf],
    pub folders: &'a [PathBuf],
    /// How `folders` are watched.
    pub mode: RecursiveMode,
}

/// Watch `within` for a path `ours` takes. The watch is lost when one of
/// `spelled` goes, which are the ways an event can name each of its folders.
pub(crate) fn watch_in(
    within: &Within<'_>,
    spelled: Vec<PathBuf>,
    ours: impl Fn(&Path) -> bool + Send + 'static,
    changed: impl Fn() + Send + 'static,
) -> Result<FileWatch> {
    let lost = Arc::new(AtomicBool::new(false));
    let backend = backend(within, listener(ours, spelled, Arc::clone(&lost), changed))?;
    Ok(FileWatch {
        _backend: backend,
        waiting: false,
        lost,
    })
}

/// What [`watch_in`] does with each message about `folders` and what is in them:
/// call `changed` for a path `ours` takes, and set `lost` first for a folder gone.
pub(crate) fn listener(
    ours: impl Fn(&Path) -> bool,
    folders: Vec<PathBuf>,
    lost: Arc<AtomicBool>,
    changed: impl Fn(),
) -> impl Fn(notify::Result<notify::Event>) {
    move |heard| {
        let gone = match &heard {
            Ok(event) => {
                leaves(&event.kind) && event.paths.iter().any(|path| folders.contains(path))
            }
            Err(error) => ended(error),
        };
        if gone {
            lost.store(true, Ordering::Relaxed);
        }
        if gone || names(&heard, |path, _| ours(path)) {
            changed();
        }
    }
}

/// Whether `error` is the end of a watch on a folder that was removed. Windows
/// sends it in place of the removal when the folder is gone before the next read
/// is asked for. Any other error is left alone: a folder that fails every watch
/// would otherwise be armed again without end.
pub(crate) fn ended(error: &notify::Error) -> bool {
    matches!(&error.kind, notify::ErrorKind::Io(io) if io.kind() == std::io::ErrorKind::PermissionDenied)
}

/// Whether `heard` is a change, not a read, to a path that `wanted` takes for its kind.
fn names(
    heard: &notify::Result<notify::Event>,
    wanted: impl Fn(&Path, &EventKind) -> bool,
) -> bool {
    heard.as_ref().is_ok_and(|event| {
        !matches!(event.kind, EventKind::Access(_))
            && event.paths.iter().any(|path| wanted(path, &event.kind))
    })
}

/// Watch the folder above `path`'s for `path`'s folder being made, when that one
/// is there. One level only: a watch on a home folder would be a stream over
/// the whole tree on macOS.
fn watch_above(path: &Path, changed: impl Fn() + Send + 'static) -> Result<Option<FileWatch>> {
    let Some((above, name)) = path.parent().and_then(split) else {
        return Ok(None);
    };
    if !above.is_dir() {
        return Ok(None);
    }
    let spellings: Vec<PathBuf> = roots_of(above)
        .into_iter()
        .map(|spelled| spelled.join(name))
        .collect();
    let backend = arm(
        &[above.to_path_buf()],
        RecursiveMode::NonRecursive,
        move |seen, _| spellings.iter().any(|made| made == seen),
        changed,
    )?;
    Ok(Some(FileWatch {
        _backend: backend,
        waiting: true,
        lost: Arc::default(),
    }))
}

/// The folder `path` is in, `.` for a bare name, and its last part.
fn split(path: &Path) -> Option<(&Path, &std::ffi::OsStr)> {
    let (folder, name) = (path.parent()?, path.file_name()?);
    let folder = if folder.as_os_str().is_empty() {
        Path::new(".")
    } else {
        folder
    };
    Some((folder, name))
}

/// Watch each of `targets` in `mode`, and call `changed` for an event naming a
/// path that `wanted` takes for its kind. A read is not an event.
pub(crate) fn arm(
    targets: &[PathBuf],
    mode: RecursiveMode,
    wanted: impl Fn(&Path, &EventKind) -> bool + Send + 'static,
    changed: impl Fn() + Send + 'static,
) -> Result<notify::RecommendedWatcher> {
    let within = Within {
        above: &[],
        folders: targets,
        mode,
    };
    backend(&within, move |heard| {
        if names(&heard, &wanted) {
            changed();
        }
    })
}

/// Watch the folders of `within`, sending every message to `heard`.
fn backend(
    within: &Within<'_>,
    heard: impl Fn(notify::Result<notify::Event>) + Send + 'static,
) -> Result<notify::RecommendedWatcher> {
    let mut backend = notify::recommended_watcher(heard).map_err(|e| Error::Watch(Box::new(e)))?;
    // First, so nothing below goes unheard while the rest arm.
    for folder in within.above {
        let _ = backend.watch(folder, RecursiveMode::NonRecursive);
    }
    for folder in within.folders {
        backend
            .watch(folder, within.mode)
            .map_err(|e| Error::Watch(Box::new(e)))?;
    }
    Ok(backend)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicU32;

    use notify::event::RemoveKind;

    use super::*;

    /// A folder removed with its file, as Windows tells it when the folder is
    /// gone before the next read: the file's removal, then an error.
    #[test]
    fn folder_gone_by_error() {
        let folder = PathBuf::from("home");
        let file = folder.join("config");
        let lost = Arc::new(AtomicBool::new(false));
        let woken = Arc::new(AtomicU32::new(0));
        let wakes = Arc::clone(&woken);
        let named = file.clone();
        let heard = listener(
            move |path| path == named,
            vec![folder],
            Arc::clone(&lost),
            move || {
                wakes.fetch_add(1, Ordering::Relaxed);
            },
        );
        let state = || (woken.load(Ordering::Relaxed), lost.load(Ordering::Relaxed));

        let removed = notify::Event::new(EventKind::Remove(RemoveKind::Any)).add_path(file);
        heard(Ok(removed));
        assert_eq!(state(), (1, false), "the file's removal is a wake");
        let failed = |code| Err(notify::Error::io(std::io::Error::from_raw_os_error(code)));
        heard(failed(OTHER));
        assert_eq!(state(), (1, false), "another error is not the folder's end");
        heard(failed(DENIED));
        assert_eq!(state(), (2, true), "the folder's end was dropped");
    }

    /// Access denied, and an error that says nothing about the folder.
    const DENIED: i32 = if cfg!(windows) { 5 } else { 13 };
    const OTHER: i32 = if cfg!(windows) { 1 } else { 22 };
}
