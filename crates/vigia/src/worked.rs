//! Where an agent's tool call did its work, read from what the call was given.
//!
//! An agent that another session started can work in a worktree its own folder
//! does not show: it edits files there by path, or starts each shell command
//! with a `cd`. This reads the folders such a call changed or built in. It
//! guesses at nothing: what it cannot follow, such as a variable, a loop or a
//! script, names no folder, and a command that only reads names none either.

use std::path::{Component, Path, PathBuf};

use serde_json::Value;

/// The most of one shell command that is read. A longer one is mostly the text
/// of a file it writes, whose place is named before that.
const COMMAND_MAX: usize = 64 * 1024;

/// The most `$(` read one in another, since each takes stack.
const DEPTH_MAX: usize = 50;

/// What a path in a command is resolved with.
#[derive(Debug, Clone, Copy)]
pub struct Paths<'a> {
    /// The folder the tool ran in.
    pub cwd: &'a Path,
    /// What `~` stands for.
    pub home: Option<&'a Path>,
    /// Whether the shell is Git Bash, which spells `C:\` as `/c/`.
    pub windows: bool,
}

/// The folders and files the call of `tool` with `input` worked on, in the order
/// it did. They need not exist.
#[must_use]
pub fn worked(tool: &str, input: &Value, paths: Paths<'_>) -> Vec<PathBuf> {
    let text = |name: &str| input.get(name).and_then(Value::as_str);
    let found = match tool {
        "Edit" | "MultiEdit" | "Write" => text("file_path"),
        "NotebookEdit" => text("notebook_path"),
        "Bash" => return text("command").map_or_else(Vec::new, |it| Shell::read(it, paths)),
        _ => None,
    };
    let found = found.and_then(|path| resolved(paths.cwd, path, paths));
    found.into_iter().collect()
}

/// `path` as seen from `dir`, with its `.` and `..` taken out by their spelling.
fn resolved(dir: &Path, path: &str, paths: Paths<'_>) -> Option<PathBuf> {
    let home = path
        .strip_prefix('~')
        .filter(|rest| rest.is_empty() || rest.starts_with(['/', '\\']));
    let whole = match home {
        Some(rest) => paths.home?.join(rest.trim_start_matches(['/', '\\'])),
        // Another user's home.
        None if path.starts_with('~') => return None,
        None => match drive(path).filter(|_| paths.windows) {
            Some(path) => PathBuf::from(path),
            None => dir.join(path),
        },
    };
    let mut plain = PathBuf::new();
    for part in whole.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                plain.pop();
            }
            part => plain.push(part),
        }
    }
    Some(plain)
}

/// Git Bash's `/c/folder` as Windows spells it.
fn drive(path: &str) -> Option<String> {
    let rest = path.strip_prefix('/')?;
    let letter = rest.chars().next().filter(char::is_ascii_alphabetic)?;
    let rest = &rest[1..];
    (rest.is_empty() || rest.starts_with('/')).then(|| format!("{letter}:/{rest}"))
}

/// A word of a command, or `None` where what it says is only known when it runs.
type Word = Option<String>;

/// One command being read, up to the `;`, `|` or line end that closes it.
#[derive(Default)]
struct Simple {
    words: Vec<Word>,
    /// The files it writes its output to.
    writes: Vec<Word>,
    /// Whether it runs only where the one before it failed.
    instead: bool,
    /// Whether it reads what the one before it says, in a shell of its own.
    piped: bool,
    /// Whether the line it is on goes on from the one before.
    joined: bool,
}

struct Shell<'a> {
    text: std::iter::Peekable<std::str::Chars<'a>>,
    paths: Paths<'a>,
    /// Where the next command runs, `None` once that is not known.
    dir: Option<PathBuf>,
    /// The folder the line, or what follows its last `;`, began in.
    began: Option<PathBuf>,
    /// For each open `if`, the folder it began in, and whether a branch left it.
    branches: Vec<(Option<PathBuf>, bool)>,
    /// The folders to go back to where each open `(` closes.
    outer: Vec<Option<PathBuf>>,
    /// The ends of the here documents that begin after this line, and whether
    /// each may be indented.
    documents: Vec<(String, bool)>,
    /// How many `$(` are open, one in another.
    depth: usize,
    found: Vec<PathBuf>,
}

impl<'a> Shell<'a> {
    fn read(command: &'a str, paths: Paths<'a>) -> Vec<PathBuf> {
        let end = command.floor_char_boundary(COMMAND_MAX);
        let mut shell = Self {
            text: command[..end].chars().peekable(),
            paths,
            dir: Some(paths.cwd.to_path_buf()),
            began: Some(paths.cwd.to_path_buf()),
            branches: Vec::new(),
            outer: Vec::new(),
            documents: Vec::new(),
            depth: 0,
            found: Vec::new(),
        };
        shell.run();
        shell.found
    }

    fn run(&mut self) {
        let mut now = Simple::default();
        while let Some(letter) = self.text.next() {
            match letter {
                // A line that goes on.
                '\\' if self.text.next_if_eq(&'\n').is_some() => {}
                '\n' => {
                    self.done(&mut now);
                    self.skip_documents();
                    if !now.joined {
                        self.began.clone_from(&self.dir);
                    }
                }
                ';' => {
                    self.done(&mut now);
                    self.began.clone_from(&self.dir);
                }
                '|' if self.text.next_if_eq(&'|').is_some() => {
                    self.done(&mut now);
                    now.instead = true;
                    now.joined = true;
                }
                '|' => {
                    // A `cd` before or after it moves only a shell of its own.
                    let dir = self.dir.clone();
                    self.done(&mut now);
                    self.dir = dir;
                    now.piped = true;
                    now.joined = true;
                }
                '&' if self.text.next_if_eq(&'>').is_some() => self.redirect(&mut now),
                '&' if self.text.next_if_eq(&'&').is_some() => {
                    self.done(&mut now);
                    now.joined = true;
                }
                '&' => {
                    // What ran in the background had a shell of its own too.
                    self.done(&mut now);
                    self.dir.clone_from(&self.began);
                }
                '(' => {
                    self.done(&mut now);
                    if self.text.next_if_eq(&'(').is_some() {
                        // Arithmetic, where `>` compares.
                        self.skip_group(2);
                    } else {
                        self.outer.push(self.dir.clone());
                        self.began.clone_from(&self.dir);
                    }
                }
                ')' => {
                    self.done(&mut now);
                    if let Some(dir) = self.outer.pop() {
                        self.dir = dir;
                        self.began.clone_from(&self.dir);
                    }
                }
                '>' => self.redirect(&mut now),
                '<' => self.input(&mut now),
                '#' => while self.text.next_if(|it| *it != '\n').is_some() {},
                letter if letter.is_whitespace() => {}
                letter => {
                    let word = self.word(letter);
                    // The number of what is redirected, as in `2>`.
                    let number = |it: &str| it.bytes().all(|byte| byte.is_ascii_digit());
                    let redirects = matches!(self.text.peek(), Some('>' | '<'));
                    if !(redirects && word.as_deref().is_some_and(number)) {
                        now.words.push(word);
                    }
                }
            }
        }
        self.done(&mut now);
    }

    /// What follows a `>`.
    fn redirect(&mut self, now: &mut Simple) {
        if self.text.next_if_eq(&'(').is_some() {
            self.skip_group(1);
            return;
        }
        while self.text.next_if(|it| matches!(it, '>' | '|')).is_some() {}
        if self.text.next_if_eq(&'&').is_some() {
            // Another descriptor, as in `2>&1`.
            let _ = self.next_word();
            return;
        }
        let file = self.next_word();
        now.writes.push(file);
    }

    /// What follows a `<`.
    fn input(&mut self, now: &mut Simple) {
        if self.text.next_if_eq(&'(').is_some() {
            self.skip_group(1);
            now.words.push(None);
            return;
        }
        if self.text.next_if_eq(&'<').is_some() {
            self.document();
        } else {
            let _ = self.next_word();
        }
    }

    /// What follows a `<<`.
    fn document(&mut self) {
        if self.text.next_if_eq(&'<').is_some() {
            // A word, given as a file.
            let _ = self.next_word();
            return;
        }
        let indented = self.text.next_if_eq(&'-').is_some();
        // An end that is not known hides the rest of the command.
        let end = self.next_word().unwrap_or_default();
        self.documents.push((end, indented));
    }

    fn next_word(&mut self) -> Word {
        while self.text.next_if(|it| matches!(it, ' ' | '\t')).is_some() {}
        let ends = |it: &char| it.is_whitespace() || ";|&()<>".contains(*it);
        let first = self.text.next_if(|it| !ends(it))?;
        self.word(first)
    }

    /// The word that begins with `first`, which is already taken.
    fn word(&mut self, first: char) -> Word {
        let mut word = String::new();
        let mut known = true;
        // Whether it has what can match a name, which these words are not for.
        let mut matches = false;
        let mut next = Some(first);
        while let Some(letter) = next {
            match letter {
                '\'' => {
                    for letter in self.text.by_ref().take_while(|it| *it != '\'') {
                        word.push(letter);
                    }
                }
                '"' => known &= self.quoted(&mut word),
                '\\' => match self.text.next() {
                    Some('\n') | None => {}
                    Some(letter) => word.push(letter),
                },
                '$' => {
                    known = false;
                    self.skip_value();
                }
                '`' => {
                    known = false;
                    while self.text.next_if(|it| *it != '`').is_some() {}
                    self.text.next();
                }
                '*' | '?' | '[' | '{' => {
                    matches = true;
                    word.push(letter);
                }
                letter => word.push(letter),
            }
            next = self
                .text
                .next_if(|it| !it.is_whitespace() && !";|&()<>".contains(*it));
        }
        matches &= !["[", "[[", "{"].contains(&word.as_str());
        // One that only sets a value is known to do that, whatever the value.
        (known && !matches || is_assignment(&word)).then_some(word)
    }

    /// The rest of a `"` string, added to `word`. Whether all of it is known.
    fn quoted(&mut self, word: &mut String) -> bool {
        let mut known = true;
        while let Some(letter) = self.text.next() {
            match letter {
                '"' => break,
                '\\' => match self.text.next() {
                    Some('\n') | None => {}
                    Some(letter @ ('$' | '`' | '"' | '\\')) => word.push(letter),
                    Some(letter) => word.extend(['\\', letter]),
                },
                '$' => {
                    known = false;
                    self.skip_value();
                }
                '`' => known = false,
                letter => word.push(letter),
            }
        }
        known
    }

    /// The rest of what a `$` begins, as far as it could hold a separator.
    fn skip_value(&mut self) {
        if self.text.next_if_eq(&'(').is_some() {
            self.skip_group(1);
        } else if self.text.next_if_eq(&'{').is_some() {
            while self.text.next_if(|it| *it != '}').is_some() {}
            self.text.next();
        }
    }

    /// What is inside `open` brackets, up to where they close.
    fn skip_group(&mut self, mut open: usize) {
        if self.depth == DEPTH_MAX {
            self.text = "".chars().peekable();
            return;
        }
        self.depth += 1;
        while open > 0
            && let Some(letter) = self.text.next()
        {
            match letter {
                '(' => open += 1,
                ')' => open -= 1,
                '\\' => {
                    self.text.next();
                }
                '\'' | '"' => {
                    let _ = self.word(letter);
                }
                '<' if self.text.next_if_eq(&'<').is_some() => self.document(),
                '\n' => self.skip_documents(),
                _ => {}
            }
        }
        self.depth -= 1;
    }

    fn skip_documents(&mut self) {
        for (end, indented) in std::mem::take(&mut self.documents) {
            while self.text.peek().is_some() {
                let line: String = self.text.by_ref().take_while(|it| *it != '\n').collect();
                let line = line.trim_end_matches('\r');
                let line = if indented {
                    line.trim_start_matches('\t')
                } else {
                    line
                };
                if line == end {
                    break;
                }
            }
        }
    }

    /// Take in the command read so far, and begin the next.
    fn done(&mut self, now: &mut Simple) {
        if now.words.is_empty() && now.writes.is_empty() {
            return;
        }
        let Simple {
            words,
            writes,
            instead,
            piped,
            ..
        } = std::mem::take(now);
        let Some(words) = self.command(&words) else {
            return;
        };
        for file in &writes {
            self.touches(file.as_deref());
        }
        let Some((Some(name), args)) = words.split_first() else {
            return;
        };
        let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
        let name = name.strip_suffix(".exe").unwrap_or(name);
        let option = |it: &&Word| it.as_deref().is_some_and(|it| it.starts_with('-'));
        let last = args.iter().rfind(|it| !option(it));
        let last = last.and_then(|word| word.as_deref());
        match name {
            "cd" | "pushd" | "popd" if piped => {}
            // Which of the two it went to is not known.
            "cd" | "pushd" if instead => self.dir = None,
            "cd" | "pushd" => self.goes(args),
            "popd" => self.dir = None,
            "git" => self.git(args),
            "cargo" => self.cargo(args),
            "sed" | "gsed" | "perl" if args.iter().flatten().any(|it| edits_in_place(it)) => {
                self.touches(last);
            }
            "cp" | "mv" if args.iter().flatten().any(|it| names_target(it)) => {}
            "tee" | "cp" | "mv" | "touch" => self.touches(last),
            "patch" => self.found.extend(self.dir.clone()),
            name if BUILDERS.contains(&name) => self.build(name, args),
            _ => {}
        }
    }

    /// The command in `words`, past the shell's own words and those that run it.
    /// `None` where there is none to read.
    fn command<'w>(&mut self, mut words: &'w [Word]) -> Option<&'w [Word]> {
        while let Some((Some(first), rest)) = words.split_first() {
            match first.as_str() {
                "[[" => return None,
                "if" => self.branches.push((self.dir.clone(), false)),
                "else" | "elif" => {
                    if let Some((began, left)) = self.branches.last_mut() {
                        *left |= *began != self.dir;
                        self.dir.clone_from(began);
                    }
                }
                "fi" => {
                    // Which branch ran is not known.
                    if let Some((began, left)) = self.branches.pop()
                        && (left || began != self.dir)
                    {
                        self.dir = None;
                    }
                }
                "esac" => self.dir = None,
                "command" if matches!(rest.first(), Some(Some(it)) if it == "-v" || it == "-V") => {
                    return None;
                }
                word if BEFORE.contains(&word) || is_assignment(word) => {}
                _ => break,
            }
            words = rest;
            // Its own options, before the command it runs.
            while let Some((Some(option), rest)) = words.split_first()
                && is_option(option)
            {
                let value = usize::from(BEFORE_VALUES.contains(&option.as_str()));
                words = rest.get(value..).unwrap_or_default();
            }
        }
        Some(words)
    }

    fn goes(&mut self, args: &[Word]) {
        let mut names = args.iter().filter(|it| it.as_deref() != Some("--"));
        self.dir = match (names.next(), names.next()) {
            (Some(Some(to)), None) if !to.starts_with(['-', '+']) => {
                self.under(self.dir.as_deref(), to)
            }
            _ => None,
        };
    }

    /// `path` as seen from `dir`, which an absolute one does not need.
    fn under(&self, dir: Option<&Path>, path: &str) -> Option<PathBuf> {
        let found = resolved(dir.unwrap_or(Path::new("")), path, self.paths);
        found.filter(|it| dir.is_some() || it.has_root())
    }

    /// Note that the command wrote `file`, where that is known.
    fn touches(&mut self, file: Option<&str>) {
        let found = file.and_then(|file| self.under(self.dir.as_deref(), file));
        self.found.extend(found);
    }

    fn git(&mut self, args: &[Word]) {
        let mut dir = self.dir.clone();
        let mut args = args.iter();
        while let Some(word) = args.next() {
            let Some(word) = word.as_deref() else { return };
            match word {
                "-C" => {
                    let Some(Some(to)) = args.next() else { return };
                    dir = self.under(dir.as_deref(), to);
                }
                "-c" => {
                    args.next();
                }
                _ if word.starts_with("--git-dir") || word.starts_with("--work-tree") => return,
                _ if word.starts_with('-') => {}
                _ => {
                    let tries = args.flatten().any(|it| {
                        let short = it == "-n" && matches!(word, "add" | "mv" | "rm");
                        short || ["--check", "--dry-run", "--stat"].contains(&it.as_str())
                    });
                    if GIT_WORKS.contains(&word) && !tries {
                        self.found.extend(dir);
                    }
                    return;
                }
            }
        }
    }

    fn cargo(&mut self, args: &[Word]) {
        let mut names = args.iter().flatten();
        let mut first = None;
        while let Some(word) = names.next() {
            if CARGO_VALUES.contains(&word.as_str()) {
                names.next();
            } else if !word.starts_with(['+', '-']) {
                first = Some(word.as_str());
                break;
            }
        }
        if !first.is_some_and(|it| CARGO_WORKS.contains(&it)) {
            return;
        }
        let args = own_args(args);
        match folder_in(args) {
            Some((_, path)) => self.touches(path),
            None => self.found.extend(self.dir.clone()),
        }
    }

    /// Note the folder that the build tool `name` works on.
    fn build(&mut self, name: &str, args: &[Word]) {
        let args = own_args(args);
        let folder = folder_in(args);
        let skipped = folder.clone().map_or(0..0, |(at, _)| at);
        let others = args.iter().enumerate();
        let others = others.filter(|(at, _)| !skipped.contains(at));
        let words: Vec<&str> = others.filter_map(|(_, word)| word.as_deref()).collect();
        let first = words.iter().find(|it| !it.starts_with('-'));
        let tells = first.is_some_and(|it| BUILD_TELLS.contains(it))
            || words.iter().any(|it| BUILD_TELLS_OPTIONS.contains(it))
            || matches!(words[..], ["-v" | "-V"])
            || matches!(name, "make" | "just") && words.contains(&"-n");
        // A path of its own can be what it builds, as `cmake -S` has it.
        if tells || words.iter().any(|it| names_elsewhere(it)) {
            return;
        }
        match folder {
            Some((_, path)) => self.touches(path),
            None => self.found.extend(self.dir.clone()),
        }
        // One inside can be in a worktree of its own, and then neither counts.
        for path in words.iter().flat_map(|it| values(it)) {
            if path.contains('/') {
                self.touches(Some(path));
            }
        }
    }
}

/// `args` up to a `--`, past which they are another program's.
fn own_args(args: &[Word]) -> &[Word] {
    let end = args.iter().position(|it| it.as_deref() == Some("--"));
    &args[..end.unwrap_or(args.len())]
}

/// The folder an option in `args` names in place of the one a tool runs in, `None`
/// inside where it is not known, and which of `args` say so.
fn folder_in(args: &[Word]) -> Option<(std::ops::Range<usize>, Option<&str>)> {
    args.iter().enumerate().find_map(|(at, word)| {
        let word = word.as_deref()?;
        if BUILD_FOLDER.contains(&word) {
            let path = args.get(at + 1).and_then(|word| word.as_deref());
            return Some((at..at + 2, path));
        }
        let (option, path) = word.split_once('=')?;
        let known = BUILD_FOLDER.contains(&option);
        known.then_some((at..at + 1, Some(path)))
    })
}

/// Whether the word of a build tool has a path outside the folder it runs in.
fn names_elsewhere(word: &str) -> bool {
    let outside = |it: &str| {
        it.starts_with(['/', '~']) || it.starts_with("..") || it.get(1..3) == Some(":\\")
    };
    values(word).any(outside)
}

/// What can be a path in the word of a build tool, as in `--file=x` and `-Cx`.
fn values(word: &str) -> impl Iterator<Item = &str> {
    let value = word.split_once('=').map_or(word, |(_, value)| value);
    let joined = value.strip_prefix('-').and_then(|it| it.get(1..));
    [Some(value), joined].into_iter().flatten()
}

/// An option or a length of time, such as `timeout`'s.
fn is_option(word: &str) -> bool {
    word.starts_with('-') || word.starts_with(|it: char| it.is_ascii_digit())
}

fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && name
                .bytes()
                .all(|it| it == b'_' || it.is_ascii_alphanumeric())
    })
}

/// Whether `option` has `sed` or `perl` write the file it reads.
fn edits_in_place(option: &str) -> bool {
    option.starts_with("--in-place")
        || option
            .strip_prefix('-')
            .filter(|letters| !letters.starts_with('-'))
            .is_some_and(|letters| {
                // The rest of the word is a value after one of these.
                let mut letters = letters.chars().take_while(|it| !"efmIM".contains(*it));
                letters.any(|it| it == 'i')
            })
}

/// Whether `option` of `cp` or `mv` names where to, which is then not the last word.
fn names_target(option: &str) -> bool {
    option.starts_with("-t") || option.starts_with("--target-directory")
}

/// Words before a command that leave it the one that runs.
const BEFORE: [&str; 14] = [
    "!",
    "{",
    "then",
    "while",
    "until",
    "do",
    "time",
    "env",
    "nohup",
    "nice",
    "timeout",
    "caffeinate",
    "command",
    "exec",
];

/// The options of those that take the word after them.
const BEFORE_VALUES: [&str; 8] = ["-u", "-s", "-k", "-n", "-a", "-t", "--signal", "--unset"];

/// The options of `cargo` that take the word after them.
const CARGO_VALUES: [&str; 3] = ["--color", "--config", "-Z"];

/// The git commands that change what is checked out or staged. Not those that
/// bring a checkout up to date, which an agent also does where it does not work.
const GIT_WORKS: [&str; 13] = [
    "add",
    "am",
    "apply",
    "checkout",
    "cherry-pick",
    "commit",
    "mv",
    "rebase",
    "reset",
    "restore",
    "revert",
    "rm",
    "switch",
];

const CARGO_WORKS: [&str; 18] = [
    "add", "b", "bench", "build", "c", "check", "clippy", "doc", "fix", "fmt", "mutants",
    "nextest", "r", "remove", "run", "t", "test", "xtask",
];

/// Commands that build or test the folder they run in.
const BUILDERS: [&str; 24] = [
    "bun",
    "bundle",
    "cmake",
    "ctest",
    "deno",
    "dotnet",
    "go",
    "gradle",
    "gradlew",
    "just",
    "make",
    "mix",
    "mvn",
    "ninja",
    "npm",
    "pnpm",
    "pytest",
    "rake",
    "swift",
    "tox",
    "tsc",
    "uv",
    "xcodebuild",
    "yarn",
];

/// What a build tool is asked when it only tells something.
const BUILD_TELLS: [&str; 15] = [
    "config", "doc", "env", "explain", "help", "info", "list", "ls", "outdated", "search", "show",
    "tree", "version", "view", "why",
];

/// The same as an option.
const BUILD_TELLS_OPTIONS: [&str; 9] = [
    "--dry-run",
    "--help",
    "--info",
    "--list",
    "--summary",
    "--version",
    "-h",
    "-list",
    "-version",
];

/// The options that name the folder a build tool works on, in place of the one it
/// runs in.
const BUILD_FOLDER: [&str; 7] = [
    "--cwd",
    "--dir",
    "--directory",
    "--manifest-path",
    "--package-path",
    "--prefix",
    "-C",
];

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn paths(windows: bool) -> Paths<'static> {
        Paths {
            cwd: Path::new("/dev/repo"),
            home: Some(Path::new("/home/me")),
            windows,
        }
    }

    /// Where `command` worked, each place once, as this platform spells it.
    fn places(command: &str) -> Vec<PathBuf> {
        let input = json!({ "command": command });
        let mut found = worked("Bash", &input, paths(false));
        found.dedup();
        found
    }

    fn check(table: &[(&str, &[&str])]) {
        for (command, wanted) in table {
            let wanted: Vec<PathBuf> = wanted.iter().map(PathBuf::from).collect();
            assert_eq!(places(command), wanted, "{command}");
        }
    }

    #[test]
    fn follows_folders() {
        check(&[
            ("cargo build", &["/dev/repo"]),
            ("cd ../repo.1 && cargo build", &["/dev/repo.1"]),
            ("cd ../repo.1; cd src; make", &["/dev/repo.1/src"]),
            ("cd /dev/repo.1\ncargo +1.100 test", &["/dev/repo.1"]),
            ("cd ../repo.1 && \\\n  cargo test", &["/dev/repo.1"]),
            ("cd ../repo.1 && \\\n\\\n cargo test", &["/dev/repo.1"]),
            ("cd ~/repo.1 && npm test", &["/home/me/repo.1"]),
            ("cd '../a b' && make", &["/dev/a b"]),
            ("cd ../a\\ b && make", &["/dev/a b"]),
            ("cd \"../a b\"; make", &["/dev/a b"]),
            (
                "(cd ../repo.1 && make); make",
                &["/dev/repo.1", "/dev/repo"],
            ),
            ("cd ../repo.1 || exit 1; make", &["/dev/repo.1"]),
            ("if cd ../repo.1; then make; fi", &["/dev/repo.1"]),
            ("cd -- ../repo.1 2>&1 && make &", &["/dev/repo.1"]),
            // Each of these has a shell of its own.
            ("cd ../a && make & make", &["/dev/a", "/dev/repo"]),
            ("cd ../a &&\n make &\n make", &["/dev/a", "/dev/repo"]),
            ("cd ../a &&\n make\n make & make", &["/dev/a"]),
            ("cd ../a | cat; make", &["/dev/repo"]),
            ("cat x | cd ../a; make", &["/dev/repo"]),
            ("cd ../a; make | tail; make", &["/dev/a"]),
            (
                "if x; then cd ../a; make; else make; fi",
                &["/dev/a", "/dev/repo"],
            ),
            ("if x; then make; fi; make", &["/dev/repo"]),
        ]);
    }

    #[test]
    fn unknown_folders() {
        check(&[
            ("cd $DIR && make", &[]),
            ("cd \"${DIR}/x\" && make", &[]),
            ("cd \"$(git rev-parse --show-toplevel)\" && make", &[]),
            ("cd `pwd`; make", &[]),
            ("cd ../repo.* && make", &[]),
            ("cd ../repo.{1,2}; make", &[]),
            ("cd - && make", &[]),
            ("cd && make", &[]),
            ("cd ~other && make", &[]),
            ("pushd ../repo.1; popd; make", &[]),
            ("cd ../repo.1 || cd ../repo.2; make", &[]),
            ("false ||\n cd ../b; make", &[]),
            ("if x; then cd ../a; else cd ../b; fi; make", &[]),
            ("if x; then cd ../a; fi; make", &[]),
            ("case x in a) cd ../a;; b) cd ../b;; esac; make", &[]),
            ("for it in a b; do (cd $it; make); done", &[]),
            ("bash -c 'cd ../repo.1 && make'", &[]),
            // Known again from an absolute path on.
            (
                "cd $DIR; cd src; make; cd /dev/repo.1; make",
                &["/dev/repo.1"],
            ),
            ("cd $DIR; git -C /dev/repo.1 commit", &["/dev/repo.1"]),
            ("cd $DIR; git -C src commit", &[]),
        ]);
    }

    #[test]
    fn git_commands() {
        check(&[
            ("git -C ../repo.1 commit -m 'x; y'", &["/dev/repo.1"]),
            ("git -C .. -C repo.1 add .", &["/dev/repo.1"]),
            ("git -c a.b=c --no-pager rebase main", &["/dev/repo"]),
            ("git -C $DIR commit", &[]),
            ("git --git-dir=x --work-tree y add .", &[]),
            ("git --git-dir x add .", &[]),
            ("git --git-dir=/a/.git --work-tree=/a add .", &[]),
            (
                "git apply --check x; git add -n .; git commit --dry-run",
                &[],
            ),
            ("git commit -n -m x", &["/dev/repo"]),
            ("git -C ../repo.1 status; git diff; git log", &[]),
            ("git worktree add ../repo.1; git fetch; git push", &[]),
            ("git", &[]),
        ]);
    }

    #[test]
    fn build_tools() {
        check(&[
            ("cargo metadata; cargo tree; cargo --version", &[]),
            ("cargo -q t", &["/dev/repo"]),
            (
                "cargo build --manifest-path ../a/Cargo.toml",
                &["/dev/a/Cargo.toml"],
            ),
            (
                "cargo build --manifest-path=../a/Cargo.toml",
                &["/dev/a/Cargo.toml"],
            ),
            ("make -C ../a $X", &["/dev/a"]),
            ("make $X -C ../a", &["/dev/a"]),
            ("make -C $X", &[]),
            ("npm view left-pad; go version; npm ls", &[]),
            (
                "RUST_LOG=x timeout 20 caffeinate -i cargo test",
                &["/dev/repo"],
            ),
            ("env A=b /usr/bin/make", &["/dev/repo"]),
            ("A=$X RUSTFLAGS=\"$Y\" cargo test", &["/dev/repo"]),
            ("env -u A cargo test", &["/dev/repo"]),
            (
                "timeout -s KILL 60 cargo --color always test",
                &["/dev/repo"],
            ),
            ("cargo run -- --dir /x; npm test -- -C /x", &["/dev/repo"]),
            ("cargo -v test; pytest -v tests; ctest -V x", &["/dev/repo"]),
            ("command -v npm; npm -v; just --list; make -n", &[]),
            ("npm --prefix ../a ls; go doc fmt; npm outdated", &[]),
            ("npm --prefix ../a test", &["/dev/a"]),
            (
                "make --directory ../a; make --directory=../b",
                &["/dev/a", "/dev/b"],
            ),
            // The hook makes nothing of two worktrees.
            ("pytest a/b", &["/dev/repo", "/dev/repo/a/b"]),
            ("make --file=c/d", &["/dev/repo", "/dev/repo/c/d"]),
            // What it builds is not its own folder.
            ("cmake -S /a -B /a/b; cmake --build ../b; make -C/a", &[]),
            ("mvn -f ../a/pom.xml test; pytest ~/a", &[]),
            ("echo cargo build", &[]),
            ("patch -p1 < ../a.patch", &["/dev/repo"]),
        ]);
    }

    #[test]
    fn written_files() {
        check(&[
            ("sed -i '' s/a/b/ ../a/x.rs", &["/dev/a/x.rs"]),
            ("sed -i.bak -e s/a/b/ x.rs", &["/dev/repo/x.rs"]),
            ("perl -0pi -e 's/a/b/' x.rs", &["/dev/repo/x.rs"]),
            ("sed s/a/b/ ../a/x.rs -i", &["/dev/a/x.rs"]),
            (
                "tee ../a/x -a; cp -t ../a b; mv --target-directory=a b",
                &["/dev/a/x"],
            ),
            (
                "sed --quiet 1,5p x; sed --posix p x; sed --in-place p x",
                &["/dev/repo/x"],
            ),
            ("sed -n 1,5p ../a/x.rs; perl -Mstrict -e 'print 1'", &[]),
            (
                "cp a ../a/b; mv a $D; touch c",
                &["/dev/a/b", "/dev/repo/c"],
            ),
            ("echo a > ../a/b", &["/dev/a/b"]),
            ("echo a >> ../a/b 2>&1", &["/dev/a/b"]),
            ("echo a >| b &> c", &["/dev/repo/b", "/dev/repo/c"]),
            (
                "cat < in 2> /tmp/err | tee out",
                &["/tmp/err", "/dev/repo/out"],
            ),
            ("echo 'a > b' \"c > d\" a\\>b # > e", &[]),
            ("[[ a > b ]]; (( 2 > 1 )); echo $(( 2 > 1 ))", &[]),
            ("echo $(cat a > b) `c > d` <(e > f)", &[]),
            ("grep x > $F", &[]),
        ]);
    }

    #[test]
    fn here_documents() {
        let text = "cd ../x > y\nmake\n";
        check(&[
            (
                &format!("cd ../a; cat > b <<'E'\n{text}E\nmake"),
                &["/dev/a/b", "/dev/a"],
            ),
            (
                &format!("cat <<-E > b\n{text}\tE\nmake -C ../a"),
                &["/dev/repo/b", "/dev/a"],
            ),
            (
                &format!("cat <<A <<B\n{text}A\n{text}B\nmake"),
                &["/dev/repo"],
            ),
            (&format!("cat <<E\r\n{text}E\r\nmake"), &["/dev/repo"]),
            (&format!("cat <<E\n{text}"), &[]),
            ("cat <<< word; make", &["/dev/repo"]),
            (
                "gh pr create --body \"$(cat <<'E'\nIt doesn't ) work\nE\n)\"; cd ../a; make",
                &["/dev/a"],
            ),
        ]);
    }

    /// Nothing an agent types stops the hook.
    #[test]
    fn broken_commands() {
        let whole = "cd \"a b\" && (x $(y `z`) <<'E' > \\\n ${q} | w)\nE\n";
        for (at, _) in whole.char_indices() {
            let _ = places(&whole[at..]);
            let _ = places(&whole[..at]);
        }
        for command in [
            "",
            "(",
            ")",
            "'",
            "\"",
            "\\",
            "$",
            "$(",
            "${",
            "<<",
            ">",
            "&",
            "((",
            "\u{1f980}",
        ] {
            assert!(places(command).is_empty(), "{command}");
        }
        let deep = format!("make; {} make", "\"$(".repeat(20_000));
        assert_eq!(places(&deep), [PathBuf::from("/dev/repo")]);
        let long = format!(
            "cd ../a; make; echo '{}'; make -C ../b",
            "\u{1f980}".repeat(40_000)
        );
        assert_eq!(places(&long), [PathBuf::from("/dev/a")]);
    }

    #[test]
    fn edited_files() {
        let file = json!({ "file_path": "/dev/a/./b/../x.rs", "notebook_path": "/dev/n.ipynb" });
        let found = |tool| worked(tool, &file, paths(false));
        for tool in ["Edit", "Write", "MultiEdit"] {
            assert_eq!(found(tool), [PathBuf::from("/dev/a/x.rs")]);
        }
        assert_eq!(found("NotebookEdit"), [PathBuf::from("/dev/n.ipynb")]);
        assert!(found("Read").is_empty() && found("Grep").is_empty());
        assert!(worked("Bash", &json!({ "command": 1 }), paths(false)).is_empty());
        assert!(worked("Edit", &Value::Null, paths(false)).is_empty());
    }

    #[test]
    fn git_bash_drives() {
        let input = json!({ "command": "cd /c/dev/repo.1 && make; git -C /d commit" });
        let found = worked("Bash", &input, paths(true));
        assert_eq!(
            found,
            [PathBuf::from("c:/dev/repo.1"), PathBuf::from("d:/")]
        );
        let input = json!({ "command": "cd /dev/repo.1 && make" });
        let found = worked("Bash", &input, paths(true));
        assert_eq!(found, [PathBuf::from("/dev/repo.1")]);
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths() {
        let paths = Paths {
            cwd: Path::new(r"C:\dev\repo"),
            home: Some(Path::new(r"C:\Users\me")),
            windows: true,
        };
        for (command, wanted) in [
            (r"cd ../repo.1 && make", r"C:\dev\repo.1"),
            (r"cd 'C:\dev\repo.1' && make", r"C:\dev\repo.1"),
            (r"cd C:/dev/repo.1 && make", r"C:\dev\repo.1"),
            (r"cd ~/repo.1 && make", r"C:\Users\me\repo.1"),
        ] {
            let found = worked("Bash", &json!({ "command": command }), paths);
            assert_eq!(found, [PathBuf::from(wanted)], "{command}");
        }
        let file = json!({ "file_path": r"C:\dev\repo.1\x.rs" });
        let found = worked("Edit", &file, paths);
        assert_eq!(found, [PathBuf::from(r"C:\dev\repo.1\x.rs")]);
    }
}
