//! Watching single files through the folders that hold them.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use notify::{EventKind, RecursiveMode, Watcher as _};

use crate::error::{Error, Result};
use crate::watch::roots_of;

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
    let lost = Arc::new(AtomicBool::new(false));
    let gone = Arc::clone(&lost);
    let backend = arm(
        &folders,
        RecursiveMode::NonRecursive,
        move |seen, kind| {
            let left = matches!(
                kind,
                EventKind::Remove(_) | EventKind::Modify(notify::event::ModifyKind::Name(_))
            );
            if left && spelled_folders.iter().any(|folder| folder == seen) {
                gone.store(true, Ordering::Relaxed);
                return true;
            }
            spellings.iter().any(|file| file == seen)
        },
        changed,
    )?;
    Ok(Some(FileWatch {
        _backend: backend,
        waiting: false,
        lost,
    }))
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
    let mut backend = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Ok(event) = res else {
            return;
        };
        if matches!(event.kind, EventKind::Access(_)) {
            return;
        }
        if event.paths.iter().any(|path| wanted(path, &event.kind)) {
            changed();
        }
    })
    .map_err(|e| Error::Watch(Box::new(e)))?;
    for target in targets {
        backend
            .watch(target, mode)
            .map_err(|e| Error::Watch(Box::new(e)))?;
    }
    Ok(backend)
}
