//! The config menu.

use ratatui::layout::Rect;
use ratatui::style::Modifier;

use super::{MENU_EDGE_RULE, overlay_target, row_ink};
use crate::glyphs::Glyphs;
use crate::input::{Hovered, Sheet};
use crate::menu;
use crate::menu::{Menu, TABS, TALLEST};
use crate::render::footer::Footer;
use crate::render::layout::margins_of;
use crate::render::text::{cut_tail, widest, widest_fitting_or_last, width_of, wrapped_two};
use crate::render::{CARET, Chrome, Painter};

/// The bottom edge, widest rung first.
const MENU_HINT_RUNGS: [&str; 3] = [
    " Tab switch · ↑↓ move · ←→ Space change · Esc close ",
    " Tab · ↑↓ · ←→ Space · Esc ",
    "",
];

/// Columns between the widest label and the value cell at the tight rung.
const MENU_GAP: usize = 2;

/// The gap the roomy rung wants, which is what buys the wider inset.
const MENU_AIR: usize = 6;

/// The widest label the narrowest box draws. Every label is ASCII, so bytes are
/// columns.
const MENU_LABEL: usize = {
    let (mut tab, mut most) = (0, 0);
    while tab < TABS.len() {
        let mut row = 0;
        while row < TABS[tab].1.len() {
            if TABS[tab].1[row].short().len() > most {
                most = TABS[tab].1[row].short().len();
            }
            row += 1;
        }
        tab += 1;
    }
    most
};

/// Columns the value cell takes, the widest word a value row draws.
const VALUE_WIDTH: usize = widest(
    &menu::PROTOCOLS,
    widest(&crate::config::GLYPHS, menu::OFF.len()),
);

/// What ends a line under the `Claude Code` row, and how far it is set in.
const YES: &str = "yes";
const NO: &str = "no";
const CLAUDE_INDENT: usize = 2;

/// Where a row's label starts and the gap that rung wants. Widest first.
const MENU_INSETS: [(usize, usize); 2] = [(5, MENU_AIR), (4, MENU_GAP)];

/// What one rung costs.
const fn menu_span(rung: (usize, usize)) -> usize {
    rung.0 * 2 + MENU_LABEL + rung.1 + VALUE_WIDTH
}

/// The narrowest box that can carry a row at all.
const MENU_FLOOR: usize = menu_span(MENU_INSETS[1]);

/// Each tab's title as the strip draws it, padding inside the title so the
/// reversed active tab reads as a block.
fn tab_titles() -> [String; TABS.len()] {
    TABS.map(|(name, _)| format!(" {name} "))
}

/// Columns the whole strip takes: every padded title and a divider between.
/// Tab names are ASCII, so bytes are columns.
const STRIP_WIDTH: usize = {
    let (mut at, mut sum) = (0, TABS.len() - 1);
    while at < TABS.len() {
        sum += TABS[at].0.len() + 2;
        at += 1;
    }
    sum
};

/// The widest tab name. Tab names are ASCII, so bytes are columns.
const NAME_WIDTH: usize = {
    let (mut at, mut most) = (0, 0);
    while at < TABS.len() {
        if TABS[at].0.len() > most {
            most = TABS[at].0.len();
        }
        at += 1;
    }
    most
};

/// The title bar, corner excluded.
const MENU_TITLE: &str = "─ config ";

/// The title's word, which the rounded rungs draw brighter than the rule.
pub const MENU_SPLICE: &str = " config ";

/// Rows the description takes: the blank above it and its two lines.
const MENU_DESCRIBE: usize = 3;

/// Rows the box costs beyond its row slots and description: two edges and the strip.
const MENU_FIXED: usize = 3;

/// Where the config menu goes, or `None` on a pane that cannot hold one.
///
/// [`menu::BOX_WIDTH`] by [`menu::BOX_HEIGHT`], clamped to the pane. A short pane
/// gives up the description first, then the blank rows (empty slots, then the
/// air), and only then do the rows scroll under the pinned strip and edge.
pub(in crate::render) fn menu_plan(
    area: Rect,
    footer_rows: u16,
    margins: (u16, u16),
    menu: &Menu,
) -> Option<MenuPlan> {
    let body = usize::from(area.height.saturating_sub(1 + footer_rows));
    let room = usize::from(area.width.saturating_sub(margins.0 + margins.1));
    if room < MENU_FLOOR {
        return None;
    }
    let wanted_width = usize::from(menu::BOX_WIDTH);
    let wanted_height = usize::from(menu::BOX_HEIGHT);
    // Two rows of air: under the strip and above the bottom edge.
    let wanted_slots = wanted_height
        .saturating_sub(MENU_FIXED + 2 + MENU_DESCRIBE)
        .max(1);
    let cost = |slots: usize, air: bool, describe: bool| {
        MENU_FIXED + slots + if air { 2 } else { 0 } + if describe { MENU_DESCRIBE } else { 0 }
    };
    let floor = TALLEST.min(wanted_slots);
    let (rows, air, describe) = if cost(wanted_slots, true, true) <= body {
        (wanted_slots, true, true)
    } else if cost(wanted_slots, true, false) <= body {
        (wanted_slots, true, false)
    } else if cost(floor, true, false) <= body {
        (body - cost(0, true, false), true, false)
    } else if body > MENU_FIXED {
        (floor.min(body - MENU_FIXED), false, false)
    } else {
        return None;
    };
    let of = menu::rows(menu.caret.tab).len();
    let top = menu.caret.window(rows);
    let counter = (rows < of).then(|| overlay_counter(top, rows, of));
    let titled = width_of(MENU_TITLE) + counter.as_deref().map_or(0, width_of) + 5;
    let total = wanted_width.min(room).max(titled);
    if total > room {
        return None;
    }
    let inset = MENU_INSETS
        .iter()
        .find(|rung| menu_span(**rung) <= total)
        .unwrap_or(&MENU_INSETS[1])
        .0;

    let width = u16::try_from(total).unwrap_or(u16::MAX);
    let height = u16::try_from(cost(rows, air, describe)).unwrap_or(u16::MAX);
    let left = area.x + margins.0 + (u16::try_from(room).unwrap_or(u16::MAX) - width) / 2;
    let top_row = area.y + 1 + (u16::try_from(body).unwrap_or(0) - height) / 2;
    // Whole when it fits beside the label column, else one name and its place.
    let collapsed = inset - 1 + STRIP_WIDTH > total - 2;
    Some(MenuPlan {
        area: Rect {
            x: left,
            y: top_row,
            width,
            height,
        },
        inset,
        rows,
        air,
        describe,
        collapsed,
        counter,
        overflow: rows < of,
        close: (left + width - 3, top_row),
    })
}

/// The value cell of the row the caret is on, for its receipt to run over.
#[must_use]
pub fn menu_cell(area: Rect, chrome: &Chrome, files: usize) -> Option<Rect> {
    let menu = chrome.menu.as_ref()?;
    let row = *menu::rows(menu.caret.tab).get(menu.caret.at)?;
    let value = menu.value(row)?;
    let footer = Footer::plan(area, chrome, files).height();
    let plan = menu_plan(area, footer, margins_of(area.width), menu)?;
    let window = menu.caret.window(plan.rows);
    let offset = menu.caret.at.checked_sub(window)?;
    Some(plan.drawn_value(offset, row, &value.word, value.short).1)
}

/// How many rows the config menu's window has on this pane, and zero where it
/// draws none.
pub(in crate::render) fn menu_rows_of(
    area: Rect,
    footer_rows: u16,
    margins: (u16, u16),
    menu: &Menu,
) -> usize {
    menu_plan(area, footer_rows, margins, menu).map_or(0, |plan| plan.rows)
}

/// `1-6 of 9`, in the gestures sheet's own words: a box that cannot draw everything it
/// holds says so the same way wherever it happens.
pub(super) fn overlay_counter(top: usize, rows: usize, of: usize) -> String {
    format!("{}-{} of {of} ", top + 1, top + rows)
}

/// Where the config menu is drawn and how its rows are laid out inside it.
pub(in crate::render) struct MenuPlan {
    /// The whole box, frame included.
    pub(in crate::render) area: Rect,
    /// Columns in from the frame where a label starts.
    inset: usize,
    /// Row slots the window has, the same on every tab.
    rows: usize,
    /// Whether the blank rows under the strip and above the bottom edge are drawn.
    air: bool,
    /// Whether the description lines are drawn.
    describe: bool,
    /// Whether the tab's rows are more than the window draws.
    overflow: bool,
    /// Whether the strip is one name and its place rather than every tab.
    collapsed: bool,
    /// The counter its title bar carries, where it cannot draw them all.
    counter: Option<String>,
    /// The close control's cell.
    close: (u16, u16),
}

impl MenuPlan {
    /// The strip's row.
    const fn strip_row(&self) -> u16 {
        self.area.y + 1
    }

    /// The screen row of the slot `offset` rows down the window.
    fn row_y(&self, offset: usize) -> u16 {
        self.area.y + 2 + u16::from(self.air) + u16::try_from(offset).unwrap_or(0)
    }

    /// The left column of the strip.
    fn strip_x(&self) -> u16 {
        self.area.x + u16::try_from(self.inset).unwrap_or(1) - 1
    }

    /// Each tab's columns when the strip is whole.
    fn spans(&self) -> [(u16, u16); TABS.len()] {
        let mut spans = [(0, 0); TABS.len()];
        let mut x = self.strip_x();
        for (at, (name, _)) in TABS.iter().enumerate() {
            let w = u16::try_from(name.len() + 2).unwrap_or(0);
            spans[at] = (x, x + w);
            x += w + 1;
        }
        spans
    }

    /// The collapsed strip's text between its arrows for tab `tab`, and the
    /// two arrow cells.
    fn collapsed_strip(&self, tab: usize) -> (String, (u16, u16)) {
        // Padded to the widest name, so the arrows keep their cells on every tab.
        let text = format!("{:<NAME_WIDTH$} {}/{}", TABS[tab].0, tab + 1, TABS.len());
        let x = self.area.x + u16::try_from(self.inset).unwrap_or(0);
        let end = x + u16::try_from(width_of(&text) + 3).unwrap_or(1);
        (text, (x, end))
    }

    /// What a pointer needs to know about it.
    pub(in crate::render) fn target(&self, tab: usize) -> Sheet {
        let mut sheet = overlay_target(self.area, self.close);
        sheet.first = self.row_y(0);
        sheet.rows = u16::try_from(self.rows).unwrap_or(0);
        sheet.strip = crate::input::Strip {
            row: self.strip_row(),
            spans: if self.collapsed {
                [(0, 0); TABS.len()]
            } else {
                self.spans()
            },
            steps: self.collapsed.then(|| self.collapsed_strip(tab).1),
        };
        sheet.overflow = self.overflow;
        sheet
    }

    /// Columns a row has left of its value cell.
    fn room(&self) -> usize {
        usize::from(self.area.width).saturating_sub(self.inset * 2 + VALUE_WIDTH)
    }

    /// The label `row` draws at this width.
    fn label_of(&self, row: menu::Row) -> &'static str {
        let room = self.room();
        if width_of(row.label()) <= room {
            row.label()
        } else {
            row.short()
        }
    }

    /// The word a value row draws and the cells it takes. A wider value grows
    /// left over the gap after its own label, and takes its short form where
    /// the row has no room for it.
    fn drawn_value<'a>(
        &self,
        offset: usize,
        row: menu::Row,
        word: &'a str,
        short: Option<&'static str>,
    ) -> (&'a str, Rect) {
        let room = self.room();
        let spare = room.saturating_sub(width_of(self.label_of(row)) + MENU_GAP);
        let word = match short {
            Some(short) if width_of(word) > VALUE_WIDTH + spare => short,
            _ => word,
        };
        let cell = self.value_cell(offset);
        let width = u16::try_from(width_of(word)).unwrap_or(0);
        let end = cell.x + cell.width;
        let x = end.saturating_sub(width);
        (
            word,
            Rect {
                x,
                width: end - x,
                ..cell
            },
        )
    }

    /// The value cell of the slot `offset` rows down the window.
    fn value_cell(&self, offset: usize) -> Rect {
        let x =
            self.area.x + self.area.width - u16::try_from(self.inset + VALUE_WIDTH).unwrap_or(0);
        Rect {
            x,
            y: self.row_y(offset),
            width: u16::try_from(VALUE_WIDTH).unwrap_or(0),
            height: 1,
        }
    }
}

impl Painter<'_> {
    /// Draw the gestures sheet over whatever the regions already drew.
    /// The config menu, drawn over cells the regions have already painted.
    /// `SPEC.md` §11.2 B22. It shares the sheet's frame, splice, counter and close
    /// control, so the two read as one kind of thing.
    pub(in crate::render) fn menu(&mut self, plan: &MenuPlan, menu: &Menu) {
        let area = plan.area;
        let frame = self.theme.chrome_dim;
        let width = usize::from(area.width);
        let rounded = !matches!(self.glyphs, Glyphs::Block);

        self.overlay_head(
            area,
            MENU_TITLE,
            MENU_SPLICE,
            plan.counter.as_deref().unwrap_or_default(),
            plan.close,
        );
        self.sheet_pipes_over(area, area.y + 1);
        self.menu_strip(plan, menu.caret.tab, !rounded);

        let rows = menu::rows(menu.caret.tab);
        let window = menu.caret.window(plan.rows);
        for offset in 0..plan.rows {
            let Some(row) = rows.get(window + offset).copied() else {
                break;
            };
            self.menu_row(plan, menu, offset, row, window);
        }
        self.claude_lines(plan, menu);

        if plan.describe
            && let Some(row) = rows.get(menu.caret.at)
        {
            let inset = u16::try_from(plan.inset).unwrap_or(0);
            let y = area.y + area.height - 4;
            let room = width.saturating_sub(plan.inset * 2);
            for (line, text) in wrapped_two(&menu.describe(*row), room).iter().enumerate() {
                let y = y + u16::try_from(line).unwrap_or(0);
                self.put_marked(area.x + inset, y, text, room, frame);
            }
        }

        let hint =
            widest_fitting_or_last(&MENU_HINT_RUNGS, width.saturating_sub(2 + MENU_EDGE_RULE));
        let corners = if rounded {
            ('╰', '╯')
        } else {
            ('└', '┘')
        };
        self.box_edge(
            area.x,
            area.y + area.height - 1,
            width,
            corners,
            (hint, ""),
            frame,
        );
        if !hint.is_empty() {
            self.put(
                area.x + 1,
                area.y + area.height - 1,
                hint,
                width_of(hint),
                frame,
            );
        }
    }

    /// The tab strip, ratatui's own `Tabs` when whole.
    fn menu_strip(&mut self, plan: &MenuPlan, tab: usize, ascii: bool) {
        let y = plan.strip_row();
        let lit = self.theme.chrome;
        let active = lit.add_modifier(Modifier::REVERSED | Modifier::BOLD);
        if plan.collapsed {
            let (text, (back, on)) = plan.collapsed_strip(tab);
            self.put(back + 2, y, &text, width_of(&text), lit);
            let arrows = if ascii { ["<", ">"] } else { ["‹", "›"] };
            for (cell, glyph) in [back, on].into_iter().zip(arrows) {
                let ink = if self.hovered == Some(Hovered::Button(cell, y)) {
                    self.theme.path_hover
                } else {
                    lit
                };
                self.put(cell, y, glyph, 1, ink);
            }
            // The name of the active tab in the same marking the whole strip uses.
            let name_x = back + 2;
            self.put(name_x, y, TABS[tab].0, width_of(TABS[tab].0), active);
            return;
        }
        let spans = plan.spans();
        let strip = Rect {
            x: plan.strip_x(),
            y,
            width: u16::try_from(STRIP_WIDTH).unwrap_or(0),
            height: 1,
        };
        ratatui::widgets::Widget::render(
            ratatui::widgets::Tabs::new(tab_titles().to_vec())
                .select(tab)
                .style(lit)
                .highlight_style(active)
                .divider(ratatui::text::Span::styled("·", self.theme.chrome_dim))
                .padding("", ""),
            strip,
            self.buf,
        );
        if let Some(Hovered::MenuTab(at)) = self.hovered
            && at != tab
            && let Some((from, to)) = spans.get(at)
        {
            for x in *from..*to {
                if let Some(cell) = self.buf.cell_mut((x, y)) {
                    cell.set_style(self.theme.path_hover);
                }
            }
        }
    }

    /// What works and what does not, under the `Claude Code` row. A line that
    /// does not is a press away from working, so it is drawn brighter and takes
    /// the pointer's mark.
    fn claude_lines(&mut self, plan: &MenuPlan, menu: &Menu) {
        let Some(lines) = menu.claude.lines() else {
            return;
        };
        let x = plan.area.x + u16::try_from(plan.inset + CLAUDE_INDENT).unwrap_or(0);
        let end = plan.area.x + plan.area.width - u16::try_from(plan.inset).unwrap_or(0);
        let room = usize::from(end.saturating_sub(x)).saturating_sub(YES.len() + MENU_GAP);
        for offset in 0..plan.rows {
            let Some(line) = menu::claude_line(menu.caret.tab, plan.rows, offset) else {
                continue;
            };
            let (text, works) = lines[line];
            let y = plan.row_y(offset);
            let (word, ink) = if works {
                (YES, self.theme.added)
            } else {
                (NO, self.theme.removed)
            };
            let name = if works || !menu.claude.fixable() {
                self.theme.chrome_dim
            } else if self.hovered == Some(Hovered::MenuRow(y)) {
                self.theme.chrome.add_modifier(Modifier::UNDERLINED)
            } else {
                self.theme.chrome
            };
            self.put(x, y, &cut_tail(text, room), room, name);
            let width = u16::try_from(word.len()).unwrap_or(0);
            self.put(end - width, y, word, word.len(), ink);
        }
    }

    /// One row: its mark, its name, and its value.
    fn menu_row(
        &mut self,
        plan: &MenuPlan,
        menu: &Menu,
        offset: usize,
        row: menu::Row,
        window: usize,
    ) {
        let area = plan.area;
        let y = plan.row_y(offset);
        let at = window + offset;
        let inset = u16::try_from(plan.inset).unwrap_or(0);
        let carets = at == menu.caret.at;
        let pointed = self.hovered == Some(Hovered::MenuRow(y));
        let value = menu.value(row);
        let held = value.as_ref().is_some_and(|value| value.held);
        let name = if held {
            self.theme.chrome_dim
        } else {
            row_ink(self.theme, carets, pointed)
        };

        if carets {
            self.put(area.x + inset - 2, y, CARET, 1, name);
        }
        let room = plan.room();
        self.put(area.x + inset, y, plan.label_of(row), room, name);

        let Some(menu::Value {
            word,
            short,
            on,
            held,
        }) = value
        else {
            return;
        };
        let ink = match row {
            _ if held => self.theme.chrome_dim,
            menu::Row::Protocol | menu::Row::Glyphs => self.theme.chrome,
            menu::Row::Cleanup if on => self.theme.chrome,
            menu::Row::Cleanup => self.theme.chrome_dim,
            _ if on => self.theme.added,
            _ => self.theme.removed,
        };
        let (word, cell) = plan.drawn_value(offset, row, &word, short);
        self.put(cell.x, y, word, usize::from(cell.width), ink);
    }
}
