//! Text measured and cut to the columns it has: widths, elision and wrapping.

use ratatui::text::Span as TextSpan;

use super::layout::line_origin;
use crate::view::Row;

/// Columns a tab advances to the next multiple of.
const TAB_STOP: usize = 4;

/// Characters a column may cost before the walk gives up on the row.
const CHARS_PER_COLUMN: usize = 4;

/// Stands in for a character that cannot be drawn.
const UNPRINTABLE: char = '·';

/// Shown where a path had to lose its head to fit.
const ELIDED: char = '…';

/// Shown where anything else ran past the right edge.
pub(super) const CONTINUES: &str = "›";

/// What a wrapped content line's continuation draws in the sigil column, and
/// what the first row of an agent's reply draws at the content origin.
pub(super) const WRAPPED: char = '↳';

/// The narrowest the text column may get before line numbers are dropped.
const MIN_TEXT_WIDTH: usize = 24;

/// The widest rung of `ladder` that fits in `room`.
pub(super) fn widest_fitting<S: AsRef<str>>(ladder: &[S], room: usize) -> &str {
    fitting(ladder, room).unwrap_or("")
}

/// The widest rung that fits, or `None` when none does.
fn fitting<S: AsRef<str>>(ladder: &[S], room: usize) -> Option<&str> {
    ladder
        .iter()
        .map(AsRef::as_ref)
        .find(|rung| width_of(rung) <= room)
}

/// The index the ladder rule picks: widest first, the last rung where none fits. Taken
/// by width so the token's ladder, whose rungs carry an offset, reads the same rule.
pub(super) fn fitting_at(rungs: usize, width: impl Fn(usize) -> usize, room: usize) -> usize {
    (0..rungs)
        .find(|at| width(*at) <= room)
        .unwrap_or(rungs.saturating_sub(1))
}

/// The widest rung of `ladder` that fits, or its last rung when none does.
pub(super) fn widest_fitting_or_last<S: AsRef<str>>(ladder: &[S], room: usize) -> &str {
    let at = fitting_at(ladder.len(), |at| width_of(ladder[at].as_ref()), room);
    ladder.get(at).map_or("", AsRef::as_ref)
}

/// `text` broken at spaces into at most two lines of `room` columns.
pub(super) fn wrapped_two(text: &str, room: usize) -> Vec<String> {
    let mut lines: Vec<String> = vec![String::new()];
    for word in text.split(' ') {
        let full = lines.len() == 2;
        let line = lines.last_mut().expect("a line");
        if line.is_empty() || width_of(line) + 1 + width_of(word) <= room || full {
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        } else {
            lines.push(word.to_string());
        }
    }
    lines
}

/// The longest of `words`, and no shorter than `least`.
pub(super) const fn widest(words: &[&str], least: usize) -> usize {
    let (mut at, mut most) = (0, least);
    while at < words.len() {
        if words[at].len() > most {
            most = words[at].len();
        }
        at += 1;
    }
    most
}

pub(crate) fn width_of(text: &str) -> usize {
    TextSpan::raw(text).width()
}

/// `text` with each tab expanded to the stop it advances to, the column
/// restarting at every newline. Borrowed unchanged where there is no tab,
/// which is every note body but a pasted one, since this runs per drawn note
/// row per frame.
///
/// A note's prose is measured two ways that agree only once the tabs are gone:
/// [`width_of`] gives a tab the nothing the buffer draws it as, a grapheme
/// holding a control character never reaching a cell, while [`split_at`] walks
/// it out to its stop the way a diff line is drawn. Left in, the body breaks
/// against columns its rows never spend. Expanding keeps pasted indentation
/// visible instead of silently gone.
pub(crate) fn detabbed(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains('\t') {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + TAB_STOP);
    let mut column = 0usize;
    for c in text.chars() {
        match c {
            '\t' => {
                let stop = TAB_STOP - (column % TAB_STOP);
                out.extend(std::iter::repeat_n(' ', stop));
                column += stop;
            }
            '\n' => {
                out.push(c);
                column = 0;
            }
            c => {
                out.push(c);
                column += width_of(c.encode_utf8(&mut [0u8; 4]));
            }
        }
    }
    std::borrow::Cow::Owned(out)
}

/// One side of a hunk header, in git's own shorthand.
pub(crate) fn span(start: u32, lines: u32) -> String {
    if lines == 1 {
        format!("{start}")
    } else {
        format!("{start},{lines}")
    }
}

/// Digits to reserve for the line numbers of `rows`, or zero to draw none.
pub(crate) fn gutter_width(rows: &[Row], width: usize) -> usize {
    digits_for(largest_in(rows), width)
}

/// The largest line number `rows` draw, or zero for none.
pub(crate) fn largest_in(rows: &[Row]) -> u32 {
    rows.iter()
        .filter_map(|row| match row {
            Row::Line { number, .. } => Some(*number),
            // A continuation carries no number, named rather than swept up by the arm
            // below. It adds no protection today and is not pretending to: both arms
            // answer `None` and deleting this one changes nothing.
            Row::Wrap { .. } => None,
            _ => None,
        })
        .max()
        .unwrap_or(0)
}

/// Digits to reserve for line numbers up to `largest`, or zero to draw none.
pub(crate) fn digits_for(largest: u32, width: usize) -> usize {
    let digits = largest.max(1).ilog10() as usize + 1;
    // Through [`line_origin`] rather than a literal: `digits + 2` is exact while the
    // sigil stands alone and a column behind the moment it gets its gap, so the gutter
    // survives on 23 columns of text where `MIN_TEXT_WIDTH` rules 24.
    if width.saturating_sub(line_origin(digits)) >= MIN_TEXT_WIDTH {
        digits
    } else {
        0
    }
}

/// Columns a content row has for its text, once the gutter and the sigil are paid.
pub(crate) fn content_width(gutter: usize, width: usize) -> usize {
    width.saturating_sub(line_origin(gutter))
}

/// `text` in at most `room` columns, saying so when it was cut.
pub(crate) fn clipped(text: &str, room: usize) -> String {
    if width_of(text) <= room {
        return text.to_owned();
    }
    let room = room.saturating_sub(1);
    let at = split_at(text, room).unwrap_or(0);
    format!("{}{CONTINUES}", &text[..at])
}

/// Keep the tail of `text`, marking the loss, when it will not fit.
pub(super) fn elide_head(text: &str, room: usize) -> String {
    if width_of(text) <= room {
        return text.to_owned();
    }
    if room == 0 {
        return String::new();
    }

    // Walked backwards, accumulating width, rather than forwards testing each
    // suffix. The forward form re-measures the whole tail once per candidate,
    // which is quadratic in the path length and runs once per visible file row.
    let budget = room - 1;
    let mut start = text.len();
    let mut kept_width = 0usize;
    for (i, c) in text.char_indices().rev() {
        let next = kept_width + width_of(&text[i..i + c.len_utf8()]);
        if next > budget {
            break;
        }
        kept_width = next;
        start = i;
    }

    let mut kept = String::with_capacity(text.len() - start + ELIDED.len_utf8());
    kept.push(ELIDED);
    kept.push_str(&text[start..]);
    kept
}

/// `text` cut at its end to `room` columns, with a mark where it was cut.
pub(super) fn cut_tail(text: &str, room: usize) -> std::borrow::Cow<'_, str> {
    if width_of(text) <= room {
        return text.into();
    }
    let Some(room) = room.checked_sub(1) else {
        return "".into();
    };
    let kept = split_at(text, room).map_or(text, |at| &text[..at]);
    format!("{}{ELIDED}", kept.trim_end()).into()
}

/// One run of a line, made safe for the screen and stopped at the pane's edge.
pub(super) struct Printed {
    pub(super) text: String,
    /// Source characters examined to produce it, for [`PaintStats::examined`](super::PaintStats::examined).
    pub(super) examined: u64,
    /// Whether the source had more to give than the room allowed.
    pub(super) clipped: bool,
    /// Byte offset after the last character that left the walk inside `room`,
    /// or the source's length where the source ran out first.
    at: usize,
    /// Columns the walk reached, so a caller can tell *the room ran out* from
    /// *the character bound ran out*.
    column: usize,
}

/// Characters a row of `room` columns may examine, across all its runs.
pub(super) fn walk_of(room: usize) -> u64 {
    room.saturating_mul(CHARS_PER_COLUMN)
        .saturating_add(TAB_STOP) as u64
}

/// A worktree's name as a content row draws it, so what is measured is what is drawn.
pub(super) fn worktree_name(name: &str) -> String {
    printable(name, &mut 0, usize::MAX, 0).text
}

/// Make one line of file content safe to write into terminal cells.
pub(super) fn printable(text: &str, column: &mut usize, room: usize, spent: u64) -> Printed {
    // Sized from what will be kept rather than from what was offered. Four bytes
    // a column is the widest UTF-8 encoding, and a tab can expand past the end
    // by at most one stop.
    let out = String::with_capacity(
        text.len()
            .min(room.saturating_mul(4).saturating_add(TAB_STOP)),
    );
    walk_printable(text, column, room, Some(out), spent)
}

/// Where a line has to break to fit `room` columns, or `None` when it fits.
pub(crate) fn split_at(text: &str, room: usize) -> Option<usize> {
    let mut column = 0usize;
    let cut = walk_printable(text, &mut column, room, None, 0);
    // `column >= room` as well as `clipped`.
    (cut.clipped && cut.column >= room && cut.at > 0 && cut.at < text.len()).then_some(cut.at)
}

/// Every byte offset a line breaks at, in order, to fit `room` columns a row.
pub(crate) fn breaks_of(text: &str, room: usize, limit: usize) -> Vec<usize> {
    let mut cuts = Vec::new();
    let mut at = match split_at(text, room) {
        Some(at) => at,
        None => return cuts,
    };
    // The continuation stands in by the line's own indent, so every row after the
    // first has that much less to give. `indent_of` caps it at half the content,
    // so this cannot reach zero and the walk cannot fail to advance.
    let tail = room.saturating_sub(indent_of(text, room)).max(1);
    while cuts.len() < limit {
        cuts.push(at);
        // A line can be a whole minified file, so a plain piece is not walked
        // a character at a time.
        if let Some(piece) = text.as_bytes().get(at..at + tail)
            && at + tail < text.len()
            && plain(piece)
        {
            at += tail;
            continue;
        }
        match split_at(&text[at..], tail) {
            // `+ at` because the split is measured from the tail's own start, and
            // every offset this returns is into the whole line.
            Some(next) => at += next,
            None => break,
        }
    }
    cuts
}

/// Whether every byte is a character of one column.
fn plain(bytes: &[u8]) -> bool {
    // No early exit, so this runs many bytes at a time.
    bytes
        .iter()
        .fold(true, |plain, byte| plain & matches!(byte, b' '..=b'~'))
}

/// How wide `text` is, which is what [`breaks_of`] breaks it by. A wide character
/// or a tab inside the line can break it a column early, which this cannot say.
pub(crate) fn breadth_of(text: &str) -> vigia_core::Breadth {
    let mut indent = 0usize;
    let mut from = text.len();
    for (at, byte) in text.bytes().enumerate() {
        match byte {
            b'\t' => indent += TAB_STOP - (indent % TAB_STOP),
            b' ' => indent += 1,
            _ => {
                from = at;
                break;
            }
        }
    }
    let rest = &text[from..];
    let columns = if plain(rest.as_bytes()) {
        indent + rest.len()
    } else {
        let mut column = 0;
        walk_printable(text, &mut column, usize::MAX, None, 0);
        column
    };
    vigia_core::Breadth { columns, indent }
}

/// Columns a wrapped line's continuation stands in by, so a block keeps its shape.
pub(crate) fn indent_of(text: &str, content: usize) -> usize {
    let mut column = 0usize;
    for c in text.chars() {
        match c {
            '\t' => column += TAB_STOP - (column % TAB_STOP),
            ' ' => column += 1,
            _ => break,
        }
    }
    column.min(content / 2)
}

/// Write `times` copies of `c` into the walk's output, where there is one.
fn emit(out: &mut Option<String>, c: char, times: usize) {
    if let Some(out) = out.as_mut() {
        out.extend(std::iter::repeat_n(c, times));
    }
}

/// [`printable`] and [`split_at`] as one walk, with the string made optional.
fn walk_printable(
    text: &str,
    column: &mut usize,
    room: usize,
    mut out: Option<String>,
    spent: u64,
) -> Printed {
    // `None` is [`split_at`] asking where the break falls, and it must stay `None` all
    // the way down rather than becoming an empty `String`: an empty one allocates the
    // moment anything is pushed into it, and this runs once per drawn content row per
    // frame.

    // What is left of the row's walk after the runs before this one.
    let walk = walk_of(room).saturating_sub(spent);
    let mut examined = 0u64;
    // Where the grapheme being measured began, and what it has cost so far.
    let mut cluster = 0usize;
    let mut cluster_width = 0usize;
    // Where the walk still fitted. Advanced at the end of each character's
    // arm, so a character that took the row past `room` leaves this on the byte
    // before it. See [`Printed::at`].
    let mut fitted = 0usize;
    for (i, c) in text.char_indices() {
        if *column >= room || examined >= walk {
            // Stopped with source left over, which is the caller's signal to
            // mark the row and stop asking the rest of the spans for anything.
            return Printed {
                text: out.unwrap_or_default(),
                examined,
                clipped: true,
                at: fitted,
                column: *column,
            };
        }
        examined += 1;
        match c {
            // The emoji presentation selector is dropped, not drawn.
            '\u{fe0f}' => {}
            '\t' => {
                let stop = TAB_STOP - (*column % TAB_STOP);
                emit(&mut out, ' ', stop);
                *column += stop;
            }
            c if c.is_control() => {
                emit(&mut out, UNPRINTABLE, 1);
                *column += 1;
            }
            c if c.is_ascii() => {
                emit(&mut out, c, 1);
                *column += 1;
                (cluster, cluster_width) = (i, 1);
            }
            c => {
                emit(&mut out, c, 1);
                // Only the non-ASCII tail pays for a width lookup, which keeps
                // the common line off the measuring path entirely.
                let end = i + c.len_utf8();
                let width = width_of(&text[i..end]);
                if width == 0 && cluster_width > 0 {
                    // A zero-width character joins what came before it and can
                    // change what the pair is worth, so the pair is what gets
                    // measured, and only the difference is charged.
                    let joined = width_of(&text[cluster..end]);
                    *column += joined.saturating_sub(cluster_width);
                    cluster_width = joined;
                } else {
                    *column += width;
                    (cluster, cluster_width) = (i, width);
                }
            }
        }
        if *column <= room {
            fitted = i + c.len_utf8();
        }
    }
    Printed {
        text: out.unwrap_or_default(),
        at: text.len(),
        column: *column,
        // The source ran out rather than the room, so the only way this row
        // still overflows is a two-column glyph that straddled the last cell.
        clipped: *column > room,
        examined,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines at every width around each break, plain and indented.
    #[test]
    fn breadth_counts_the_breaks() {
        for lead in ["", "  ", "\t", "\t\t  ", "            "] {
            for length in 0..140 {
                let text = format!("{lead}{}", "x".repeat(length));
                for content in [8, 20, 33, 80] {
                    assert_eq!(
                        breadth_of(&text).rows(content),
                        1 + breaks_of(&text, content, usize::MAX).len(),
                        "{lead:?} and {length} characters at {content} columns"
                    );
                }
            }
        }
    }

    /// A character at a time and a piece at a time break a line alike.
    #[test]
    fn plain_pieces_break_alike() {
        let walked = |text: &str, room: usize| {
            let tail = room - indent_of(text, room);
            let mut cuts: Vec<usize> = split_at(text, room).into_iter().collect();
            while let Some(&at) = cuts.last()
                && let Some(next) = split_at(&text[at..], tail)
            {
                cuts.push(at + next);
            }
            cuts
        };
        for text in [
            "a plain line of words ".repeat(40),
            format!("    {}", "indented and long ".repeat(30)),
            format!("{}漢字{}", "x".repeat(95), "y".repeat(300)),
            format!("{}\t{}", "x".repeat(130), "y".repeat(90)),
        ] {
            for room in [10, 33, 64, 100] {
                assert_eq!(breaks_of(&text, room, usize::MAX), walked(&text, room));
            }
        }
    }
}
