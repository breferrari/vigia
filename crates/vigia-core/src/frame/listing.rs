//! The length and modification time of files the status walk did not `stat`,
//! from one read of each folder that holds them. On Windows the folder has both.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::Path;

use super::WalkStat;
use crate::change::FileChange;
use crate::git;

/// The fewest files wanted from a folder for reading it. With fewer, a read that
/// stops at [`ENTRIES_EACH`] costs more than a `stat` for each.
const FOLDER_LEAST: usize = 3;

/// The most entries read of a folder for each file wanted from it, so a large
/// folder with few new files is not read whole. 32 cost about half a `stat`.
const ENTRIES_EACH: usize = 32;

/// A file not found keeps no [`FileChange::walked`].
pub(super) fn fill(files: &mut [FileChange], workdir: &Path) {
    let mut found = Vec::new();
    let mut folders: HashMap<&Path, HashMap<&OsStr, usize>> = HashMap::new();
    for (at, change) in files.iter().enumerate() {
        if change.walked.is_none()
            && change.reads_worktree()
            && let Some(path) = git::path_of(change.key())
            && let (Some(folder), Some(name)) = (path.parent(), path.file_name())
        {
            folders.entry(folder).or_default().insert(name, at);
        }
    }
    folders.retain(|_, wanted| wanted.len() >= FOLDER_LEAST);
    for (folder, mut wanted) in folders {
        let Ok(entries) = std::fs::read_dir(workdir.join(folder)) else {
            continue;
        };
        for entry in entries.take(wanted.len() * ENTRIES_EACH).flatten() {
            if let Some(at) = wanted.remove(&*entry.file_name())
                && let Some(walked) = entry.metadata().ok().as_ref().and_then(WalkStat::listed)
            {
                found.push((at, walked));
            }
            if wanted.is_empty() {
                break;
            }
        }
    }
    for (at, walked) in found {
        files[at].walked = Some(walked);
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::super::fingerprint;
    use super::super::tests::change;
    use super::*;
    use crate::change::ChangeKind;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vigia-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    fn new_file(path: &str) -> FileChange {
        FileChange {
            path: path.to_owned(),
            ..change(ChangeKind::Added, None)
        }
    }

    fn write_new(dir: &Path, names: &[&str]) -> Vec<FileChange> {
        for name in names {
            std::fs::write(dir.join(name), "x").expect("write");
        }
        names.iter().map(|name| new_file(name)).collect()
    }

    fn listed(files: &[FileChange]) -> Vec<bool> {
        files.iter().map(|file| file.walked.is_some()).collect()
    }

    #[test]
    fn matches_fingerprint() {
        let dir = folder("listing-matches");
        let mut files = write_new(&dir, &["file", "empty", "other"]);
        std::fs::write(dir.join("empty"), "").expect("write");
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink("file", dir.join("link"));
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_file("file", dir.join("link"));
        if linked.is_ok() {
            files.push(new_file("link"));
        } else {
            eprintln!("note: no symlinks here, so links are not compared");
        }
        fill(&mut files, &dir);
        for file in &files {
            let own = fingerprint(&dir.join(&file.path)).expect("stat");
            let walked = file.walked.expect("listed");
            assert_eq!(
                (walked.len, walked.mtime),
                (own.len, own.mtime),
                "{} lists differently",
                file.path
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_folder() {
        let dir = folder("listing-missing");
        let mut files = write_new(&dir, &["a", "b", "c"]);
        // Folders are read in no order, so enough that some come first.
        for gone in 0..50 {
            files.extend(["a", "b", "c"].map(|name| new_file(&format!("gone{gone}/{name}"))));
        }
        files.push(new_file("lost"));
        fill(&mut files, &dir);
        assert_eq!(listed(&files[..3]), [true; 3]);
        assert_eq!(listed(&files[3..]), [false; 151]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn walk_stat_kept() {
        let dir = folder("listing-kept");
        let mut files = write_new(&dir, &["a", "b", "c", "d"]);
        let epoch = std::time::SystemTime::UNIX_EPOCH;
        let own = WalkStat::new(9, epoch, epoch);
        files[0].walked = Some(own);
        fill(&mut files, &dir);
        assert_eq!(files[0].walked, Some(own));
        assert_eq!(listed(&files), [true; 4]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn crowded_folder() {
        let dir = folder("listing-crowded");
        let most = ENTRIES_EACH * FOLDER_LEAST;
        for at in 0..=most {
            std::fs::write(dir.join(format!("f{at}")), "x").expect("write");
        }
        let order: Vec<String> = std::fs::read_dir(&dir)
            .expect("list")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .into_string()
                    .expect("name")
            })
            .collect();
        for (last, within) in [(most - 1, true), (most, false)] {
            let mut files = [0, 1, last].map(|at| new_file(&order[at]));
            fill(&mut files, &dir);
            assert_eq!(listed(&files), [true, true, within], "entry {last}");
        }
        let mut few = [0, 1].map(|at| new_file(&order[at]));
        fill(&mut few, &dir);
        assert_eq!(listed(&few), [false; 2], "too few to read the folder");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
