//! What the pane starts as, before anybody presses anything.

use std::fmt;
use std::path::{Path, PathBuf};

use vigia_core::Hidden;

/// Where the view defaults are read from, under the reader's home directory.
pub const CONFIG_FILE: &str = ".config/vigia/config";

/// The state a pane starts in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Move the viewport to what just changed. `f`.
    ///
    /// A key of this file only since `SPEC.md` §11.2 B22: the ruling that made the
    /// config menu the way in also made what a reader flips here worth keeping, and
    /// `f` is a toggle like any other once the writing is theirs.
    pub follow: bool,
    /// Ask for the pinned list beside the diff. `r`.
    pub rail: bool,
    /// Pin the diff to one file. `s`.
    pub single: bool,
    /// Draw the file list alone, with no diff under it. `o`.
    pub overview: bool,
    /// Draw the staged run beside the unstaged one. `a`.
    pub staged: bool,
    /// Wrap a content line too wide for the pane onto the row below. `w`.
    pub wrap: bool,
    /// Draw the rows of the reader's notes under their lines. `c`.
    pub notes: bool,
    /// Send each note as it is written, rather than keep it. Config and menus only.
    pub auto_send: bool,
    /// Draw a file-type icon before every listed path. No gesture; config only.
    pub icons: bool,
    /// Wrap every listed path in an OSC 8 hyperlink to its file. Config only.
    pub links: bool,
    /// The picture protocol, as an index into [`PICTURES`]. `0` is `auto`.
    pub pictures: usize,
    /// The glyph style, as an index into [`GLYPHS`]. `0` is `auto`.
    pub glyphs: usize,
    /// Whether the pane asks the registry for a newer version.
    pub update: bool,
    /// Paths to keep out of the pane entirely. No gesture: a pattern is a
    /// decision about a repository rather than about a moment.
    pub hide: Option<Hidden>,
}

/// Every toggle off but follow, the notes, their sending and the links, which is the shipped pane.
impl Default for Config {
    fn default() -> Self {
        Self {
            follow: true,
            rail: false,
            single: false,
            overview: false,
            staged: false,
            wrap: false,
            notes: true,
            auto_send: true,
            icons: false,
            links: true,
            pictures: 0,
            glyphs: 0,
            update: true,
            hide: None,
        }
    }
}

/// Every toggle this file accepts, in the order the gestures sheet lists them.
pub const KEYS: [&str; 10] = [
    "follow",
    "rail",
    "single",
    "overview",
    "staged",
    "wrap",
    "notes",
    "auto-send",
    "icons",
    "links",
];

/// Every setting that takes a value rather than `on` or `off`.
///
/// Apart from [`KEYS`] because a toggle is a pane some key could reach and a
/// valued setting is reachable by no gesture, so a keymap sweep accounts for the
/// first list and never the second.
pub const VALUES: [&str; 4] = ["hide", "pictures", "glyphs", "update"];

/// The words `glyphs` takes, which are `VIGIA_GLYPHS`'s.
pub const GLYPHS: [&str; 4] = crate::glyphs::WORDS;

/// The words `pictures` takes, which are `VIGIA_PICTURES`'s.
pub const PICTURES: [&str; 5] = ["auto", "kitty", "sixel", "iterm2", "halfblocks"];

/// The words `update` takes, which are `VIGIA_UPDATE`'s.
pub const UPDATE: [&str; 2] = ["auto", "off"];

impl Config {
    /// Set `key`, one of [`KEYS`]; any other key sets nothing.
    fn set(&mut self, key: &str, on: bool) {
        match key {
            "follow" => self.follow = on,
            "rail" => self.rail = on,
            "single" => self.single = on,
            "overview" => self.overview = on,
            "staged" => self.staged = on,
            "wrap" => self.wrap = on,
            "notes" => self.notes = on,
            "auto-send" => self.auto_send = on,
            "icons" => self.icons = on,
            "links" => self.links = on,
            _ => {}
        }
    }
}

/// What is wrong with a config file, and which line it is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    /// The file could not be written, which is only ever reached on a change made
    /// in the menu.
    Unwritable {
        /// Where the write was aimed.
        path: PathBuf,
        /// What the filesystem said.
        why: String,
    },
    /// The file exists and could not be read.
    Unreadable {
        /// Where it was looked for.
        path: PathBuf,
        /// What the filesystem said.
        why: String,
    },
    /// A key this file does not have.
    #[deprecated(since = "1.3.1", note = "never returned: an unknown key is skipped")]
    UnknownKey {
        /// 1-based, as a reader's editor counts.
        line: usize,
        /// What they wrote.
        key: String,
    },
    /// A `hide` value that is not a regular expression.
    BadPattern {
        /// 1-based.
        line: usize,
        /// The engine's own words, with no sentence around them: the message
        /// below is the sentence.
        why: String,
    },
    /// A valued key given a word it does not take.
    #[deprecated(
        since = "1.3.1",
        note = "never returned: an unknown value keeps the default"
    )]
    UnknownChoice {
        /// 1-based.
        line: usize,
        /// The key.
        key: String,
        /// What they wrote.
        value: String,
        /// The words it takes.
        choices: &'static [&'static str],
    },
    /// A value that is neither `on` nor `off`.
    #[deprecated(
        since = "1.3.1",
        note = "never returned: an unknown value keeps the default"
    )]
    UnknownValue {
        /// 1-based.
        line: usize,
        /// The key it was given to, so the message can name both.
        key: String,
        /// What they wrote.
        value: String,
    },
    /// A key with nothing after its `=`, or nothing but a comment.
    MissingValue {
        /// 1-based.
        line: usize,
    },
    /// A line that is not a comment and has no `=` in it.
    MissingSeparator {
        /// 1-based.
        line: usize,
        /// The line, so the message can quote it back.
        text: String,
    },
    /// The same key twice.
    RepeatedKey {
        /// 1-based, the second occurrence.
        line: usize,
        /// The key, so the message can name it.
        key: String,
        /// Where it was set before, so a reader can find the other one.
        first: usize,
    },
}

// The deprecated variants still have to print.
#[allow(deprecated)]
impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreadable { path, why } => write!(f, "{}: {why}", path.display()),
            // The footer cuts a notice's tail and a path is the long half, so at I6's
            // forty columns the reason is what a refused write has to say first.
            Self::Unwritable { path, why } => write!(f, "{why}: {}", path.display()),
            Self::UnknownKey { line, key } => write!(
                f,
                "line {line}: {key:?} is not a view setting. There are {}: {}",
                KEYS.len() + VALUES.len(),
                KEYS.iter()
                    .chain(VALUES.iter())
                    .copied()
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::BadPattern { line, why } => {
                write!(f, "line {line}: hide is not a pattern: {why}")
            }
            Self::UnknownChoice {
                line,
                key,
                value,
                choices,
            } => write!(
                f,
                "line {line}: {key} is {value:?}, which is not one of {}",
                choices.join(", ")
            ),
            Self::UnknownValue { line, key, value } => write!(
                f,
                "line {line}: {key} is {value:?}, which is neither `on` nor `off`"
            ),
            Self::MissingValue { line } => write!(
                f,
                "line {line}: this key has nothing after its `=`. Write `on` or `off`"
            ),
            Self::MissingSeparator { line, text } => {
                write!(f, "line {line}: {text:?} has no `=` in it")
            }
            Self::RepeatedKey { line, key, first } => write!(
                f,
                "line {line}: {key} was already set on line {first}. Remove one of \
                 them rather than leaving which one wins to the reader"
            ),
        }
    }
}

impl std::error::Error for ConfigError {}

/// Everything after a key's `=` that is not a comment, trimmed.
///
/// A `#` opens a comment at the start of the value or after whitespace, and
/// nowhere else. What the word-by-word reading this replaced could not do is
/// leave a value alone: rejoining its words normalises runs of spaces, and ` +`
/// and `  +` are different patterns.
fn value_of(after: &str) -> &str {
    let mut opens = true;
    for (at, c) in after.char_indices() {
        if c == '#' && opens {
            return after[..at].trim();
        }
        opens = c.is_whitespace();
    }
    after.trim()
}

/// Parse a config, which is a list of `key = on` lines and nothing else.
///
/// ```text
/// # the pane I want
/// rail     = on    # from 134 columns
/// single   = off
/// staged   = on    # both runs, every session
/// ```
///
/// The theme file's grammar, less what a config has no use for. A theme is a base
/// plus overrides, so two things a theme expresses legitimately are mistakes
/// here: a repeated key ([`ConfigError::RepeatedKey`]) and a value that is
/// nothing but a comment ([`ConfigError::MissingValue`]).
///
/// A key this version does not know is skipped, and so is a word it does not know,
/// which leaves that key's default: a file saved by a newer version must not stop
/// this one starting. A mistyped key or word is silent for the same reason.
///
/// A byte order mark is stripped. U+FEFF is `Cf` rather than `White_Space`, so it
/// survives every trim and lands inside the first key, and a file saved by Notepad
/// would otherwise lose its first setting without a word.
///
/// # Errors
///
/// A line is not `key = value`: a missing value or separator, a repeated key, or a
/// `hide` that is not a pattern.
pub fn parse(source: &str) -> Result<Config, ConfigError> {
    let source = source.strip_prefix('\u{FEFF}').unwrap_or(source);

    let mut config = Config::default();
    // The line each key was set on, so a repeat can name the one it collides with.
    let mut seen: Vec<(String, usize)> = Vec::new();

    for (index, raw) in source.lines().enumerate() {
        let line = index + 1;
        let text = raw.trim();
        // Checked on the trimmed line rather than after any `#` handling: a key
        // never begins with `#`, so a leading one is always a comment.
        if text.is_empty() || text.starts_with('#') {
            continue;
        }

        let Some((key, value)) = text.split_once('=') else {
            return Err(ConfigError::MissingSeparator {
                line,
                text: text.to_owned(),
            });
        };
        let key = key.trim();
        if !KEYS.contains(&key) && !VALUES.contains(&key) {
            continue;
        }

        // Before the value, so a repeat is refused even when its value is empty.
        if let Some((_, first)) = seen.iter().find(|(name, _)| name == key) {
            return Err(ConfigError::RepeatedKey {
                line,
                key: key.to_owned(),
                first: *first,
            });
        }

        let value = value_of(value);
        if value.is_empty() {
            return Err(ConfigError::MissingValue { line });
        }

        assign(&mut config, key, value, line)?;
        seen.push((key.to_owned(), line));
    }

    Ok(config)
}

/// Set `key` to `value`, as the file on `line` spells them.
fn assign(config: &mut Config, key: &str, value: &str, line: usize) -> Result<(), ConfigError> {
    if VALUES.contains(&key) {
        // A word this version lacks keeps the default, as a key it lacks does.
        let choice = |choices: &[&str]| choices.iter().position(|word| *word == value);
        match key {
            "pictures" => {
                if let Some(at) = choice(&PICTURES) {
                    config.pictures = at;
                }
            }
            "glyphs" => {
                if let Some(at) = choice(&GLYPHS) {
                    config.glyphs = at;
                }
            }
            // Any word but `auto` is off: a mistyped opt-out must not send a request.
            "update" => config.update = value == UPDATE[0],
            _ => {
                config.hide = Some(Hidden::new(value).map_err(|why| ConfigError::BadPattern {
                    line,
                    why: why.to_string(),
                })?);
            }
        }
        return Ok(());
    }

    if let Some(on) = match value {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    } {
        config.set(key, on);
    }
    Ok(())
}

/// The reader's file with each of `wanted`'s keys set to its word.
///
/// **Only the value is replaced, never the line.** A line carries the reader's
/// alignment before its `=`, their comment after the value and their own ending,
/// and rebuilding it would reformat the file on every change while their editor put
/// it back on every save. Every other line survives byte for byte. A wanted key the
/// file lacks is appended when `append` is set, so a hand-written file only grows at
/// the end. `source` has to parse, which rules out a key set twice.
#[must_use]
pub fn rewrite(source: &str, wanted: &[(&str, &str)], append: bool) -> String {
    // Off the front and back on, for the reason `parse` strips it: U+FEFF is `Cf`
    // rather than `White_Space`, so it survives every trim and lands inside the first
    // key, which would then be unrecognised and appended a second time.
    let mark = source.starts_with('\u{FEFF}');
    let body = if mark {
        &source['\u{FEFF}'.len_utf8()..]
    } else {
        source
    };

    let mut out = String::with_capacity(source.len() + wanted.len() * 16);
    if mark {
        out.push('\u{FEFF}');
    }
    let mut written: Vec<&str> = Vec::with_capacity(wanted.len());
    // The first line's ending, so a file written on Windows stays one and an
    // appended key takes what the rest of it has. The first rather than the last
    // because a file carrying both is already inconsistent, and the first is the
    // one the reader's editor goes on using.
    let mut ending = None;

    for piece in body.split_inclusive('\n') {
        let raw = piece.trim_end_matches('\n').trim_end_matches('\r');
        let tail = &piece[raw.len()..];
        if !tail.is_empty() && ending.is_none() {
            ending = Some(tail);
        }
        match key_at(raw).and_then(|(key, at)| {
            wanted
                .iter()
                .find(|(name, _)| *name == key && !written.contains(name))
                .map(|(name, word)| (*name, *word, at))
        }) {
            Some((key, word, at)) => {
                written.push(key);
                let after = &raw[at + 1..];
                out.push_str(&raw[..=at]);
                out.push_str(&after[..after.len() - after.trim_start().len()]);
                out.push_str(word);
                // What the reader wrote after their value, which is a comment or
                // nothing, with the spacing they put before it.
                if let Some(said) = comment_in(after) {
                    let before = &after[..after.len() - said.len()];
                    out.push_str(&before[before.trim_end().len()..]);
                    out.push_str(said.trim_end());
                }
            }
            None => out.push_str(raw),
        }
        out.push_str(tail);
    }

    let missing: Vec<String> = wanted
        .iter()
        .filter(|(key, _)| append && !written.contains(key))
        .map(|(key, word)| format!("{key} = {word}"))
        .collect();
    if !missing.is_empty() {
        let ending = ending.unwrap_or("\n");
        // The body rather than the output, or a file that is only a byte order mark
        // takes a blank line it never had, and *an* ending rather than this one,
        // because a file carrying both ends with whichever its last line used.
        if !body.is_empty() && !out.ends_with('\n') {
            out.push_str(ending);
        }
        for line in missing {
            out.push_str(&line);
            out.push_str(ending);
        }
    }
    out
}

/// The key one line sets and the offset of its `=`.
fn key_at(raw: &str) -> Option<(&str, usize)> {
    let text = raw.trim_start();
    if text.is_empty() || text.starts_with('#') {
        return None;
    }
    let at = raw.find('=')?;
    Some((raw[..at].trim(), at))
}

/// The comment a value carries, from its `#` to the line's end.
fn comment_in(after: &str) -> Option<&str> {
    let mut opens = true;
    for (at, c) in after.char_indices() {
        if c == '#' && opens {
            return Some(&after[at..]);
        }
        opens = c.is_whitespace();
    }
    None
}

/// What `key` spells in the file, given `config`. `None` for a key the menu does
/// not write, which is `hide`.
#[must_use]
pub fn word_for(key: &str, config: &Config) -> Option<&'static str> {
    let on = match key {
        "follow" => config.follow,
        "rail" => config.rail,
        "single" => config.single,
        "overview" => config.overview,
        "staged" => config.staged,
        "wrap" => config.wrap,
        "notes" => config.notes,
        "auto-send" => config.auto_send,
        "icons" => config.icons,
        "links" => config.links,
        "pictures" => return PICTURES.get(config.pictures).copied(),
        "glyphs" => return GLYPHS.get(config.glyphs).copied(),
        "update" => return Some(UPDATE[usize::from(!config.update)]),
        _ => return None,
    };
    Some(if on { "on" } else { "off" })
}

/// The keys whose words differ between `before` and `after`, with `after`'s word.
#[must_use]
pub fn changed(before: &Config, after: &Config) -> Vec<(&'static str, &'static str)> {
    KEYS.iter()
        .chain(&VALUES)
        .filter_map(|key| {
            let word = word_for(key, after)?;
            (word_for(key, before) != Some(word)).then_some((*key, word))
        })
        .collect()
}

/// Where a write to `path` has to land: what a link points at, never the link.
/// `canonicalize` refuses a path with anything missing in it, which is a first save
/// and also a link laid down before what it names exists, and that is still a link.
pub(crate) fn landing(path: &Path) -> PathBuf {
    if let Ok(whole) = std::fs::canonicalize(path) {
        return whole;
    }
    let Ok(to) = std::fs::read_link(path) else {
        return path.to_owned();
    };
    match path.parent() {
        Some(dir) if to.is_relative() => dir.join(to),
        _ => to,
    }
}

/// Set `wanted`'s keys in the reader's own file, read fresh, so an edit made
/// outside the pane since it launched survives. `append` adds a key the file lacks;
/// without it a key the file lacks stays absent, and a file left as it was is not
/// written at all. A file or folder that is missing is made.
///
/// Temp-and-rename, the note store's shape and for its reason: a reader who quits
/// mid-write has a whole file either way, and the id in the temp keeps two panes apart.
///
/// **A file that no longer parses is refused rather than rewritten**, because it
/// means a reader is editing it by hand or it already holds what the next launch
/// will refuse, and writing over either decides for them what their file says.
/// What is left is two panes writing in turn, where the last change wins: closing
/// that needs a lock, and a lock is a file nobody asked this program to write.
///
/// # Errors
///
/// The directory cannot be made, the file cannot be read or no longer parses, or
/// the write cannot land.
pub fn write_keys(path: &Path, wanted: &[(&str, &str)], append: bool) -> Result<(), ConfigError> {
    let source = read_fresh(path)?;
    let out = rewrite(&source, wanted, append);
    if out == source {
        return Ok(());
    }
    land(path, out)
}

/// The file at `path` as it is now, empty when it is missing, refused when it no
/// longer parses.
fn read_fresh(path: &Path) -> Result<String, ConfigError> {
    let source = match std::fs::read_to_string(path) {
        Ok(source) => source,
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(why) => {
            return Err(ConfigError::Unwritable {
                path: path.to_owned(),
                why: why.to_string(),
            });
        }
    };
    parse(&source)?;
    Ok(source)
}

/// Whether the line `raw` is one this version does not use: a key it does not
/// know, or a known key with a word it does not read.
fn unused_line(raw: &str) -> bool {
    let text = raw.trim();
    if text.is_empty() || text.starts_with('#') {
        return false;
    }
    let Some((key, value)) = text.split_once('=') else {
        return false;
    };
    let (key, value) = (key.trim(), value_of(value));
    let known = KEYS.contains(&key) || VALUES.contains(&key);
    // A known key with no value fails `parse`, which refuses the whole file.
    if known && value.is_empty() {
        return false;
    }
    match key {
        "pictures" => !PICTURES.contains(&value),
        // Every other valued key reads any word: `update` reads one it lacks as
        // off, so removing it would turn the check on.
        _ if VALUES.contains(&key) => false,
        _ if KEYS.contains(&key) => !matches!(value, "on" | "off"),
        _ => true,
    }
}

/// How many lines of `source` this version does not use.
#[must_use]
pub fn unused(source: &str) -> usize {
    let source = source.strip_prefix('\u{FEFF}').unwrap_or(source);
    source.lines().filter(|raw| unused_line(raw)).count()
}

/// [`unused`], or why `source` does not parse, which the cleanup would refuse.
///
/// # Errors
///
/// The [`ConfigError`] [`parse`] gives.
pub fn unused_in(source: &str) -> Result<usize, ConfigError> {
    parse(source).map(|_| unused(source))
}

/// `source` without the lines this version does not use. Every other line,
/// comments and blank lines included, is kept byte for byte.
#[must_use]
pub fn without_unused(source: &str) -> String {
    let (mark, body) = source
        .strip_prefix('\u{FEFF}')
        .map_or(("", source), |body| ("\u{FEFF}", body));
    let mut out = String::with_capacity(source.len());
    out.push_str(mark);
    for piece in body.split_inclusive('\n') {
        if !unused_line(piece) {
            out.push_str(piece);
        }
    }
    out
}

/// Remove the lines of the file at `path` this version does not use, and say
/// how many went. A file that is missing has none.
///
/// # Errors
///
/// As [`write_keys`]: the file cannot be read or no longer parses, or the write
/// cannot land.
pub fn remove_unused(path: &Path) -> Result<usize, ConfigError> {
    let source = read_fresh(path)?;
    let removed = unused(&source);
    if removed > 0 {
        land(path, without_unused(&source))?;
    }
    Ok(removed)
}

/// Put `out` at `path` through a temp file and a rename, so a reader who quits
/// mid-write has a whole file either way.
fn land(path: &Path, out: String) -> Result<(), ConfigError> {
    let refuse = |why: std::io::Error| ConfigError::Unwritable {
        path: path.to_owned(),
        why: why.to_string(),
    };
    let target = landing(path);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(refuse)?;
    }
    let temp = target.with_extension(format!("writing-{}", std::process::id()));
    let wipe = |why: std::io::Error| {
        let _ = std::fs::remove_file(&temp);
        refuse(why)
    };
    std::fs::write(&temp, out).map_err(wipe)?;
    std::fs::rename(&temp, &target).map_err(wipe)
}

/// Why a write was refused, as far as saying so again goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The file or its folder could not be made or written.
    Unwritable,
    /// The file no longer parses, so it is left as the reader has it.
    Invalid,
}

/// The alert a write's `result` raises, given the refusals already `said`. A
/// refusal for a cause already said is quiet, and a write that lands clears them.
pub fn alert(said: &mut Vec<Refusal>, result: Result<(), ConfigError>) -> Option<String> {
    match result {
        Ok(()) => {
            said.clear();
            None
        }
        Err(why) => first(said, &why).then(|| format!("not saved: {why}")),
    }
}

/// Whether `why` is a cause not yet in `said`, which it is added to.
fn first(said: &mut Vec<Refusal>, why: &ConfigError) -> bool {
    let cause = if matches!(why, ConfigError::Unwritable { .. }) {
        Refusal::Unwritable
    } else {
        Refusal::Invalid
    };
    if said.contains(&cause) {
        return false;
    }
    said.push(cause);
    true
}

/// How long a file that will not read is given to finish being saved before the
/// pane says so, which is the frame's settle margin.
pub const REREAD: std::time::Duration = std::time::Duration::from_secs(2);

/// The reader's file as the pane last knew it: what it said at the last good read
/// or the pane's own write, which refusals have been said, and when a file caught
/// mid-save is read again.
#[derive(Debug)]
pub struct Watched {
    seen: Config,
    said: Vec<Refusal>,
    reread: Option<std::time::Instant>,
    unwatched: Option<String>,
}

/// What one read of the file asks the pane to do.
#[derive(Debug, PartialEq, Eq)]
pub enum Reread {
    /// Nothing changed, or nothing can be said yet.
    Quiet,
    /// Take `to`'s value for each of `keys`.
    Adopt {
        /// The file as it now reads.
        to: Config,
        /// The keys whose value it changed.
        keys: Vec<&'static str>,
    },
    /// The file still does not read, which the pane says once.
    Alert(String),
}

impl Watched {
    /// A file that said `seen` at launch.
    #[must_use]
    pub fn new(seen: Config) -> Self {
        Self {
            seen,
            said: Vec::new(),
            reread: None,
            unwatched: None,
        }
    }

    /// The alert an attempt to watch the file raises: a cause already said is
    /// quiet, and a watch that arms clears it.
    pub fn armed(&mut self, result: Result<(), String>) -> Option<String> {
        match result {
            Ok(()) => {
                self.unwatched = None;
                None
            }
            Err(why) if self.unwatched.as_ref() == Some(&why) => None,
            Err(why) => {
                let alert = format!("not watching the config file: {why}");
                self.unwatched = Some(why);
                Some(alert)
            }
        }
    }

    /// When a file caught mid-save is read again.
    #[must_use]
    pub fn due(&self) -> Option<std::time::Instant> {
        self.reread
    }

    /// The pane wrote `wanted`, with `result`: what it wrote is the file's from
    /// now on, and a refusal is the alert [`alert`] decides.
    pub fn wrote(
        &mut self,
        wanted: &[(&str, &str)],
        result: Result<(), ConfigError>,
    ) -> Option<String> {
        if result.is_ok() {
            for (key, word) in wanted {
                // A word the pane wrote is one the parser takes.
                let _ = assign(&mut self.seen, key, word, 0);
            }
        }
        alert(&mut self.said, result)
    }

    /// Remove the unused lines of `path`, as [`remove_unused`] does: how many went,
    /// or the alert [`alert`] decides.
    pub fn clean(&mut self, path: &Path) -> Result<usize, Option<String>> {
        match remove_unused(path) {
            Ok(removed) => {
                self.said.clear();
                Ok(removed)
            }
            Err(why) => Err(alert(&mut self.said, Err(why))),
        }
    }

    /// Write `wanted` into `path`, as [`write_keys`] does. A file the write makes
    /// holds only what it wrote, so what the pane knew of the old one is dropped.
    pub fn write(&mut self, path: &Path, wanted: &[(&str, &str)], append: bool) -> Option<String> {
        if matches!(path.try_exists(), Ok(false)) {
            self.seen = Config::default();
        }
        let result = write_keys(path, wanted, append);
        self.wrote(wanted, result)
    }

    /// The pane could not take `key` and still holds `pane`'s value, so the next
    /// read offers it again.
    pub fn refused(&mut self, key: &str, pane: &Config) {
        if let Some(word) = word_for(key, pane) {
            let _ = assign(&mut self.seen, key, word, 0);
        }
    }

    /// Read `path` at `now`. A file that is gone changes nothing, and one that
    /// will not read is read again after [`REREAD`] before it is said.
    pub fn read(&mut self, path: &Path, now: std::time::Instant) -> Reread {
        let due = self.reread.is_some_and(|at| at <= now);
        if matches!(path.try_exists(), Ok(false)) {
            self.reread = None;
            return Reread::Quiet;
        }
        let to = match load(path) {
            Ok(to) => to,
            Err(why) if due => {
                self.reread = None;
                return if first(&mut self.said, &why) {
                    Reread::Alert(format!("not reloaded: {why}"))
                } else {
                    Reread::Quiet
                };
            }
            Err(_) => {
                self.reread.get_or_insert(now + REREAD);
                return Reread::Quiet;
            }
        };
        self.reread = None;
        self.said.clear();
        let mut keys: Vec<&'static str> = changed(&self.seen, &to)
            .into_iter()
            .map(|(key, _)| key)
            .collect();
        if to.hide != self.seen.hide {
            keys.push("hide");
        }
        self.seen = to.clone();
        if keys.is_empty() {
            Reread::Quiet
        } else {
            Reread::Adopt { to, keys }
        }
    }
}

/// Read and parse a config file.
///
/// # Errors
///
/// The file cannot be read, or it does not parse.
pub fn load(path: &Path) -> Result<Config, ConfigError> {
    let source = std::fs::read_to_string(path).map_err(|why| ConfigError::Unreadable {
        path: path.to_owned(),
        why: why.to_string(),
    })?;
    parse(&source)
}

/// The view defaults this process should start with.
///
/// # Errors
///
/// The configuration file named by the environment cannot be read, or does not parse.
pub fn from_env(lookup: impl Fn(&str) -> Option<String>) -> Result<Config, ConfigError> {
    match crate::theme::home_file(CONFIG_FILE, &lookup).filter(|path| path.is_file()) {
        Some(path) => load(&path),
        None => Ok(Config::default()),
    }
}
