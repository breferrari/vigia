//! Watching single files through the folders that hold them.

use std::path::{Path, PathBuf};

use notify::{EventKind, RecursiveMode, Watcher as _};

use crate::error::{Error, Result};
use crate::watch::roots_of;

/// An armed watch over one file, alive for as long as it is held.
pub struct FileWatch {
    _backend: notify::RecommendedWatcher,
}

/// Call `changed` from the platform's watch thread whenever `path` is written,
/// replaced by a rename, made or removed. A file reached through a link is also
/// watched where the link points, since an editor saving through the link
/// writes there.
///
/// The folder is watched rather than the file, so a save that renames a new
/// file over the old one is still seen. A folder that does not exist yet is
/// `Ok(None)`: the caller asks again once something has made it.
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
    for file in &files {
        let (Some(folder), Some(name)) = (file.parent(), file.file_name()) else {
            continue;
        };
        let folder = if folder.as_os_str().is_empty() {
            Path::new(".")
        } else {
            folder
        };
        if !folder.is_dir() {
            continue;
        }
        for spelled in roots_of(folder) {
            let spelled = spelled.join(name);
            if !spellings.contains(&spelled) {
                spellings.push(spelled);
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
        return Ok(None);
    }
    let backend = arm(
        &folders,
        RecursiveMode::NonRecursive,
        move |seen| spellings.iter().any(|file| file == seen),
        changed,
    )?;
    Ok(Some(FileWatch { _backend: backend }))
}

/// Watch each of `targets` in `mode`, and call `changed` for an event naming a
/// path that `wanted` takes. A read is not an event.
pub(crate) fn arm(
    targets: &[PathBuf],
    mode: RecursiveMode,
    wanted: impl Fn(&Path) -> bool + Send + 'static,
    changed: impl Fn() + Send + 'static,
) -> Result<notify::RecommendedWatcher> {
    let mut backend = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Ok(event) = res else {
            return;
        };
        if matches!(event.kind, EventKind::Access(_)) {
            return;
        }
        if event.paths.iter().any(|path| wanted(path)) {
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
