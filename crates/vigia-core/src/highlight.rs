//! Incremental re-highlighting: I2b.
//!
//! > Re-highlighting is incremental. Only changed hunks are re-parsed, and the
//! > cost follows the edit rather than the file.
//!
//! `syntect` parses a line at a time, and every line's answer depends on the
//! state the line before it left behind. That single fact decides the whole
//! shape of this module, because it means highlighting cannot be a pure function
//! of the line the way [`Worktree::diff`](crate::Worktree::diff) is a pure
//! function of one file's two sides.
//!
//! Measured on this repository's own budget fixture, release build:
//!
//! | | |
//! |---|---|
//! | Load the bundled grammars (217 syntaxes, uncompressed dump) | 674µs, against I7's 50ms |
//! | Parse one screenful, 24 lines | 1.53ms, against I9's 16ms |
//! | Parse a 1006-line hunk whole | 60.97ms, which is 3.8x over I9 |
//! | Hash that hunk to revalidate it | 7.1µs |
//!
//! The third row is the one the design is built around, and it is the same
//! finding I2a made about re-diffing: the obvious implementation breaks the
//! frame budget on its own rather than merely wasting work. Under I9's own
//! shape, one line rewritten before every frame, parsing a hunk whole would
//! re-parse a thousand lines every frame. So a hunk is parsed forward only as
//! far as something has asked for, and what it has parsed is kept.
//!
//! Three decisions follow, and each is a budget rather than a preference.
//!
//! A hunk is identified by its content, never by a generation counter. A
//! counter bumped whenever the frame path recomputes a diff would be free to
//! check and wrong: inside the two-second settle margin the frame path
//! legitimately re-diffs an untouched file on every frame, so every hunk of it
//! would look new and I2b would fail on files nobody edited. Hashing 44 KiB
//! costs 7.1µs, is exact where it matters, and its one failure mode is a
//! sixty-four-bit collision showing stale colour rather than stale content.
//!
//! Two parse states per hunk, one for each side of the diff. Context feeds
//! both, a removal feeds the index side and an addition feeds the working-tree
//! side. Running the display order through a single state instead is cheaper and
//! visibly wrong: removing a line that opens a string and adding one that opens
//! it again applies the construct twice, and the rest of the hunk turns into
//! string. The cost is that a context line is parsed twice, which is at most six
//! lines per change group and none at all in an all-additions hunk.
//!
//! The cache is bounded by the viewport, not by the diff and not by the
//! session. [`Highlighter::pass`] hands out a guard that drops everything the
//! frame did not draw, and it sweeps in `Drop` rather than asking a caller to,
//! so a bulk edit across ten thousand files cannot grow it: the screen is the
//! bound. That is a stronger claim than the frame path's own, which is bounded
//! by the current diff, and it is what keeps I3 out of reach of this module. It
//! costs a re-parse when a hunk scrolls off and back, and a screenful is 1.53ms.
//!
//! A changed hunk rewinds rather than starting over. Throwing the parse away
//! made a frame cost the reader's scroll depth rather than what it drew, on
//! every frame, for as long as the file being read was the file being written:
//! 53ms p99 five hundred rows in. See [`CHECKPOINT_STRIDE`].
//!
//! A row far below what is parsed does not make the paint wait. It is drawn
//! plain, or with the colours it had before an edit, and
//! [`Highlighter::parse_ahead`] parses the lines above it on a thread, a run at
//! a time. See [`PAINTED_GAP`].
//!
//! What this module does not do is decide a colour. It maps a syntax scope
//! onto one of nine [`Class`]es and stops, because spec §6 puts no terminal
//! in this crate and §11.1 leaves the palette to the shell.

use std::borrow::Cow;
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::io::Read as _;
use std::path::Path;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};

use crate::hunk::{Hunk, Line, LineKind};

/// What a run of characters means, with no colour attached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// Anything with no meaning worth colouring, which is most of a line.
    Plain,
    /// `fn`, `if`, `pub`, `mut`.
    Keyword,
    /// A type's name, whether built in or declared.
    Type,
    /// A function's name, at its definition or its call.
    Function,
    /// A binding, a parameter, a field.
    Variable,
    /// A named constant, and a language literal like `true`.
    Constant,
    /// A string literal, quotes included.
    String,
    /// A numeric literal.
    Number,
    /// A comment of any shape, its delimiters included.
    Comment,
}

/// A run of bytes within one line, and what it means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    /// Bytes this run covers.
    pub len: usize,
    /// What those bytes mean.
    pub class: Class,
}

/// What a [`Highlighter`] has done since it was created.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[doc(hidden)]
pub struct HighlightStats {
    /// Hunks parsed from scratch: never seen, or seen with different content.
    pub parsed: u64,
    /// Hunks whose parse survived from an earlier frame.
    pub reused: u64,
    /// Lines actually run through the parser.
    pub lines: u64,
    /// Bytes of those lines.
    pub bytes: u64,
    /// Hunks dropped because they left the viewport.
    pub evicted: u64,
    /// Blocks quoted in a note's answer whose parse began. One per block per
    /// write while the note's line is on the pane, since the parse outlives
    /// every frame that asks for it.
    pub quoted: u64,
    /// Lines of those blocks run through the parser, a subset of `lines`: a
    /// block is parsed as far as the last line a frame draws.
    pub quoted_lines: u64,
}

/// Scope prefixes and what each one means, most specific first.
const CLASSES: [(&str, Class); 25] = [
    ("comment", Class::Comment),
    ("string", Class::String),
    ("constant.numeric", Class::Number),
    ("constant", Class::Constant),
    ("keyword", Class::Keyword),
    ("storage.modifier", Class::Keyword),
    ("storage.type.function", Class::Keyword),
    ("storage.type", Class::Type),
    ("storage", Class::Keyword),
    ("entity.name.function", Class::Function),
    // A heading's text: Sublime's Markdown grammar scopes it `entity.name.section`
    // *inside* `markup.heading`, and innermost-first classification reaches it before
    // the markup row ever gets asked, so without this row a heading reads as a type
    // while its `#` reads as a heading.
    ("entity.name.section", Class::Function),
    ("entity.name", Class::Type),
    // HTML attributes, CSS selectors, and their JSX/Vue/Svelte descendants.
    ("entity.other.attribute-name", Class::Variable),
    ("support.function", Class::Function),
    ("support.type", Class::Type),
    ("support.class", Class::Type),
    ("variable.language", Class::Keyword),
    ("variable", Class::Variable),
    ("markup.heading", Class::Function),
    ("markup.bold", Class::Keyword),
    ("markup.italic", Class::Keyword),
    ("markup.raw", Class::String),
    ("markup.underline.link", Class::Constant),
    ("markup.quote", Class::Comment),
    // The one deliberate `meta.*` row.
    ("meta.link.inline.description", Class::Constant),
];

/// Lines between the parse positions a later frame can rewind to.
#[doc(hidden)]
pub const CHECKPOINT_STRIDE: usize = 32;

/// Hunks kept after they have left the screen.
#[doc(hidden)]
pub const RETAINED_HUNKS: usize = 4;

/// Lines above a row that a paint parses itself. Past this the row is drawn
/// without them and [`Highlighter::parse_ahead`] parses them.
const PAINTED_GAP: usize = CHECKPOINT_STRIDE;

/// Lines one run of [`Highlighter::parse_ahead`] parses at most, a whole number
/// of strides.
const RUN_LINES: usize = 32 * CHECKPOINT_STRIDE;

/// How long a run goes on, past which it stops at the next stride: about what a
/// jump elsewhere waits for. Some grammars take six times as long a line as
/// Rust's.
const RUN_FOR: Duration = Duration::from_millis(150);

/// Bytes of text one run takes, past which it stops at the next stride. It
/// bounds what a paint copies for it.
const RUN_BYTES: usize = 256 * 1024;

/// Lines a run aims past the row that asked, so a tall screen is parsed whole.
const RUN_PAST: usize = 4 * CHECKPOINT_STRIDE;

/// Both sides of one hunk, each parsed as the file it describes.
#[derive(Clone)]
struct Sides {
    /// The index side: context and removals.
    old: Side,
    /// The working-tree side: context and additions.
    new: Side,
}

/// One file's parse position: where the grammar is, and what scope it is under.
#[derive(Clone)]
struct Side {
    state: ParseState,
    stack: ScopeStack,
}

impl Side {
    fn new(syntax: &SyntaxReference) -> Self {
        Self {
            state: ParseState::new(syntax),
            stack: ScopeStack::new(),
        }
    }

    /// Run a line through this side without building spans for it.
    fn advance(&mut self, buf: &str, syntaxes: &SyntaxSet) {
        let Ok(ops) = self.state.parse_line(buf, syntaxes) else {
            return;
        };
        for (_, op) in &ops {
            if self.stack.apply(op).is_err() {
                return;
            }
        }
    }

    /// Run a line through this side and turn its scope changes into spans.
    ///
    /// `text` rather than the [`Line`] it usually comes from, because a block
    /// quoted in a note's answer has no side of a diff to be on.
    fn spans(
        &mut self,
        buf: &str,
        text: &str,
        syntaxes: &SyntaxSet,
        table: &[(Scope, Class)],
    ) -> Vec<Span> {
        let text_len = text.len();
        // A grammar that fails on a line leaves that line uncoloured rather than
        // failing the frame.
        let Ok(ops) = self.state.parse_line(buf, syntaxes) else {
            return plain(text_len);
        };

        let mut spans: Vec<Span> = Vec::new();
        let mut at = 0usize;
        for (offset, op) in &ops {
            // Clamped, because `buf` carries the newline the grammars need and
            // the line does not. Everything at or past the end contributes no
            // span while still advancing the state the next line starts from.
            let offset = (*offset).min(text_len);
            if offset > at {
                push(&mut spans, offset - at, classify(&self.stack, table));
                at = offset;
            }
            if self.stack.apply(op).is_err() {
                break;
            }
        }
        push(&mut spans, text_len - at, classify(&self.stack, table));
        spans
    }
}

impl Sides {
    fn new(syntax: &SyntaxReference) -> Self {
        Self {
            old: Side::new(syntax),
            new: Side::new(syntax),
        }
    }

    /// Advance the sides a line of `kind` exists on, and hand back its spans.
    fn parse(
        &mut self,
        kind: LineKind,
        text: &str,
        buf: &mut String,
        syntaxes: &SyntaxSet,
        table: &[(Scope, Class)],
    ) -> Vec<Span> {
        // The embedded dump is built from the newlines variant (`xtask` merges onto
        // `two_face::syntax::extra_newlines` and loads extras with
        // lines-include-newline); the no-newline form is documented as unreliable
        // because grammars anchor on end of line.
        buf.clear();
        buf.push_str(text);
        buf.push('\n');

        match kind {
            LineKind::Removed => self.old.spans(buf, text, syntaxes, table),
            LineKind::Added => self.new.spans(buf, text, syntaxes, table),
            LineKind::Context => {
                self.old.advance(buf, syntaxes);
                self.new.spans(buf, text, syntaxes, table)
            }
        }
    }
}

/// A block an answer quoted whose grammar nothing has compiled, and what it
/// takes to compile one.
///
/// The path-driven warmer cannot reach these. It resolves a grammar from a file
/// it opens, and a fence naming a language of its own names one the worktree may
/// hold no file of, so there is nothing for it to open. The block's own lines go
/// with the demand rather than a probe line, because a grammar warmed on some
/// other text leaves this block costing 9.4ms of a 16ms frame where its own text
/// leaves it costing 93 microseconds. Measured 2026-09-12, release, `sh`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Uncompiled {
    /// The language the fence named, where it named one.
    #[doc(hidden)]
    pub token: Option<String>,
    /// The file the note is anchored to, which names the grammar otherwise.
    #[doc(hidden)]
    pub path: String,
    /// The block's lines, which are the text a warm has to parse.
    #[doc(hidden)]
    pub lines: Vec<String>,
}

/// One block quoted in a note's answer, kept between frames and filled forward
/// to the last line a frame draws. Never rewound: an answer is rewritten whole.
struct Quote {
    /// The note this block belongs to.
    id: String,
    /// Which block of that answer, in the order they were written.
    ordinal: usize,
    /// Content digest of the block this parse describes.
    digest: u64,
    /// Whether the frame in progress has claimed it. See [`Highlighter::sweep`].
    live: bool,
    /// Whether the pass before this one passed it over.
    missed: bool,
    /// The grammar this block drew plain waiting for, where nothing had compiled
    /// one when it was parsed.
    deferred: Option<Scope>,
    /// Where the grammar stands after `lines`, so the next line asked for parses
    /// from there. `None` where the block draws plain.
    parse: Option<Side>,
    /// Spans per line, covering each line's bytes exactly, filled forward to the
    /// last line a frame drew and never rebuilt.
    lines: Vec<Vec<Span>>,
}

/// One hunk's parse, kept between frames.
struct Entry {
    path: String,
    /// Which hunk of that file, in file order.
    ordinal: usize,
    /// Content digest of the hunk this parse describes.
    digest: u64,
    /// Digest of every whole stride of this hunk, deepest last.
    marks: Vec<u64>,
    /// Parse positions this entry can rewind to, one per whole stride
    /// parsed, deepest last.
    checkpoints: Vec<Sides>,
    /// Whether the frame in progress has claimed it. See [`Highlighter::sweep`].
    live: bool,
    /// Whether this entry is parsing, waiting on a warm, or will never parse.
    parse: Parse,
    /// Spans per display line, filled forward on demand and never rebuilt.
    /// Empty unless this entry parses.
    lines: Vec<Vec<Span>>,
    /// [`print_of`] each of `lines`.
    prints: Vec<u64>,
    /// Lines of the hunk this parse describes.
    len: usize,
    /// What the lines an edit rewound had, drawn until they are parsed again.
    earlier: Option<Earlier>,
    /// The run of a row nothing coloured, kept so a frame can borrow it.
    plain: Vec<Span>,
    /// Scratch for the newline the grammars expect. One per hunk, not per line.
    buf: String,
}

/// The tail of a parse an edit rewound.
struct Earlier {
    /// Where in the hunk `lines` began.
    from: usize,
    /// How many lines that hunk had.
    len: usize,
    lines: Vec<Vec<Span>>,
    prints: Vec<u64>,
}

impl Earlier {
    /// The spans `line` had before the edit, where it is the same line. Looked
    /// for at its own index, then as far from the hunk's end as it is now, which
    /// is where an edit above it leaves it.
    fn spans(&self, index: usize, line: &Line, len: usize) -> Option<&[Span]> {
        let print = print_of(line.kind, &line.text);
        let from_end = (index + self.len).checked_sub(len);
        [Some(index), from_end]
            .into_iter()
            .flatten()
            .filter_map(|at| at.checked_sub(self.from))
            .find(|&at| self.prints.get(at) == Some(&print))
            .map(|at| &self.lines[at][..])
    }
}

/// Lines of one hunk to parse away from the paint, and where to start.
struct Piece {
    path: String,
    ordinal: usize,
    /// Lines already parsed, which is the first line this one parses.
    from: usize,
    /// The hunk's digest at each stride past `from`, which covers every line
    /// before it.
    marks: Vec<u64>,
    /// The parse after `from` lines.
    sides: Sides,
    /// The lines' text, one after another.
    text: String,
    /// Each line's kind, and where in `text` it ends.
    ends: Vec<(LineKind, usize)>,
}

/// What a [`Piece`] parsed into.
struct Run {
    path: String,
    ordinal: usize,
    from: usize,
    /// The hunk's digest where this ends, which is a whole stride.
    mark: Option<u64>,
    /// The parse after the last line.
    sides: Sides,
    /// The parse at each stride boundary passed, one at `from` included.
    checkpoints: Vec<Sides>,
    lines: Vec<Vec<Span>>,
    prints: Vec<u64>,
    bytes: u64,
}

impl Piece {
    /// Parse these lines for `limit`, and on to the end where that is less than a
    /// screen away, so the paint that takes them has no screen left to parse.
    fn parse(self, syntaxes: &SyntaxSet, table: &[(Scope, Class)], limit: Duration) -> Run {
        let began = Instant::now();
        let Self {
            path,
            ordinal,
            from,
            marks,
            mut sides,
            text,
            ends,
        } = self;
        let mut checkpoints = Vec::new();
        let mut lines = Vec::with_capacity(ends.len());
        let mut prints = Vec::with_capacity(ends.len());
        let mut buf = String::new();
        let mut start = 0;
        let to = from + ends.len();
        for (at, (kind, end)) in (from..).zip(ends) {
            if at > 0 && at.is_multiple_of(CHECKPOINT_STRIDE) {
                if at > from && to - at > RUN_PAST && began.elapsed() >= limit {
                    break;
                }
                checkpoints.push(sides.clone());
            }
            let line = &text[start..end];
            start = end;
            lines.push(sides.parse(kind, line, &mut buf, syntaxes, table));
            prints.push(print_of(kind, line));
        }
        let strides = (from + lines.len()) / CHECKPOINT_STRIDE - from / CHECKPOINT_STRIDE;
        Run {
            path,
            ordinal,
            from,
            mark: strides.checked_sub(1).and_then(|at| marks.get(at).copied()),
            sides,
            checkpoints,
            lines,
            prints,
            bytes: start as u64,
        }
    }
}

/// What an entry is doing about colour, which is three things and not two.
enum Parse {
    /// Nothing in the dump recognises the file type, which is not an error and
    /// never becomes one. Every line is plain forever.
    Unsupported,
    /// The grammar is known and nothing has compiled it yet, so this draws plain
    /// and [`Highlighter::spans`] rebuilds the entry once the warmer has been
    /// over that scope.
    Deferred(Scope),
    /// Parsing, forward-only, from the position these sides hold.
    Ready(Sides),
}

impl Entry {
    /// Build the parse of one hunk, deferring when its grammar is uncompiled.
    fn new(
        path: &str,
        ordinal: usize,
        content: Content,
        len: usize,
        syntaxes: &SyntaxSet,
        first_line: Option<&str>,
        attempted: Option<&Mutex<HashSet<Scope>>>,
    ) -> Self {
        Self {
            path: path.to_owned(),
            ordinal,
            digest: content.digest,
            marks: content.marks,
            checkpoints: Vec::new(),
            live: true,
            // The one branch this whole change turns on.
            parse: match syntax_for(syntaxes, path, first_line) {
                None => Parse::Unsupported,
                Some(syntax) if !compiled(syntax.scope, attempted) => Parse::Deferred(syntax.scope),
                Some(syntax) => Parse::Ready(Sides::new(syntax)),
            },
            lines: Vec::new(),
            prints: Vec::new(),
            len,
            earlier: None,
            plain: Vec::new(),
            buf: String::new(),
        }
    }

    /// The grammar this entry is waiting on a warm for, if it is waiting.
    fn deferred(&self) -> Option<Scope> {
        match self.parse {
            Parse::Deferred(scope) => Some(scope),
            _ => None,
        }
    }

    /// Whether this entry is the parse of that hunk.
    fn is(&self, path: &str, ordinal: usize) -> bool {
        self.ordinal == ordinal && self.path == path
    }

    /// Keep as much of this parse as `content` still agrees with, and report
    /// whether anything survived.
    fn rewind(&mut self, content: &Content, len: usize) -> bool {
        // How many whole strides of the new content match what is cached, and
        // of those, how many were actually parsed deep enough to have a
        // position to resume from.
        let agreed = self
            .marks
            .iter()
            .zip(&content.marks)
            .take_while(|(cached, fresh)| cached == fresh)
            .count();
        let usable = agreed.min(self.checkpoints.len());
        self.set_aside(usable * CHECKPOINT_STRIDE);
        if usable == 0 {
            return false;
        }

        self.checkpoints.truncate(usable);
        // Cloned rather than taken: the reader may sit here for many frames, and
        // each one needs to rewind to this same position again.
        self.parse = Parse::Ready(self.checkpoints[usable - 1].clone());
        self.digest = content.digest;
        self.marks.clone_from(&content.marks);
        self.len = len;
        true
    }

    /// Take the lines from `keep` on out of the parse, to be drawn until they
    /// are parsed again. What an earlier edit set aside stays: the parse has not
    /// reached the screen since, or it would be gone.
    fn set_aside(&mut self, keep: usize) {
        let lines = self.lines.split_off(keep);
        let prints = self.prints.split_off(keep);
        if self.earlier.is_none() && !lines.is_empty() {
            self.earlier = Some(Earlier {
                from: keep,
                len: self.len,
                lines,
                prints,
            });
        }
    }

    /// Whether line `index` has more unparsed lines above it than a paint parses.
    fn behind(&self, index: usize) -> bool {
        matches!(self.parse, Parse::Ready(_)) && index > self.lines.len() + PAINTED_GAP
    }

    /// The lines to parse next towards row `index`. Runs end a whole number of
    /// [`RUN_LINES`] short of where the last one does, so the last is a full one
    /// and reaches the end of the screen.
    fn piece(&self, index: usize, hunk: &Hunk) -> Option<Piece> {
        let Parse::Ready(sides) = &self.parse else {
            return None;
        };
        let from = self.lines.len();
        let aim = (index + RUN_PAST).min(hunk.lines.len());
        let aim = aim - aim % CHECKPOINT_STRIDE;
        let left = aim.checked_sub(from + 1)?;
        let to = aim - left / RUN_LINES * RUN_LINES;

        let mut text = String::new();
        let mut ends = Vec::with_capacity(to - from);
        for line in &hunk.lines[from..to] {
            if text.len() > RUN_BYTES && (from + ends.len()).is_multiple_of(CHECKPOINT_STRIDE) {
                break;
            }
            text.push_str(&line.text);
            ends.push((line.kind, text.len()));
        }
        let strides = from / CHECKPOINT_STRIDE..(from + ends.len()) / CHECKPOINT_STRIDE;
        Some(Piece {
            path: self.path.clone(),
            ordinal: self.ordinal,
            from,
            marks: self.marks.get(strides)?.to_vec(),
            sides: sides.clone(),
            text,
            ends,
        })
    }

    /// Take a run's lines where they still belong: the hunk is the same down to
    /// the run's end, and the parse reaches its start and not past its end.
    fn land(&mut self, run: Run) {
        let to = run.from + run.lines.len();
        let mark = (to / CHECKPOINT_STRIDE)
            .checked_sub(1)
            .and_then(|at| self.marks.get(at));
        if mark.is_none()
            || mark != run.mark.as_ref()
            || !(run.from..to).contains(&self.lines.len())
        {
            return;
        }
        // The run holds the boundary at its start, so only those before it stay.
        let before = run.from.saturating_sub(1) / CHECKPOINT_STRIDE;
        self.checkpoints.truncate(before);
        self.checkpoints.extend(run.checkpoints);
        self.lines.truncate(run.from);
        self.lines.extend(run.lines);
        self.prints.truncate(run.from);
        self.prints.extend(run.prints);
        self.parse = Parse::Ready(run.sides);
    }

    /// The spans a row nothing has parsed yet is drawn with: what it had before
    /// the edit that rewound it, or none.
    fn unparsed(&mut self, index: usize, hunk: &Hunk) -> &[Span] {
        let line = &hunk.lines[index];
        if let Some(earlier) = &self.earlier
            && let Some(spans) = earlier.spans(index, line, hunk.lines.len())
        {
            return spans;
        }
        self.plain.clear();
        push(&mut self.plain, line.text.len(), Class::Plain);
        &self.plain
    }

    /// Parse forward until line `index` has spans, where this entry parses.
    fn fill_to(
        &mut self,
        index: usize,
        hunk: &Hunk,
        syntaxes: &SyntaxSet,
        table: &[(Scope, Class)],
        stats: &mut HighlightStats,
    ) {
        while self.lines.len() <= index {
            // A whole stride has been parsed, so freeze where it left off.
            let done = self.lines.len();
            if done > 0
                && done.is_multiple_of(CHECKPOINT_STRIDE)
                && self.checkpoints.len() < done / CHECKPOINT_STRIDE
                && let Parse::Ready(sides) = &self.parse
            {
                self.checkpoints.push(sides.clone());
            }

            let Parse::Ready(sides) = &mut self.parse else {
                return;
            };
            let line = &hunk.lines[self.lines.len()];
            stats.lines += 1;
            stats.bytes += line.text.len() as u64;
            let spans = sides.parse(line.kind, &line.text, &mut self.buf, syntaxes, table);
            self.prints.push(print_of(line.kind, &line.text));
            self.lines.push(spans);
        }
    }
}

/// The syntax classes of whatever is on screen, kept between frames.
///
/// Created once and driven per frame through [`Highlighter::pass`], which is the
/// only way to reach a hunk's spans and which sweeps the cache when it drops.
///
/// ```no_run
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let worktree = vigia_core::Worktree::discover(".")?;
/// let mut frame = worktree.frame();
/// let mut highlighter = vigia_core::Highlighter::new();
/// frame.advance()?;
///
/// let (_, diff) = frame.diff(0)?;
/// let path = diff.path.clone();
/// let hunk = diff.hunks[0].clone();
///
/// let mut pass = highlighter.pass();
/// for i in 0..hunk.lines.len() {
///     println!("{:?}", pass.spans(&path, 0, &hunk, i, None));
/// }
/// # Ok(())
/// # }
/// ```
pub struct Highlighter {
    /// The bundled grammars, shared rather than owned outright.
    syntaxes: Arc<SyntaxSet>,
    /// [`CLASSES`] resolved once, because a [`Scope`] is an interned atom and
    /// building one from a string takes a lock on syntect's global repository.
    table: Vec<(Scope, Class)>,
    /// A `Vec` rather than a map, and that is a consequence of the viewport bound
    /// rather than an oversight.
    entries: Vec<Entry>,
    /// Hunks that have left the screen, newest last, capped at
    /// [`RETAINED_HUNKS`].
    retired: VecDeque<Entry>,
    /// Blocks quoted in the answers the frame drew, bounded the same way the
    /// entries are: what this frame did not ask for is swept.
    quotes: Vec<Quote>,
    stats: HighlightStats,
    /// Grammars the warmer has run over, shared with every thread it spawns.
    attempted: Option<Arc<Mutex<HashSet<Scope>>>>,
    /// Paths whose grammar was uncompiled during the pass in progress, one per
    /// grammar, in the order the frame reached them.
    wanted: Vec<String>,
    /// The same for the blocks an answer quoted, which the paths cannot name.
    uncompiled: Vec<Uncompiled>,
    /// Scopes already on `wanted` this pass, so the dedup above costs no scan.
    demanded: HashSet<Scope>,
    /// What the first row of this pass too far below its parse waits for. One
    /// at most, so a jump elsewhere replaces it.
    owed: Option<Piece>,
    /// The run on its thread, if any. One at a time.
    running: Option<Receiver<Run>>,
}

impl Highlighter {
    /// Load the bundled grammars and start with an empty cache.
    pub fn new() -> Self {
        Self {
            attempted: Some(Arc::new(Mutex::new(HashSet::new()))),
            ..Self::eager()
        }
    }

    /// The same highlighter, parsing whatever it resolves, cold or not.
    ///
    /// # Panics
    ///
    /// The grammar dump compiled into this binary fails to deserialise, which is a corrupt
    /// build rather than a runtime condition: the bytes are `include_bytes!`d from
    /// `assets/syntaxes.bin` and cannot vary at run time.
    #[doc(hidden)]
    pub fn eager() -> Self {
        Self {
            syntaxes: Arc::new(
                syntect::dumps::from_uncompressed_data(include_bytes!("../assets/syntaxes.bin"))
                    .expect("the embedded dump deserialises"),
            ),
            table: CLASSES
                .iter()
                .filter_map(|(prefix, class)| Some((Scope::new(prefix).ok()?, *class)))
                .collect(),
            entries: Vec::new(),
            retired: VecDeque::with_capacity(RETAINED_HUNKS),
            quotes: Vec::new(),
            stats: HighlightStats::default(),
            attempted: None,
            wanted: Vec::new(),
            uncompiled: Vec::new(),
            demanded: HashSet::new(),
            owed: None,
            running: None,
        }
    }

    /// Paths whose grammar nothing has compiled, one per grammar, as of the last
    /// pass.
    pub fn wanted(&self) -> &[String] {
        &self.wanted
    }

    /// Blocks an answer quoted whose grammar nothing has compiled, as of the last
    /// pass. [`Self::warm_quoted`] is what these are for.
    pub fn uncompiled(&self) -> &[Uncompiled] {
        &self.uncompiled
    }

    /// Compile grammars ahead of the reader, on a thread, and report how many
    /// files it managed.
    pub fn warm_ahead(
        &self,
        root: std::path::PathBuf,
        paths: Vec<String>,
        done: Option<Warmed>,
    ) -> std::thread::JoinHandle<WarmReport> {
        let syntaxes = Arc::clone(&self.syntaxes);
        let attempted = self.attempted.clone();
        std::thread::spawn(move || {
            let report = Self::warm_run(&syntaxes, attempted.as_deref(), &root, paths);
            // After the work rather than before it, so a wake means there is
            // something new to draw. Ignored on failure: the receiver having
            // gone is the shell shutting down, which is nothing to report to.
            if let Some(done) = done {
                done();
            }
            report
        })
    }

    /// Compile the grammars the blocks in `blocks` were quoted in, on a thread.
    ///
    /// [`Self::warm_ahead`]'s sibling for what a path cannot name. It opens no
    /// file: the text is the block's own, which arrived over the wire with the
    /// answer, so nothing here reads the worktree and the path is used only to
    /// resolve a grammar the fence did not name.
    pub fn warm_quoted(
        &self,
        blocks: Vec<Uncompiled>,
        done: Option<Warmed>,
    ) -> std::thread::JoinHandle<WarmReport> {
        let syntaxes = Arc::clone(&self.syntaxes);
        let attempted = self.attempted.clone();
        std::thread::spawn(move || {
            let mut report = WarmReport::default();
            let mut seen: HashSet<Scope> = HashSet::new();
            for block in blocks.into_iter().take(WARM_FILES) {
                // Nothing to parse is nothing compiled, and `Attempt` marks a
                // scope attempted when it drops however little ran under it. A
                // block with no lines that marked its grammar would tell the
                // frame path the warmer had been over it, and the next hunk of
                // that language would pay the whole compile where it draws.
                if block.lines.is_empty() {
                    continue;
                }
                let Some(syntax) = (match &block.token {
                    Some(token) => syntaxes.find_syntax_by_token(token),
                    None => syntax_for(&syntaxes, &block.path, None),
                }) else {
                    continue;
                };
                // One warm per grammar however many blocks named it, which is
                // `warm_run`'s per-grammar cap at the only count that can arise
                // here: an answer quotes a handful of blocks, not a worktree.
                if !seen.insert(syntax.scope) {
                    continue;
                }
                let _attempt = Attempt::new(attempted.as_deref(), Some(syntax.scope));
                let mut state = ParseState::new(syntax);
                for line in &block.lines {
                    // A grammar that fails on a line stops this block rather than
                    // the thread, exactly as `warm` treats a file.
                    if state.parse_line(&format!("{line}\n"), &syntaxes).is_err() {
                        break;
                    }
                }
                report.warmed += 1;
            }
            if let Some(done) = done {
                done();
            }
            report
        })
    }

    /// Parse towards the first row the last pass drew without its lines above
    /// it, on a thread. `done` is called when the next pass has more to draw
    /// with, which is short of the row where it is far below: the pass after
    /// asks again if its rows still need it.
    pub fn parse_ahead(&mut self, done: Warmed) {
        if self.running.is_some() {
            return;
        }
        let Some(piece) = self.owed.take() else {
            return;
        };
        let syntaxes = Arc::clone(&self.syntaxes);
        let table = self.table.clone();
        let (landed, running) = std::sync::mpsc::sync_channel(1);
        let spawned = std::thread::Builder::new()
            .name("vigia-colour".to_owned())
            .spawn(move || {
                // Refused only where the highlighter has gone.
                let _ = landed.send(piece.parse(&syntaxes, &table, RUN_FOR));
                done();
            });
        self.running = spawned.is_ok().then_some(running);
    }

    /// Take a finished run into the hunk it is of, on the screen or off it.
    fn land(&mut self) {
        let Some(running) = &self.running else {
            return;
        };
        match running.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {}
            Ok(run) => {
                self.stats.lines += run.lines.len() as u64;
                self.stats.bytes += run.bytes;
                if let Some(entry) = self
                    .entries
                    .iter_mut()
                    .chain(&mut self.retired)
                    .find(|entry| entry.is(&run.path, run.ordinal))
                {
                    entry.land(run);
                }
            }
        }
        self.running = None;
    }

    /// Compile the grammars this repository leads with, on a thread.
    pub fn warm_repository(
        &self,
        root: std::path::PathBuf,
        done: Option<Warmed>,
    ) -> std::thread::JoinHandle<WarmReport> {
        let syntaxes = Arc::clone(&self.syntaxes);
        let attempted = self.attempted.clone();
        std::thread::spawn(move || {
            let paths = leading_paths(&syntaxes, &root);
            let report = Self::warm_run(&syntaxes, attempted.as_deref(), &root, paths);
            if let Some(done) = done {
                done();
            }
            report
        })
    }

    /// One warm, on the thread its caller spawned.
    fn warm_run(
        syntaxes: &SyntaxSet,
        attempted: Option<&Mutex<HashSet<Scope>>>,
        root: &Path,
        paths: Vec<String>,
    ) -> WarmReport {
        // Resolved once: every path below is checked against it, and a root
        // that cannot be resolved is a worktree that has gone away, which is
        // nothing to warm rather than something to guess at.
        let Ok(canonical_root) = std::fs::canonicalize(root) else {
            return WarmReport::default();
        };
        let mut report = WarmReport::default();
        let mut per_grammar: HashMap<Scope, usize> = HashMap::new();
        for path in paths.into_iter().take(WARM_FILES) {
            // The total, which the per-grammar cap does not bound. A
            // polyglot changed set has as many budgets as it has languages:
            // fifty distinct extensions warmed forty-three files in
            // 3.93s of held core before this line existed, against the
            // 1.053s worst case the per-grammar cap was reasoned about with.
            // No single-language fixture can see that, which is the spec
            // §7's ASCII-fixture rule one axis over.
            if report.warmed >= WARM_TOTAL {
                break;
            }

            // Repository-relative, and refused otherwise.
            if !std::path::Path::new(&path).components().all(|c| {
                matches!(
                    c,
                    std::path::Component::Normal(_) | std::path::Component::CurDir
                )
            }) {
                continue;
            }

            // Looked up before anything is read, which is what makes the per-grammar
            // cap save the I/O and not merely the parse.
            let by_path = syntax_for(syntaxes, &path, None);

            // The cap, cheaply, on the answer the path alone gives.
            if !content_sensitive(&path)
                && by_path.is_some_and(|by_path| {
                    per_grammar
                        .get(&by_path.scope)
                        .is_some_and(|seen| *seen >= WARM_PER_GRAMMAR)
                })
            {
                continue;
            }

            // Armed as soon as any grammar has a name, and fired on the way out however
            // this turn ends.
            let mut attempt = Attempt::new(attempted, by_path.map(|by_path| by_path.scope));

            // And where it actually lands, which the component check cannot know.
            let Ok(target) = std::fs::canonicalize(root.join(&path)) else {
                continue;
            };
            if !target.starts_with(&canonical_root) {
                continue;
            }

            // Bounded at the read rather than after it: see `WARM_BYTES`.
            let Ok(file) = std::fs::File::open(&target) else {
                continue;
            };
            let mut buf = Vec::with_capacity(WARM_BYTES);
            if file.take(WARM_BYTES as u64).read_to_end(&mut buf).is_err() {
                continue;
            }
            // Counted here, at the read itself, so the number means what
            // [`WarmReport::read`] says it means: files this thread opened
            // and pulled bytes from, whatever happened afterwards.
            report.read += 1;
            // A bounded read lands mid-codepoint on any file that is not ASCII, so the
            // tail is trimmed to the last complete character rather than the read being
            // widened to avoid it.
            let text = std::str::from_utf8(&buf)
                .unwrap_or_else(|e| std::str::from_utf8(&buf[..e.valid_up_to()]).unwrap_or(""));

            // Nothing compiled means nothing spent, which is the rule a vanished path
            // already follows.
            if text.is_empty() {
                continue;
            }

            // Now the text is in hand, so this is the grammar the frame path would
            // resolve and the one `warm` is about to compile.
            let Some(grammar) = syntax_for(syntaxes, &path, text.lines().next()) else {
                continue;
            };
            let seen = per_grammar.entry(grammar.scope).or_insert(0);
            if *seen >= WARM_PER_GRAMMAR {
                continue;
            }

            // The grammar that was actually compiled, which is not always the one the
            // path named.
            attempt.retarget(grammar.scope);

            warm(syntaxes, &path, text);
            *seen += 1;
            report.warmed += 1;
        }
        report
    }

    /// Begin a frame, and hand back the only thing that can ask for spans.
    pub fn pass(&mut self) -> Pass<'_> {
        for entry in &mut self.entries {
            entry.live = false;
        }
        for quote in &mut self.quotes {
            quote.live = false;
        }
        self.wanted.clear();
        self.uncompiled.clear();
        self.demanded.clear();
        self.owed = None;
        self.land();
        Pass { highlighter: self }
    }

    /// Retire every hunk the pass did not draw, and drop what will not fit.
    fn sweep(&mut self) {
        // Dropped on the second pass that passes it over rather than the first,
        // where a hunk has the retired queue. A frame that overshoots its bottom
        // clamp drops its pass and walks again, and a quote swept on the first
        // miss would be parsed twice on that frame for every answer on screen.
        // One pass of grace is all that takes, so what is held is what the last
        // two passes drew rather than what the last one did.
        self.quotes.retain_mut(|quote| {
            let keep = quote.live || !quote.missed;
            quote.missed = !quote.live;
            keep
        });
        // Destructured for the reason `spans` is: two fields of one struct are
        // written at once, and through `&mut self` the borrow checker sees one
        // whole thing.
        let Self {
            entries,
            retired,
            stats,
            ..
        } = self;

        retired.extend(entries.extract_if(.., |entry| !entry.live));
        while retired.len() > RETAINED_HUNKS {
            retired.pop_front();
            stats.evicted += 1;
        }
    }

    /// Take a retired hunk back, if this is one the reader has come back to.
    fn recover(&mut self, path: &str, ordinal: usize) -> Option<Entry> {
        let at = self
            .retired
            .iter()
            .position(|entry| entry.is(path, ordinal))?;
        self.retired.remove(at)
    }

    /// Find a hunk that an edit above it gave another number, by its content,
    /// where the parse `found` under `ordinal` is not of it. The two swap numbers.
    fn renumber(
        &mut self,
        path: &str,
        ordinal: usize,
        digest: u64,
        found: Option<usize>,
    ) -> Option<usize> {
        if found.is_some_and(|slot| self.entries[slot].digest == digest) {
            return None;
        }
        let same = |entry: &Entry| !entry.live && entry.digest == digest && entry.path == path;
        let at = match self.entries.iter().position(same) {
            Some(at) => at,
            None => {
                let at = self.retired.iter().position(same)?;
                self.entries.push(self.retired.remove(at)?);
                self.entries.len() - 1
            }
        };
        let was = std::mem::replace(&mut self.entries[at].ordinal, ordinal);
        if let Some(slot) = found {
            self.entries[slot].ordinal = was;
        }
        Some(at)
    }

    fn spans(
        &mut self,
        path: &str,
        ordinal: usize,
        hunk: &Hunk,
        index: usize,
        first_line: Option<&str>,
    ) -> &[Span] {
        // One scan, and the miss is where the retired queue is consulted, so a hunk the
        // reader has scrolled back to lands in `entries` and everything below sees one
        // cache rather than two.
        let found = match self
            .entries
            .iter()
            .position(|entry| entry.is(path, ordinal))
        {
            Some(slot) => Some(slot),
            None => self.recover(path, ordinal).map(|entry| {
                self.entries.push(entry);
                self.entries.len() - 1
            }),
        };
        // Already claimed this frame, so its content has been checked already.
        // This is what keeps the digest to once per hunk per frame rather than
        // once per line.
        let claimed = found.is_some_and(|slot| self.entries[slot].live);
        let content = (!claimed).then(|| content_of(hunk));
        let found = match &content {
            Some(content) => self
                .renumber(path, ordinal, content.digest, found)
                .or(found),
            None => found,
        };

        // Destructured so the syntax set can be read while one entry and the
        // counters are written. Through `&mut self` alone the borrow checker
        // sees one whole thing.
        let Self {
            syntaxes,
            table,
            entries,
            stats,
            attempted,
            wanted,
            demanded,
            owed,
            running,
            ..
        } = self;
        let attempted = attempted.as_deref();

        // `built` is set by the two arms that construct or re-construct a parse,
        // so the counter below is written once instead of in both of them.
        let mut built = false;
        let slot = match (found, content) {
            (Some(slot), None) => slot,
            (Some(slot), Some(content)) => {
                // A deferred entry is rebuilt on the grammar rather than on the
                // content, and that is the whole of how colour arrives.
                let thaw = entries[slot]
                    .deferred()
                    .is_some_and(|scope| compiled(scope, attempted));
                if entries[slot].digest == content.digest && !thaw {
                    // Neither parsed nor reused when the entry is deferred,
                    // for the reason the `parsed` counter is guarded the same
                    // way below: a deferred hunk has no `Sides`, so no parse
                    // survived from an earlier frame and saying one did would
                    // overclaim exactly what `HighlightStats::reused` promises.
                    if entries[slot].deferred().is_none() {
                        stats.reused += 1;
                    }
                    entries[slot].live = true;
                    slot
                } else {
                    // A deferred entry always starts over, whether or not its grammar
                    // has arrived.
                    let len = hunk.lines.len();
                    if entries[slot].deferred().is_some() || !entries[slot].rewind(&content, len) {
                        let earlier = entries[slot].earlier.take();
                        entries[slot] = Entry::new(
                            path,
                            ordinal,
                            content.into_owned(),
                            len,
                            syntaxes,
                            first_line,
                            attempted,
                        );
                        entries[slot].earlier = earlier;
                    }
                    entries[slot].live = true;
                    built = true;
                    slot
                }
            }
            (None, content) => {
                entries.push(Entry::new(
                    path,
                    ordinal,
                    content.unwrap_or_else(|| content_of(hunk)).into_owned(),
                    hunk.lines.len(),
                    syntaxes,
                    first_line,
                    attempted,
                ));
                built = true;
                entries.len() - 1
            }
        };

        // Counted once, and only when something was actually parsed. A deferred hunk is
        // a hunk this frame declined to parse, and reporting it as parsed would put a
        // number I2b's gates read out by exactly the hunks the deferral saved.
        if built && entries[slot].deferred().is_none() {
            stats.parsed += 1;
        }

        // The demand, renewed every frame it is still true.
        if let Some(scope) = entries[slot].deferred()
            && demanded.insert(scope)
        {
            wanted.push(path.to_owned());
        }

        let entry = &mut entries[slot];
        // An eager highlighter has nobody to hand a run to, so it parses here.
        if attempted.is_some() && entry.behind(index) {
            if owed.is_none() && running.is_none() {
                *owed = entry.piece(index, hunk);
            }
            return entry.unparsed(index, hunk);
        }
        entry.fill_to(index, hunk, syntaxes, table, stats);
        if index >= entry.lines.len() {
            return entry.unparsed(index, hunk);
        }
        entry.earlier = None;
        &entry.lines[index]
    }

    fn quoted(
        &mut self,
        id: &str,
        ordinal: usize,
        token: Option<&str>,
        path: &str,
        lines: &[String],
    ) -> &[Vec<Span>] {
        self.quoted_to(id, ordinal, token, path, lines, lines.len())
    }

    /// Whether the block at `at` waits on a grammar the warmer has compiled
    /// since, or on one its fence no longer names: either way a draw would
    /// rebuild it.
    fn stale(&self, at: usize, token: Option<&str>) -> bool {
        let Some(scope) = self.quotes[at].deferred else {
            return false;
        };
        let named = token.and_then(|token| self.syntaxes.find_syntax_by_token(token));
        compiled(scope, self.attempted.as_deref())
            || named.is_some_and(|syntax| syntax.scope != scope)
    }

    /// The demand for a block's grammar, renewed every frame the block still
    /// waits on one: the pass clears it, so one raised where the parse happens
    /// is gone before a warmer is served.
    fn demand(&mut self, slot: usize, token: Option<&str>, path: &str, lines: &[String]) {
        if let Some(scope) = self.quotes[slot].deferred
            && !lines.is_empty()
            && self.demanded.insert(scope)
        {
            self.uncompiled.push(Uncompiled {
                token: token.map(str::to_owned),
                path: path.to_owned(),
                lines: lines.to_vec(),
            });
        }
    }

    /// Keeps a block's parse without asking for a line. A block behind the
    /// window costs the frame a lookup, a lock while it waits on a grammar, and
    /// one rebuild on the frame the grammar arrives; a rewrite of its text is
    /// seen when it is next drawn.
    fn hold(
        &mut self,
        id: &str,
        ordinal: usize,
        token: Option<&str>,
        path: &str,
        lines: &[String],
    ) {
        let found = self
            .quotes
            .iter()
            .position(|quote| quote.ordinal == ordinal && quote.id == id);
        let Some(at) = found.filter(|&at| !self.stale(at, token)) else {
            self.quoted_to(id, ordinal, token, path, lines, 0);
            return;
        };
        self.demand(at, token, path, lines);
        self.quotes[at].live = true;
    }

    fn quoted_to(
        &mut self,
        id: &str,
        ordinal: usize,
        token: Option<&str>,
        path: &str,
        lines: &[String],
        upto: usize,
    ) -> &[Vec<Span>] {
        let upto = upto.min(lines.len());
        let digest = digest_of(token, lines);
        let found = self
            .quotes
            .iter()
            .position(|quote| quote.ordinal == ordinal && quote.id == id);
        let hit = found.filter(|&at| self.quotes[at].digest == digest && !self.stale(at, token));

        let slot = match hit {
            Some(at) => at,
            None => {
                // Destructured for the reason `spans` is: the syntax set is read
                // while the quotes and the counters are written, and through
                // `&mut self` alone the borrow checker sees one whole thing.
                let Self {
                    syntaxes,
                    quotes,
                    stats,
                    attempted,
                    ..
                } = self;
                // A fence that names a language is the agent saying the block
                // is not the file's, so a name the dump does not hold draws
                // plain rather than falling through to the anchored path's
                // grammar, which would be wrong on every token in exactly the
                // case something told us it would be.
                let syntax = match token {
                    Some(token) => syntaxes.find_syntax_by_token(token),
                    None => syntax_for(syntaxes, path, None),
                };
                // A grammar nothing has compiled yet is left alone rather than
                // compiled here, which would cost 20.6ms of a 16ms frame on a
                // cold `sh`. The block draws plain now, goes out as a demand, and
                // arrives in colour on the frame after the warm: `Parse::Deferred`'s
                // rule without an entry's bookkeeping. A fence naming a language
                // of its own is why the demand carries more than the path, which
                // names a grammar the worktree may hold no file of.
                let deferred = syntax
                    .map(|syntax| syntax.scope)
                    .filter(|scope| !compiled(*scope, attempted.as_deref()));
                // One side, not two: a quoted block is one stream of text and
                // has no index side to keep apart from a working-tree one.
                let parse = syntax.filter(|_| deferred.is_none()).map(Side::new);
                if parse.is_some() {
                    stats.quoted += 1;
                }
                let built = Quote {
                    id: id.to_owned(),
                    ordinal,
                    digest,
                    live: false,
                    missed: false,
                    deferred,
                    parse,
                    lines: Vec::new(),
                };
                // Over the stale entry where there was one, so a note whose answer
                // the agent keeps rewriting does not walk down the vector.
                match found {
                    Some(at) => {
                        quotes[at] = built;
                        at
                    }
                    None => {
                        quotes.push(built);
                        quotes.len() - 1
                    }
                }
            }
        };

        // Filled forward to the last line the frame draws and no further, so the
        // frame a block arrives on costs a screenful of it.
        {
            let Self {
                syntaxes,
                table,
                quotes,
                stats,
                ..
            } = self;
            let quote = &mut quotes[slot];
            let mut buf = String::new();
            while quote.lines.len() < upto {
                let text = &lines[quote.lines.len()];
                let spans = match &mut quote.parse {
                    Some(side) => {
                        stats.lines += 1;
                        stats.quoted_lines += 1;
                        stats.bytes += text.len() as u64;
                        buf.clear();
                        buf.push_str(text);
                        buf.push('\n');
                        side.spans(&buf, text, syntaxes, table)
                    }
                    None => plain(text.len()),
                };
                quote.lines.push(spans);
            }
        }

        self.demand(slot, token, path, lines);

        self.quotes[slot].live = true;
        &self.quotes[slot].lines
    }

    /// Counters for what this highlighter has done.
    #[doc(hidden)]
    pub fn stats(&self) -> HighlightStats {
        self.stats
    }

    /// Hunks currently held between frames.
    #[doc(hidden)]
    pub fn tracked(&self) -> usize {
        self.entries.len() + self.retired.len()
    }
}

/// One frame's worth of highlighting, which sweeps the cache when it is dropped.
pub struct Pass<'h> {
    highlighter: &'h mut Highlighter,
}

impl Pass<'_> {
    /// Spans for display line `index` of `hunk`, which is hunk `ordinal` of
    /// `path`.
    /// # Panics
    ///
    /// If `index` is past the end of `hunk.lines`, the same way indexing a slice
    /// does.
    pub fn spans(
        &mut self,
        path: &str,
        ordinal: usize,
        hunk: &Hunk,
        index: usize,
        first_line: Option<&str>,
    ) -> &[Span] {
        self.highlighter
            .spans(path, ordinal, hunk, index, first_line)
    }

    /// Spans for each line of block `ordinal` quoted in note `id`'s answer,
    /// one `Vec` per line, covering that line's bytes exactly.
    ///
    /// The grammar is the one `token` names when the dump holds it, and `path`'s
    /// otherwise, so a block that says what language it is in is taken at its
    /// word and one that says nothing takes the anchored file's. Every line is
    /// plain where neither answers, and where the grammar is not compiled yet.
    ///
    /// Parsed on the frame the block's content first appears and kept until a
    /// frame stops asking for it, so an answer that nothing has rewritten costs
    /// a digest a frame rather than a parse.
    #[doc(hidden)]
    pub fn quoted(
        &mut self,
        id: &str,
        ordinal: usize,
        token: Option<&str>,
        path: &str,
        lines: &[String],
    ) -> &[Vec<Span>] {
        self.highlighter.quoted(id, ordinal, token, path, lines)
    }

    /// Keeps a block's parse between frames without asking for a line, and its
    /// demand for a grammar standing. A rewrite is seen when the block is drawn.
    pub fn hold(
        &mut self,
        id: &str,
        ordinal: usize,
        token: Option<&str>,
        path: &str,
        lines: &[String],
    ) {
        self.highlighter.hold(id, ordinal, token, path, lines);
    }

    /// [`Self::quoted`] as far as line `upto` and no further, so a frame parses
    /// the lines it draws. What comes back covers at least those.
    pub fn quoted_to(
        &mut self,
        id: &str,
        ordinal: usize,
        token: Option<&str>,
        path: &str,
        lines: &[String],
        upto: usize,
    ) -> &[Vec<Span>] {
        self.highlighter
            .quoted_to(id, ordinal, token, path, lines, upto)
    }

    /// Counters for what the highlighter has done, mid-pass.
    #[cfg(test)]
    pub(crate) fn stats(&self) -> HighlightStats {
        self.highlighter.stats()
    }
}

impl Drop for Pass<'_> {
    fn drop(&mut self) {
        self.highlighter.sweep();
    }
}

impl Default for Highlighter {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for Highlighter {
    /// Hand written because the bundled grammars are a couple of hundred
    /// syntaxes of compiled regex, and a derived `Debug` would put all of them
    /// in whatever this is nested inside.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Highlighter")
            .field("tracked", &self.entries.len())
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

/// One path's turn at the warmer, which marks its grammar as attempted however
/// that turn ends.
struct Attempt<'a> {
    attempted: Option<&'a Mutex<HashSet<Scope>>>,
    /// `None` while no grammar has a name yet, which is an extensionless path before
    /// its first line has been read.
    scope: Option<Scope>,
}

impl<'a> Attempt<'a> {
    fn new(attempted: Option<&'a Mutex<HashSet<Scope>>>, scope: Option<Scope>) -> Self {
        Self { attempted, scope }
    }

    /// Name the grammar this turn is really about, once the file's first line
    /// has settled it.
    fn retarget(&mut self, scope: Scope) {
        self.scope = Some(scope);
    }
}

impl Drop for Attempt<'_> {
    fn drop(&mut self) {
        if let (Some(attempted), Some(scope)) = (self.attempted, self.scope) {
            attempted
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert(scope);
        }
    }
}

/// Files to warm from the repository's own population: the grammars it leads
/// with, merged across every extension that spells them.
fn leading_paths(syntaxes: &SyntaxSet, root: &Path) -> Vec<String> {
    let mut merged: Vec<(Scope, usize, Vec<String>)> = Vec::new();
    for indexed in crate::worktree::indexed_extensions(root, WARM_PER_GRAMMAR) {
        let probe = format!("a.{}", indexed.extension);
        let Some(syntax) = syntax_for(syntaxes, &probe, None) else {
            continue;
        };
        match merged.iter_mut().find(|(scope, ..)| *scope == syntax.scope) {
            Some((_, files, paths)) => {
                *files += indexed.files;
                let room = WARM_PER_GRAMMAR.saturating_sub(paths.len());
                paths.extend(indexed.paths.into_iter().take(room));
            }
            None => merged.push((syntax.scope, indexed.files, indexed.paths)),
        }
    }
    merged.sort_by_key(|left| std::cmp::Reverse(left.1));
    merged
        .into_iter()
        .take(WARM_LEADING)
        .flat_map(|(_, _, paths)| paths)
        .collect()
}

/// What a warm calls when it ends, so a caller blocked on something else can
/// find out.
pub type Warmed = Box<dyn FnOnce() + Send + 'static>;

/// Whether the warmer has run over `scope`, so a parse under it will not pay
/// the compile cliff.
fn compiled(scope: Scope, attempted: Option<&Mutex<HashSet<Scope>>>) -> bool {
    match attempted {
        None => true,
        Some(attempted) => attempted
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains(&scope),
    }
}

/// One `Plain` span covering `len` bytes, or none at all for an empty line.
fn plain(len: usize) -> Vec<Span> {
    if len == 0 {
        Vec::new()
    } else {
        vec![Span {
            len,
            class: Class::Plain,
        }]
    }
}

/// Paths [`Highlighter::warm_ahead`] will consider, at most.
pub const WARM_FILES: usize = 64;

/// Files [`Highlighter::warm_ahead`] will parse per grammar.
#[doc(hidden)]
pub const WARM_PER_GRAMMAR: usize = 3;

/// Files [`Highlighter::warm_ahead`] will parse in total, whatever the mix.
#[doc(hidden)]
pub const WARM_TOTAL: usize = 12;

/// Bytes of each file [`Highlighter::warm_ahead`] will read and parse, at most.
#[doc(hidden)]
pub const WARM_BYTES: usize = 64 * 1024;

/// Grammars [`Highlighter::warm_repository`] will compile from the repository's
/// own population, whatever else it holds.
#[doc(hidden)]
pub const WARM_LEADING: usize = 3;

/// What one [`Highlighter::warm_ahead`] run did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WarmReport {
    /// Files parsed, and so grammars actually compiled against.
    #[doc(hidden)]
    pub warmed: usize,
    /// Files opened and read, which the per-grammar cap is meant to keep near
    /// `warmed` rather than near the changed set.
    #[doc(hidden)]
    pub read: usize,
}

/// Compile the patterns `text` reaches under `path`'s grammar, so a later frame
/// drawing that content does not.
///
/// A free function over `&SyntaxSet` rather than a method, because the caller is on
/// another thread and the compiled patterns land in the set both of them share.
///
/// There is no such thing as a warm grammar: `fancy_regex` compiles per *pattern*,
/// so warming on one file leaves a different file of the same language still
/// paying. This records nothing and claims nothing, and callers must not build a
/// `warmed: HashSet<Grammar>` on top of it — that would report a grammar warm and
/// let the next file pay tens of milliseconds against I9's 16ms.
/// [`Highlighter::attempted`] is the record, it says only that this function has
/// been over a file of that grammar, and the frame path acts on its absence rather
/// than on its presence.
///
/// A path with no grammar is a no-op. Crate-private, which is what keeps `syntect`
/// out of `vigia`'s vocabulary (spec §6); [`Highlighter::warm_ahead`] is the
/// way in.
fn warm(syntaxes: &SyntaxSet, path: &str, text: &str) {
    // The text is in hand, so resolution here sees the same first line the frame path
    // will.
    let Some(syntax) = syntax_for(syntaxes, path, text.lines().next()) else {
        return;
    };
    let mut state = ParseState::new(syntax);
    // `split_inclusive` keeps the trailing newline each line was stored with,
    // which is what the newlines-variant grammars expect; splitting it off
    // would parse every line as though the file ended there.
    for line in text.split_inclusive('\n') {
        // A grammar that fails on a line stops the warm rather than the process.
        // Nothing downstream depends on this having finished, by construction.
        if state.parse_line(line, syntaxes).is_err() {
            return;
        }
    }
}

/// Extensions whose grammar is chosen by a written rule rather than by
/// registration accident, because more than one grammar in the dump claims
/// them. Spec §6 carries the reasons row by row; the short form:
const AMBIGUOUS: [(&str, &str); 5] = [
    ("h", "Objective-C"),
    ("m", "Objective-C"),
    ("v", "V"),
    ("sass", "Sass"),
    ("jsx", "TypeScriptReact"),
];

/// Formats whose own grammar this stack cannot carry, resolved to the nearest
/// grammar in the dump rather than to nothing. Spec §6 records each gap
/// with its reason; the short form:
const CONTENT_SENSITIVE: [&str; 1] = ["ts"];

/// Whether `path`'s grammar depends on its content. See [`CONTENT_SENSITIVE`].
fn content_sensitive(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            CONTENT_SENSITIVE
                .iter()
                .any(|candidate| ext.eq_ignore_ascii_case(candidate))
        })
}

const NEAREST: [(&str, &str); 5] = [
    ("astro", "HTML"),
    ("bicep", "JavaScript"),
    ("mdx", "Markdown"),
    ("mojo", "Python"),
    ("🔥", "Python"),
];

/// The grammar for `path`, by spec §6's five steps: the ambiguity rules,
/// the whole file name (with a leading-dot retry), the extension, the
/// nearest-grammar approximations of [`NEAREST`], and the file's first line.
fn syntax_for<'s>(
    syntaxes: &'s SyntaxSet,
    path: &str,
    first_line: Option<&str>,
) -> Option<&'s SyntaxReference> {
    let path = Path::new(path);
    let ext = path.extension().and_then(|ext| ext.to_str());

    if let Some(ext) = ext {
        // The one content-aware ambiguity: a `.ts` whose first line is an XML
        // declaration is a Qt translation file, and TypeScript-colouring an
        // XML document is wrong on every token.
        if CONTENT_SENSITIVE
            .iter()
            .any(|candidate| ext.eq_ignore_ascii_case(candidate))
            && first_line.is_some_and(|line| {
                // A BOM survives `trim_start` (U+FEFF is not whitespace), and
                // a BOM'd Qt file is still a Qt file.
                line.trim_start_matches('\u{feff}')
                    .trim_start()
                    .starts_with("<?xml")
            })
            && let Some(syntax) = syntaxes.find_syntax_by_extension("xml")
        {
            return Some(syntax);
        }
        if let Some(syntax) = ruled(syntaxes, ext, &AMBIGUOUS) {
            return Some(syntax);
        }
    }

    if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
        if let Some(syntax) = syntaxes.find_syntax_by_extension(name) {
            return Some(syntax);
        }
        if let Some(bare) = name.strip_prefix('.')
            && let Some(syntax) = syntaxes.find_syntax_by_extension(bare)
        {
            return Some(syntax);
        }
    }

    if let Some(syntax) = ext.and_then(|ext| syntaxes.find_syntax_by_extension(ext)) {
        return Some(syntax);
    }

    if let Some(ext) = ext
        && let Some(syntax) = ruled(syntaxes, ext, &NEAREST)
    {
        return Some(syntax);
    }

    first_line.and_then(|line| syntaxes.find_syntax_by_first_line(line))
}

/// The grammar a rule table names for `ext`, when the dump holds it.
fn ruled<'s>(
    syntaxes: &'s SyntaxSet,
    ext: &str,
    table: &[(&str, &str)],
) -> Option<&'s SyntaxReference> {
    // Case-insensitive, because syntect's own extension lookup is: a rule
    // that `FOO.H` slips past case-sensitively would hand exactly the files
    // the table exists for back to registration accident.
    table
        .iter()
        .find(|(candidate, _)| ext.eq_ignore_ascii_case(candidate))
        .and_then(|(_, grammar)| syntaxes.find_syntax_by_name(grammar))
}

/// A hunk's content, hashed whole and at every stride boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Content {
    /// Digest of the whole hunk, which is what decides reuse. A hash rather
    /// than a counter, because inside the settle margin the frame path
    /// re-diffs a file nobody touched on every frame, and a counter would
    /// re-highlight it.
    digest: u64,
    /// Digest of the first `(i + 1) * CHECKPOINT_STRIDE` lines, deepest last.
    marks: Vec<u64>,
}

/// A digest of one line, which tells whether a line an edit moved is the same.
fn print_of(kind: LineKind, text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    (kind as u8).hash(&mut hasher);
    text.hash(&mut hasher);
    hasher.finish()
}

/// Content digest of a quoted block, the grammar it named included: a fence that
/// changes language over the same lines is a different block.
fn digest_of(token: Option<&str>, lines: &[String]) -> u64 {
    let mut hasher = DefaultHasher::new();
    token.hash(&mut hasher);
    lines.hash(&mut hasher);
    hasher.finish()
}

/// What a hunk holds, from the digest it carries where it has one.
fn content_of(hunk: &Hunk) -> Cow<'_, Content> {
    match &hunk.digested.0 {
        Some(taken) => Cow::Borrowed(taken),
        None => Cow::Owned(hashed(hunk)),
    }
}

/// Hash a hunk, keeping the running value at every stride boundary.
pub(crate) fn hashed(hunk: &Hunk) -> Content {
    let mut hasher = DefaultHasher::new();
    let mut marks = Vec::with_capacity(hunk.lines.len() / CHECKPOINT_STRIDE);
    for (at, line) in hunk.lines.iter().enumerate() {
        (line.kind as u8).hash(&mut hasher);
        line.text.hash(&mut hasher);
        if (at + 1) % CHECKPOINT_STRIDE == 0 {
            marks.push(hasher.clone().finish());
        }
    }
    Content {
        digest: hasher.finish(),
        marks,
    }
}

/// Append `len` bytes of `class`, merging into the run before it when they
/// agree.
fn push(spans: &mut Vec<Span>, len: usize, class: Class) {
    if len == 0 {
        return;
    }
    match spans.last_mut() {
        Some(last) if last.class == class => last.len += len,
        _ => spans.push(Span { len, class }),
    }
}

/// What the innermost scope on `stack` means.
fn classify(stack: &ScopeStack, table: &[(Scope, Class)]) -> Class {
    for scope in stack.as_slice().iter().rev() {
        for (prefix, class) in table {
            if prefix.is_prefix_of(*scope) {
                return *class;
            }
        }
    }
    Class::Plain
}

#[cfg(test)]
mod tests {
    //! The parts that are pure, tested as the pure things they are.

    use super::*;

    fn line(kind: LineKind, text: &str) -> Line {
        Line {
            kind,
            text: text.to_owned(),
            emph: Vec::new(),
        }
    }

    fn hunk(lines: Vec<Line>) -> Hunk {
        Hunk {
            old_start: 1,
            old_lines: lines.len() as u32,
            new_start: 1,
            new_lines: lines.len() as u32,
            lines,
            digested: Default::default(),
        }
    }

    /// Every span of every line, for a whole hunk of one file.
    fn spans_for(path: &str, hunk: &Hunk) -> Vec<Vec<Span>> {
        let mut highlighter = Highlighter::eager();
        let mut pass = highlighter.pass();
        (0..hunk.lines.len())
            .map(|i| pass.spans(path, 0, hunk, i, None).to_vec())
            .collect()
    }

    /// The class of the run covering byte `at`.
    fn class_at(spans: &[Span], at: usize) -> Class {
        let mut start = 0;
        for span in spans {
            if at < start + span.len {
                return span.class;
            }
            start += span.len;
        }
        panic!("byte {at} is past the end of {spans:?}");
    }

    /// The whole contract [`Span`] documents, over content chosen to exercise
    /// every class the table can produce.
    #[test]
    fn spans_cover_a_line_exactly_and_never_reach_the_newline() {
        let texts = [
            "pub fn compute(path: String) -> u32 { 42 }",
            "    // an ordinary comment",
            "let s = \"a string\"; // and a trailing comment",
            "",
            "        ",
            "let n = 0xdead_beef;",
        ];
        let source = hunk(texts.iter().map(|t| line(LineKind::Added, t)).collect());

        for (spans, text) in spans_for("src/lib.rs", &source).iter().zip(texts) {
            let covered: usize = spans.iter().map(|span| span.len).sum();
            assert_eq!(
                covered,
                text.len(),
                "spans for {text:?} cover {covered} bytes of {}",
                text.len()
            );
            assert!(
                spans.iter().all(|span| span.len > 0),
                "a zero-length span in {spans:?} for {text:?}"
            );
        }
    }

    /// The table's order, which is the whole of its correctness.
    #[test]
    fn the_scope_table_resolves_the_pairs_that_shadow_each_other() {
        let highlighter = Highlighter::eager();
        let class_of = |scope: &str| {
            let mut stack = ScopeStack::new();
            stack.push(Scope::new("source.rust").expect("scope"));
            stack.push(Scope::new(scope).expect("scope"));
            classify(&stack, &highlighter.table)
        };

        // `fn` is scoped as a storage *type* and has to read as a keyword, while
        // `u32` is a storage type and has to read as one.
        assert_eq!(class_of("storage.type.function.rust"), Class::Keyword);
        assert_eq!(class_of("storage.type.rust"), Class::Type);
        // A numeric literal is a constant, so the specific row has to win.
        assert_eq!(
            class_of("constant.numeric.integer.decimal.rust"),
            Class::Number
        );
        assert_eq!(class_of("constant.language.rust"), Class::Constant);
        // A function's name is an entity name, so again the specific row first.
        assert_eq!(class_of("entity.name.function.rust"), Class::Function);
        assert_eq!(class_of("entity.name.struct.rust"), Class::Type);
        // `self` is a variable in the grammar and a keyword to a reader.
        assert_eq!(class_of("variable.language.rust"), Class::Keyword);
        assert_eq!(class_of("variable.parameter.rust"), Class::Variable);

        assert_eq!(class_of("storage.modifier.rust"), Class::Keyword);
        assert_eq!(class_of("comment.block.rust"), Class::Comment);
        assert_eq!(class_of("string.quoted.double.rust"), Class::String);
        // Nothing claims punctuation, and nothing should: a screen where every
        // brace is coloured is a screen with no emphasis left to spend.
        assert_eq!(
            class_of("punctuation.section.block.begin.rust"),
            Class::Plain
        );
        assert_eq!(class_of("meta.function.parameters.rust"), Class::Plain);
    }

    /// The scopes above, reached through a real parse rather than pushed by
    /// hand, because a table that is right about strings nothing produces is
    /// right about nothing.
    #[test]
    fn a_parsed_line_gets_the_classes_a_reader_expects() {
        let text = "pub fn compute(n: u32) -> u32 { 7 }";
        let source = hunk(vec![line(LineKind::Context, text)]);
        let spans = &spans_for("src/lib.rs", &source)[0];

        let at = |needle: &str| text.find(needle).expect("in the fixture");
        assert_eq!(class_at(spans, at("pub")), Class::Keyword);
        assert_eq!(class_at(spans, at("fn")), Class::Keyword);
        assert_eq!(class_at(spans, at("compute")), Class::Function);
        assert_eq!(class_at(spans, at("u32")), Class::Type);
        assert_eq!(class_at(spans, at("7")), Class::Number);
        assert_eq!(class_at(spans, at("{")), Class::Plain);
    }

    /// The markup rows, through a real Markdown parse rather than pushed stacks,
    /// because Markdown drew at 4.5% while being a covered language and nothing could
    /// see it .
    #[test]
    fn markdown_reaches_the_markup_classes() {
        let texts = [
            "# A heading",
            "Some **bold** text and `a code span` here.",
            "[a link](https://example.com) closes it.",
        ];
        let source = hunk(texts.iter().map(|t| line(LineKind::Added, t)).collect());
        let spans = spans_for("README.md", &source);

        assert_eq!(
            class_at(&spans[0], texts[0].find('A').unwrap()),
            Class::Function
        );
        assert_eq!(
            class_at(&spans[1], texts[1].find("bold").unwrap()),
            Class::Keyword
        );
        assert_eq!(
            class_at(&spans[1], texts[1].find("code").unwrap()),
            Class::String
        );
        assert_eq!(
            class_at(&spans[2], texts[2].find("a link").unwrap()),
            Class::Constant
        );
        assert_eq!(
            class_at(&spans[2], texts[2].find("https").unwrap()),
            Class::Constant
        );
        // And a bullet's text must stay plain: `markup.list` is a meta scope
        // over the whole item, which is why it has no row.
        let list = hunk(vec![line(LineKind::Added, "- plain list text")]);
        let list_spans = spans_for("README.md", &list);
        assert_eq!(class_at(&list_spans[0], "- plain ".len()), Class::Plain);
    }

    /// The attribute row, through real HTML and CSS parses: both were plain before ,
    /// and both reach JSX, Vue and Svelte the moment their grammars resolve.
    #[test]
    fn an_attribute_name_is_no_longer_plain() {
        let source = hunk(vec![line(LineKind::Added, "<a href=\"x\">t</a>")]);
        let spans = spans_for("index.html", &source);
        assert_eq!(class_at(&spans[0], "<a ".len()), Class::Variable);
    }

    /// Merging, which is what keeps a line of ordinary code from becoming a span
    /// per token.
    #[test]
    fn adjacent_runs_of_one_class_become_one_span() {
        let source = hunk(vec![line(LineKind::Added, "// one two three four five")]);
        let spans = &spans_for("src/lib.rs", &source)[0];
        assert_eq!(
            spans,
            &[Span {
                len: "// one two three four five".len(),
                class: Class::Comment,
            }],
            "a comment came back as {} spans",
            spans.len()
        );
    }

    /// A file type nothing recognises, which spec §11.1 rules is ordinary.
    #[test]
    fn an_unrecognised_file_type_is_one_plain_span_and_parses_nothing() {
        let source = hunk(vec![line(LineKind::Added, "fn this is not any language")]);
        let mut highlighter = Highlighter::eager();
        let spans = highlighter
            .pass()
            .spans("a/b.zzzznope", 0, &source, 0, None)
            .to_vec();

        assert_eq!(
            spans,
            vec![Span {
                len: "fn this is not any language".len(),
                class: Class::Plain,
            }]
        );
        assert_eq!(
            highlighter.stats().lines,
            0,
            "an unrecognised file type still went through the parser"
        );
        assert_eq!(highlighter.stats().bytes, 0);
    }

    /// A file with no extension at all, which is why the lookup has two steps.
    #[test]
    fn a_file_named_rather_than_extended_still_finds_its_grammar() {
        let syntaxes = &Highlighter::eager().syntaxes;
        assert!(syntax_for(syntaxes, "src/lib.rs", None).is_some());
        assert!(syntax_for(syntaxes, "Makefile", None).is_some());
        assert!(syntax_for(syntaxes, "deep/nested/Makefile", None).is_some());
        assert!(syntax_for(syntaxes, "src/no-such-thing.zzzznope", None).is_none());
    }

    /// The grammar `path` resolves to, by name, or what it failed on.
    fn grammar_of(path: &str, first_line: Option<&str>) -> String {
        let highlighter = Highlighter::eager();
        syntax_for(&highlighter.syntaxes, path, first_line)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "<none>".to_owned())
    }

    /// §6's ambiguity table, row by row. Each of these had two grammars (or a
    /// wrong one) claiming the extension, and each answer here is the written
    /// rule rather than whichever grammar happened to register first.
    #[test]
    fn an_ambiguous_extension_resolves_by_rule_not_registration_order() {
        assert_eq!(grammar_of("include/thing.h", None), "Objective-C");
        assert_eq!(grammar_of("Sources/AppDelegate.m", None), "Objective-C");
        // `.sass` resolved to Ruby Haml for two phases; unresolved would beat
        // that, and Sass is in the dump, so the rule finds the real grammar.
        assert_eq!(grammar_of("styles/site.sass", None), "Sass");
        // TSX is a superset of JSX, and the Babel grammar is fancy-excluded.
        assert_eq!(grammar_of("src/App.jsx", None), "TypeScriptReact");
        // An ordinary TypeScript file is TypeScript...
        assert_eq!(grammar_of("src/main.ts", None), "TypeScript");
        // ...and a Qt translation file is an XML document whose extension
        // lies; the first line is what tells them apart.
        assert_eq!(
            grammar_of(
                "i18n/app_de.ts",
                Some("<?xml version=\"1.0\" encoding=\"utf-8\"?>")
            ),
            "XML"
        );
        // A BOM survives trim_start (U+FEFF is not whitespace) and must not
        // defeat the sniff.
        assert_eq!(
            grammar_of("i18n/app_de.ts", Some("\u{feff}<?xml version=\"1.0\"?>")),
            "XML"
        );
    }

    /// The rules are case-insensitive, because syntect's own extension lookup
    /// is: a `FOO.H` that slipped past the table case-sensitively would
    /// resolve by registration accident, which is the exact failure the table
    /// exists to end.
    #[test]
    fn an_uppercase_extension_resolves_by_the_same_rule() {
        assert_eq!(grammar_of("INCLUDE/THING.H", None), "Objective-C");
        assert_eq!(grammar_of("DOCS/POST.MDX", None), "Markdown");
        assert_eq!(
            grammar_of("APP_DE.TS", Some("<?xml version=\"1.0\"?>")),
            "XML"
        );
    }

    /// Step three's leading-dot retry and step four's first-line fallback,
    /// which are what give dotfiles and extensionless scripts a language.
    #[test]
    fn dotfiles_and_shebang_scripts_resolve() {
        assert_eq!(grammar_of(".gitignore", None), "Git Ignore");
        assert_eq!(grammar_of("Dockerfile", None), "Dockerfile");
        assert_eq!(grammar_of("cmake/CMakeLists.txt", None), "CMake");
        assert_eq!(grammar_of("go.mod", None), "Gomod");
        // No extension, no known name: the shebang is all there is.
        assert_eq!(
            grammar_of("scripts/deploy", Some("#!/usr/bin/env bash")),
            "Bourne Again Shell (bash)"
        );
        // And without a first line the same path stays plain, which §11.1
        // rules is ordinary rather than an error.
        assert_eq!(grammar_of("scripts/deploy", None), "<none>");
    }

    /// The nearest-grammar approximations: formats whose own grammar this
    /// stack cannot carry, each resolved to the grammar its upstream builds on
    /// (or the language it is a superset of) rather than to nothing. §6
    /// records the gaps.
    #[test]
    fn a_gap_format_resolves_to_its_nearest_grammar() {
        assert_eq!(grammar_of("src/pages/index.astro", None), "HTML");
        assert_eq!(grammar_of("infra/main.bicep", None), "JavaScript");
        assert_eq!(grammar_of("docs/post.mdx", None), "Markdown");
        assert_eq!(grammar_of("kernels/matmul.mojo", None), "Python");
        assert_eq!(grammar_of("kernels/matmul.🔥", None), "Python");
        // And the ruled formats that DO have their own grammar now: the
        // survey's headline plus the whole vendored tail.
        assert_eq!(grammar_of("cli/main.v", None), "V");
        assert_eq!(grammar_of("src/app.gleam", None), "Gleam");
        assert_eq!(grammar_of("deploy.ps1", None), "PowerShell");
    }

    /// Why the two sides are parsed apart.
    #[test]
    fn a_removal_does_not_leak_its_state_into_the_lines_after_it() {
        let source = hunk(vec![
            line(LineKind::Removed, "let s = \"before"),
            line(LineKind::Added, "let s = \"after"),
            line(LineKind::Added, "still inside the string\";"),
        ]);
        let spans = spans_for("src/lib.rs", &source);

        assert_eq!(
            class_at(&spans[2], 0),
            Class::String,
            "the line after an unterminated addition is not in the string, so \
             the removal's quote closed it"
        );
    }

    /// The other half of the same claim: context reaches both sides, so a
    /// removal is coloured by what came before it on its own side.
    #[test]
    fn a_removal_sees_the_context_above_it() {
        let source = hunk(vec![
            line(LineKind::Context, "/* a block comment opens here"),
            line(LineKind::Removed, "and this removal is inside it"),
            line(LineKind::Added, "and so is this addition"),
        ]);
        let spans = spans_for("src/lib.rs", &source);

        assert_eq!(class_at(&spans[1], 0), Class::Comment);
        assert_eq!(class_at(&spans[2], 0), Class::Comment);
    }

    /// The digest is what "the same hunk" means, so it has to see a kind change
    /// that leaves the text alone.
    #[test]
    fn the_digest_separates_hunks_that_differ_only_in_kind() {
        let text = "let value = 1;";
        let removed = hunk(vec![line(LineKind::Removed, text)]);
        let added = hunk(vec![line(LineKind::Added, text)]);
        let context = hunk(vec![line(LineKind::Context, text)]);

        assert_ne!(content_of(&removed).digest, content_of(&added).digest);
        assert_ne!(content_of(&added).digest, content_of(&context).digest);
        assert_eq!(
            content_of(&added).digest,
            content_of(&hunk(vec![line(LineKind::Added, text)])).digest
        );
    }

    /// Line numbers are not part of it, which is what lets a hunk that only
    /// moved keep its colours.
    #[test]
    fn the_digest_ignores_where_a_hunk_sits_in_the_file() {
        let lines = vec![line(LineKind::Added, "let value = 1;")];
        let here = hunk(lines.clone());
        let moved = Hunk {
            old_start: 900,
            new_start: 901,
            ..hunk(lines)
        };
        assert_eq!(content_of(&here).digest, content_of(&moved).digest);
    }

    #[test]
    fn carried_digest_is_used() {
        let mut taken = hunk(vec![line(LineKind::Added, "let value = 1;"); 100]);
        let fresh = hashed(&taken);
        taken.digest();
        assert_eq!(*content_of(&taken), fresh);
        // The lines move and the digest does not, so nothing hashed them again.
        taken.lines.clear();
        assert_eq!(*content_of(&taken), fresh);
    }

    /// Lines of every kind, with a comment and a string that run over many of
    /// them, so a parse that starts in the wrong place shows.
    fn long_hunk(lines: usize) -> Hunk {
        hunk(
            (0..lines)
                .map(|n| {
                    let kind = match n % 11 {
                        3 => LineKind::Removed,
                        5 => LineKind::Context,
                        _ => LineKind::Added,
                    };
                    match n % 700 {
                        50 => line(LineKind::Context, "/* a comment that goes on"),
                        90 => line(LineKind::Context, "until here */ let shut = 1;"),
                        _ => line(kind, &format!("    let v{n} = compute({n}, \"t\");")),
                    }
                })
                .collect(),
        )
    }

    /// A highlighter that hands off, with Rust's grammar compiled.
    fn handing() -> Highlighter {
        let highlighter = Highlighter::new();
        let rust = syntax_for(&highlighter.syntaxes, "a.rs", None).expect("the Rust grammar");
        let attempted = highlighter.attempted.as_ref().expect("a warmer's record");
        attempted.lock().expect("the record").insert(rust.scope);
        highlighter
    }

    fn drawn(
        highlighter: &mut Highlighter,
        hunk: &Hunk,
        rows: std::ops::Range<usize>,
    ) -> Vec<Vec<Span>> {
        let mut pass = highlighter.pass();
        rows.map(|at| pass.spans("a.rs", 0, hunk, at, None).to_vec())
            .collect()
    }

    /// Run what the last pass left owed, and wait for it. False with nothing owed.
    fn run_owed(highlighter: &mut Highlighter) -> bool {
        let (tx, rx) = std::sync::mpsc::channel();
        highlighter.parse_ahead(Box::new(move || tx.send(()).expect("the test waits")));
        rx.recv().is_ok()
    }

    /// Draw `rows` and run what they owe until they owe nothing: every screen on
    /// the way.
    fn settled(
        highlighter: &mut Highlighter,
        hunk: &Hunk,
        rows: std::ops::Range<usize>,
    ) -> Vec<Vec<Vec<Span>>> {
        let mut screens = vec![drawn(highlighter, hunk, rows.clone())];
        while run_owed(highlighter) {
            screens.push(drawn(highlighter, hunk, rows.clone()));
        }
        screens
    }

    fn all_plain(hunk: &Hunk, rows: std::ops::Range<usize>) -> Vec<Vec<Span>> {
        rows.map(|at| plain(hunk.lines[at].text.len())).collect()
    }

    #[test]
    fn far_rows_follow() {
        let source = long_hunk(6_000);
        let rows = 5_000..5_060;
        let right = drawn(&mut Highlighter::eager(), &source, rows.clone());
        let mut highlighter = handing();

        let first = drawn(&mut highlighter, &source, rows.clone());
        assert_eq!(first, all_plain(&source, rows.clone()), "the first screen");
        assert_eq!(highlighter.stats().lines, 0, "the paint parsed lines");

        let screens = settled(&mut highlighter, &source, rows.clone());
        assert_eq!(screens.last(), Some(&right), "the colours that landed");
        for screen in &screens[..screens.len() - 1] {
            assert_eq!(screen, &first, "a screen on the way changed");
        }
        assert!(
            highlighter.stats().lines <= (rows.end + RUN_PAST) as u64,
            "lines were parsed twice or past the screen: {}",
            highlighter.stats().lines
        );
    }

    #[test]
    fn near_rows_same_frame() {
        let source = long_hunk(200);
        let right = drawn(&mut Highlighter::eager(), &source, 0..200);
        let mut highlighter = handing();
        assert_eq!(
            drawn(&mut highlighter, &source, PAINTED_GAP..60),
            right[PAINTED_GAP..60],
            "a row with a stride above it waited"
        );
        assert_eq!(
            drawn(&mut highlighter, &source, 60 + PAINTED_GAP + 1..100),
            all_plain(&source, 60 + PAINTED_GAP + 1..100),
            "a row with more than a stride above it was parsed on the paint"
        );
    }

    #[test]
    fn jumps_do_not_queue() {
        let source = long_hunk(20_000);
        let mut highlighter = handing();
        drawn(&mut highlighter, &source, 19_000..19_040);
        assert!(run_owed(&mut highlighter), "a jump asks for a run");
        // Before that run is taken, the reader goes elsewhere twice.
        let mut pass = highlighter.pass();
        pass.spans("b.rs", 0, &source, 9_000, None);
        drop(pass);
        drawn(&mut highlighter, &source, 0..40);
        assert!(
            !run_owed(&mut highlighter),
            "a run for a screen left behind"
        );
        assert!(
            highlighter.stats().lines <= RUN_LINES as u64 + 40,
            "{} lines for one run and one screen",
            highlighter.stats().lines
        );
    }

    #[test]
    fn left_hunk_still_lands() {
        let source = long_hunk(9_000);
        let mut highlighter = handing();
        drawn(&mut highlighter, &source, 8_000..8_040);
        assert!(run_owed(&mut highlighter));
        // Its hunk has left the screen when the run is taken.
        let other = hunk(vec![line(LineKind::Added, "let other = 1;")]);
        highlighter.retired.extend(highlighter.entries.drain(..));
        highlighter.pass().spans("b.rs", 0, &other, 0, None);
        drawn(&mut highlighter, &source, 8_000..8_040);
        let owed = highlighter.owed.take().expect("more of the jump is owed");
        assert!(owed.from > 0, "what the run parsed was lost");
    }

    #[test]
    fn renumbered_hunk_keeps_colours() {
        let (mine, next) = (long_hunk(2_000), long_hunk(1_990));
        let mut highlighter = handing();
        let rows = 1_500..1_540;
        let before = settled(&mut highlighter, &mine, rows.clone())
            .pop()
            .expect("a screen");
        highlighter.pass().spans("a.rs", 1, &next, 0, None);
        let lines = highlighter.stats().lines;

        // A hunk made above both moves each one down by one.
        for number in [1, 0, 2] {
            let mut pass = highlighter.pass();
            let screen: Vec<_> = rows
                .clone()
                .map(|at| pass.spans("a.rs", number, &mine, at, None).to_vec())
                .collect();
            assert_eq!(screen, before, "hunk {number}");
            assert_eq!(pass.stats().lines, lines, "hunk {number} was parsed again");
            drop(pass);
            assert_eq!(highlighter.tracked(), 2, "a hunk was held twice");
        }
    }

    #[test]
    fn edit_above_keeps_colours() {
        let source = long_hunk(6_000);
        let mut highlighter = handing();
        let rows = 5_000..5_060;
        let before = settled(&mut highlighter, &source, rows.clone())
            .pop()
            .expect("a screen");

        // One line in and one out in turn, faster than the parse can follow.
        let mut edited = source.clone();
        for round in 0..3 {
            let text = format!("let added_{round} = 1;");
            edited.lines.insert(5 + round, line(LineKind::Added, &text));
            let moved = rows.start + round + 1..rows.end + round + 1;
            assert_eq!(
                drawn(&mut highlighter, &edited, moved),
                before,
                "round {round}: rows an edit moved lost their colours"
            );
            // The parse gets part of the way back before the next edit.
            assert!(run_owed(&mut highlighter), "round {round}: nothing owed");
        }
        let moved = rows.start + 3..rows.end + 3;
        let screens = settled(&mut highlighter, &edited, moved.clone());
        assert!(screens.iter().all(|screen| screen == &before), "a flicker");

        // An edit that changes what the rows are: the old colours, then the new.
        edited.lines[2].text = "/* never shut".to_owned();
        for shut in edited
            .lines
            .iter_mut()
            .filter(|line| line.text.contains("*/"))
        {
            shut.text = "until nowhere".to_owned();
        }
        let right = drawn(&mut Highlighter::eager(), &edited, moved.clone());
        assert_ne!(right, before, "the fixture changes the colours");
        let screens = settled(&mut highlighter, &edited, moved);
        assert_eq!(screens.last(), Some(&right));
        assert!(
            screens[..screens.len() - 1]
                .iter()
                .all(|screen| screen == &before),
            "a screen that was neither"
        );
    }

    #[test]
    fn overtaken_run_is_dropped() {
        let source = long_hunk(3_000);
        let mut highlighter = handing();
        drawn(&mut highlighter, &source, 900..940);
        let piece = highlighter.owed.take().expect("a jump owes a run");
        let mut edited = source.clone();
        edited.lines[400].text = "/* opened since".to_owned();
        let right = drawn(&mut Highlighter::eager(), &edited, 900..940);
        // The edit is drawn first, so the run comes back to another version.
        drawn(&mut highlighter, &edited, 900..940);
        // Past the edit, on however slow a machine: a run cut short before it still fits.
        let run = piece.parse(&highlighter.syntaxes, &highlighter.table, Duration::MAX);
        highlighter.entries[0].land(run);
        assert!(
            highlighter.entries[0].lines.is_empty(),
            "the old run landed"
        );
        let screens = settled(&mut highlighter, &edited, 900..940);
        assert_eq!(
            screens.last(),
            Some(&right),
            "the old version's colours stood"
        );
    }

    #[test]
    fn run_meets_scroll() {
        let source = long_hunk(3_000);
        let right = drawn(&mut Highlighter::eager(), &source, 0..3_000);
        // The reader scrolls on from the top while the run for a jump is out.
        for reached in [1, 31, 32, 33, 64, 200] {
            let mut highlighter = handing();
            drawn(&mut highlighter, &source, 0..reached);
            drawn(&mut highlighter, &source, 1_500..1_540);
            let piece = highlighter.owed.take().expect("a jump owes a run");
            assert_eq!(piece.from, reached);
            for on in reached..reached + 100 {
                drawn(&mut highlighter, &source, on..on + 20);
            }
            let run = piece.parse(&highlighter.syntaxes, &highlighter.table, RUN_FOR);
            let entry = &mut highlighter.entries[0];
            entry.land(run);
            assert_eq!(
                entry.lines[..],
                right[..entry.lines.len()],
                "from {reached}"
            );
            // The positions around the join have to resume the parse.
            let join = reached / CHECKPOINT_STRIDE;
            for keep in join.max(1)..join + 3 {
                let mut again = source.clone();
                let at = keep * CHECKPOINT_STRIDE;
                again.lines[at].text = "\"open".to_owned();
                let eager = drawn(&mut Highlighter::eager(), &again, 0..at + 40);
                let entry = &mut highlighter.entries[0];
                let (lines, prints) = (entry.lines.clone(), entry.prints.clone());
                let checkpoints = entry.checkpoints.clone();
                assert_eq!(
                    drawn(&mut highlighter, &again, at..at + 40),
                    eager[at..],
                    "resumed at {at}, from {reached}"
                );
                let entry = &mut highlighter.entries[0];
                let content = hashed(&source);
                (entry.lines, entry.prints) = (lines, prints);
                entry.checkpoints = checkpoints;
                (entry.digest, entry.marks) = (content.digest, content.marks);
            }
        }
    }

    #[test]
    fn slow_run_stops_short() {
        let source = long_hunk(3_000);
        let right = drawn(&mut Highlighter::eager(), &source, 900..940);
        let mut highlighter = handing();
        let mut runs = 0;
        loop {
            let screen = drawn(&mut highlighter, &source, 900..940);
            let Some(piece) = highlighter.owed.take() else {
                assert_eq!(screen, right);
                break;
            };
            let run = piece.parse(&highlighter.syntaxes, &highlighter.table, Duration::ZERO);
            assert!(
                run.lines.len() <= RUN_PAST + CHECKPOINT_STRIDE,
                "a run out of time parsed {} lines",
                run.lines.len()
            );
            highlighter.entries[0].land(run);
            runs += 1;
        }
        assert!(runs > 20, "{runs} runs, so none was cut short");
        assert_eq!(highlighter.stats().lines, 0, "the paint parsed the rest");
    }

    #[test]
    fn long_lines_split_runs() {
        let mut source = long_hunk(3_000);
        for line in &mut source.lines {
            line.text = format!("// {}", "x".repeat(2_000));
        }
        let mut highlighter = handing();
        drawn(&mut highlighter, &source, 900..940);
        let piece = highlighter.owed.take().expect("a jump owes a run");
        let most = RUN_BYTES + CHECKPOINT_STRIDE * 2_003;
        assert!(
            piece.text.len() <= most,
            "{} bytes copied",
            piece.text.len()
        );
        assert!(!piece.ends.is_empty() && piece.ends.len().is_multiple_of(CHECKPOINT_STRIDE));
    }
}
