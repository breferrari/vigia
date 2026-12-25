//! The watch and diff engine behind `vigia`.
//!
//! Everything that can be proven without a terminal: opening a repository,
//! streaming working-tree-vs-index changes, and turning them into hunks. No
//! `ratatui` and no terminal I/O, which is what makes every invariant in
//! the spec except I6 and I8 testable headlessly.
//!
//! [`Worktree::changes`] and [`Worktree::diff`] are the primitives and
//! recompute everything they are asked for. A monitor redrawing on every
//! filesystem event drives a [`Frame`] instead, which keeps the previous
//! frame's answers and revalidates them (I2a). [`History`] is the one thing
//! here that outlives the diff, bounded by I10.
//!
//! ```no_run
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let worktree = vigia_core::Worktree::discover(".")?;
//! for change in worktree.changes()? {
//!     let change = change?;
//!     let diff = worktree.diff(&change)?;
//!     println!("{} +{} -{}", diff.path, diff.added, diff.removed);
//! }
//! # Ok(())
//! # }
//! ```

#![deny(missing_docs)]
#![deny(unsafe_code)]
#![cfg_attr(
    not(test),
    warn(clippy::print_stdout, clippy::print_stderr, clippy::unwrap_used)
)]
#![deny(rustdoc::broken_intra_doc_links)]

mod breadth;
mod catch;
mod change;
mod compared;
mod drift;
mod emphasis;
mod error;
mod filewatch;
mod frame;
#[doc(hidden)]
pub mod fuzz;
mod git;
mod hidden;
mod highlight;
mod history;
mod hunk;
mod notes;
mod others;
mod picture;
mod pulse;
mod rediff;
mod rename;
mod session;
mod standing;
mod timing;
mod watch;
mod worktree;

pub use breadth::{Breadth, Breadths, Gauge};
pub use catch::{Stage, armed, catching, caught, left_to_catch, panic_next};
pub use change::{ChangeKind, FileChange, Origin};
pub use drift::Drift;
pub use emphasis::{Emphasis, mark};
pub use error::{Error, Result};
pub use filewatch::{FileWatch, watch_file, watch_folder};
pub use frame::{Churn, Frame, FrameStats, fingerprints};
#[doc(hidden)]
pub use git::live_walks;
pub use hidden::{Hidden, NotAPattern};
pub use highlight::{
    CHECKPOINT_STRIDE, Class, HighlightStats, Highlighter, Pass, RETAINED_HUNKS, Span, Uncompiled,
    WARM_BYTES, WARM_FILES, WARM_LEADING, WARM_PER_GRAMMAR, WARM_TOTAL, WarmReport, Warmed,
};
pub use history::{
    HISTORY_BUCKET, HISTORY_BUCKETS, HISTORY_PATHS, HISTORY_SAMPLE, HISTORY_SAMPLES,
    HISTORY_WINDOW, History, HistoryStats, PULSE_SAMPLES, Recency, SPARK_GROUPS, scale_of,
};
pub use hunk::{CONTEXT, Digested, FileDiff, FileSpan, Freshness, Hunk, Line, LineKind};
pub use notes::{
    Changed, First, Holder, LineRef, Listing, NEAR, Note, Placement, Side, Status, Store,
    StoreWatch, first_of, key, names_a_record, resolve, run_of,
};
pub use others::{
    AHEAD_CAP, Activity, Agent, Away, Coverage, FILE_ROWS, FileRow, Files, Head, Other, Others,
    Reach, Tally, Tracked, canonical as worktree_key,
};
pub use picture::{Format, ImageSide, Picture, Source, Sources};
pub use pulse::{PULSE_CELLS, PULSE_SPAN, ROW_CELLS};
pub use rediff::{DRAWN_SHARE, Derive, HANDED_BYTES, HANDED_WAIT, Rediff};
pub use rename::{Candidate, PairKey, Rest, Scorer, SideSizes, candidate_score, pair_score, pairs};
pub use session::{
    Directories, Lineage, Place, Registration, Registry, SentFrom, Servers, Subagent, Subagents,
    Whereabouts,
};
pub use standing::{Reading, Standing};
pub use timing::{FrameTiming, Samples};
pub use watch::{Hider, Named, Stop, Tick, WatchOptions, WatchStats, Watcher};
pub use worktree::{
    ChangeOptions, Changes, Counted, HeadPage, INDEXED_EXTENSION, INDEXED_EXTENSIONS, INDEXED_PATH,
    Indexed, Landmark, Page, RuleCost, SHORT_ID, UnreadableRule, Worktree, indexed_extensions,
    listing_walks,
};
