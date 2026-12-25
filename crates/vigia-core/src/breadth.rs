//! How wide a diff's rows are, so its wrapped height at any width costs no read.

use crate::hunk::FileDiff;

/// How wide one line is, as the caller draws it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Breadth {
    /// Columns the whole line takes.
    pub columns: usize,
    /// How many of them come before its first character that is no blank.
    pub indent: usize,
}

impl Breadth {
    /// Rows the line takes where a row has `content` columns: each after the
    /// first stands in by the indent, up to half the room.
    #[must_use]
    #[doc(hidden)]
    pub fn rows(self, content: usize) -> usize {
        if self.columns <= content || content == 0 {
            return 1;
        }
        let tail = content - self.indent.min(content / 2);
        1 + (self.columns - content).div_ceil(tail)
    }
}

/// Measures one line for [`Breadths`].
pub type Gauge = fn(&str) -> Breadth;

/// Rows between two of [`Laid::marks`].
const STRIDE: usize = 1024;

/// Bits of a packed row that hold its indent. The columns have the rest, and
/// both saturate.
const INDENT_BITS: u32 = 10;

fn packed(breadth: Breadth) -> u32 {
    let columns = breadth.columns.min((1 << (32 - INDENT_BITS)) - 1) as u32;
    let indent = breadth.indent.min((1 << INDENT_BITS) - 1) as u32;
    columns << INDENT_BITS | indent
}

fn rows(packed: u32, content: usize) -> usize {
    Breadth {
        columns: (packed >> INDENT_BITS) as usize,
        indent: (packed & ((1 << INDENT_BITS) - 1)) as usize,
    }
    .rows(content)
}

/// How wide every row of one file's hunks is, headers included, and the largest
/// line number among them.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Breadths {
    /// One row each, packed: a file's diff can have a million.
    packed: Vec<u32>,
    largest: u32,
    laid: Option<Laid>,
}

/// What the rows come to at one width.
#[derive(Debug, PartialEq, Eq)]
struct Laid {
    content: usize,
    /// The rows above every [`STRIDE`]th one.
    marks: Vec<usize>,
    total: usize,
}

impl Breadths {
    pub(crate) fn header(&mut self) {
        self.packed.push(0);
    }

    pub(crate) fn line(&mut self, breadth: Breadth) {
        self.packed.push(packed(breadth));
    }

    pub(crate) fn number(&mut self, number: u32) {
        self.largest = self.largest.max(number);
    }

    pub(crate) fn of(diff: &FileDiff, gauge: Gauge) -> Self {
        let mut found = Self::default();
        for hunk in &diff.hunks {
            found.header();
            for (number, line) in hunk.numbered() {
                found.number(number);
                found.line(gauge(&line.text));
            }
        }
        found.trimmed()
    }

    /// Shrunk to fit, since it is held as long as its file is.
    pub(crate) fn trimmed(mut self) -> Self {
        self.packed.shrink_to_fit();
        self
    }

    /// The largest line number a row of the diff has, or zero with no line.
    #[must_use]
    pub fn largest(&self) -> u32 {
        self.largest
    }

    /// Rows the hunks have, headers included.
    #[must_use]
    pub fn len(&self) -> usize {
        self.packed.len()
    }

    /// Whether the file has no hunks.
    #[doc(hidden)]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.packed.is_empty()
    }

    fn laid(&mut self, content: usize) -> &Laid {
        if self
            .laid
            .as_ref()
            .is_none_or(|laid| laid.content != content)
        {
            let mut marks = Vec::with_capacity(self.packed.len().div_ceil(STRIDE));
            let mut total = 0;
            for chunk in self.packed.chunks(STRIDE) {
                marks.push(total);
                total += chunk.iter().map(|&row| rows(row, content)).sum::<usize>();
            }
            self.laid = Some(Laid {
                content,
                marks,
                total,
            });
        }
        self.laid.as_ref().expect("just laid")
    }

    /// Rows of the screen the hunks take at `content` columns a row.
    pub fn total(&mut self, content: usize) -> usize {
        self.laid(content).total
    }

    /// Rows of the screen above row `row` of the hunks.
    pub fn above(&mut self, row: usize, content: usize) -> usize {
        let row = row.min(self.packed.len());
        let mark = row / STRIDE;
        let laid = self.laid(content);
        let Some(&above) = laid.marks.get(mark) else {
            return laid.total;
        };
        let from = mark * STRIDE;
        above
            + self.packed[from..row]
                .iter()
                .map(|&row| rows(row, content))
                .sum::<usize>()
    }

    /// Rows of the screen row `row` of the hunks takes.
    #[must_use]
    pub fn rows_at(&self, row: usize, content: usize) -> usize {
        self.packed.get(row).map_or(1, |&row| rows(row, content))
    }

    /// The row of the hunks that `target` rows of the screen are above, and how
    /// many of its own are among them. `None` past the last.
    pub fn at(&mut self, target: usize, content: usize) -> Option<(usize, usize)> {
        let laid = self.laid(content);
        if target >= laid.total {
            return None;
        }
        let mark = laid.marks.partition_point(|&above| above <= target) - 1;
        let mut left = target - laid.marks[mark];
        for (row, &packed) in self.packed.iter().enumerate().skip(mark * STRIDE) {
            let rows = rows(packed, content);
            if left < rows {
                return Some((row, left));
            }
            left -= rows;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every answer against a plain sum, over more rows than one stride.
    #[test]
    fn sums_agree() {
        let mut held = Breadths::default();
        for at in 0..STRIDE * 2 + 77 {
            held.line(Breadth {
                columns: at * 37 % 400,
                indent: at % 50,
            });
        }
        for content in [1, 7, 40, 90] {
            let mut above = 0;
            for row in 0..held.packed.len() {
                assert_eq!(held.above(row, content), above, "row {row} at {content}");
                assert_eq!(held.at(above, content), Some((row, 0)));
                let rows = held.rows_at(row, content);
                assert_eq!(held.at(above + rows - 1, content), Some((row, rows - 1)));
                above += rows;
            }
            assert_eq!(held.total(content), above);
            assert_eq!(held.at(above, content), None, "past the last row");
        }
    }
}
