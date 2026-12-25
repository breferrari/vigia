//! The two panics that are caught, one picture's and one of gix's, and how the
//! panic hook knows to leave them to the catch.
//!
//! The release build unwinds so a malformed image cannot close the pane, but
//! the hook runs before any unwinding: it has to know, on the panicking
//! thread, that a catch is waiting. For a picture a flag on the thread says so,
//! and its name cannot, because the same thread runs work outside the catch too.
//! gix's is raised on a thread that runs nothing of ours, so its message and the
//! thread's name say it.

use std::cell::Cell;
use std::panic::{AssertUnwindSafe, PanicHookInfo};
use std::sync::atomic::{AtomicU8, Ordering};

thread_local! {
    static CATCHING: Cell<bool> = const { Cell::new(false) };
    /// Panics the hook has seen inside the current catch.
    static SEEN: Cell<u32> = const { Cell::new(0) };
}

/// `work`, or `None` if it panicked. The panic hook leaves a panic in here to
/// this catch.
pub fn caught<T>(work: impl FnOnce() -> T) -> Option<T> {
    let outer = CATCHING.with(|catching| catching.replace(true));
    let seen = SEEN.with(|seen| seen.replace(0));
    let result = std::panic::catch_unwind(AssertUnwindSafe(work));
    CATCHING.with(|catching| catching.set(outer));
    SEEN.with(|cell| cell.set(seen));
    result.ok()
}

/// Whether the panic the hook is running for will reach a [`caught`] on this
/// thread. A second one inside the same catch is raised while the first
/// unwinds, and the runtime aborts on it, so it is not.
#[doc(hidden)]
pub fn catching() -> bool {
    CATCHING.with(Cell::get) && SEEN.with(|seen| seen.replace(seen.get() + 1)) == 0
}

/// What `gix-dir` asserts when the folder a status walk starts in was a
/// repository when it was classified and is empty when it is listed.
const EMPTIED: &str = "it shouldn't be possible to classify an empty dir as repository";

/// Whether `said` is a thread reporting that one it joined had panicked.
fn joining(said: &str) -> bool {
    said.starts_with("no panic: Any") || said == "a scoped thread panicked"
}

/// Whether the panic the hook is running for will reach a catch: one inside
/// [`caught`], or a status walk whose worktree was removed under it. gix raises
/// that one on a thread of its own, so no flag on the thread can say so.
pub fn left_to_catch(info: &PanicHookInfo<'_>) -> bool {
    if catching() {
        return true;
    }
    let Some(said) = info.payload_as_str() else {
        return false;
    };
    if said.contains(EMPTIED) {
        return std::thread::current().name() == Some("gix_status::dirwalk");
    }
    // The panic it reports came first, and was judged then.
    joining(said) && info.location().is_some_and(|at| at.file().contains("gix-"))
}

/// `walk`, or `None` if a thread gix joined in it panicked. Any other panic goes
/// on. Under the app's hook only [`EMPTIED`] can be behind it.
pub(crate) fn joined<T>(walk: impl FnOnce() -> T) -> Option<T> {
    match std::panic::catch_unwind(AssertUnwindSafe(walk)) {
        Ok(walked) => Some(walked),
        Err(panicked) => {
            let owned = panicked.downcast_ref::<String>().map(String::as_str);
            let said = owned.or_else(|| panicked.downcast_ref::<&str>().copied());
            if said.is_some_and(joining) {
                return None;
            }
            std::panic::resume_unwind(panicked)
        }
    }
}

/// Where a test has asked the next picture to panic, or nothing.
static ARMED: AtomicU8 = AtomicU8::new(0);

/// Where [`panic_next`] makes the next panic happen.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Reading an image's header, on the frame's thread.
    Header = 1,
    /// Decoding it, on a picture builder.
    Decode = 2,
    /// Encoding a panel for the terminal.
    Encode = 3,
    /// A picture builder, outside any catch.
    Worker = 4,
    /// The thread that scores renames, outside any catch.
    Pairs = 5,
    /// The status walk's thread.
    Walk = 6,
    /// The worker that diffs files.
    Rediff = 7,
}

/// Make the next picture panic at `stage`, as a malformed file would. A test
/// seam: in release it costs one relaxed load at each stage it guards.
#[doc(hidden)]
pub fn panic_next(stage: Stage) {
    ARMED.store(stage as u8, Ordering::Relaxed);
}

/// Panic here if a test armed `stage`.
#[doc(hidden)]
pub fn armed(stage: Stage) {
    if ARMED.load(Ordering::Relaxed) == stage as u8 {
        ARMED.store(0, Ordering::Relaxed);
        panic!("a test asked {stage:?} to panic");
    }
}
