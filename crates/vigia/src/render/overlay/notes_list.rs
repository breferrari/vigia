//! The notes list, with the list of agents and the question drawn over it.

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use vigia_core::Status;

use super::menu::overlay_counter;
use super::{MENU_EDGE_RULE, overlay_target, row_ink};
use crate::glyphs::Glyphs;
use crate::input::{Hovered, NotesCells, Sheet, Token};
use crate::menu::{OFF, ON, SENDS_EACH, SENDS_SHORT};
use crate::notes_list::{Layout, Line, NotesMenu, PickLine, can_go, chosen, counted, pick_lines};
use crate::outbox::{Entry, Outbox, Post, name_within};
use crate::render::footer::Footer;
use crate::render::header::tray_token;
use crate::render::layout::margins_of;
use crate::render::text::{clipped, widest_fitting_or_last, width_of};
use crate::render::{CARET, Chrome, OPENED, OPENS, Painter};
use crate::view::View;

/// The widest the list is drawn, and the narrowest.
const WIDTH: (u16, u16) = (70, 30);

/// Where a line's text starts from the list's left edge. The caret hangs two
/// columns inside it.
const INSET: u16 = 4;

/// Columns from the end of a line's text to the list's right edge, its frame
/// included.
const OUTSET: u16 = 3;

/// Rows the frame takes.
const FRAME: u16 = 2;

/// The state column, the place column at its widest, and the gaps around them.
const STATE: usize = 15;
const PLACE: usize = 14;
const GAP: usize = 2;

/// The fewest columns a note's own words keep before the place gives way.
const WORDS: usize = 16;

/// The word on a note that waits, and what it says under the pointer.
const WAITS: &str = "to send";
const SENDS: &str = "send";

/// The list of agents: its width, and where a name and what it means start.
const AGENTS: u16 = 46;
const AGENT: (u16, usize) = (4, 15);
const MEANS: (u16, usize) = (21, 21);

/// What is said of an agent elsewhere whose notes server is an older one.
const OUTDATED: &str = "needs a new session";

/// The question: its width, its height with air and without, and where its
/// answers start from its left edge.
const QUESTION: u16 = 48;
const ASK_ROWS: (u16, u16) = (8, 5);
const KEEP: &str = "Keep them";
const CLEAR: &str = "Clear them";

/// The question's title, on its top edge.
const ASK_SPLICE: &str = " clear notes ";

/// Where the list is drawn and what is open over it.
pub(in crate::render) struct ListPlan {
    /// The list's own box, from the row under the header.
    pub(in crate::render) area: Rect,
    /// The header's count, when the header draws it.
    notch: Option<Token>,
    layout: Layout,
    /// What the Send row says, and the agent at its end.
    send: (String, String),
    /// The agent list's box, and the first of its lines drawn.
    agents: Option<(Rect, usize)>,
    /// The question's box.
    question: Option<Rect>,
}

impl ListPlan {
    /// The first column of every line's text, and the one after its last.
    fn span(&self) -> (u16, u16) {
        (
            self.area.x + INSET,
            self.area.x + self.area.width.saturating_sub(OUTSET),
        )
    }

    /// The screen row the line `offset` down is drawn on.
    fn row(&self, offset: usize) -> u16 {
        let offset = u16::try_from(offset).unwrap_or(u16::MAX);
        self.first().saturating_add(offset)
    }

    fn first(&self) -> u16 {
        self.area.y + 1 + u16::from(self.layout.air)
    }

    fn who(&self) -> Token {
        let width = u16::try_from(width_of(&self.send.1)).unwrap_or(0);
        Token {
            left: self.span().1.saturating_sub(width),
            row: self.first(),
            width,
        }
    }

    /// The question's answers: keep, then clear, each with its caret's columns.
    fn answers(&self) -> Option<[Token; 2]> {
        let area = self.question?;
        let row = area.y + area.height - if area.height == ASK_ROWS.0 { 3 } else { 2 };
        let second = if area.width == QUESTION { 19 } else { 16 };
        let answer = |from: u16, label: &str| Token {
            left: area.x + from,
            row,
            width: u16::try_from(width_of(label)).unwrap_or(0) + 2,
        };
        Some([answer(3, KEEP), answer(second, CLEAR)])
    }

    /// The cells a pointer is told about.
    pub(in crate::render) fn target(&self, menu: &NotesMenu) -> NotesCells {
        let mut list = overlay_target(self.area, (self.area.x, self.area.y));
        list.first = self.first();
        list.rows = u16::try_from(self.layout.lines()).unwrap_or(u16::MAX);
        let held = menu.outbox.held();
        let waiting = held
            .min(self.layout.top + self.layout.shown)
            .saturating_sub(self.layout.top);
        let end = self.span().1;
        let wide = u16::try_from(WAITS.len()).unwrap_or(0);
        NotesCells {
            list,
            layout: self.layout,
            who: self.who(),
            waiting: (
                self.row(self.layout.notes_at()),
                u16::try_from(waiting).unwrap_or(u16::MAX),
            ),
            words: (end.saturating_sub(wide), end),
            agents: self.agents.map(|(area, _)| agents_target(area)),
            agents_top: self.agents.map_or(0, |(_, top)| top),
            answers: self.answers(),
        }
    }

    /// Everything the list covers, for the marks that stay off it.
    pub(in crate::render) fn covers(&self) -> Rect {
        self.agents
            .map_or(self.area, |(agents, _)| self.area.union(agents))
    }
}

fn agents_target(area: Rect) -> Sheet {
    let mut sheet = overlay_target(area, (area.x, area.y));
    sheet.first = area.y + 1;
    sheet.rows = area.height.saturating_sub(FRAME);
    sheet
}

/// What the Send row says and who it names, in `room` columns. The agent's name
/// is cut before the count is, and the count's second half goes first.
fn send_words(outbox: &Outbox, picking: bool, room: usize) -> (String, String) {
    let due = outbox.due();
    let notes = counted(due.ids.len());
    let said = match (due.ids.len(), due.moved) {
        (0, _) => [
            "Nothing new to send".to_owned(),
            "Nothing to send".to_owned(),
        ],
        (n, moved) if n == moved => [format!("Move {notes}"), format!("Move {notes}")],
        (_, 0) => [format!("Send {notes}"), format!("Send {notes}")],
        (_, moved) => [
            format!("Send {notes}, {moved} from another agent"),
            format!("Send {notes}"),
        ],
    };
    let who = outbox.who();
    let mark = if picking { OPENED } else { OPENS };
    let whole = width_of(&said[0]) + GAP + width_of(&who) + 2 <= room;
    let said = if whole { &said[0] } else { &said[1] };
    let left = room.saturating_sub(width_of(said) + GAP + 2);
    (said.clone(), format!("{} {mark}", clipped(&who, left)))
}

/// The list's plan, or `None` on a pane that cannot hold it.
pub(in crate::render) fn list_plan(
    area: Rect,
    footer_rows: u16,
    margins: (u16, u16),
    notch: Option<Token>,
    menu: &NotesMenu,
) -> Option<ListPlan> {
    let count = menu.outbox.entries().len();
    let right = (area.x + area.width).saturating_sub(margins.1);
    let left = (area.x + margins.0.saturating_sub(1)).max(right.saturating_sub(WIDTH.0));
    let width = right.saturating_sub(left);
    let body = usize::from(area.height.saturating_sub(1 + footer_rows));
    if width < WIDTH.1 || count == 0 {
        return None;
    }
    let bare = Layout {
        air: false,
        top: 0,
        shown: 0,
    };
    let airy = Layout { air: true, ..bare };
    // The frame, and with air a blank row under its top edge.
    let frame = usize::from(FRAME);
    let spare = |layout: Layout| body.checked_sub(layout.lines() + frame + usize::from(layout.air));
    let (layout, spare) = [airy, bare].into_iter().find_map(|layout| {
        spare(layout)
            .filter(|spare| *spare > 0)
            .map(|it| (layout, it))
    })?;
    // Up to about half the pane, so the diff stays in sight under it.
    let half = (usize::from(area.height) / 2).saturating_sub(4).max(3);
    let shown = count.min(half).min(spare);
    let top = match menu.list.line(&menu.outbox) {
        Line::Note(at) => menu.list.top.clamp((at + 1).saturating_sub(shown), at),
        Line::Shown | Line::AutoSend => menu.list.top,
        Line::Send | Line::Clear => 0,
    }
    .min(count - shown);
    let layout = Layout {
        top,
        shown,
        ..layout
    };
    let rows = layout.lines() + frame + usize::from(layout.air);
    let list = Rect {
        x: left,
        y: area.y + 1,
        width,
        height: u16::try_from(rows).unwrap_or(u16::MAX),
    };
    let room = usize::from(width.saturating_sub(INSET + OUTSET));
    let mut plan = ListPlan {
        area: list,
        notch: notch.filter(|token| token.left > left && token.left + token.width + 1 < right),
        layout,
        send: send_words(
            &menu.outbox,
            menu.list.picking(&menu.outbox).is_some(),
            room,
        ),
        agents: None,
        question: None,
    };
    plan.agents = menu.list.picking(&menu.outbox).map(|caret| {
        let lines = pick_lines(menu.outbox.agents());
        let y = plan.first() + 1;
        // From its own top edge to the last row over the footer.
        let fit = (area.y + area.height)
            .saturating_sub(footer_rows + y + FRAME)
            .max(1);
        let drawn = lines.len().min(usize::from(fit));
        let at = lines
            .iter()
            .position(|line| *line == PickLine::Choice(caret))
            .unwrap_or(0);
        let width = AGENTS.min(width);
        let agents = Rect {
            x: right.saturating_sub(1 + width).max(left),
            y,
            width,
            height: u16::try_from(drawn).unwrap_or(fit) + FRAME,
        };
        (agents, (at + 1).saturating_sub(drawn))
    });
    plan.question = menu.list.asking().map(|_| {
        let under = u16::try_from(body).unwrap_or(u16::MAX);
        let height = if under >= ASK_ROWS.0 {
            ASK_ROWS.0
        } else {
            ASK_ROWS.1
        };
        let width = QUESTION.min(width);
        Rect {
            x: left + (list.width - width) / 2,
            y: (list.y + 4).min((list.y + under).saturating_sub(height)),
            width,
            height,
        }
    });
    Some(plan)
}

/// The plan for this chrome, with the header's count it opens under.
pub(in crate::render) fn list_drawn(
    area: Rect,
    footer_rows: u16,
    chrome: &Chrome,
    view: &View,
) -> Option<ListPlan> {
    let menu = chrome.notes_list.as_ref()?;
    let margins = margins_of(area.width);
    let notch = tray_token(area, chrome, view, margins);
    list_plan(area, footer_rows, margins, notch, menu)
}

/// The word the last change was to, for its arrival to run over: the agent on
/// the Send row, or the setting's own.
#[must_use]
pub fn notes_list_cell(area: Rect, chrome: &Chrome, view: &View) -> Option<Rect> {
    let menu = chrome.notes_list.as_ref()?;
    let footer = Footer::plan(area, chrome, view.files).height();
    let plan = list_drawn(area, footer, chrome, view)?;
    match menu.list.line(&menu.outbox) {
        Line::Send => {
            let who = plan.who();
            Some(Rect::new(who.left, who.row, who.width.saturating_sub(2), 1))
        }
        line @ (Line::Shown | Line::AutoSend) => {
            let (on, up) = if line == Line::Shown {
                (menu.shown, 2)
            } else {
                (menu.auto_send, 1)
            };
            let width = u16::try_from(word_of(on).len()).unwrap_or(0);
            let left = plan.span().1.saturating_sub(width);
            Some(Rect::new(
                left,
                plan.row(plan.layout.lines() - up),
                width,
                1,
            ))
        }
        Line::Clear | Line::Note(_) => None,
    }
}

const fn word_of(on: bool) -> &'static str {
    if on { ON } else { OFF }
}

/// The word on a note's line in `room` columns: what became of it, after the
/// agent it is with when that is not the one the Send row names. With nobody
/// named there, that is one in another folder.
fn state_of(entry: &Entry, outbox: &Outbox, room: usize) -> String {
    let another = |session: &str| match outbox.target() {
        Some(target) => target.id != session,
        None => outbox
            .agents()
            .iter()
            .any(|it| it.id == session && it.elsewhere.is_some()),
    };
    match &entry.post {
        Post::With {
            agent,
            ended: false,
        } if another(&agent.session) => {
            const WITH: &str = "with ";
            if entry.note.status != Status::Open {
                return entry.word_within(None, room);
            }
            name_within(&agent.name, room.saturating_sub(WITH.len()))
                .map_or_else(|| "sent".to_owned(), |name| format!("{WITH}{name}"))
        }
        // With no agent named, none is another.
        Post::With { agent, .. } => entry.word_within(
            outbox
                .agents()
                .iter()
                .find(|it| it.id == agent.session)
                .or(outbox.auto()),
            room,
        ),
        _ => entry.word_within(None, room),
    }
}

/// The columns a note's line gives its state and its place, in `room`, with
/// `widest` what the longest state asks for.
fn columns(widest: usize, room: usize) -> (usize, usize) {
    let place = PLACE.min(room / 4);
    let left = room.saturating_sub(WORDS + GAP + place + 1);
    if left >= STATE {
        return (widest.clamp(STATE, left), place);
    }
    (widest.min(STATE).min(room / 2), 0)
}

impl Painter<'_> {
    /// The notes list, dropped from the header's count, then what is open over
    /// it.
    pub(in crate::render) fn notes_list(&mut self, plan: &ListPlan, menu: &NotesMenu) {
        let area = plan.area;
        let dim = self.theme.chrome_dim;
        self.blank(area, dim);
        self.drop_top(area, plan.notch);
        self.sheet_pipes_over(area, area.y + 1);
        let entries = menu.outbox.entries();
        let (x, end) = plan.span();
        // Over all of them, so the columns stay where they are as it scrolls.
        let states = entries
            .iter()
            .map(|entry| state_of(entry, &menu.outbox, usize::MAX));
        let widest = states.map(|it| width_of(&it)).max().unwrap_or(0);
        let columns = columns(widest, usize::from(end.saturating_sub(x)));
        for offset in 0..plan.layout.lines() {
            if let Some(line) = plan.layout.line(offset) {
                self.notes_line(plan, menu, line, plan.row(offset), columns);
            }
        }
        let room = usize::from(area.width).saturating_sub(2 + MENU_EDGE_RULE);
        let counter = if plan.layout.shown < entries.len() {
            let (top, shown) = (plan.layout.top, plan.layout.shown);
            format!(" {}", overlay_counter(top, shown, entries.len()))
        } else {
            String::new()
        };
        let hints = hints_of(menu);
        let hint = widest_fitting_or_last(&hints, room.saturating_sub(width_of(&counter)));
        self.box_edge(
            area.x,
            area.y + area.height - 1,
            usize::from(area.width),
            self.corners(false),
            (hint, &counter),
            dim,
        );
        if let Some((agents, top)) = plan.agents {
            self.notes_agents(agents, top, menu);
        }
        if let Some(question) = plan.question {
            self.notes_question(question, plan.answers(), menu);
        }
    }

    fn notes_line(
        &mut self,
        plan: &ListPlan,
        menu: &NotesMenu,
        line: Line,
        y: u16,
        (state, place): (usize, usize),
    ) {
        let (x, end) = plan.span();
        let room = usize::from(end.saturating_sub(x));
        let (dim, plain) = (self.theme.chrome_dim, self.theme.chrome);
        let on = menu.list.line(&menu.outbox) == line;
        let ink = row_ink(self.theme, on, self.hovered == Some(Hovered::NotesRow(y)));
        let word_hovered = self.hovered == Some(Hovered::NotesWord(y));
        if on {
            self.put(x - 2, y, CARET, 1, plain);
        }
        let outbox = &menu.outbox;
        match line {
            Line::Send => {
                let (said, who) = &plan.send;
                let idle = outbox.due().ids.is_empty() && !on;
                self.put(x, y, said, room, if idle { dim } else { ink });
                let at = plan.who();
                let ink = if word_hovered {
                    self.theme.path_hover
                } else {
                    plain
                };
                self.put(at.left, y, who, usize::from(at.width), ink);
            }
            Line::Clear => {
                let said = format!("Clear {}…", counted(outbox.entries().len()));
                self.put(x, y, &said, room, ink);
            }
            Line::Shown | Line::AutoSend => {
                let (said, set) = if line == Line::Shown {
                    ("Show notes in the code", menu.shown)
                } else {
                    let whole = width_of(SENDS_EACH) + GAP + OFF.len() <= room;
                    let said = if whole { SENDS_EACH } else { SENDS_SHORT };
                    (said, menu.auto_send)
                };
                let word = word_of(set);
                let state = if set {
                    self.theme.added
                } else {
                    self.theme.removed
                };
                self.put_marked(x, y, said, room - 4, ink);
                let width = u16::try_from(word.len()).unwrap_or(0);
                self.put(end - width, y, word, word.len(), state);
            }
            Line::Note(at) => {
                let entry = &outbox.entries()[at];
                let placed = if place > 0 { place + 1 } else { 0 };
                let own = room.saturating_sub(GAP + placed + state);
                // A note of several lines is one line here.
                let body = entry.note.body.split_whitespace().collect::<Vec<_>>();
                self.put_marked(x, y, &body.join(" "), own, ink);
                if place > 0 {
                    let name = entry.note.path.rsplit('/').next().unwrap_or_default();
                    let at = format!("{name}:{}", entry.note.line);
                    let from = x + u16::try_from(own + GAP).unwrap_or(0);
                    self.put_marked(from, y, &at, place, dim);
                }
                let word = state_of(entry, outbox, state);
                let waits = entry.post == Post::Held;
                let ink = if waits {
                    self.theme.note_ink(WAITS)
                } else {
                    dim
                };
                let (word, ink) = if waits && word_hovered {
                    (SENDS, ink.add_modifier(Modifier::UNDERLINED))
                } else {
                    (word.as_str(), ink)
                };
                let width = width_of(word).min(state);
                let from = end - u16::try_from(width).unwrap_or(0);
                self.put_marked(from, y, word, width, ink);
            }
        }
    }

    /// Who the notes can go to, dropped from the Send row's own word.
    fn notes_agents(&mut self, area: Rect, top: usize, menu: &NotesMenu) {
        let dim = self.theme.chrome_dim;
        let width = usize::from(area.width);
        self.blank(area, dim);
        self.box_edge(area.x, area.y, width, self.corners(true), ("", ""), dim);
        self.sheet_pipes_over(area, area.y + 1);
        let agents = menu.outbox.agents();
        let has = chosen(&menu.outbox);
        let tick = area.x + area.width - 3;
        let lines = pick_lines(agents);
        for (line, y) in lines[top..]
            .iter()
            .zip(area.y + 1..area.y + area.height - 1)
        {
            let choice = match line {
                PickLine::Blank => continue,
                PickLine::Elsewhere => {
                    self.put(area.x + AGENT.0, y, "Elsewhere", AGENT.1, dim);
                    continue;
                }
                PickLine::Choice(choice) => *choice,
            };
            let agent = choice.checked_sub(1).and_then(|at| agents.get(at));
            let (name, means) = match agent {
                Some(agent) if agent.outdated => (agent.name.clone(), Some(OUTDATED.to_owned())),
                Some(agent) => (agent.name.clone(), agent.elsewhere.clone()),
                None => (
                    "Auto".to_owned(),
                    Some(match menu.outbox.auto() {
                        Some(agent) => format!("{}, active last", clipped(&agent.name, 8)),
                        None => "no agent here".to_owned(),
                    }),
                ),
            };
            let on = menu.list.picking(&menu.outbox) == Some(choice);
            let ink = if menu.outbox.refuses(choice) {
                dim
            } else {
                row_ink(self.theme, on, self.hovered == Some(Hovered::NotesAgent(y)))
            };
            if on {
                self.put(area.x + 2, y, CARET, 1, self.theme.chrome);
            }
            let until = |from: u16| usize::from(tick.saturating_sub(from + 1));
            // With nothing beside it a name takes the row.
            let room = if means.is_some() { AGENT.1 } else { width };
            let from = area.x + AGENT.0;
            self.put_marked(from, y, &name, room.min(until(from)), ink);
            let from = area.x + MEANS.0;
            let means = means.unwrap_or_default();
            self.put_marked(from, y, &means, MEANS.1.min(until(from)), dim);
            if Some(choice) == has {
                self.put(tick, y, "✓", 1, self.theme.added);
            }
        }
        let room = width.saturating_sub(2 + MENU_EDGE_RULE);
        let picking = menu.list.picking(&menu.outbox);
        let hints: &[&str] = if picking.is_some_and(|choice| menu.outbox.refuses(choice)) {
            &[" ↑↓ move · Esc back ", " ↑↓ · Esc ", ""]
        } else {
            &[
                " ↑↓ move · Space pick · Esc back ",
                " ↑↓ · Space · Esc ",
                "",
            ]
        };
        let hint = widest_fitting_or_last(hints, room);
        let y = area.y + area.height - 1;
        self.box_edge(area.x, y, width, self.corners(false), (hint, ""), dim);
    }

    /// The question before clearing, over the list.
    fn notes_question(&mut self, area: Rect, answers: Option<[Token; 2]>, menu: &NotesMenu) {
        let dim = self.theme.chrome_dim;
        let width = usize::from(area.width);
        self.blank(area, dim);
        let title = format!("─{ASK_SPLICE}");
        self.box_edge(area.x, area.y, width, self.corners(true), (&title, ""), dim);
        if !matches!(self.glyphs, Glyphs::Block) {
            let room = ASK_SPLICE.len();
            self.put(area.x + 2, area.y, ASK_SPLICE, room, self.theme.chrome);
        }
        self.sheet_pipes_over(area, area.y + 1);
        let (x, room) = (area.x + 3, width.saturating_sub(5));
        let y = area.y + if area.height == ASK_ROWS.0 { 2 } else { 1 };
        let all = format!("Clear {}?", counted(menu.outbox.entries().len()));
        self.put(x, y, &all, room, self.theme.path_current);
        let never = match menu.outbox.held() {
            0 => None,
            1 => Some("1 was never sent.".to_owned()),
            held => Some(format!("{held} were never sent.")),
        };
        let undone = "This can't be undone.";
        let lost = match never {
            Some(never) => [format!("{never} {undone}"), never],
            None => [undone.to_owned(), undone.to_owned()],
        };
        self.put(x, y + 1, widest_fitting_or_last(&lost, room), room, dim);
        let clearing = menu.list.asking() == Some(true);
        for (clears, at) in answers.into_iter().flatten().enumerate() {
            let clears = clears == 1;
            let on = clearing == clears;
            let pointed = self.hovered == Some(Hovered::NotesAnswer(clears));
            let mut ink: Style = row_ink(self.theme, on, pointed);
            if clears && on {
                ink = self.theme.removed;
            }
            if on {
                self.put(at.left, at.row, CARET, 1, ink);
            }
            let label = if clears { CLEAR } else { KEEP };
            self.put(at.left + 2, at.row, label, label.len(), ink);
        }
        let hint = widest_fitting_or_last(
            &[
                " ←→ move · Space choose · Esc keep ",
                " ←→ · Space · Esc ",
                "",
            ],
            width.saturating_sub(2 + MENU_EDGE_RULE),
        );
        let y = area.y + area.height - 1;
        self.box_edge(area.x, y, width, self.corners(false), (hint, ""), dim);
    }
}

/// The list's bottom edge, widest rung first. `move` and `Space` keep their
/// columns from line to line, and only the verb after `Space` changes.
fn hints_of(menu: &NotesMenu) -> [&'static str; 3] {
    let entries = menu.outbox.entries();
    match menu.list.line(&menu.outbox) {
        Line::Send => [
            " ↑↓ move · Space send · Tab changes who · Esc close ",
            " ↑↓ · Space · Tab · Esc ",
            "",
        ],
        Line::Clear => [
            " ↑↓ move · Space clear · Esc close ",
            " ↑↓ · Space · Esc ",
            "",
        ],
        Line::Note(at) if entries.get(at).is_some_and(|it| can_go(it, &menu.outbox)) => [
            " ↑↓ move · Space open · s send · x remove · Esc close ",
            " ↑↓ · Space · s · x · Esc ",
            "",
        ],
        Line::Note(_) => [
            " ↑↓ move · Space open · x remove · Esc close ",
            " ↑↓ · Space · x · Esc ",
            "",
        ],
        Line::Shown | Line::AutoSend => [
            " ↑↓ move · Space change · Esc close ",
            " ↑↓ · Space · Esc ",
            "",
        ],
    }
}
