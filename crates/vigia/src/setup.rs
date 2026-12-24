//! Claude Code's side of the notes: which of the server entry and the hooks it
//! has, and adding the ones it lacks on the reader's press.

use std::fs;
use std::io::{self, Read as _, Write as _};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use vigia_core::Registry;

/// The variable that moves Claude Code's own folder.
pub const CONFIG_DIR_VAR: &str = "CLAUDE_CONFIG_DIR";

/// The most of a hook's script that is read.
const SCRIPT_MAX: u64 = 64 * 1024;

/// How long `claude mcp add` may take. It answers in well under a second.
pub const PATIENCE: Duration = Duration::from_secs(10);

/// Where Claude Code keeps what it reads for one worktree.
#[derive(Debug, Clone)]
pub struct Files {
    /// The user's settings, the one file written here.
    pub settings: PathBuf,
    /// Claude Code's own state, where `claude mcp add` puts the server.
    pub state: PathBuf,
    home: PathBuf,
    workdir: PathBuf,
}

impl Files {
    /// The files for a pane on `workdir`, or `None` with no home to look in.
    #[must_use]
    pub fn of(
        workdir: &Path,
        windows: bool,
        lookup: impl Fn(&str) -> Option<String>,
    ) -> Option<Self> {
        let set = |name: &str| lookup(name).filter(|value| !value.is_empty());
        let moved = set(CONFIG_DIR_VAR).map(PathBuf::from);
        // As Node finds the home, which on Windows is never `HOME`.
        let home = set(if windows { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
        let home = home.or_else(|| moved.clone())?;
        Some(Self {
            settings: moved
                .clone()
                .unwrap_or_else(|| home.join(".claude"))
                .join("settings.json"),
            state: moved.unwrap_or_else(|| home.clone()).join(".claude.json"),
            home,
            workdir: workdir.to_owned(),
        })
    }

    /// Whether Claude Code is in use here: its folder exists, or `claude` is on
    /// `PATH`.
    #[must_use]
    pub fn in_use(&self, windows: bool, lookup: impl Fn(&str) -> Option<String>) -> bool {
        if self.settings.parent().is_some_and(Path::is_dir) {
            return true;
        }
        let names: &[&str] = if windows {
            &["claude.exe", "claude.cmd"]
        } else {
            &["claude"]
        };
        lookup("PATH").is_some_and(|path| {
            std::env::split_paths(&path)
                // An empty entry is the working directory, so the repository's.
                .filter(|folder| !folder.as_os_str().is_empty())
                .any(|folder| names.iter().any(|name| folder.join(name).is_file()))
        })
    }

    /// Every settings file whose hooks run here, the one that wins first.
    fn all_settings(&self) -> [PathBuf; 3] {
        let project = self.workdir.join(".claude");
        [
            project.join("settings.local.json"),
            project.join("settings.json"),
            self.settings.clone(),
        ]
    }
}

/// A hook the notes use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hook {
    /// Records a session as it starts.
    Start,
    /// Clears it as it ends.
    End,
    /// Says what is waiting, at each prompt.
    Prompt,
    /// Moves a session that changes directory.
    Moved,
    /// Moves a session that enters or leaves a worktree with a tool.
    Tool,
    /// Records an agent that a session starts.
    AgentStart,
    /// Finishes one, once it has its notes.
    AgentStop,
    /// Gives one its notes after a tool call.
    AgentStep,
}

impl Hook {
    /// Those for the agents a session starts.
    const AGENTS: [Self; 3] = [Self::AgentStart, Self::AgentStop, Self::AgentStep];

    const ALL: [Self; 8] = [
        Self::Start,
        Self::End,
        Self::Prompt,
        Self::Moved,
        Self::Tool,
        Self::AgentStart,
        Self::AgentStop,
        Self::AgentStep,
    ];

    /// What its matcher must cover, empty where Claude Code ignores one.
    fn needs(self) -> &'static [&'static str] {
        match self {
            Self::Start => &["startup", "resume", "clear", "compact", "fork"],
            Self::End => &["clear", "resume", "logout", "prompt_input_exit", "other"],
            Self::Prompt | Self::Moved => &[],
            Self::Tool => &["EnterWorktree", "ExitWorktree"],
            // Every type of agent, and every tool.
            Self::AgentStart | Self::AgentStop | Self::AgentStep => &["*"],
        }
    }

    fn event(self) -> &'static str {
        match self {
            Self::Start => "SessionStart",
            Self::End => "SessionEnd",
            Self::Prompt => "UserPromptSubmit",
            Self::Moved => "CwdChanged",
            Self::Tool | Self::AgentStep => "PostToolUse",
            Self::AgentStart => "SubagentStart",
            Self::AgentStop => "SubagentStop",
        }
    }

    fn word(self) -> &'static str {
        if matches!(self, Self::Prompt | Self::AgentStep) {
            "pending"
        } else {
            "register"
        }
    }

    /// The entry as `docs/NOTES.md` spells it.
    fn entry(self) -> String {
        let hooks = format!(
            r#""hooks": [{{ "type": "command", "command": "vigia mcp {}" }}]"#,
            self.word()
        );
        if self == Self::Tool {
            format!(r#"{{ "matcher": "{}", {hooks} }}"#, self.needs().join("|"))
        } else {
            format!("{{ {hooks} }}")
        }
    }
}

/// What the menu's Claude Code row and its four lines say.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Setup {
    /// The agent can read the notes.
    pub reads: bool,
    /// A note reaches a running session.
    pub reaches: bool,
    /// Open notes are mentioned at each prompt.
    pub mentions: bool,
    /// Notes follow the agent to its worktree.
    pub follows: bool,
    /// `disableAllHooks` is on, which a press does not change.
    pub hooks_off: bool,
    /// Why a file could not be read, when one could not.
    pub trouble: Option<String>,
    /// Claude Code is in use here. The shell says, since [`read`] is not asked.
    pub in_use: bool,
    missing: Vec<Hook>,
}

impl Setup {
    /// Whether everything is in place.
    #[must_use]
    pub fn ready(&self) -> bool {
        self.broken() == 0
    }

    /// How many of the four lines read `no`.
    #[must_use]
    pub fn broken(&self) -> usize {
        [self.reads, self.reaches, self.mentions, self.follows]
            .iter()
            .filter(|line| !**line)
            .count()
    }

    /// The row's value.
    #[must_use]
    pub fn value(&self) -> String {
        match self.broken() {
            _ if self.hooks_off => "hooks off".to_owned(),
            0 => "ready".to_owned(),
            4 => "not set up".to_owned(),
            some => format!("{some} to fix"),
        }
    }

    /// Whether notes reach a session: everything is in place, but for a `cd` that
    /// is followed only at the next prompt, and for the agents it starts.
    #[must_use]
    pub fn delivers(&self) -> bool {
        let beside = |hook: &Hook| *hook == Hook::Moved || Hook::AGENTS.contains(hook);
        let session = self.reads && self.reaches && self.mentions;
        session && self.missing.iter().all(beside)
    }

    /// Whether a press has anything to add.
    #[must_use]
    pub fn fixable(&self) -> bool {
        !self.reads || !self.missing.is_empty()
    }
}

/// What a press came to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fixed {
    /// The server was added.
    pub server: bool,
    /// The hooks that were added.
    pub hooks: Vec<Hook>,
    /// What could not be added, and why, in a few words each.
    pub refused: Vec<String>,
}

impl Fixed {
    /// Whether a session already open still lacks something: it loads a server
    /// only as it starts.
    #[must_use]
    pub fn needs_new_session(&self) -> bool {
        self.server
    }
}

/// Whether a session in `registry` answers, which shows that a hook registers
/// sessions, whichever file or plugin it came from.
pub fn registered(registry: &Registry, mut probe: impl FnMut(&str) -> io::Result<()>) -> bool {
    registry
        .list()
        .is_ok_and(|listed| listed.iter().any(|one| probe(&one.socket).is_ok()))
}

/// Read the setup. `registered` is [`registered`]'s answer.
#[must_use]
pub fn read(files: &Files, windows: bool, registered: bool) -> Setup {
    let mut trouble = None;
    let mut parsed = |path: &Path| match load(path) {
        Ok(value) => value,
        Err(why) => {
            trouble.get_or_insert(why);
            None
        }
    };
    let reads = serves(files, &mut parsed);
    let settings: Vec<Value> = files
        .all_settings()
        .iter()
        .filter_map(|path| parsed(path))
        .collect();
    let hooks_off = settings
        .iter()
        .find_map(|one| one.get("disableAllHooks")?.as_bool())
        .unwrap_or(false);
    if hooks_off {
        return Setup {
            reads,
            hooks_off,
            trouble,
            ..Setup::default()
        };
    }

    let has = |hook| settings.iter().any(|one| runs_hook(one, hook, files));
    let lacks: Vec<Hook> = Hook::ALL.into_iter().filter(|hook| !has(*hook)).collect();
    let lacks = |hook: Hook| lacks.contains(&hook);
    // Registered by a hook no file here holds: what supplies it is taken to
    // supply the end hook too. The prompt hook registers as well and has no end
    // hook beside it, so a file that holds that one rules this out.
    let elsewhere = registered && lacks(Hook::Start) && lacks(Hook::Prompt);
    let reaches = elsewhere || (!lacks(Hook::End) && (registered || !lacks(Hook::Start)));
    let mentions = !lacks(Hook::Prompt);
    // Elsewhere than on Windows the pane asks a registered session's own process
    // where it is, which shows everything but a `cd`.
    let moves = !lacks(Hook::Moved) && !Hook::AGENTS.into_iter().any(lacks);
    let follows = if windows {
        moves && !lacks(Hook::Tool)
    } else {
        reaches && (elsewhere || moves)
    };

    let mut wanted = Vec::new();
    if !reaches {
        wanted.extend([Hook::Start, Hook::End]);
    }
    if !mentions {
        wanted.push(Hook::Prompt);
    }
    if windows {
        wanted.extend([Hook::Moved, Hook::Tool]);
        wanted.extend(Hook::AGENTS);
    } else if !elsewhere {
        // The same place may supply these too.
        wanted.push(Hook::Moved);
        wanted.extend(Hook::AGENTS);
    }
    wanted.retain(|hook| lacks(*hook));
    Setup {
        in_use: false,
        reads,
        reaches,
        mentions,
        follows,
        hooks_off,
        trouble,
        missing: wanted,
    }
}

/// Add what is missing now: the server through `add_server`, the hooks to the
/// user's settings. Nothing else in that file changes, and one that does not
/// parse is left alone.
pub fn fix(
    files: &Files,
    windows: bool,
    registered: bool,
    add_server: impl FnOnce() -> Result<(), String>,
) -> Fixed {
    let now = read(files, windows, registered);
    let mut fixed = Fixed::default();
    if !now.reads {
        match add_server() {
            Ok(()) => fixed.server = true,
            Err(why) => fixed.refused.push(why),
        }
    }
    if !now.missing.is_empty() {
        match add_hooks(&files.settings, &now.missing) {
            Ok(()) => fixed.hooks = now.missing,
            Err(why) => fixed.refused.push(why),
        }
    }
    fixed
}

/// Have Claude Code add the server to its own file, which it rewrites as it
/// runs and so is not ours to edit.
///
/// # Errors
///
/// `claude` is not there, refuses, or does not answer in [`PATIENCE`].
pub fn add_server() -> Result<(), String> {
    let add = |program: &str| {
        let mut command = Command::new(program);
        command.args([
            "mcp", "add", "--scope", "user", "vigia", "--", "vigia", "mcp",
        ]);
        answer(command, PATIENCE)
    };
    match add("claude") {
        // npm installs a script there, which only its full name finds.
        Err(Refused::Absent) if cfg!(windows) => add("claude.cmd"),
        other => other,
    }
    .map_err(|why| why.to_string())
}

/// Why a command did not do what it was run for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// It is not on `PATH`.
    Absent,
    /// It did not finish in time, and was stopped.
    Silent,
    /// It failed, with the first line of what it said.
    Said(String),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Absent => f.write_str("claude is not on PATH"),
            Self::Silent => f.write_str("claude did not answer"),
            Self::Said(line) if line.is_empty() => f.write_str("claude failed"),
            Self::Said(line) => write!(f, "claude: {line}"),
        }
    }
}

/// Run `command` to its end, or stop it after `patience`.
///
/// # Errors
///
/// As [`Refused`] says.
pub fn answer(mut command: Command, patience: Duration) -> Result<(), Refused> {
    let until = Instant::now() + patience;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|why| match why.kind() {
            io::ErrorKind::NotFound => Refused::Absent,
            _ => Refused::Said(why.to_string()),
        })?;
    // On a thread, because a process the command leaves behind can hold the
    // pipe open after the command itself has ended.
    let (tx, rx) = mpsc::channel();
    if let Some(mut pipe) = child.stderr.take() {
        std::thread::spawn(move || {
            let mut said = Vec::new();
            let _ = pipe.read_to_end(&mut said);
            let _ = tx.send(said);
        });
    }
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(_)) => {
                let said = rx.recv_timeout(Duration::from_millis(200));
                let said = said.unwrap_or_default();
                let said = String::from_utf8_lossy(&said);
                let line = said.lines().map(str::trim).find(|line| !line.is_empty());
                let line = line.unwrap_or_default();
                return Err(Refused::Said(line.replace(char::is_control, "")));
            }
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Refused::Silent);
            }
        }
    }
}

/// The JSON at `path`, or `None` for a file that is missing or blank.
fn load(path: &Path) -> Result<Option<Value>, String> {
    match fs::read_to_string(path) {
        Ok(text) if text.trim().is_empty() => Ok(None),
        Ok(text) => parse(path, &text).map(Some),
        Err(why) if why.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(why) => Err(format!("{}: {why}", name_of(path))),
    }
}

fn parse(path: &Path, text: &str) -> Result<Value, String> {
    serde_json::from_str(text).map_err(|why| {
        format!(
            "{} does not parse, line {}",
            name_of(path),
            why.line().max(1)
        )
    })
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Whether any server Claude Code starts here is `vigia mcp`, under any name.
fn serves(files: &Files, parsed: &mut impl FnMut(&Path) -> Option<Value>) -> bool {
    let any = |holder: &Value| {
        holder
            .get("mcpServers")
            .and_then(Value::as_object)
            .is_some_and(|servers| servers.values().any(is_server))
    };
    let state = parsed(&files.state);
    // One spelling of a path on Windows, which has two.
    let plain = |path: &str| path.replace('\\', "/");
    let local = || {
        let here = plain(files.workdir.to_str()?);
        let projects = state.as_ref()?.get("projects")?.as_object()?;
        let mut found = projects.iter().filter(|(path, _)| plain(path) == here);
        Some(found.any(|(_, project)| any(project)))
    };
    state.as_ref().is_some_and(any)
        || local().unwrap_or(false)
        || parsed(&files.workdir.join(".mcp.json"))
            .as_ref()
            .is_some_and(any)
}

fn is_server(server: &Value) -> bool {
    let Some(command) = server.get("command").and_then(Value::as_str) else {
        return false;
    };
    let mut said = vec![command.to_owned()];
    for arg in strings(server.get("args")) {
        said.extend(words(arg));
    }
    matches!(said.as_slice(), [.., program, mcp] if is_vigia(program) && mcp == "mcp")
}

fn strings(list: Option<&Value>) -> impl Iterator<Item = &str> {
    list.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

/// Whether `settings` runs `hook` every time it is needed.
fn runs_hook(settings: &Value, hook: Hook, files: &Files) -> bool {
    let Some(groups) = settings
        .get("hooks")
        .and_then(|hooks| hooks.get(hook.event()))
        .and_then(Value::as_array)
    else {
        return false;
    };
    let runs = |group: &&Value| {
        group
            .get("hooks")
            .and_then(Value::as_array)
            .is_some_and(|handlers| handlers.iter().any(|one| calls(one, hook.word(), files)))
    };
    let matchers: Vec<&str> = groups
        .iter()
        .filter(runs)
        .map(|group| group.get("matcher").and_then(Value::as_str).unwrap_or(""))
        .collect();
    // Claude Code reads a matcher with any other character as a pattern. Of
    // those, only a list of whole names is understood; the rest count as no.
    let covers = |matcher: &str, value: &str| {
        let list = matcher
            .chars()
            .all(|letter| letter.is_ascii_alphanumeric() || "_- ,|".contains(letter));
        matches!(matcher, "" | "*" | ".*")
            || if list {
                matcher.split(['|', ',']).any(|one| one.trim() == value)
            } else {
                let bare = |one: &str| one.trim_matches(['^', '$', '(', ')']) == value;
                matcher.split('|').any(bare)
            }
    };
    !matchers.is_empty()
        && hook
            .needs()
            .iter()
            .all(|value| matchers.iter().any(|matcher| covers(matcher, value)))
}

/// Whether a hook's handler runs `vigia mcp <word>`, itself or in its script.
fn calls(handler: &Value, word: &str, files: &Files) -> bool {
    let Some(command) = handler.get("command").and_then(Value::as_str) else {
        return false;
    };
    // On a tool's event it narrows the hook, and on any other stops it.
    if handler.get("if").is_some() {
        return false;
    }
    let mut said = words(command);
    said.extend(strings(handler.get("args")).map(str::to_owned));
    says(&said, word)
        || said
            .iter()
            .filter_map(|one| script(one, files))
            .any(|text| {
                text.lines()
                    .filter(|line| !line.trim_start().starts_with('#'))
                    .any(|line| says(&words(line), word))
            })
}

fn says(said: &[String], word: &str) -> bool {
    said.windows(3)
        .any(|run| is_vigia(&run[0]) && run[1] == "mcp" && run[2] == word)
}

/// Whether `program` is `vigia`, bare or by any path to it.
fn is_vigia(program: &str) -> bool {
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
    name == "vigia" || name.eq_ignore_ascii_case("vigia.exe")
}

/// The text of the script `word` names, when it names one.
fn script(word: &str, files: &Files) -> Option<String> {
    let under = |name: &str| {
        word.strip_prefix(&format!("${name}/"))
            .or_else(|| word.strip_prefix(&format!("${{{name}}}/")))
    };
    let path = if let Some(rest) = word.strip_prefix("~/").or_else(|| under("HOME")) {
        files.home.join(rest)
    } else if let Some(rest) = under(CONFIG_DIR_VAR) {
        files.settings.with_file_name(rest)
    } else if let Some(rest) = under("CLAUDE_PROJECT_DIR") {
        files.workdir.join(rest)
    } else if word.contains(['/', '\\']) {
        files.workdir.join(word)
    } else {
        return None;
    };
    // Asked first, because opening a pipe or a device can wait forever.
    if !fs::metadata(&path).ok()?.is_file() {
        return None;
    }
    let mut text = Vec::new();
    let file = fs::File::open(&path).ok()?;
    file.take(SCRIPT_MAX).read_to_end(&mut text).ok()?;
    Some(String::from_utf8_lossy(&text).into_owned())
}

/// `line` split as a shell would, near enough to find a command in it: quotes
/// taken off, and `;`, `&`, `|` and brackets as words of their own.
fn words(line: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    let mut letters = line.chars().peekable();
    while let Some(letter) = letters.next() {
        match (quote, letter) {
            (Some(open), _) if letter == open => quote = None,
            (None, '"' | '\'') => quote = Some(letter),
            // Only before what it can escape, so a Windows path keeps its own.
            (None, '\\') if letters.peek().is_some_and(|next| " \"'".contains(*next)) => {
                word.extend(letters.next());
            }
            (None, _) if letter.is_whitespace() || ";&|()".contains(letter) => {
                if !word.is_empty() {
                    found.push(std::mem::take(&mut word));
                }
                if !letter.is_whitespace() {
                    found.push(letter.to_string());
                }
            }
            _ => word.push(letter),
        }
    }
    if !word.is_empty() {
        found.push(word);
    }
    found
}

/// Put `hooks` in the settings at `path` and nothing else.
fn add_hooks(path: &Path, hooks: &[Hook]) -> Result<(), String> {
    let refuse = |why: io::Error| format!("{}: {why}", name_of(path));
    let before = match fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(why) if why.kind() == io::ErrorKind::NotFound => None,
        Err(why) => return Err(refuse(why)),
    };
    let text = before.as_deref().unwrap_or_default();
    let after = with_hooks(path, text, hooks)?;
    land(path, before.as_deref(), &after).map_err(refuse)
}

/// `text` with `hooks` added, every other byte as it was.
fn with_hooks(path: &Path, text: &str, hooks: &[Hook]) -> Result<String, String> {
    let shape = || format!("{} has an unexpected shape", name_of(path));
    let blank = text.trim().is_empty();
    let mut out = if blank {
        "{}\n".to_owned()
    } else {
        text.to_owned()
    };
    let mut wanted = parse(path, &out)?;
    if !wanted.is_object() {
        return Err(shape());
    }
    if wanted.get("hooks").is_none() {
        insert(&mut out, &[], r#""hooks": {}"#).ok_or_else(shape)?;
        wanted["hooks"] = json!({});
    }
    for hook in hooks {
        let event = hook.event();
        let held = wanted["hooks"].as_object_mut().ok_or_else(shape)?;
        if !held.contains_key(event) {
            insert(&mut out, &["hooks"], &format!(r#""{event}": []"#)).ok_or_else(shape)?;
            held.insert(event.to_owned(), json!([]));
        }
        let entry = hook.entry();
        let list = held.get_mut(event).and_then(Value::as_array_mut);
        list.ok_or_else(shape)?.push(parse(path, &entry)?);
        insert(&mut out, &["hooks", event], &entry).ok_or_else(shape)?;
    }
    // What lands is what was meant: the same settings with these entries more.
    if parse(path, &out)? == wanted {
        Ok(out)
    } else {
        Err(shape())
    }
}

/// Add `item` at the end of the object or list at `at`, in the layout around
/// it. `text` must already parse.
fn insert(text: &mut String, at: &[&str], item: &str) -> Option<()> {
    let root = text.find(|letter: char| !letter.is_whitespace())?;
    let held = at.iter().try_fold(root, |open, key| {
        // The last of a repeated key, which is the one a parser keeps.
        let members = items(text, open)?;
        let member = members.into_iter().rev().find(|member| {
            string_end(text, member.start).is_some_and(|end| {
                serde_json::from_str::<String>(&text[member.start..end]).is_ok_and(|it| it == *key)
            })
        })?;
        let end = string_end(text, member.start)?;
        let colon = end + text[end..].find(':')?;
        Some(skip_space(text, colon + 1))
    })?;

    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let indent_of = |at: usize| {
        let line = text[..at].rfind('\n').map_or(0, |end| end + 1);
        let rest = &text[line..];
        &rest[..rest.len() - rest.trim_start_matches([' ', '\t']).len()]
    };
    let members = items(text, held)?;
    if let (Some(first), Some(last)) = (members.first(), members.last()) {
        let gap = if text[held..first.start].contains('\n') {
            format!(",{newline}{}", indent_of(first.start))
        } else {
            ", ".to_owned()
        };
        text.insert_str(last.end, &format!("{gap}{item}"));
        return Some(());
    }
    let close = skip_space(text, held + 1);
    let unit = items(text, root)?
        .first()
        .map(|first| indent_of(first.start))
        .filter(|unit| !unit.is_empty())
        .unwrap_or("  ");
    let outer = indent_of(held);
    let filled = format!("{newline}{outer}{unit}{item}{newline}{outer}");
    text.replace_range(held + 1..close, &filled);
    Some(())
}

/// Where each member of the object or list that opens at `open` sits. `None`
/// for anything else.
fn items(text: &str, open: usize) -> Option<Vec<Range<usize>>> {
    let bytes = text.as_bytes();
    if !matches!(bytes.get(open)?, b'{' | b'[') {
        return None;
    }
    let mut found = Vec::new();
    let mut start = skip_space(text, open + 1);
    let (mut at, mut depth) = (start, 0_usize);
    loop {
        match bytes.get(at)? {
            b'"' => {
                at = string_end(text, at)?;
                continue;
            }
            b'{' | b'[' => depth += 1,
            close @ (b'}' | b']' | b',') if depth == 0 => {
                let end = start + text[start..at].trim_end().len();
                if end > start {
                    found.push(start..end);
                }
                if *close != b',' {
                    return Some(found);
                }
                start = skip_space(text, at + 1);
            }
            b'}' | b']' => depth -= 1,
            _ => {}
        }
        at += 1;
    }
}

/// Just past the string that opens at `open`.
fn string_end(text: &str, open: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    if *bytes.get(open)? != b'"' {
        return None;
    }
    let mut at = open + 1;
    loop {
        match bytes.get(at)? {
            b'\\' => at += 2,
            b'"' => return Some(at + 1),
            _ => at += 1,
        }
    }
}

fn skip_space(text: &str, at: usize) -> usize {
    text.len() - text[at..].trim_start().len()
}

/// Put `after` at `path` through a temp file and a rename, if the file still
/// holds `before`. A save between that look and the rename is lost: closing
/// that needs a lock Claude Code would have to take too.
fn land(path: &Path, before: Option<&str>, after: &str) -> io::Result<()> {
    let target = crate::config::landing(path);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let mode = match fs::metadata(&target) {
        Ok(it) if it.permissions().readonly() => {
            return Err(io::Error::other("it is read-only"));
        }
        Ok(it) => Some(it.permissions()),
        Err(_) => None,
    };
    let temp = target.with_extension(format!("vigia-{}", std::process::id()));
    let written = (|| {
        let _ = fs::remove_file(&temp);
        let mut file = fs::File::create_new(&temp)?;
        // Before the content, which the old file may keep from other users.
        if let Some(mode) = mode {
            file.set_permissions(mode)?;
        }
        file.write_all(after.as_bytes())?;
        file.sync_all()?;
        drop(file);
        let now = match fs::read(&target) {
            Ok(bytes) => Some(bytes),
            Err(why) if why.kind() == io::ErrorKind::NotFound => None,
            Err(why) => return Err(why),
        };
        if now.as_deref() != before.map(str::as_bytes) {
            return Err(io::Error::other("it changed while being written"));
        }
        fs::rename(&temp, &target)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changed_file_kept() {
        // A save that lands after the read is not overwritten.
        let dir = std::env::temp_dir().join(format!("vigia-setup-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("a folder");
        let path = dir.join("settings.json");
        fs::write(&path, "{\"theirs\": 1}").expect("write");
        let landed = land(&path, Some("{}"), "{\"ours\": 1}");
        let kept = fs::read_to_string(&path).expect("read");
        let left = fs::read_dir(&dir).expect("list").count();
        fs::remove_dir_all(&dir).expect("remove");
        assert!(landed.is_err(), "a changed file was written over");
        assert_eq!(kept, "{\"theirs\": 1}");
        assert_eq!(left, 1, "the temp file was left behind");
    }

    #[test]
    fn words_split() {
        for (line, wanted) in [
            (
                r#""C:\Program Files\vigia.exe" mcp"#,
                vec![r"C:\Program Files\vigia.exe", "mcp"],
            ),
            (r"C:\bin\vigia.exe mcp", vec![r"C:\bin\vigia.exe", "mcp"]),
            (
                r"/my\ dir/vigia mcp||exit",
                vec!["/my dir/vigia", "mcp", "|", "|", "exit"],
            ),
            (r#""$HOME"/x.sh; y"#, vec!["$HOME/x.sh", ";", "y"]),
        ] {
            assert_eq!(words(line), wanted, "{line}");
        }
    }
}
