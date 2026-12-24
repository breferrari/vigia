//! What one file's block costs in rows, and where follow lands in it.

use vigia_core::{
    ChangeKind, FileDiff, Frame, Freshness, HISTORY_BUCKETS, History, Hunk, ImageSide, LineKind,
    Note, Origin, Picture, Recency, Result, Span,
};

use super::FileEntry;
use super::heat::{FileNotes, HEAT_BUCKETS, HeatBucket};

/// The letter shown for a kind of change.
pub(crate) fn letter(kind: &ChangeKind) -> char {
    match kind {
        ChangeKind::Added => 'A',
        ChangeKind::Modified => 'M',
        ChangeKind::Removed => 'D',
        ChangeKind::Renamed { .. } => 'R',
        ChangeKind::Copied { .. } => 'C',
        ChangeKind::TypeChange => 'T',
        ChangeKind::Conflict => 'U',
        ChangeKind::IntentToAdd => 'I',
    }
}

/// Whether a file draws a one-line stand-in rather than hunks, without building
/// the line: [`note_for`] formats an image's.
pub(super) fn noted(kind: &ChangeKind, diff: &FileDiff) -> bool {
    matches!(kind, ChangeKind::Conflict | ChangeKind::TypeChange)
        || diff.unreadable.is_some()
        || diff.binary
}

/// The one-line stand-in for a file with no line-level diff, if it needs one.
pub(super) fn note_for(kind: &ChangeKind, diff: &FileDiff) -> Option<String> {
    if !noted(kind, diff) {
        return None;
    }
    match kind {
        ChangeKind::Conflict => Some("unresolved conflict".to_owned()),
        ChangeKind::TypeChange => Some("type changed".to_owned()),
        _ => diff
            .unreadable
            .clone()
            .or_else(|| diff.picture.as_ref().and_then(size_line))
            .or_else(|| diff.binary.then(|| "binary".to_owned())),
    }
}

/// What a changed image is, in one line: `PNG 1242×2688 · 731 KiB → 748 KiB`.
/// A part the two sides share is said once.
pub(super) fn size_line(picture: &Picture) -> Option<String> {
    let size = |side: &ImageSide| {
        // A PDF's size is its page's, in points.
        let unit = if side.format == vigia_core::Format::Pdf {
            " pt"
        } else {
            ""
        };
        format!("{}×{}{unit}", side.width, side.height)
    };
    let shape = |side: &ImageSide| format!("{} {}", side.format, size(side));
    // A side the worker has yet to size: the kind and the bytes alone.
    let waiting = [&picture.before, &picture.after]
        .into_iter()
        .flatten()
        .find(|side| !side.sized());
    if let Some(side) = waiting {
        let sizes = match (&picture.before, &picture.after) {
            (Some(old), Some(new)) if old.bytes != new.bytes => {
                format!("{} → {}", file_size(old.bytes), file_size(new.bytes))
            }
            _ => file_size(side.bytes),
        };
        return Some(format!("{} · {sizes}", side.format));
    }
    let either = |old: String, new: String| {
        if old == new {
            old
        } else {
            format!("{old} → {new}")
        }
    };
    Some(match (&picture.before, &picture.after) {
        (Some(old), Some(new)) => {
            let shapes = if old.format == new.format {
                format!("{} {}", new.format, either(size(old), size(new)))
            } else {
                format!("{} → {}", shape(old), shape(new))
            };
            let sizes = match (file_size(old.bytes), file_size(new.bytes)) {
                _ if old.bytes == new.bytes => file_size(new.bytes),
                // Rounding would hide the change, so the bytes are said exactly.
                (rounded, again) if rounded == again => {
                    format!("{} B → {} B", old.bytes, new.bytes)
                }
                (old, new) => format!("{old} → {new}"),
            };
            format!("{shapes} · {sizes}")
        }
        (Some(one), None) | (None, Some(one)) => {
            format!("{} · {}", shape(one), file_size(one.bytes))
        }
        (None, None) => return None,
    })
}

/// A file's length in binary units: `900 B`, `731 KiB`, `2.1 MiB`.
pub(super) fn file_size(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = KIB * KIB;
    let kib = (bytes + KIB / 2) / KIB;
    match bytes {
        0..KIB => format!("{bytes} B"),
        _ if kib < KIB => format!("{kib} KiB"),
        _ => format!("{:.1} MiB", bytes as f64 / MIB as f64),
    }
}

/// Rows one file contributes: its heading, then either a note or its hunks.
pub(super) fn span_of(kind: &ChangeKind, diff: &FileDiff) -> usize {
    if noted(kind, diff) {
        return 2;
    }
    1 + diff.hunks.iter().map(hunk_span).sum::<usize>()
}

/// The syntax runs covering one byte range of a line, re-based onto it.
pub(super) fn spans_in(spans: &[Span], from: usize, to: usize) -> Vec<Span> {
    crate::quote::rebase(spans, &(from..to))
}

/// The word-emphasis ranges covering one byte range of a line, re-based onto it.
pub(super) fn emph_in(
    emph: &[std::ops::Range<u32>],
    from: usize,
    to: usize,
) -> Vec<std::ops::Range<u32>> {
    let (from, to) = (from as u32, to as u32);
    emph.iter()
        .filter_map(|range| {
            let start = range.start.max(from);
            let end = range.end.min(to);
            (end > start).then(|| start - from..end - from)
        })
        .collect()
}

/// Rows one hunk occupies: its `@@` header and then its lines.
pub(super) fn hunk_span(hunk: &Hunk) -> usize {
    1 + hunk.lines.len()
}

/// The blank row closing the block of the file at `index`, as a count.
pub(super) fn gap_rows(index: usize, files: usize) -> usize {
    usize::from(index + 1 < files)
}

/// Where a changed image's pictures go: columns, rows, and the device cell.
pub(super) type Room = (u16, u16, crate::pictures::Cell);

/// Display rows a changed image's pictures take under its size line in `room`.
pub(super) fn picture_rows(kind: &ChangeKind, diff: &FileDiff, room: Option<Room>) -> usize {
    match (room, &diff.picture) {
        (Some(room), Some(picture)) if noted(kind, diff) => shape_rows(picture, room),
        _ => 0,
    }
}

fn shape_rows(picture: &Picture, (width, rows, cell): Room) -> usize {
    crate::pictures::shape(picture, width, rows, cell, true)
        .map_or(0, |shape| usize::from(shape.rows))
}

/// [`picture_rows`] for the file at `index`, from the diff the frame holds or
/// from its count: none until one of them has read the image, so this reads
/// nothing.
pub(super) fn pictured(frame: &Frame, index: usize, room: Option<Room>) -> usize {
    room.zip(frame.picture(index))
        .map_or(0, |(room, picture)| shape_rows(picture, room))
}

/// Rows of the screen wrapped lines add to the file at `index`, with `content`
/// columns for text and none where no line wraps.
pub(super) fn wrapped(frame: &mut Frame, index: usize, content: Option<usize>) -> usize {
    let Some((content, breadths)) = content.zip(frame.breadths(index)) else {
        return 0;
    };
    breadths.total(content) - breadths.len()
}

/// Rows of the screen the file at `index` takes past its rows of the diff: its
/// pictures' and those its wrapped lines add.
pub(super) fn added(frame: &mut Frame, index: usize, measure: Measure) -> usize {
    pictured(frame, index, measure.room) + wrapped(frame, index, measure.content)
}

/// The largest line number in the diff, or in the `pinned` file.
pub(super) fn largest_in_diff(frame: &mut Frame, pinned: Option<usize>) -> Result<u32> {
    if let Some(file) = pinned {
        span_in(frame, file)?;
        return Ok(frame.breadths(file).map_or(0, |held| held.largest()));
    }
    diff_rows(frame)?;
    Ok(frame.largest_number())
}

/// Rows of the screen the whole diff takes, or `single` alone: the scrollbar's
/// total.
pub(crate) fn extent(frame: &mut Frame, single: Option<usize>, measure: Measure) -> Result<usize> {
    let files = frame.files().len();
    let (rows, range) = match single {
        Some(file) => (span_in(frame, file)?, file..file + 1),
        None => (diff_rows(frame)?, 0..files),
    };
    Ok(rows
        + range
            .map(|index| added(frame, index, measure))
            .sum::<usize>())
}

/// What a row of the diff takes on the screen, as the last frame laid it out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Measure {
    /// Columns a content row has for its text, or `None` with wrap off.
    pub(super) content: Option<usize>,
    /// The columns and rows a changed image's pictures may take.
    pub(super) room: Option<Room>,
}

/// Rows the block of the file at `index` occupies: the file's own rows and the
/// blank that closes it.
pub(super) fn block_of(kind: &ChangeKind, diff: &FileDiff, index: usize, files: usize) -> usize {
    span_of(kind, diff) + gap_rows(index, files)
}

/// Rows into a file's block where follow should put the top of the viewport.
pub(super) fn landing_of(
    kind: &ChangeKind,
    diff: &FileDiff,
    height: usize,
    content: Option<usize>,
) -> usize {
    if noted(kind, diff) {
        return 0;
    }

    // Row zero is the heading, so the first header sits at one. Walked rather than
    // indexed because a hunk's height is its own line count, which is exactly the sum
    // `span_of` takes.
    let rows_of_line = |text: &str| match content {
        Some(content) if content > 0 => 1 + crate::render::breaks_of(text, content, height).len(),
        _ => 1,
    };

    let mut row = 1;
    let mut seen = 1;
    let mut busiest = 0;
    let mut landing = 0;
    let mut landing_seen = 0;
    let mut change_seen = 0;
    for hunk in &diff.hunks {
        let mut changed = 0;
        let mut lead = None;
        for (at, line) in hunk.lines.iter().enumerate() {
            if line.kind != LineKind::Context {
                changed += 1;
                lead.get_or_insert(at);
            }
        }
        if let Some(lead) = lead
            && changed > busiest
        {
            busiest = changed;
            landing = row;
            landing_seen = seen;
            change_seen = seen
                + 1
                + hunk.lines[..lead]
                    .iter()
                    .map(|line| rows_of_line(&line.text))
                    .sum::<usize>();
        }
        row += hunk_span(hunk);
        // The exact count stops once it has passed the pane, which bounds the text this
        // walks to roughly one screenful rather than to the file.
        seen += if seen < height {
            1 + hunk
                .lines
                .iter()
                .map(|line| rows_of_line(&line.text))
                .sum::<usize>()
        } else {
            1 + hunk.lines.len()
        };
    }

    // Two questions, and a landing has to answer both. `height` is the diff
    // region's, so this is the one place the rule depends on the pane, and it is
    // why a reader who makes the pane taller stops being moved off the heading.

    // Already drawn from the heading, so the jump would cost the heading and buy
    // nothing.
    if change_seen < height {
        return 0;
    }
    // And still not drawn from the landing, which is `Body::split`'s floor: a one-row
    // region draws the `@@` and nothing under it, and one bare hunk header is strictly
    // less than the heading it replaced, which carries the path, the counts, the sigil
    // and the strip.
    if change_seen - landing_seen >= height {
        return 0;
    }
    landing
}

/// The same block, counted from the span cache rather than from a diff.
pub fn block_rows(frame: &mut Frame, index: usize) -> Result<usize> {
    let files = frame.files().len();
    Ok(frame.rows_of(index, rows_of)? + gap_rows(index, files))
}

/// Rows the whole diff occupies, the blanks between files included.
pub fn diff_rows(frame: &mut Frame) -> Result<usize> {
    let files = frame.files().len();
    Ok(frame.height(rows_of)? + files.saturating_sub(1))
}

/// One changed file as the walk has it: what happened, what it diffs to, and
/// where it sits in the frame's list.
pub(super) struct Changed<'f> {
    pub(super) kind: &'f ChangeKind,
    /// Which run this file is in, for the ink on the row's kind letter.
    pub(super) origin: Origin,
    pub(super) diff: &'f FileDiff,
    pub(super) index: usize,
    /// Whether a blank closes this file's block, which is every file but the
    /// last ([`gap_rows`]).
    pub(super) closes: bool,
    /// Whether the pane has a pinned list at all.
    pub(super) listed: bool,
    /// The reader's notes on this file, by its path and by the path it was
    /// renamed from, as the rows to draw under their lines.
    pub(super) notes: Vec<&'f Note>,
    /// The same, as the row's mark, resolved before [`Self::notes`] drops the
    /// one an open box holds.
    pub(super) marks: FileNotes,
    /// The note box, as the anchor it is open on, when that anchor is in this
    /// file.
    pub(super) boxed: Option<&'f crate::notes::Standing<'f>>,
    /// Where the change sits in the file, projected once per diff by the frame.
    pub(super) heat: [HeatBucket; HEAT_BUCKETS],
}

/// Everything a row about this file needs, for either region.
pub(super) fn entry_of(
    kind: &ChangeKind,
    origin: Origin,
    diff: &FileDiff,
    history: Option<&History>,
    notes: FileNotes,
    heat: [HeatBucket; HEAT_BUCKETS],
) -> FileEntry {
    FileEntry {
        path: diff.path.clone(),
        origin,
        from: kind.source().map(str::to_owned),
        kind: letter(kind),
        churn: (!noted(kind, diff) && diff.freshness != Freshness::Pending)
            .then_some((diff.added, diff.removed)),
        spark: history
            .and_then(|watch| watch.level(&diff.path))
            .unwrap_or([0; HISTORY_BUCKETS]),
        recency: history.map_or(Recency::Cold, |watch| watch.recency(&diff.path)),
        newest: history.is_some_and(|watch| watch.newest(&diff.path)),
        heat,
        notes,
    }
}

/// How many rows a file occupies, from its span rather than from its diff.
pub fn rows_of(change: &vigia_core::FileChange, span: &vigia_core::FileSpan) -> usize {
    // A note is a heading and one line saying why, which is exactly what
    // `noted` answers for the same four cases.
    if span.noted(&change.kind) {
        return 2;
    }
    1 + span.hunks as usize + span.lines as usize
}

/// Rows the file at `index` draws, without the blank that would close its block.
/// # Panics
///
/// If `index` is out of range, the same way [`vigia_core::Frame::rows_of`] does.
/// `App::pinned_file` keeps the pinned callers off that index.
pub fn span_in(frame: &mut Frame, index: usize) -> Result<usize> {
    frame.rows_of(index, rows_of)
}

/// How many rows the block of the file at `index` would occupy.
pub fn rows_in(frame: &mut Frame, index: usize) -> Result<usize> {
    let files = frame.files().len();
    let (change, diff) = frame.diff(index)?;
    Ok(block_of(&change.kind, diff, index, files))
}
