//! The pane's own settings, drawn where a reader can see them.

use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

use std::borrow::Cow;

use crate::input::{Action, Sheet};
use crate::setup::{Fixed, Setup};

/// One toggle the menu draws.
///
/// Each variant carries both the label and the action that flips it, so the row
/// a reader clicks and the key they could press instead cannot come apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    /// `f`.
    Follow,
    /// `r`.
    Rail,
    /// `s`.
    Single,
    /// `o`.
    Overview,
    /// `a`.
    Staged,
    /// `w`.
    Wrap,
    /// `c`.
    Notes,
    /// No key; the notes list has it too.
    AutoSend,
    /// No key; the config file alone.
    Icons,
    /// No key either.
    Links,
}

/// Every toggle, in the order the menu draws them.
///
/// The order is the reader's drawing: what the body is made of first, then what
/// a listed path carries. `b` is absent because where the pane stands is a
/// state rather than a setting, which is `SPEC.md` §11.2 B22's rule.
pub const SETTINGS: [Setting; 10] = [
    Setting::Follow,
    Setting::Rail,
    Setting::Single,
    Setting::Overview,
    Setting::Staged,
    Setting::Wrap,
    Setting::Notes,
    Setting::AutoSend,
    Setting::Icons,
    Setting::Links,
];

/// The row that sends each note as it is written, here and in the notes list.
pub const SENDS_EACH: &str = "Send each note as I write it";

/// The same where that does not fit.
pub const SENDS_SHORT: &str = "Send as I write";

/// What the state cell spells when a setting is on.
pub const ON: &str = "on";

/// And when it is off.
pub const OFF: &str = "off";

impl Setting {
    /// What the row spells.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Follow => "Follow changes",
            Self::Rail => "Left rail",
            Self::Single => "Single file",
            Self::Overview => "File list only",
            Self::Staged => "Staged changes",
            Self::Wrap => "Wrap lines",
            Self::Notes => "Notes",
            Self::AutoSend => SENDS_EACH,
            Self::Icons => "File icons",
            Self::Links => "Path links",
        }
    }

    /// The action that flips it, which is the same action its key sends.
    #[must_use]
    pub const fn action(self) -> Action {
        match self {
            Self::Follow => Action::ToggleFollow,
            Self::Rail => Action::ToggleRail,
            Self::Single => Action::ToggleSingle,
            Self::Overview => Action::ToggleOverview,
            Self::Staged => Action::ToggleStaged,
            Self::Wrap => Action::ToggleWrap,
            Self::Notes => Action::ToggleNotes,
            Self::AutoSend => Action::ToggleAutoSend,
            Self::Icons => Action::ToggleIcons,
            Self::Links => Action::ToggleLinks,
        }
    }

    /// Where it stands right now.
    #[must_use]
    pub const fn of(self, settings: Settings) -> bool {
        match self {
            Self::Follow => settings.follow,
            Self::Rail => settings.rail,
            Self::Single => settings.single,
            Self::Overview => settings.overview,
            Self::Staged => settings.staged,
            Self::Wrap => settings.wrap,
            Self::Notes => settings.notes,
            Self::AutoSend => settings.auto_send,
            Self::Icons => settings.icons,
            Self::Links => settings.links,
        }
    }
}

/// Every toggle the pane has, as it stands.
///
/// Not [`crate::Config`], which carries `hide` and has no `follow`: this is what
/// is true of the running pane, where that is what a file asked for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Settings {
    /// Whether the viewport is moving itself to what just changed.
    pub follow: bool,
    /// Whether the pinned list is beside the diff.
    pub rail: bool,
    /// Whether the diff is pinned to one file.
    pub single: bool,
    /// Whether the file list is drawn alone.
    pub overview: bool,
    /// Whether the staged run is drawn beside the unstaged one.
    pub staged: bool,
    /// Whether a long content line continues on the row below.
    pub wrap: bool,
    /// Whether the reader's notes draw their rows.
    pub notes: bool,
    /// Whether a note goes as it is written.
    pub auto_send: bool,
    /// Whether a listed path carries a file-type icon.
    pub icons: bool,
    /// Whether a listed path is an OSC 8 hyperlink.
    pub links: bool,
    /// The picture protocol, as an index into [`PROTOCOLS`].
    pub protocol: usize,
    /// Whether `VIGIA_PICTURES` holds it.
    pub protocol_env: bool,
    /// What `auto` picked, once the terminal has answered.
    pub protocol_auto: Option<crate::pictures::Picked>,
    /// Whether the update check runs.
    pub updates: bool,
    /// Whether `VIGIA_UPDATE` holds it.
    pub updates_env: bool,
    /// The glyph style, as an index into [`crate::config::GLYPHS`].
    pub glyphs: usize,
    /// Whether `VIGIA_GLYPHS` holds it.
    pub glyphs_env: bool,
    /// The rung `auto` stands for on this terminal.
    pub glyphs_auto: crate::Glyphs,
    /// Lines of the config file this version does not use, or `None` when the
    /// file does not parse.
    pub unused: Option<usize>,
}

/// The box's width in columns, on a pane wide enough.
pub const BOX_WIDTH: u16 = 64;
/// The box's height in rows, on a pane tall enough.
pub const BOX_HEIGHT: u16 = 16;

/// Whether a press outside the box closes the menu, as a press outside the
/// note box closes it, rather than doing nothing.
pub const OUTSIDE_CLOSES: bool = true;

/// The words the protocol row steps through, which are the config file's.
pub const PROTOCOLS: [&str; crate::config::PICTURES.len()] = crate::config::PICTURES;

/// What a value row draws in its column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Value {
    /// The word, as wide as the row allows.
    pub word: Cow<'static, str>,
    /// The word where the row has no room for [`Value::word`].
    pub short: Option<&'static str>,
    /// Whether a toggle is on; a value row is always drawn as on.
    pub on: bool,
    /// Whether an environment variable holds it.
    pub held: bool,
}

/// One row of a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    /// A toggle, with its state beside it.
    Toggle(Setting),
    /// The picture protocol, a value Space steps through.
    Protocol,
    /// The glyph style, a value Space steps through.
    Glyphs,
    /// The update check.
    Updates,
    /// Claude Code's setup for the notes, which Space completes. Last on its
    /// tab: its four lines are drawn under the tab's rows.
    Claude,
    /// Remove the config file's unused lines, which it counts.
    Cleanup,
    /// Put every setting back. No value.
    Reset,
}

/// The tabs, their names and their rows.
pub const TABS: [(&str, &[Row]); 5] = [
    (
        "View",
        &[
            Row::Toggle(Setting::Follow),
            Row::Toggle(Setting::Staged),
            Row::Toggle(Setting::Single),
            Row::Toggle(Setting::Overview),
        ],
    ),
    (
        "Look",
        &[
            // The rail and what is in it, then the diff, then the drawing style.
            Row::Toggle(Setting::Rail),
            Row::Toggle(Setting::Icons),
            Row::Toggle(Setting::Links),
            Row::Toggle(Setting::Wrap),
            Row::Glyphs,
        ],
    ),
    ("Pictures", &[Row::Protocol]),
    (
        "Notes",
        &[
            Row::Toggle(Setting::Notes),
            Row::Toggle(Setting::AutoSend),
            Row::Claude,
        ],
    ),
    ("App", &[Row::Updates, Row::Cleanup, Row::Reset]),
];

/// The most rows any tab has, with the lines under the `Claude Code` row, which
/// sizes the box on every tab.
pub const TALLEST: usize = {
    let (mut at, mut most) = (0, 0);
    while at < TABS.len() {
        let (rows, mut row) = (TABS[at].1, 0);
        let mut tall = rows.len();
        while row < rows.len() {
            if matches!(rows[row], Row::Claude) {
                tall += CLAUDE_LINES;
            }
            row += 1;
        }
        if tall > most {
            most = tall;
        }
        at += 1;
    }
    most
};

/// The rows of tab `tab`.
#[must_use]
pub fn rows(tab: usize) -> &'static [Row] {
    TABS.get(tab).map_or(&[], |(_, rows)| rows)
}

/// `count` lines, in words.
pub(crate) fn lines(count: usize) -> Cow<'static, str> {
    match count {
        1 => "1 line".into(),
        n => format!("{n} lines").into(),
    }
}

/// What the reset row spells.
pub const RESET: &str = "Reset to defaults";

impl Row {
    /// What the row spells.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Toggle(setting) => setting.label(),
            Self::Protocol => "Protocol",
            Self::Glyphs => "Glyphs",
            Self::Updates => "Update check",
            Self::Claude => "Claude Code",
            Self::Cleanup => "Clean up config",
            Self::Reset => RESET,
        }
    }

    /// What it spells where the whole label does not fit.
    #[must_use]
    pub const fn short(self) -> &'static str {
        match self {
            Self::Toggle(Setting::AutoSend) => SENDS_SHORT,
            _ => self.label(),
        }
    }

    /// The one line the description slot draws for it.
    #[must_use]
    pub const fn describe(self, settings: Settings) -> &'static str {
        match self {
            Self::Protocol if settings.protocol_env => {
                "Held by VIGIA_PICTURES. Unset it to choose here."
            }
            Self::Glyphs if settings.glyphs_env => "Held by VIGIA_GLYPHS. Unset it to choose here.",
            Self::Protocol
                if settings.protocol == 0
                    && matches!(
                        settings.protocol_auto,
                        Some(crate::pictures::Picked::Nothing)
                    ) =>
            {
                "Nothing this terminal can draw. Pictures show as text."
            }
            Self::Glyphs => match crate::Glyphs::named(settings.glyphs) {
                None => "Picked from the terminal. Space to choose.",
                Some(crate::Glyphs::Braille) => "Two-column dots. Most terminals draw these.",
                Some(crate::Glyphs::Octant) => {
                    "Solid cells. Needs a terminal that draws Unicode 16 octants."
                }
                Some(crate::Glyphs::Block) => "Plain blocks. The safest choice for older consoles.",
            },
            Self::Updates if settings.updates_env => {
                "Held by VIGIA_UPDATE. Unset it to choose here."
            }
            Self::Toggle(Setting::Follow) => "Jump to each change as it lands.",
            Self::Toggle(Setting::Staged) => "Show staged changes as well.",
            Self::Toggle(Setting::Single) => "Show one file at a time.",
            Self::Toggle(Setting::Overview) => "List the changed files, no diff.",
            Self::Toggle(Setting::Rail) => "Keep the file list beside the diff.",
            Self::Toggle(Setting::Wrap) => "Carry long lines onto the next row.",
            Self::Toggle(Setting::Icons) => "Show an icon for each file's type.",
            Self::Toggle(Setting::Links) => "Make paths clickable links.",
            Self::Toggle(Setting::Notes) => "Show the notes pinned to lines.",
            Self::Toggle(Setting::AutoSend) => "Off keeps your notes until you press S.",
            Self::Protocol => "Which image protocol draws pictures.",
            Self::Updates => "Look for a new release now and at launch.",
            // Menu::describe says it from the setup.
            Self::Claude => "",
            Self::Cleanup if matches!(settings.unused, Some(0)) => {
                "Nothing to remove: every line is in use."
            }
            Self::Cleanup => "Remove lines this version does not use: newer keys and typos.",
            Self::Reset => "Put every setting back as shipped.",
        }
    }

    /// What the value column draws for this row.
    #[must_use]
    pub fn value(self, settings: Settings) -> Option<Value> {
        let value = |word: &'static str, on, held| Value {
            word: word.into(),
            short: None,
            on,
            held,
        };
        match self {
            Self::Toggle(setting) => {
                let on = setting.of(settings);
                Some(value(if on { ON } else { OFF }, on, false))
            }
            Self::Protocol => Some(
                match (settings.protocol % PROTOCOLS.len(), settings.protocol_auto) {
                    (0, Some(picked)) => Value {
                        short: Some(PROTOCOLS[0]),
                        ..value(picked.auto_word(), true, settings.protocol_env)
                    },
                    (at, _) => value(PROTOCOLS[at], true, settings.protocol_env),
                },
            ),
            Self::Glyphs => Some(match crate::Glyphs::named(settings.glyphs) {
                Some(chosen) => value(chosen.word(), true, settings.glyphs_env),
                None => Value {
                    short: Some(crate::glyphs::WORDS[0]),
                    ..value(settings.glyphs_auto.auto_word(), true, settings.glyphs_env)
                },
            }),
            Self::Updates => Some(value(
                if settings.updates { ON } else { OFF },
                settings.updates,
                settings.updates_env,
            )),
            Self::Cleanup => Some(match settings.unused {
                // Held, as an environment variable holds a row: dim, and a press does nothing.
                None => value("", false, true),
                Some(0) => value("none", false, false),
                Some(count) => Value {
                    word: lines(count),
                    ..value("", true, false)
                },
            }),
            // Menu::value reads the setup.
            Self::Claude | Self::Reset => None,
        }
    }
}

/// What the pane knows of Claude Code's setup.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Claude {
    /// As last read, or `None` until the first read answers.
    pub setup: Option<Setup>,
    /// Whether a press is being carried out.
    pub fixing: bool,
    /// What the last press came to, until the menu opens again.
    pub fixed: Option<Fixed>,
}

impl Claude {
    /// The four lines under the row, and whether each works.
    #[must_use]
    pub fn lines(&self) -> Option<[(&'static str, bool); CLAUDE_LINES]> {
        let setup = self.setup.as_ref()?;
        Some([
            ("The agent can read your notes", setup.reads),
            ("A note reaches a running session", setup.reaches),
            ("Open notes are mentioned at each prompt", setup.mentions),
            ("Notes follow the agent to its worktree", setup.follows),
        ])
    }

    /// Whether a press has anything to do.
    #[must_use]
    pub fn fixable(&self) -> bool {
        !self.fixing && self.setup.as_ref().is_some_and(Setup::fixable)
    }

    fn value(&self) -> Option<Value> {
        if self.fixing {
            return Some(Value {
                word: "adding".into(),
                short: None,
                on: false,
                held: true,
            });
        }
        let setup = self.setup.as_ref()?;
        Some(Value {
            word: setup.value().into(),
            short: None,
            on: setup.ready(),
            held: false,
        })
    }

    fn describe(&self) -> Cow<'_, str> {
        if self.fixing {
            return "Adding what is missing.".into();
        }
        let Some(setup) = &self.setup else {
            return "".into();
        };
        match (&self.fixed, &setup.trouble) {
            (Some(fixed), _) if !fixed.refused.is_empty() => fixed.refused.join("; ").into(),
            (_, Some(why)) => why.as_str().into(),
            (Some(fixed), _) if fixed.needs_new_session() => {
                "Fixed. Agents you start from now on have it.".into()
            }
            (Some(fixed), _) if !fixed.hooks.is_empty() => "Fixed.".into(),
            _ if setup.hooks_off && setup.fixable() => {
                "Hooks are turned off in Claude Code's settings. Space adds the server.".into()
            }
            _ if setup.hooks_off => "Hooks are turned off in Claude Code's settings.".into(),
            _ if setup.ready() => "Your notes reach the agent.".into(),
            _ => "Space fixes it. Adds what is missing to Claude Code's settings.".into(),
        }
    }
}

/// How many lines say what works under the `Claude Code` row.
const CLAUDE_LINES: usize = 4;

/// Which of those lines the slot `offset` rows down a window of `slots` draws
/// on tab `tab`. All of them or none: a part of the list would read as the
/// whole.
#[must_use]
pub fn claude_line(tab: usize, slots: usize, offset: usize) -> Option<usize> {
    let rows = rows(tab);
    let line = offset.checked_sub(rows.len())?;
    (rows.last() == Some(&Row::Claude) && slots >= rows.len() + CLAUDE_LINES && line < CLAUDE_LINES)
        .then_some(line)
}

/// Where the reader is inside the menu, which is all that survives between frames.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Caret {
    /// The tab it is on, as an index into [`TABS`].
    pub tab: usize,
    /// The row it is on, as an index into the tab's rows.
    pub at: usize,
    /// The first row the window shows.
    pub top: usize,
}

/// The menu as one frame draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    /// Where the reader is inside it.
    pub caret: Caret,
    /// What the rows say.
    pub settings: Settings,
    /// Why the config file does not parse, which the cleanup row says in place
    /// of its description.
    pub refused: Option<String>,
    /// What the `Claude Code` row and its lines say.
    pub claude: Claude,
}

impl Menu {
    /// What the value column draws for `row`.
    #[must_use]
    pub fn value(&self, row: Row) -> Option<Value> {
        match row {
            Row::Claude => self.claude.value(),
            row => row.value(self.settings),
        }
    }

    /// The description line under the menu while the caret is on `row`.
    #[must_use]
    pub fn describe(&self, row: Row) -> Cow<'_, str> {
        match (&self.refused, row) {
            // An error can span lines, as the regex engine's does.
            (Some(why), Row::Cleanup) => {
                why.split_whitespace().collect::<Vec<_>>().join(" ").into()
            }
            (_, Row::Claude) => self.claude.describe(),
            _ => row.describe(self.settings).into(),
        }
    }
}

impl Caret {
    /// On `row`, on the tab that holds it.
    #[must_use]
    pub fn on(row: Row) -> Self {
        let place = TABS.iter().enumerate().find_map(|(tab, (_, rows))| {
            let at = rows.iter().position(|held| *held == row)?;
            Some((tab, at))
        });
        let (tab, at) = place.unwrap_or_default();
        Self { tab, at, top: 0 }
    }

    /// The window's first row, clamped so the caret is always drawn.
    #[must_use]
    pub fn window(self, rows: usize) -> usize {
        let of = self::rows(self.tab).len();
        if rows == 0 || rows >= of {
            return 0;
        }
        let top = self.top.min(of - rows);
        if self.at < top {
            self.at
        } else if self.at >= top + rows {
            self.at + 1 - rows
        } else {
            top
        }
    }

    /// Where `by` rows from here lands, clamped at both ends.
    #[must_use]
    pub fn stepped(self, by: isize) -> usize {
        let last = self::rows(self.tab).len().saturating_sub(1);
        self.at.saturating_add_signed(by).min(last)
    }

    /// The same caret on another tab, wrapping at both ends.
    #[must_use]
    pub fn tabbed(self, to: usize) -> Self {
        Self {
            tab: to % TABS.len(),
            at: 0,
            top: 0,
        }
    }
}

/// What one terminal event means while the menu is open.
///
/// The mode is deliberately narrow. Four keys change meaning and every other one
/// reaches the map underneath, so a reader who knows the letters keeps them and
/// the arrows are a second way in rather than a replacement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuRoute {
    /// Move the caret by this many rows, negative for up.
    Move(isize),
    /// Flip the row the caret is on.
    Flip,
    /// Flip the row this many rows down the drawn window.
    Row(u16),
    /// Move to the tab this many along, negative for back.
    Tab(isize),
    /// Move to this tab.
    TabTo(usize),
    /// Change the caret's row this way: back for negative.
    Change(isize),
    /// Put the menu away and do nothing else with the event.
    Close,
    /// The menu's own, and it means nothing: a press on its frame, a key's
    /// release.
    Inert,
    /// Not the menu's to answer.
    Through,
}

/// Where `event` goes while the menu is drawn over `over`.
///
/// A press outside it closes it, which is the gestures sheet's rule rather than
/// the note box's: both are overlays over cells that are already drawn, and
/// neither holds anything a reader could lose by clicking away.
#[must_use]
pub fn menu_route(event: &Event, over: Option<Sheet>) -> MenuRoute {
    match event {
        Event::Key(key) => key_route(key, over.is_some()),
        Event::Mouse(mouse) => mouse_route(mouse, over),
        _ => MenuRoute::Through,
    }
}

/// The four keys the mode owns, and everything else passing through.
///
/// `drawn` is the whole of what makes this a mode rather than a state: a pane too
/// short for the box keeps the request the way `rail on` below 134 columns does,
/// and a request that is not on screen may not take the arrows. Otherwise a reader
/// presses `m`, sees nothing, and loses scrolling with no way to know why. `Esc`
/// is the exception and closes either way, so the state cannot be stuck.
fn key_route(key: &KeyEvent, drawn: bool) -> MenuRoute {
    if key.kind == KeyEventKind::Release {
        return MenuRoute::Inert;
    }
    // Before the modifier check: Shift-Tab arrives as `BackTab` with SHIFT held.
    match key.code {
        KeyCode::Tab if drawn => return MenuRoute::Tab(1),
        KeyCode::BackTab if drawn => return MenuRoute::Tab(-1),
        _ => {}
    }
    // The menu is modal. The quit keys still quit and `Ctrl-L` still redraws; every other key the menu does not own does
    // nothing while the box is drawn.
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        return if matches!(key.code, KeyCode::Char('c' | 'd' | 'l')) || !drawn {
            MenuRoute::Through
        } else {
            MenuRoute::Inert
        };
    }
    match key.code {
        KeyCode::Esc => MenuRoute::Close,
        KeyCode::Char('m') if drawn => MenuRoute::Close,
        KeyCode::Char('q') => MenuRoute::Through,
        _ if !drawn => MenuRoute::Through,
        KeyCode::Down => MenuRoute::Move(1),
        KeyCode::Up => MenuRoute::Move(-1),
        KeyCode::Left => MenuRoute::Change(-1),
        KeyCode::Right => MenuRoute::Change(1),
        // `Space` toggles a list row in every toolkit there is. `Enter` is
        // universal for the same act and stays bound, but the edge names
        // `Space`, because `Enter` already means *commit* on this pane.
        KeyCode::Char(' ') | KeyCode::Enter => MenuRoute::Flip,
        _ => MenuRoute::Inert,
    }
}

/// A press inside the box is the box's; anywhere else closes it.
fn mouse_route(mouse: &MouseEvent, over: Option<Sheet>) -> MenuRoute {
    let Some(over) = over else {
        return MenuRoute::Through;
    };
    let inside = over.covers(mouse.column, mouse.row);
    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) if inside => {
            if (mouse.column, mouse.row) == over.close {
                return MenuRoute::Close;
            }
            if let Some(hit) = over.strip.hit(mouse.column, mouse.row) {
                return match hit {
                    crate::input::StripHit::Tab(to) => MenuRoute::TabTo(to),
                    crate::input::StripHit::Step(by) => MenuRoute::Tab(by),
                };
            }
            over.row_at(mouse.row)
                .map_or(MenuRoute::Inert, MenuRoute::Row)
        }
        MouseEventKind::Down(_) if !inside => {
            if OUTSIDE_CLOSES {
                MenuRoute::Close
            } else {
                MenuRoute::Inert
            }
        }
        MouseEventKind::ScrollDown if inside => MenuRoute::Move(1),
        MouseEventKind::ScrollUp if inside => MenuRoute::Move(-1),
        // Outside it the wheel scrolls the diff behind, as the note box's does.
        _ => MenuRoute::Through,
    }
}
