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
}

struct Shell<'a> {
    text: std::iter::Peekable<std::str::Chars<'a>>,
    paths: Paths<'a>,
    /// Where the next command runs, `None` once that is not known.
    dir: Option<PathBuf>,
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
                }
                ';' => self.done(&mut now),
                '|' => {
                    self.done(&mut now);
                    now.instead = self.text.next_if_eq(&'|').is_some();
                }
                '&' if self.text.next_if_eq(&'>').is_some() => self.redirect(&mut now),
                '&' => self.done(&mut now),
                '(' => {
                    self.done(&mut now);
                    if self.text.next_if_eq(&'(').is_some() {
                        // Arithmetic, where `>` compares.
                        self.skip_group(2);
                    } else {
                        self.outer.push(self.dir.clone());
                    }
                }
                ')' => {
                    self.done(&mut now);
                    if let Some(dir) = self.outer.pop() {
                        self.dir = dir;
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
        } else if self.text.next_if_eq(&'<').is_none() || self.text.next_if_eq(&'<').is_some() {
            // A file, or a word given as one.
            let _ = self.next_word();
        } else {
            let indented = self.text.next_if_eq(&'-').is_some();
            // An end that is not known hides the rest of the command.
            let end = self.next_word().unwrap_or_default();
            self.documents.push((end, indented));
        }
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
        (known && !matches).then_some(word)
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
        let Simple {
            words,
            writes,
            instead,
        } = std::mem::take(now);
        let mut words = words.as_slice();
        while let Some((first, rest)) = words.split_first() {
            if !first.as_deref().is_some_and(passes_on) {
                break;
            }
            words = rest;
            // Its own options, before the command it runs.
            while let Some((option, rest)) = words.split_first()
                && option.as_deref().is_some_and(is_option)
            {
                words = rest;
            }
        }
        let name = words.first().and_then(|word| word.as_deref());
        if name == Some("[[") {
            return;
        }
        for file in &writes {
            self.touches(Some(file));
        }
        let (Some(name), Some(args)) = (name, words.get(1..)) else {
            return;
        };
        let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
        match name.strip_suffix(".exe").unwrap_or(name) {
            // Which of the two it went to is not known.
            "cd" | "pushd" if instead => self.dir = None,
            "cd" | "pushd" => self.goes(args),
            "popd" => self.dir = None,
            "git" => self.git(args),
            "cargo" => self.cargo(args),
            "sed" | "gsed" | "perl" if args.iter().flatten().any(|it| edits_in_place(it)) => {
                self.touches(args.last());
            }
            "tee" | "cp" | "mv" | "touch" => self.touches(args.last()),
            "patch" => self.found.extend(self.dir.clone()),
            name if BUILDERS.contains(&name) => self.builds(args),
            _ => {}
        }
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
    fn touches(&mut self, file: Option<&Word>) {
        if let Some(Some(file)) = file {
            let found = self.under(self.dir.as_deref(), file);
            self.found.extend(found);
        }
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
                "--git-dir" | "--work-tree" => return,
                _ if word.starts_with('-') => {}
                _ if GIT_WORKS.contains(&word) => {
                    self.found.extend(dir);
                    return;
                }
                _ => return,
            }
        }
    }

    fn cargo(&mut self, args: &[Word]) {
        let mut names = args.iter().flatten();
        let first = names.find(|it| !it.starts_with(['+', '-']));
        if first.is_some_and(|it| CARGO_WORKS.contains(&it.as_str())) {
            self.builds(args);
        }
    }

    /// Note the folder a build tool with `args` works on.
    fn builds(&mut self, args: &[Word]) {
        let first = args.iter().flatten().next();
        if first.is_some_and(|it| BUILDERS_READ.contains(&it.as_str())) {
            return;
        }
        let folder = |word: &Word| {
            let word = word.as_deref()?;
            let rest = BUILDERS_FOLDER
                .iter()
                .find_map(|it| word.strip_prefix(it))?;
            let known = rest.is_empty() || rest.starts_with('=');
            known.then(|| rest.strip_prefix('=').map(str::to_owned))
        };
        let named = args.iter().enumerate();
        match named
            .filter_map(|(at, word)| Some((at, folder(word)?)))
            .next()
        {
            Some((_, Some(path))) => self.touches(Some(&Some(path))),
            Some((at, None)) => self.touches(args.get(at + 1)),
            None => self.found.extend(self.dir.clone()),
        }
    }
}

/// Words before a command that leave it the one that runs.
fn passes_on(word: &str) -> bool {
    const BEFORE: [&str; 17] = [
        "!",
        "{",
        "if",
        "then",
        "else",
        "elif",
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
    BEFORE.contains(&word) || is_assignment(word)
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
        || option.strip_prefix('-').is_some_and(|letters| {
            // The rest of the word is a value after one of these.
            let mut letters = letters.chars().take_while(|it| !"efmIM".contains(*it));
            letters.any(|it| it == 'i')
        })
}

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

/// What the first word after a build tool is when it only tells something.
const BUILDERS_READ: [&str; 14] = [
    "--help",
    "--version",
    "-V",
    "-h",
    "-v",
    "config",
    "env",
    "help",
    "info",
    "list",
    "ls",
    "show",
    "version",
    "view",
];

/// The options that name the folder a build tool works on, in place of the one it
/// runs in.
const BUILDERS_FOLDER: [&str; 7] = [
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
