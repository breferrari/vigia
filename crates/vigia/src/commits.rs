//! Each listed commit's own files and changes, counted off the loop thread.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};

use vigia_core::Landmark;

use crate::positions::Facts;

/// One commit, against its first parent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Counted {
    /// Its files and the lines they add and remove.
    pub facts: Facts,
    /// Its first files, in the order the diff draws them.
    pub rows: Vec<CommitFile>,
    /// Files past those.
    pub more: usize,
}

/// One file a commit changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitFile {
    /// Its path.
    pub path: String,
    /// Lines added and removed, or `None` for a binary file.
    pub churn: Option<(u32, u32)>,
}

/// What every count is taken under.
#[derive(Clone)]
pub struct Under {
    /// The paths the pane hides.
    pub hide: Option<vigia_core::Hidden>,
    /// Whether an SVG is drawn as a picture.
    pub svg: bool,
}

/// What the worker has counted, and how many times it has written here.
#[derive(Default)]
struct Done {
    counted: HashMap<String, Counted>,
    counts: u64,
    /// Bumped by [`Counter::reset`], so a count begun before it is dropped.
    generation: u64,
    ahead: Option<u32>,
    /// Bumped when `ahead` is dropped, so a count begun before that is too.
    ahead_generation: u64,
}

/// The counts done so far, and the workers counting the ones asked for.
pub struct Counter {
    /// These commits, replacing those asked before.
    asks: Sender<Vec<Landmark>>,
    /// How far the branch point's ref has moved.
    ahead_asks: Sender<()>,
    /// The branch point the ahead count was last asked for.
    ahead_for: Option<vigia_core::Standing>,
    done: Arc<Mutex<Done>>,
    asked: Vec<String>,
    /// The `svg` the counts are taken under, to tell when they go stale.
    pub svg: bool,
}

impl Counter {
    /// Workers on their own threads and their own opens of `workdir`. `wake` is
    /// called after each count. The ahead count has a thread to itself: it can
    /// walk the whole history, and the commits in view must not wait for it.
    #[must_use]
    pub fn start(workdir: PathBuf, under: Under, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let (asks, asked) = mpsc::channel();
        let (ahead_asks, ahead_asked) = mpsc::channel();
        let wake = Arc::new(wake);
        let done = Arc::new(Mutex::new(Done::default()));
        let svg = under.svg;
        let (at, shared, woken) = (workdir.clone(), Arc::clone(&done), Arc::clone(&wake));
        let _ = std::thread::Builder::new()
            .name("vigia-ahead".to_owned())
            .spawn(move || count_point(&at, &ahead_asked, &shared, &*woken));
        let shared = Arc::clone(&done);
        let _ = std::thread::Builder::new()
            .name("vigia-commits".to_owned())
            .spawn(move || count_asked(&workdir, &under, &asked, &shared, &*wake));
        Self {
            asks,
            ahead_asks,
            done,
            asked: Vec::new(),
            ahead_for: None,
            svg,
        }
    }

    /// Drop every count and everything asked. A count under way is finished
    /// and then dropped.
    pub fn reset(&mut self) {
        self.asked.clear();
        self.ahead_for = None;
        let _ = self.asks.send(Vec::new());
        let mut done = self
            .done
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        done.counted.clear();
        done.ahead = None;
        done.ahead_generation += 1;
        done.generation += 1;
    }

    /// Whether nothing is asked or held.
    #[must_use]
    pub fn is_clear(&self) -> bool {
        self.asked.is_empty()
            && self
                .done
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .counted
                .is_empty()
    }

    /// Count `commits` not counted yet, dropping anything asked before.
    pub fn ask(&mut self, commits: &[Landmark]) {
        let ids: Vec<String> = commits.iter().map(|commit| commit.id.to_string()).collect();
        if ids != self.asked {
            self.asked = ids;
            let _ = self.asks.send(commits.to_vec());
        }
    }

    /// Count how far `point`'s ref has moved, once for each point asked.
    pub fn ask_ahead(&mut self, point: &vigia_core::Standing) {
        if self.ahead_for.as_ref() != Some(point) {
            self.ahead_for = Some(point.clone());
            let mut done = self
                .done
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            done.ahead = None;
            done.ahead_generation += 1;
            drop(done);
            let _ = self.ahead_asks.send(());
        }
    }

    /// The counts, and how many there have been, to tell new ones from those held.
    #[must_use]
    pub fn counted(&self) -> (HashMap<String, Counted>, u64) {
        let done = self
            .done
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (done.counted.clone(), done.counts)
    }

    /// The branch point's ref's commits not on HEAD, once counted.
    #[must_use]
    pub fn ahead(&self) -> Option<u32> {
        self.done
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .ahead
    }

    /// How many times a worker has written a count, the ahead one included.
    #[must_use]
    pub fn counts(&self) -> u64 {
        self.done
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .counts
    }
}

/// Count how far the branch point's ref has moved, once for every ask waiting.
fn count_point(
    workdir: &std::path::Path,
    asked: &Receiver<()>,
    done: &Mutex<Done>,
    wake: &dyn Fn(),
) {
    let lock = || {
        done.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    while asked.recv().is_ok() {
        while asked.try_recv().is_ok() {}
        let generation = lock().ahead_generation;
        // Opened for one count, or the packs a long history maps stay in memory.
        let opened = vigia_core::Worktree::discover(workdir);
        let count = opened.and_then(|worktree| worktree.point_ahead()).ok();
        let mut done = lock();
        if done.ahead_generation == generation {
            done.ahead = count;
            done.counts += 1;
            drop(done);
            wake();
        }
    }
}

fn count_asked(
    workdir: &std::path::Path,
    under: &Under,
    asked: &Receiver<Vec<Landmark>>,
    done: &Mutex<Done>,
    wake: &dyn Fn(),
) {
    let Ok(worktree) = vigia_core::Worktree::discover(workdir) else {
        return;
    };
    let mut frame = worktree.frame();
    frame.hide(under.hide.clone());
    frame.draw_svg(under.svg);
    let lock = || {
        done.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    let mut wanted: Vec<Landmark> = Vec::new();
    loop {
        if wanted.is_empty() {
            match asked.recv() {
                Ok(commits) => wanted = commits,
                Err(_) => return,
            }
        }
        loop {
            match asked.try_recv() {
                Ok(commits) => wanted = commits,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        if wanted.is_empty() {
            continue;
        }
        let commit = wanted.remove(0);
        let key = commit.id.to_string();
        let generation = {
            let done = lock();
            if done.counted.contains_key(&key) {
                continue;
            }
            done.generation
        };
        let Some(counted) = count(&mut frame, &commit) else {
            continue;
        };
        let mut done = lock();
        if done.generation != generation {
            continue;
        }
        done.counted.insert(key, counted);
        done.counts += 1;
        drop(done);
        wake();
    }
}

/// `id` against its first parent, or the empty tree for a root commit.
fn count(frame: &mut vigia_core::Frame<'_>, commit: &Landmark) -> Option<Counted> {
    frame.stand(vigia_core::Standing::Only {
        at: commit.id,
        named: commit.named.clone(),
    });
    frame.advance().ok()?;
    let churn = frame.churn().ok()??;
    let files = frame.files().len();
    let mut rows = Vec::new();
    for index in 0..files.min(vigia_core::FILE_ROWS) {
        let path = frame.files()[index].path.clone();
        let mut read = |of: fn(&vigia_core::FileSpan) -> u32| {
            frame.rows_of(index, |_, span| of(span) as usize).ok()
        };
        let binary = read(|span| u32::from(span.binary))? == 1;
        let added = read(|span| span.added)?;
        let removed = read(|span| span.removed)?;
        let churn = (!binary).then(|| {
            (
                u32::try_from(added).unwrap_or(u32::MAX),
                u32::try_from(removed).unwrap_or(u32::MAX),
            )
        });
        rows.push(CommitFile { path, churn });
    }
    Some(Counted {
        facts: Facts {
            files,
            added: churn.added,
            removed: churn.removed,
        },
        rows,
        more: files.saturating_sub(vigia_core::FILE_ROWS),
    })
}
