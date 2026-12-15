//! A place in the diff, and turning it into a row and back.

use super::FileEntry;
use super::blocks::Room;
use super::notes::{BoxPin, Pin};

/// Where the top of the viewport sits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Position {
    /// Index into [`vigia_core::Frame::files`].
    pub file: usize,
    /// Rows of that file already scrolled past.
    pub row: usize,
    /// Rows hung under that row already scrolled past: its note box, picture
    /// and note rows. Zero is the row itself.
    pub under: usize,
}

/// The step a screen opens on, as a scroll asked for it.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Aim {
    /// [`Position::under`] of the top row.
    pub(super) under: usize,
    /// [`Viewport::rise`](super::Viewport::rise).
    pub(super) rise: Option<(Position, usize)>,
}

/// What the display pass lays the walked rows out against.
pub(super) struct Laid {
    pub(super) width: usize,
    pub(super) wrap: bool,
    pub(super) height: usize,
    /// Whether the walk reached the end of the diff.
    pub(super) at_bottom: bool,
    pub(super) aim: Aim,
}

/// A file the walk took rows from.
#[derive(Debug, Clone, Copy)]
pub(super) struct Block {
    pub(super) file: usize,
    /// The first of its rows taken.
    pub(super) first: usize,
    /// The logical row that one landed on.
    pub(super) start: usize,
    /// Rows its block has.
    pub(super) span: usize,
}

/// The position of logical row `at` of a walk.
pub(super) fn position_of(blocks: &[Block], at: usize) -> Position {
    let block = blocks
        .iter()
        .rev()
        .find(|block| block.start <= at)
        .copied()
        .unwrap_or(Block {
            file: 0,
            first: 0,
            start: 0,
            span: 0,
        });
    Position {
        file: block.file,
        row: block.first + at - block.start,
        under: 0,
    }
}

/// The logical row of a walk that `position` names, if the walk took it.
fn logical_of(blocks: &[Block], rows: usize, position: Position) -> Option<usize> {
    blocks.iter().enumerate().find_map(|(n, block)| {
        let end = blocks.get(n + 1).map_or(rows, |next| next.start);
        let at = block.start + position.row.checked_sub(block.first)?;
        (block.file == position.file && at < end).then_some(at)
    })
}

/// Display rows above the step `aim` opens on, among walked rows of
/// `(pieces, hung)` each.
pub(super) fn skipped(costs: &[(usize, usize)], blocks: &[Block], aim: Aim) -> usize {
    if costs.is_empty() {
        return 0;
    }
    let rise = aim.rise.and_then(|(anchor, by)| {
        let at = logical_of(blocks, costs.len(), anchor)?;
        Some((at, anchor.under.min(costs[at].1), by))
    });
    let (at, under) = match rise {
        Some((mut at, mut under, by)) => {
            for _ in 0..by {
                if under > 0 {
                    under -= 1;
                } else if at > 0 {
                    at -= 1;
                    under = costs[at].1;
                } else {
                    break;
                }
            }
            (at, under)
        }
        None => (0, aim.under),
    };
    let above: usize = costs[..at]
        .iter()
        .map(|(pieces, hung)| pieces + 1 + hung)
        .sum();
    above + if under == 0 { 0 } else { costs[at].0 + under }
}

/// What the walk carries beside the rows.
#[derive(Default)]
pub(super) struct Walked {
    /// Entries the body built, so the list can reuse rather than re-diff.
    /// Bounded by the viewport: one per file the walk reaches, which is one
    /// per heading that fits plus the file the viewport is sitting inside.
    pub(super) drawn: Vec<(usize, FileEntry)>,
    /// Notes placed on logical rows, for the display pass to draw.
    pub(super) pins: Vec<Pin>,
    /// The note box, placed on its logical row, when its line is on screen.
    pub(super) boxed: Option<BoxPin>,
    /// Pictures hung under their size line's logical row, for the display pass.
    pub(super) hung: Vec<Hung>,
    /// Each file the walk took rows from.
    pub(super) blocks: Vec<Block>,
    /// Columns and rows a changed image's pictures may take, or `None` where no
    /// picture is drawn.
    pub(super) room: Option<Room>,
}

/// A changed image's pictures, hung under the logical row of its size line.
pub(super) struct Hung {
    /// The size line's logical row.
    pub(super) row: usize,
    /// Display rows the pictures take.
    pub(super) rows: usize,
    /// The file's index in the frame.
    pub(super) file: usize,
    /// Both sides, as the core read them.
    pub(super) picture: vigia_core::Picture,
    /// What names them.
    pub(super) key: std::sync::Arc<crate::pictures::Key>,
}
