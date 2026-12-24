//! A place in the diff, and turning it into a row and back.

use vigia_core::{Frame, Result};

use super::FileEntry;
use super::blocks::{Measure, Room, added, block_rows, gap_rows, pictured, span_in, wrapped};
use super::notes::{BoxPin, Pin};

/// Where the top of the viewport sits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Position {
    /// Index into [`vigia_core::Frame::files`].
    pub file: usize,
    /// Rows of that file already scrolled past.
    pub row: usize,
    /// Rows of the screen under that row's first already scrolled past: the
    /// rest of a wrapped line, then its note box, picture and note rows. Zero is
    /// the row itself.
    pub under: usize,
}

/// What [`Position::under`] counted on the frame that resolved it, so another
/// width finds the same place in the line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cut {
    /// Rows the line continued on.
    pub(super) pieces: usize,
    /// The byte the reader last scrolled to. Kept across widths, even where no
    /// row starts there.
    pub(super) byte: usize,
}

/// [`added`], of the rows above `at` in its file.
pub(super) fn added_above(frame: &mut Frame, at: Position, measure: Measure) -> Result<usize> {
    let current = pictured(frame, at.file, measure.room);
    // All of its pictures once `at` is past the file's own rows, else those
    // hung under it.
    let own = if current > 0 {
        span_in(frame, at.file)?
    } else {
        0
    };
    let passed = if current == 0 {
        0
    } else if at.row >= own {
        current
    } else if at.row + 1 == own {
        // The pictures hang under the size line, the file's last row.
        at.under.min(current)
    } else {
        0
    };
    // The wrapped lines above, and the pieces passed of the one `at` is in.
    let folded = match (measure.content, at.row.checked_sub(1)) {
        (Some(content), Some(row)) => frame.breadths(at.file).map_or(0, |breadths| {
            breadths.above(row, content) - row.min(breadths.len())
                + at.under.min(breadths.rows_at(row, content) - 1)
        }),
        _ => 0,
    };
    Ok(passed + folded)
}

/// Rows of the screen from the top of the file at `first` to `at`, as far as the
/// counts know them.
pub(crate) fn rows_between(
    frame: &mut Frame,
    first: usize,
    at: Position,
    measure: Measure,
) -> Result<usize> {
    let mut rows = at.row + added_above(frame, at, measure)?;
    // `at` can be past a list that shrank since the last frame.
    for index in first..at.file.min(frame.files().len()) {
        rows += block_rows(frame, index)? + added(frame, index, measure);
    }
    Ok(rows)
}

/// The place `target` rows of the screen into the whole diff, or into `single`
/// alone, counted as the scrollbar counts them. Past the end is a row past the
/// last, which a collect resolves to the last screenful.
pub(crate) fn seek(
    frame: &mut Frame,
    target: usize,
    single: Option<usize>,
    measure: Measure,
) -> Result<Position> {
    let files = frame.files().len();
    let (first, stop) = single.map_or((0, files), |file| (file, file + 1));
    let mut left = target;
    for index in first..stop {
        let own = span_in(frame, index)?;
        let block = own + gap_rows(index, stop);
        let hung = pictured(frame, index, measure.room);
        let rows = block + hung + wrapped(frame, index, measure.content);
        if left >= rows && index + 1 < stop {
            left -= rows;
            continue;
        }
        let within = left.checked_sub(1).and_then(|row| {
            let content = measure.content?;
            frame.breadths(index)?.at(row, content)
        });
        let (row, under) = match within {
            Some((row, under)) => (row + 1, under),
            // The pictures hang under the file's last row.
            None if hung > 0 && left >= own => {
                if left < own + hung {
                    (own - 1, left + 1 - own)
                } else {
                    (left - hung, 0)
                }
            }
            None => (left - wrapped(frame, index, measure.content).min(left), 0),
        };
        return Ok(Position {
            file: index,
            row,
            under,
        });
    }
    Ok(Position::default())
}

/// The step a screen opens on, as a scroll asked for it.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Aim {
    /// [`Position::under`] of the top row.
    pub(super) under: usize,
    /// [`Viewport::rise`](super::Viewport::rise).
    pub(super) rise: Option<(Position, usize)>,
    /// [`Viewport::fall`](super::Viewport::fall).
    pub(super) fall: usize,
    /// [`Viewport::cut`](super::Viewport::cut).
    pub(super) cut: Option<Cut>,
}

impl Aim {
    /// Rows of the diff the walk may have to take past a screenful.
    pub(super) fn owed(&self) -> usize {
        self.fall
            .saturating_add(self.rise.map_or(0, |(_, rows)| rows))
    }

    /// The byte a reader scrolled to, on a frame that moves nothing.
    pub(super) fn held(&self) -> Option<usize> {
        self.cut.filter(|_| self.owed() == 0).map(|cut| cut.byte)
    }

    /// Where `under` is in a row that now breaks at `breaks` and costs so much:
    /// the same place in its text, or the same row hung under it, and never past
    /// its last.
    pub(super) fn placed(
        &self,
        under: usize,
        breaks: &[usize],
        (pieces, hung): (usize, usize),
    ) -> usize {
        let under = match self.cut {
            Some(cut) if under > cut.pieces => pieces + under - cut.pieces,
            Some(cut) if under > 0 || cut.byte > 0 => breaks.partition_point(|&at| at <= cut.byte),
            _ => under,
        };
        under.min(pieces + hung)
    }
}

/// Where the walked rows break, and the columns they broke for.
pub(super) struct Spread {
    pub(super) content: usize,
    /// Columns a note's text and the box's have. The same, unless the screen's
    /// number column is narrower than the whole diff's.
    pub(super) aside: usize,
    pub(super) breaks: Vec<Vec<usize>>,
}

/// What the display pass lays the walked rows out against.
pub(super) struct Laid {
    pub(super) spread: Spread,
    pub(super) height: usize,
    /// Whether the walk took the diff's last row.
    pub(super) ends: bool,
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
    /// Whether a worker has yet to say what they are.
    pub(super) pending: bool,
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
            pending: false,
        });
    Position {
        file: block.file,
        row: block.first + at - block.start,
        under: 0,
    }
}

/// The logical row of a walk that `position` names, if the walk took it.
pub(super) fn logical_of(blocks: &[Block], rows: usize, position: Position) -> Option<usize> {
    blocks.iter().enumerate().find_map(|(n, block)| {
        let end = blocks.get(n + 1).map_or(rows, |next| next.start);
        let at = block.start + position.row.checked_sub(block.first)?;
        (block.file == position.file && at < end).then_some(at)
    })
}

/// Display rows above the step `aim` opens on, among walked rows of
/// `(pieces, hung)` each.
pub(super) fn skipped(
    costs: &[(usize, usize)],
    breaks: &[Vec<usize>],
    blocks: &[Block],
    aim: Aim,
) -> usize {
    if costs.is_empty() {
        return 0;
    }
    let rise = aim.rise.and_then(|(anchor, by)| {
        let at = logical_of(blocks, costs.len(), anchor)?;
        Some((at, aim.placed(anchor.under, &breaks[at], costs[at]), by))
    });
    let (at, under) = match rise {
        Some((mut at, mut under, by)) => {
            for _ in 0..by {
                if under > 0 {
                    under -= 1;
                } else if at > 0 {
                    at -= 1;
                    under = costs[at].0 + costs[at].1;
                } else {
                    break;
                }
            }
            (at, under)
        }
        None => (0, aim.placed(aim.under, &breaks[0], costs[0])),
    };
    let above: usize = costs[..at]
        .iter()
        .map(|(pieces, hung)| pieces + 1 + hung)
        .sum();
    above + under + aim.fall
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
