//! A removal and an addition `gix` left unpaired, paired as a rename by git's
//! rule. `gix` pairs only content it finds unchanged; everything else is
//! scored here, as git counts shared chunks in any order.

use crate::picture::Sources;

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

/// One pair of versions: the removal's blob stamp and the addition's stamp.
pub type PairKey = (u64, u64);

/// A pair the frame could not afford to score, for the picture worker.
#[derive(Debug, Clone)]
pub struct Candidate {
    /// What [`crate::Frame::learn_pair`] files its score under.
    pub key: PairKey,
    /// The removed side, then the added side.
    pub sides: Sources,
    /// For an LFS file in the worktree, its score unless its bytes are the
    /// removed side's object, which scores in full.
    pub differ_score: Option<u64>,
}

/// The pairs a walk had room for past what it listed, cheapest first, for the
/// worker to score without another walk, and the sides it could not afford to
/// size. Each side's source is held once.
#[derive(Debug, Default)]
pub struct Rest {
    /// Each side the pairs name.
    sides: Vec<Option<crate::picture::Source>>,
    /// Each pair, by its key and its two sides' places in `sides`.
    pairs: Vec<(PairKey, u32, u32)>,
    /// Where `blobs` are read.
    git_dir: Option<std::path::PathBuf>,
    /// Blobs the walk could not afford to size.
    blobs: Vec<gix::ObjectId>,
    /// Small worktree files git cleans through LFS, by stamp, the walk could
    /// not afford to read: whether each is a pointer.
    pointers: Vec<(u64, std::path::PathBuf)>,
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
    /// How many pairs are left.
    pub fn len(&self) -> usize {
        self.pairs.len()
    }

    /// Whether no pair is left.
    pub fn is_empty(&self) -> bool {
        self.pairs.is_empty()
    }

    /// The pair at `at`, as the frame would have listed it.
    pub fn candidate(&self, at: usize) -> Option<Candidate> {
        let &(key, before, after) = self.pairs.get(at)?;
        Some(Candidate {
            key,
            sides: crate::picture::Sources {
                before: self.sides[before as usize].clone(),
                after: self.sides[after as usize].clone(),
            },
            differ_score: None,
        })
    }

    /// Hold `source`, once, and say where.
    pub(crate) fn side(&mut self, source: Option<crate::picture::Source>) -> u32 {
        self.sides.push(source);
        u32::try_from(self.sides.len() - 1).expect("at most git's limit of sides")
    }

    pub(crate) fn push(&mut self, key: PairKey, before: u32, after: u32) {
        self.pairs.push((key, before, after));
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
                Some((*stamp, crate::picture::lfs_oid(&read).is_some()))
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
        Self {
            len: data.len() as u64,
            counts,
        }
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
/// when either cannot be read.
pub fn candidate_score(candidate: &Candidate) -> u64 {
    let read = |side: &Option<crate::picture::Source>| side.as_ref().and_then(|s| s.read());
    if let Some(differ) = candidate.differ_score {
        // Compared a chunk at a time, however large the object.
        let same = || {
            let old = candidate.sides.before.as_ref()?.file()?;
            let new = candidate.sides.after.as_ref()?.file()?;
            let len = std::fs::metadata(&new).ok()?.len();
            crate::worktree::same_bytes(&old, &new, len)
        };
        return if same() == Some(true) {
            MAX_SCORE
        } else {
            differ
        };
    }
    match (read(&candidate.sides.before), read(&candidate.sides.after)) {
        (Some(old), Some(new)) => pair_score(&old, &new),
        _ => 0,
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
