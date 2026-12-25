//! A removal and an addition `gix` left unpaired, paired as a rename by git's
//! rule. `gix` pairs only content it finds unchanged; everything else is
//! scored here, as git counts shared chunks in any order.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Mutex;

use crate::picture::{Source, Sources, lfs_object, lfs_oid};

/// Git's scale for a similarity score.
const MAX_SCORE: u64 = 60_000;
/// Git's default threshold, 50%.
const MINIMUM_SCORE: u64 = MAX_SCORE / 2;
/// The most removals git weighs for one addition, its best by score.
pub(crate) const CANDIDATES: usize = 4;
/// Git's bar for a pair with the same file name on both sides, taken before
/// any other: the threshold plus half of what is left above it.
const BASENAME_SCORE: u64 = MINIMUM_SCORE + (MAX_SCORE - MINIMUM_SCORE) / 2;
/// The most unpaired removals, and additions, scored against each other:
/// git's default `diff.renameLimit`.
pub(crate) const RENAME_LIMIT: usize = 1000;
/// The most candidate bytes one frame reads. A pair past it is left to the
/// picture worker.
pub(crate) const FRAME_BUDGET: u64 = 256 * 1024;
/// The most candidate bytes the notes listing's walk reads, and separately the
/// most LFS bytes it compares.
pub(crate) const LISTING_BUDGET: u64 = 64 * 1024 * 1024;
/// What scoring one pair costs that budget beyond its sides' bytes, so a
/// frame scores at most 256 pairs however small.
pub(crate) const PAIR_COST: u64 = 1024;
/// The least any read of a side costs that budget, since what a small read
/// costs is opening the file.
pub(crate) const READ_COST: u64 = crate::hunk::BINARY_SNIFF_LEN as u64;
/// The most pairs one frame lists for the worker.
pub(crate) const LISTED_MAX: usize = (FRAME_BUDGET / PAIR_COST) as usize;
/// The most LFS pairs one frame leaves for the next before it stops looking at
/// them. One it could still afford after that many waits with them.
pub(crate) const LATER_MAX: usize = LISTED_MAX;

/// One pair of versions: the removal's blob stamp and the addition's stamp.
pub type PairKey = (u64, u64);

/// A pair the frame could not afford to score, for the picture worker.
#[derive(Debug, Clone)]
pub struct Candidate {
    /// What [`crate::Frame::learn_pair`] files its score under.
    pub key: PairKey,
    /// The removed side, then the added side.
    #[doc(hidden)]
    pub sides: Sources,
    /// For an LFS file in the worktree, its score unless its bytes are the
    /// removed side's object, which scores in full.
    #[doc(hidden)]
    pub differ_score: Option<u64>,
}

/// The pairs a walk had room for past what it listed, for the worker to score
/// without another walk, and the sides it could not afford to size. The pairs
/// of a shared file name come first, then each run's others, cheapest first.
#[derive(Debug, Default)]
pub struct Rest {
    /// Each side the pairs name.
    sides: Vec<Option<Source>>,
    /// Each pair of a shared file name, by its key and its two sides' places in
    /// `sides`. No side is in two of them.
    pairs: Vec<(PairKey, u32, u32)>,
    /// Each run's pairs past `pairs`, found as they are asked for.
    grids: Vec<HeldGrid>,
    /// Pairs scored since the walk, which [`Rest::candidate`] leaves out.
    left_out: HashSet<PairKey>,
    /// Where `blobs` are read.
    git_dir: Option<std::path::PathBuf>,
    /// Blobs the walk could not afford to size.
    blobs: Vec<gix::ObjectId>,
    /// Small worktree files git cleans through LFS, by stamp, the walk could
    /// not afford to read: whether each is a pointer.
    pointers: Vec<(u64, std::path::PathBuf)>,
}

/// One side of a held grid's pairs: its stamp, and its place in the rest's sides.
pub(crate) type GridSide = (u64, u32);

/// A grid whose pairs the worker takes, on its own thread.
#[derive(Debug)]
struct HeldGrid {
    /// How many of its pairs the record has room for.
    len: usize,
    removed: Vec<GridSide>,
    added: Vec<GridSide>,
    /// The grid, and the pairs taken from it so far. In a `Mutex` so [`Rest`]
    /// stays `Sync`.
    taken: Mutex<(Grid, Vec<(usize, usize)>)>,
}

impl HeldGrid {
    fn pair(&self, at: usize) -> Option<(PairKey, u32, u32)> {
        let mut taken = self
            .taken
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (grid, pairs) = &mut *taken;
        while pairs.len() <= at {
            pairs.push(grid.next()?);
        }
        let (row, column) = pairs[at];
        let ((from, before), (to, after)) = (self.removed[row], self.added[column]);
        Some(((from, to), before, after))
    }
}

/// The removals, as rows, by the additions, as columns: every pair whose sizes
/// git would score, given out the smallest first. It finds each pair when asked
/// for it, since listing and sorting a thousand by a thousand takes longer than
/// a frame has.
#[derive(Debug, Clone, Default)]
pub(crate) struct Grid {
    /// Each removal's size, and the columns whose size fits it.
    rows: Vec<(u64, Range<usize>)>,
    /// Each addition's size, ascending.
    columns: Vec<u64>,
    /// A bit per pair, a row after another, set once it is taken.
    taken: Vec<u64>,
    /// How many pairs are not taken.
    left: usize,
    /// Each row's smallest pair not taken, by its two sizes together, then its
    /// row and column. Filled at the first [`Grid::next`].
    heads: Option<BinaryHeap<Reverse<(u64, usize, usize)>>>,
}

impl Grid {
    /// `columns` ascend.
    pub(crate) fn new(rows: &[u64], columns: Vec<u64>) -> Self {
        debug_assert!(columns.is_sorted());
        let rows: Vec<(u64, Range<usize>)> = rows
            .iter()
            .map(|&row| {
                let low = columns.partition_point(|&size| size < row && !sizes_fit(row, size));
                let high = low + columns[low..].partition_point(|&size| sizes_fit(row, size));
                (row, low..high)
            })
            .collect();
        Self {
            left: rows.iter().map(|(_, fits)| fits.len()).sum(),
            taken: vec![0; (rows.len() * columns.len()).div_ceil(64)],
            rows,
            columns,
            heads: None,
        }
    }

    /// How many pairs are left.
    pub(crate) fn left(&self) -> usize {
        self.left
    }

    /// Take the pair out; whether it was there to take.
    pub(crate) fn take(&mut self, row: usize, column: usize) -> bool {
        if !self.rows[row].1.contains(&column) {
            return false;
        }
        let bit = row * self.columns.len() + column;
        let (word, mask) = (&mut self.taken[bit / 64], 1 << (bit % 64));
        let free = *word & mask == 0;
        *word |= mask;
        self.left -= usize::from(free);
        free
    }

    /// Take every pair of the columns `of` names.
    pub(crate) fn take_columns(&mut self, of: impl Fn(usize) -> bool) {
        for column in (0..self.columns.len()).filter(|&column| of(column)) {
            for row in 0..self.rows.len() {
                self.take(row, column);
            }
        }
    }

    /// The row's first pair not taken, from `column` on.
    fn head(&self, row: usize, column: usize) -> Option<Reverse<(u64, usize, usize)>> {
        let (size, fits) = &self.rows[row];
        let start = row * self.columns.len();
        let (mut bit, end) = (start + column.max(fits.start), start + fits.end);
        while bit < end {
            let free = !self.taken[bit / 64] >> (bit % 64);
            if free != 0 {
                bit += free.trailing_zeros() as usize;
                let column = bit - start;
                return (bit < end).then(|| Reverse((size + self.columns[column], row, column)));
            }
            bit = (bit / 64 + 1) * 64;
        }
        None
    }

    /// The smallest pair left, by its two sizes together: a tie to the earlier
    /// row, then the earlier column.
    pub(crate) fn peek(&mut self) -> Option<(usize, usize)> {
        let mut heads = self.heads.take().unwrap_or_else(|| {
            (0..self.rows.len())
                .filter_map(|row| self.head(row, 0))
                .collect()
        });
        let mut found = None;
        while let Some(&Reverse(head)) = heads.peek() {
            let (_, row, column) = head;
            let now = self.head(row, column);
            if now == Some(Reverse(head)) {
                found = Some((row, column));
                break;
            }
            // Taken since it was made a head.
            heads.pop();
            heads.extend(now);
        }
        self.heads = Some(heads);
        found
    }

    /// Take the pair [`Grid::peek`] finds.
    pub(crate) fn next(&mut self) -> Option<(usize, usize)> {
        let (row, column) = self.peek()?;
        self.take(row, column);
        Some((row, column))
    }
}

/// Places by stamp. A stamp is a hash already, and every walk looks a full
/// record's 131,072 up in here, so hashing each again costs about 2ms a walk.
pub(crate) type Places = HashMap<u64, usize, std::hash::BuildHasherDefault<StampHasher>>;

#[derive(Default)]
pub(crate) struct StampHasher(u64);

impl std::hash::Hasher for StampHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = self.0.rotate_left(8) ^ u64::from(byte);
        }
    }

    fn write_u64(&mut self, stamp: u64) {
        self.0 = stamp;
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

/// The best pairs of `sources` and `targets`, each a file name and its place in
/// `scores`' rows or columns, if it has one: git's pick, by its candidate slots.
///
/// Each target keeps [`CANDIDATES`] slots and is offered every source in order: a
/// source takes the first of the worst slots, and only if it ranks strictly
/// higher, by score and then the same file name. Then the best slots pair first,
/// a tie in slot order. A pair without a score holds a slot at 0 as git's does,
/// which an empty slot already stands for unless the pair shares the name, so
/// only the scored and the same-named are offered.
pub(crate) fn best_pairs(
    sources: &[(&str, Option<usize>)],
    targets: &[(&str, Option<usize>)],
    scores: &[Vec<(usize, u64)>],
) -> Vec<(usize, usize)> {
    let mut of_name: HashMap<&str, Vec<usize>> = HashMap::new();
    // No more columns than targets, since each is one version of them.
    let mut of_column: Vec<Vec<usize>> = vec![Vec::new(); targets.len()];
    for (target, &(name, column)) in targets.iter().enumerate() {
        of_name.entry(name).or_default().push(target);
        if let Some(column) = column {
            of_column[column].push(target);
        }
    }
    // Each slot a rank, never 0 once taken, and a source.
    let mut slots = vec![[(0, 0); CANDIDATES]; targets.len()];
    let mut offer = |target: usize, rank: u64, source: usize| {
        let slots: &mut [(u64, usize); CANDIDATES] = &mut slots[target];
        let mut worst = 0;
        for at in 1..CANDIDATES {
            if slots[at].0 < slots[worst].0 {
                worst = at;
            }
        }
        if slots[worst].0 < rank {
            slots[worst] = (rank, source);
        }
    };
    let ranked = |score: u64, same_name: bool| score * 2 + u64::from(same_name) + 1;
    // The last source of its name each target was offered, and the last scored.
    let mut named = vec![usize::MAX; targets.len()];
    let mut scored = vec![usize::MAX; targets.len()];
    for (source, &(name, row)) in sources.iter().enumerate() {
        let same = of_name.get(name).map_or(&[][..], Vec::as_slice);
        for &target in same {
            named[target] = source;
        }
        for &(column, score) in row.map_or(&[][..], |row| &scores[row]) {
            for &target in &of_column[column] {
                offer(target, ranked(score, named[target] == source), source);
                scored[target] = source;
            }
        }
        for &target in same {
            if scored[target] != source {
                offer(target, ranked(0, true), source);
            }
        }
    }
    let mut best: Vec<(u64, usize, usize)> = (0..)
        .zip(slots)
        .flat_map(|(target, slots)| slots.map(|(rank, source)| (rank, source, target)))
        .filter(|&(rank, ..)| rank >= ranked(MINIMUM_SCORE, false))
        .collect();
    best.sort_by_key(|&(rank, ..)| Reverse(rank));
    let mut used = (vec![false; sources.len()], vec![false; targets.len()]);
    best.retain(|&(_, source, target)| {
        let free = !used.0[source] && !used.1[target];
        if free {
            (used.0[source], used.1[target]) = (true, true);
        }
        free
    });
    best.into_iter()
        .map(|(_, source, target)| (source, target))
        .collect()
}

/// A side a walk could not afford to size.
pub(crate) enum Unsized {
    Blob(gix::ObjectId),
    /// A worktree file under the pointer size, by its stamp.
    Pointer(u64, std::path::PathBuf),
}

/// What the worker read for the sides a walk handed on, for
/// [`crate::Frame::learn_sides`].
#[derive(Debug, Default)]
pub struct SideSizes {
    pub(crate) blobs: Vec<(gix::ObjectId, u64)>,
    pub(crate) pointers: Vec<(u64, bool)>,
}

impl SideSizes {
    /// Whether nothing was read.
    pub fn is_empty(&self) -> bool {
        self.blobs.is_empty() && self.pointers.is_empty()
    }
}

impl Rest {
    /// How many pairs are left, those left out by [`Rest::candidate`] included.
    pub fn len(&self) -> usize {
        self.pairs.len() + self.grids.iter().map(|grid| grid.len).sum::<usize>()
    }

    /// Whether no pair is left.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The pair at `at`, its key and its sides' places in `sides`.
    fn pair(&self, mut at: usize) -> Option<(PairKey, u32, u32)> {
        if let Some(&pair) = self.pairs.get(at) {
            return Some(pair);
        }
        at -= self.pairs.len();
        for grid in &self.grids {
            if at < grid.len {
                return grid.pair(at);
            }
            at -= grid.len;
        }
        None
    }

    /// The pair at `at`, as the frame would have listed it; `None` for one
    /// scored since the walk.
    pub fn candidate(&self, at: usize) -> Option<Candidate> {
        let (key, before, after) = self.pair(at)?;
        if self.left_out.contains(&key) {
            return None;
        }
        Some(Candidate {
            key,
            sides: Sources {
                before: self.sides[before as usize].clone(),
                after: self.sides[after as usize].clone(),
            },
            differ_score: None,
        })
    }

    pub(crate) fn leave_out(&mut self, scored: HashSet<PairKey>) {
        self.left_out = scored;
    }

    /// Hold `source`, and say where.
    pub(crate) fn side(&mut self, source: Option<Source>) -> u32 {
        self.sides.push(source);
        u32::try_from(self.sides.len() - 1).expect("at most git's limit of sides")
    }

    pub(crate) fn push(&mut self, key: PairKey, before: u32, after: u32) {
        self.pairs.push((key, before, after));
    }

    /// Hold the first `len` pairs left in `grid`.
    pub(crate) fn hold_grid(
        &mut self,
        grid: Grid,
        len: usize,
        removed: Vec<GridSide>,
        added: Vec<GridSide>,
    ) {
        self.grids.push(HeldGrid {
            len,
            removed,
            added,
            taken: Mutex::new((grid, Vec::new())),
        });
    }

    /// Whether the walk left sides for the worker to size.
    pub fn has_sides(&self) -> bool {
        !self.blobs.is_empty() || !self.pointers.is_empty()
    }

    /// Read what the walk could not afford to. A side that cannot be read is
    /// left out, and asked again by a later walk.
    pub fn size_sides(&self) -> SideSizes {
        let repo = self
            .git_dir
            .as_ref()
            .and_then(|dir| crate::git::open(dir).ok());
        let blobs = repo.map_or_else(Vec::new, |repo| {
            self.blobs
                .iter()
                .filter_map(|&id| Some((id, crate::git::object_size(&repo, id)?)))
                .collect()
        });
        let pointers = self
            .pointers
            .iter()
            .filter_map(|(stamp, path)| {
                use std::io::Read as _;
                let mut read = Vec::new();
                std::fs::File::open(path)
                    .ok()?
                    .take(crate::picture::POINTER_MAX as u64)
                    .read_to_end(&mut read)
                    .ok()?;
                Some((*stamp, lfs_oid(&read).is_some()))
            })
            .collect();
        SideSizes { blobs, pointers }
    }

    pub(crate) fn hold(&mut self, side: Unsized, git_dir: &std::path::Path) {
        match side {
            Unsized::Blob(id) => {
                self.git_dir.get_or_insert_with(|| git_dir.to_owned());
                self.blobs.push(id);
            }
            Unsized::Pointer(stamp, path) => self.pointers.push((stamp, path)),
        }
    }
}

/// Whether git scores a pair of these sizes at all: one whose sizes differ by
/// more than the threshold allows is not.
pub(crate) fn sizes_fit(a: u64, b: u64) -> bool {
    let (max, min) = (a.max(b), a.min(b));
    max > 0 && max * (MAX_SCORE - MINIMUM_SCORE) >= (max - min) * MAX_SCORE
}

/// Git's similarity of `old` to `new`, on its scale of 60,000: the bytes of
/// `old`'s chunks that `new` keeps, over the larger size. A chunk ends at a
/// line feed or after 64 bytes.
#[doc(hidden)]
pub fn pair_score(old: &[u8], new: &[u8]) -> u64 {
    Spans::of(old).score(&Spans::of(new))
}

/// One side cut into git's chunks: how many bytes each chunk hash covers,
/// sorted by hash, as git's `hash_chars` leaves them.
pub(crate) struct Spans {
    len: u64,
    counts: Vec<(u32, u64)>,
}

impl Spans {
    /// `data`'s chunks. A text side drops the CR of a CRLF.
    pub(crate) fn of(data: &[u8]) -> Self {
        Self::of_side(data, false)
    }

    /// [`Spans::of`] for a side its attributes may make binary, as git's
    /// `diff` attribute does, though its bytes read as text.
    pub(crate) fn of_side(data: &[u8], unset: bool) -> Self {
        let binary = unset || crate::hunk::is_binary(data);
        let mut hashes = Vec::new();
        let (mut first, mut second, mut length) = (0u32, 0u32, 0u64);
        for (at, &byte) in data.iter().enumerate() {
            if !binary && byte == b'\r' && data.get(at + 1) == Some(&b'\n') {
                continue;
            }
            let old = first;
            first = (first << 7) ^ (second >> 25);
            second = (second << 7) ^ (old >> 25);
            first = first.wrapping_add(u32::from(byte));
            length += 1;
            if length < 64 && byte != b'\n' {
                continue;
            }
            hashes.push((hash(first, second), length));
            (first, second, length) = (0, 0, 0);
        }
        if length > 0 {
            hashes.push((hash(first, second), length));
        }
        hashes.sort_unstable_by_key(|&(hash, _)| hash);
        let mut counts: Vec<(u32, u64)> = Vec::with_capacity(hashes.len());
        for (hash, length) in hashes {
            match counts.last_mut() {
                Some(last) if last.0 == hash => last.1 += length,
                _ => counts.push((hash, length)),
            }
        }
        // Kept for as long as pairs are left, so no more than it uses.
        counts.shrink_to_fit();
        Self {
            len: data.len() as u64,
            counts,
        }
    }

    /// What it holds in memory, in bytes.
    fn size(&self) -> usize {
        size_of::<Self>() + self.counts.len() * size_of::<(u32, u64)>()
    }

    /// Git's score of this side, the old one, against `new`.
    pub(crate) fn score(&self, new: &Self) -> u64 {
        let max = self.len.max(new.len);
        if !sizes_fit(self.len, new.len) {
            return 0;
        }
        let (mut copied, mut theirs) = (0, new.counts.iter().peekable());
        for &(hash, count) in &self.counts {
            while theirs.next_if(|&&(other, _)| other < hash).is_some() {}
            if let Some(&&(other, kept)) = theirs.peek()
                && other == hash
            {
                copied += count.min(kept);
            }
        }
        copied * MAX_SCORE / max
    }
}

/// A chunk's hash, under git's prime.
fn hash(first: u32, second: u32) -> u32 {
    const HASHBASE: u32 = 107_927;
    first.wrapping_add(second.wrapping_mul(0x61)) % HASHBASE
}

/// [`pair_score`] of a candidate's two sides, read on the calling thread; 0
/// when either cannot be read. A [`Scorer`] is for more than one.
#[doc(hidden)]
pub fn candidate_score(candidate: &Candidate) -> u64 {
    Scorer::default().score(candidate)
}

/// The most bytes of cut sides a [`Scorer`] holds. One side is 1.7 MB at most,
/// since a chunk's hash has 107,927 values.
const HELD_MAX: usize = 16 * 1024 * 1024;

/// Scores candidates that share sides: the repository is opened once and each
/// side read once. Drop it when no pair is left, since it keeps pack files open.
#[derive(Default)]
pub struct Scorer {
    /// The repository last read from, by its git directory.
    repo: Option<(std::path::PathBuf, gix::Repository)>,
    /// The sides read, by stamp.
    sides: HashMap<u64, Rc<Spans>>,
    /// What `sides` holds, in bytes.
    held: usize,
    /// Sides read so far.
    reads: u64,
}

impl Scorer {
    /// [`candidate_score`], from what earlier calls read where they read it.
    pub fn score(&mut self, candidate: &Candidate) -> u64 {
        let sides = &candidate.sides;
        if let Some(differ) = candidate.differ_score {
            // Compared a chunk at a time, however large the object.
            let mut same = || {
                let old = self.file(sides.before.as_ref()?)?;
                let new = self.file(sides.after.as_ref()?)?;
                let len = std::fs::metadata(&new).ok()?.len();
                crate::worktree::same_bytes(&old, &new, len)
            };
            return if same() == Some(true) {
                MAX_SCORE
            } else {
                differ
            };
        }
        let (from, to) = candidate.key;
        let old = self.side(from, sides.before.as_ref());
        let new = self.side(to, sides.after.as_ref());
        match (old, new) {
            (Some(old), Some(new)) => old.score(&new),
            _ => 0,
        }
    }

    /// How many sides were read. A test seam.
    #[doc(hidden)]
    pub fn reads(&self) -> u64 {
        self.reads
    }

    /// The side of `stamp`, cut. One that cannot be read is tried again by the
    /// next pair that has it.
    fn side(&mut self, stamp: u64, source: Option<&Source>) -> Option<Rc<Spans>> {
        if let Some(spans) = self.sides.get(&stamp) {
            return Some(Rc::clone(spans));
        }
        let source = source?;
        self.reads += 1;
        let bytes = match source {
            Source::Blob { git_dir, .. } => source.read_with(self.repo(git_dir)?),
            Source::File(_) => source.read(),
        }?;
        let spans = Rc::new(Spans::of(&bytes));
        let size = spans.size();
        if self.held + size > HELD_MAX {
            self.sides.clear();
            self.held = 0;
        }
        self.held += size;
        self.sides.insert(stamp, Rc::clone(&spans));
        Some(spans)
    }

    /// The file a side's bytes are in: the LFS object for a stored pointer.
    fn file(&mut self, source: &Source) -> Option<std::path::PathBuf> {
        match source {
            Source::File(path) => Some(path.clone()),
            Source::Blob { git_dir, id, store } => {
                let bytes = crate::git::blob_bytes(self.repo(git_dir)?, *id)?;
                Some(lfs_object(store, lfs_oid(&bytes)?))
            }
        }
    }

    /// The repository at `git_dir`, opened if the last one read was another.
    fn repo(&mut self, git_dir: &std::path::Path) -> Option<&gix::Repository> {
        if self.repo.as_ref().is_none_or(|(at, _)| at != git_dir) {
            self.repo = Some((git_dir.to_owned(), crate::git::open(git_dir).ok()?));
        }
        self.repo.as_ref().map(|(_, repo)| repo)
    }
}

/// Whether a score pairs.
pub fn pairs(score: u64) -> bool {
    score >= MINIMUM_SCORE
}

/// Whether `score` pairs two sides by their shared file name, before the rest.
pub(crate) fn pairs_by_name(score: u64) -> bool {
    score >= BASENAME_SCORE
}

#[cfg(test)]
mod tests {
    use super::{Candidate, Grid, HELD_MAX, Scorer, Source, Sources, candidate_score, sizes_fit};

    /// The next of a fixed run of numbers under `below`.
    fn draw(state: &mut u64, below: u64) -> u64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state % below
    }

    /// A grid gives every pair git would score, in the order of listing them
    /// all and sorting by size, ties included, and none already taken.
    #[test]
    fn grid_order() {
        let mut state = 0x9e37_79b9_7f4a_7c15;
        for round in 0..400 {
            let widest = [3, 20, 2_000][round % 3];
            let mut sizes = |count: u64| -> Vec<u64> {
                (0..draw(&mut state, count))
                    .map(|_| draw(&mut state, widest))
                    .collect()
            };
            let (rows, mut columns) = (sizes(40), sizes(90));
            columns.sort_unstable();
            let mut grid = Grid::new(&rows, columns.clone());
            let mut listed: Vec<(usize, usize)> = (0..rows.len())
                .flat_map(|row| (0..columns.len()).map(move |column| (row, column)))
                .filter(|&(row, column)| sizes_fit(rows[row], columns[column]))
                .collect();
            listed.sort_by_key(|&(row, column)| rows[row] + columns[column]);
            assert_eq!(grid.left(), listed.len(), "round {round}");
            let mut take = |grid: &mut Grid, listed: &mut Vec<(usize, usize)>| {
                let share = draw(&mut state, 4);
                for row in 0..rows.len() {
                    for column in 0..columns.len() {
                        if draw(&mut state, 4) < share {
                            let there = listed.contains(&(row, column));
                            assert_eq!(grid.take(row, column), there, "round {round}");
                            listed.retain(|&pair| pair != (row, column));
                        }
                    }
                }
            };
            take(&mut grid, &mut listed);
            let some = listed.len() / 3;
            let given: Vec<_> = std::iter::from_fn(|| grid.next()).take(some).collect();
            assert_eq!(given, listed[..some], "round {round}");
            listed.drain(..some);
            // Taken after the heads were found, one a head among them.
            take(&mut grid, &mut listed);
            grid.take_columns(|column| column % 5 == 0);
            listed.retain(|&(_, column)| column % 5 != 0);
            assert_eq!(grid.left(), listed.len(), "round {round}");
            let given: Vec<_> = std::iter::from_fn(|| grid.next()).collect();
            assert_eq!(given, listed, "round {round}");
            assert_eq!(grid.left(), 0, "round {round}");
        }
    }

    /// Past the ceiling the scorer lets go of what it holds, and scores the
    /// same.
    #[test]
    fn scorer_ceiling() {
        let dir = std::env::temp_dir().join(format!("vigia-scorer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create");
        // About 100,000 lines and as many chunks, some 1.4 MiB cut.
        let sides: Vec<Source> = (0..14)
            .map(|n| {
                let path = dir.join(format!("{n}.txt"));
                let text: String = (0..100_000).map(|line| format!("{line}\n")).collect();
                std::fs::write(&path, text + &"more\n".repeat(n * 9_000)).expect("write");
                Source::File(path)
            })
            .collect();
        let mut scorer = Scorer::default();
        let mut most = 0;
        for (n, after) in (1..).zip(&sides[1..]) {
            let pair = Candidate {
                key: (0, n),
                sides: Sources {
                    before: Some(sides[0].clone()),
                    after: Some(after.clone()),
                },
                differ_score: None,
            };
            let score = scorer.score(&pair);
            assert_eq!(score, candidate_score(&pair), "side {n}");
            assert!(score > 0, "side {n} was not read");
            let held: usize = scorer.sides.values().map(|spans| spans.size()).sum();
            assert_eq!(held, scorer.held, "side {n}: the count of bytes held");
            assert!(held <= HELD_MAX, "side {n}: {held} bytes held");
            most = most.max(scorer.sides.len());
        }
        std::fs::remove_dir_all(&dir).expect("clean up");
        assert!(
            most > 2 && scorer.sides.len() < most,
            "the ceiling was not reached: at most {most} sides"
        );
    }
}
