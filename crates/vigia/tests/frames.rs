//! The docs' pictures, `assets/preview.svg` and `assets/frame-*.svg`, drawn from
//! the pane's own cells.
//!
//! `PICTURES=write cargo test -p vigia --test frames` writes them.

#[path = "../../vigia-core/tests/support/mod.rs"]
mod support;

use std::fmt::Write as _;
use std::time::{Duration, Instant, UNIX_EPOCH};

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use support::{Scratch, materialise};
use vigia::outbox::{Agent, Entry, Post};
use vigia::setup::Setup;
use vigia::{
    Action, Anchor, App, Chrome, Glyphs, Pointing, Region, Regions, Sheet, TABS, Theme,
    body_layout, regions, render,
};
use vigia_core::{Highlighter, History, Holder, Note, Side, Standing, Status, Worktree};

/// One column, and the rows' heights, as `assets/preview.svg` spaces them.
const W: f64 = 8.1;
const ROW: f64 = 26.0;
const LISTED: f64 = 30.0;
const TITLE: f64 = 46.0;
const STATUS: f64 = 30.0;
const THIN: f64 = 12.0;
/// What is left of a menu's top row when its line is the header's edge.
const HUNG: f64 = 8.0;
/// The window's corner inside the picture.
const EDGE: f64 = 8.0;
/// The columns the header's left half moves right, to clear the three dots.
const DOTS: f64 = 10.0;

const INK: &str = "#e6edf3";
const PAGE: &str = "#0d1117";
const BAR: &str = "#161b22";
const PANEL: &str = "#11161d";
const RULE: &str = "#21262d";
const FRAME_INK: &str = "#30363d";
const BOX: &str = "#484f58";
const THUMB: &str = "#8b949e";
const FONT: &str = "ui-monospace, SFMono-Regular, Menlo, Consolas, 'DejaVu Sans Mono', monospace";

const fn rgb(hex: u32) -> Color {
    Color::Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// The dark theme in the calmer inks `assets/preview.svg` draws.
fn theme() -> Theme {
    let mut theme = Theme::dark();
    theme.kind = Style::new().fg(rgb(0x7d8590));
    theme.gutter = Style::new().fg(rgb(0x6e7681));
    theme.hunk = Style::new().fg(rgb(0x6e7681));
    theme.heat_track = Style::new().fg(rgb(0x21262d));
    theme.spark_track = Style::new().fg(rgb(0x30363d));
    theme.added_row = Style::new().bg(rgb(0x0f2c1c));
    theme.removed_row = Style::new().bg(rgb(0x2d1416));
    theme.added_gutter = Style::new().bg(rgb(0x0a2013));
    theme.removed_gutter = Style::new().bg(rgb(0x1f0d0f));
    theme.added_word = Style::new().bg(rgb(0x1c4d30));
    theme.removed_word = Style::new().bg(rgb(0x5a2329));
    theme
}

fn hex(colour: Option<Color>, default: &str) -> String {
    match colour {
        Some(Color::Rgb(r, g, b)) => format!("#{r:02x}{g:02x}{b:02x}"),
        None | Some(Color::Reset) => default.to_owned(),
        Some(other) => panic!("{other:?} is not a colour the dark theme draws"),
    }
}

/// A cell's ink and ground, with what its modifiers do to them.
fn paints(style: Style) -> (String, Option<String>) {
    let faded = match style.fg {
        Some(Color::Rgb(r, g, b)) if style.add_modifier.contains(Modifier::DIM) => {
            let toward = |ink: u8, page: u16| ((u16::from(ink) * 6 + page * 4) / 10) as u8;
            Some(Color::Rgb(
                toward(r, 0x0d),
                toward(g, 0x11),
                toward(b, 0x17),
            ))
        }
        ink => ink,
    };
    let (ink, ground) = (hex(faded, INK), hex(style.bg, PAGE));
    if style.add_modifier.contains(Modifier::REVERSED) {
        return (ground, Some(ink));
    }
    (ink, (ground != PAGE).then_some(ground))
}

/// What the pane drew, and where each part of it is.
struct Shot {
    buf: Buffer,
    /// The same frame with no box over it.
    bare: Buffer,
    laid: Regions,
}

/// The sides a box-drawing glyph reaches: left, right, up, down.
fn arms(glyph: char) -> Option<[bool; 4]> {
    Some(match glyph {
        '─' => [true, true, false, false],
        '│' => [false, false, true, true],
        '┌' | '╭' => [false, true, false, true],
        '┐' | '╮' => [true, false, false, true],
        '└' | '╰' => [false, true, true, false],
        '┘' | '╯' => [true, false, true, false],
        '├' => [false, true, true, true],
        '┤' => [true, false, true, true],
        '┬' => [true, true, false, true],
        '┴' => [true, true, true, false],
        _ => return None,
    })
}

impl Shot {
    fn glyph(&self, x: u16, y: u16) -> char {
        self.buf[(x, y)].symbol().chars().next().unwrap_or(' ')
    }

    fn row(&self, y: u16) -> String {
        (0..self.buf.area.width).map(|x| self.glyph(x, y)).collect()
    }

    /// The boxes drawn over the pane.
    fn boxes(&self) -> Vec<Sheet> {
        let laid = self.laid;
        let notes = laid.notes.map(|cells| cells.list);
        let agents = laid.notes.and_then(|cells| cells.agents);
        [
            laid.sheet,
            laid.menu,
            laid.positions,
            laid.worktrees,
            notes,
            agents,
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// Whether a box drawn over the pane holds `(x, y)`.
    fn covered(&self, x: u16, y: u16) -> bool {
        (y == 0
            && self
                .tab()
                .is_some_and(|(from, to)| (from..=to).contains(&x)))
            || self.boxes().iter().any(|it| {
                (it.left..it.left + it.width).contains(&x)
                    && (it.top..it.top + it.height).contains(&y)
            })
    }

    /// The middle of row `y`, or the header's bottom edge for a menu that hangs
    /// from it.
    fn middle(&self, tops: &[f64], x: u16, y: u16) -> f64 {
        let hung = self.tab().is_some()
            && self
                .boxes()
                .iter()
                .any(|it| it.top == 1 && (it.left..it.left + it.width).contains(&x));
        if y == 1 && hung {
            return tops[1];
        }
        (tops[usize::from(y)] + tops[usize::from(y) + 1]) / 2.0
    }

    /// Whether the words at `(x, y)` run under a box, which would cut them.
    fn cut(&self, x: u16, y: u16) -> bool {
        let boxes = self.boxes();
        let Some(over) = boxes
            .iter()
            .find(|it| (it.top..it.top + it.height).contains(&y))
        else {
            return false;
        };
        let glyph = |x: u16| self.bare[(x, y)].symbol().chars().next().unwrap_or(' ');
        // A line number stands apart from its code.
        let (gutter, digits) = self.laid.diff.gutter;
        let numbered = (0..digits).any(|x| glyph(gutter + x).is_numeric()) && glyph(gutter) != '@';
        let apart = if numbered { gutter + digits } else { 0 };
        let width = self.bare.area.width;
        let gap = |x: u16| glyph(x) == ' ' && (x + 1 >= width || glyph(x + 1) == ' ');
        // A file's counts go with its name.
        let x = if !numbered && x > 2 && glyph(2) != ' ' && glyph(2) != '─' && self.named_under(y)
        {
            2
        } else {
            x
        };
        let mut from = x;
        while from > 0
            && from != apart
            && !(glyph(from - 1) == ' ' && (from < 2 || glyph(from - 2) == ' '))
        {
            from -= 1;
        }
        let mut to = x;
        while to < width && !gap(to) && !(to < apart && to + 1 == apart) {
            to += 1;
        }
        // One cell of air, so no word touches a side.
        let sides = over.left.saturating_sub(1)..over.left + over.width;
        (from..=to.min(width - 1)).any(|x| sides.contains(&x) && glyph(x) != ' ')
    }

    /// Whether a box covers part of the name at the start of row `y`.
    fn named_under(&self, y: u16) -> bool {
        let width = self.bare.area.width;
        let blank = |x: u16| self.bare[(x, y)].symbol() == " ";
        (4..width)
            .take_while(|x| !blank(*x) || (x + 1 < width && !blank(x + 1)))
            .any(|x| self.covered(x, y))
    }

    /// The columns `from..to` of row `y`, reaching the middle of a box's side
    /// where one follows, since that is where the side is drawn.
    fn span(&self, left: f64, y: u16, from: u16, to: u16) -> (f64, f64) {
        let over = |x: u16| x < self.buf.area.width && self.covered(x, y);
        let before = from > 0 && over(from - 1) && !over(from);
        let after = over(to) && !over(to - 1);
        (
            left + (f64::from(from) - if before { 0.5 } else { 0.0 }) * W,
            left + (f64::from(to) + if after { 0.5 } else { 0.0 }) * W,
        )
    }

    /// The header's tab over an open list: its two sides.
    fn tab(&self) -> Option<(u16, u16)> {
        let sides: Vec<u16> = (0..self.buf.area.width)
            .filter(|x| arms(self.glyph(*x, 0)).is_some())
            .collect();
        match sides[..] {
            [from, to] => Some((from, to)),
            _ => None,
        }
    }

    /// Whether row `y` is a line across the pane, whatever lies over it.
    fn is_rule(&self, y: u16) -> bool {
        let row = self.row(y);
        let row = row.trim_start();
        row.starts_with("────")
    }

    /// The top of each row, and the bottom of the last.
    fn tops(&self) -> Vec<f64> {
        let height = self.buf.area.height;
        let boxed = !self.boxes().is_empty();
        let covered = |y| {
            self.boxes()
                .iter()
                .any(|it| (it.top..it.top + it.height).contains(&y))
        };
        let list = self.laid.list;
        let mut tops = vec![EDGE];
        for y in 0..height {
            let tall = match y {
                0 => TITLE,
                _ if y == height - 1 => STATUS,
                1 if self.tab().is_some() => HUNG,
                _ if covered(y) => ROW,
                _ if self.is_rule(y) && y == height - 2 => 4.0,
                _ if self.is_rule(y) || (y == 1 && self.row(y).trim().is_empty()) => THIN,
                _ if !boxed && (list.top..list.top + list.rows).contains(&y) => LISTED,
                _ => ROW,
            };
            tops.push(tops[usize::from(y)] + tall);
        }
        tops
    }

    /// The line the words at `(x, y)` stand on.
    fn line(&self, tops: &[f64], x: u16, y: u16) -> f64 {
        if self.covered(x, y) {
            return self.middle(tops, x, y);
        }
        (tops[usize::from(y)] + tops[usize::from(y) + 1]) / 2.0
    }

    /// Where the header's right half starts: after its widest gap.
    fn halves(&self) -> u16 {
        let row: Vec<char> = self.row(0).chars().collect();
        let first = row.iter().position(|c| *c != ' ').unwrap_or(0);
        let last = row.iter().rposition(|c| *c != ' ').unwrap_or(0);
        let (mut widest, mut at, mut from) = (0, row.len(), first);
        for (x, glyph) in row.iter().enumerate().take(last + 1).skip(first) {
            if *glyph != ' ' {
                if x - from > widest {
                    (widest, at) = (x - from, x);
                }
                from = x + 1;
            }
        }
        assert!(widest as f64 > DOTS, "the header has no room for the dots");
        at as u16
    }

    /// The whole window, its top left corner at `(left, EDGE)`.
    fn window(&self, left: f64) -> String {
        let (width, height) = (self.buf.area.width, self.buf.area.height);
        let tops = self.tops();
        let (w, end) = (f64::from(width) * W, tops[usize::from(height)]);
        let right = left + w;
        let status = tops[usize::from(height - 1)];
        let body = EDGE + TITLE;
        let mut out = format!(
            r##"<rect x="{left}" y="{EDGE}" width="{w:.1}" height="{:.1}" rx="12" fill="{PAGE}"/>
<path d="M{left} {body}V{:.1}a12 12 0 0 1 12 -12H{:.1}a12 12 0 0 1 12 12V{body}z" fill="{BAR}"/>
<path d="M{left} {status:.1}V{:.1}a12 12 0 0 0 12 12H{:.1}a12 12 0 0 0 12 -12V{status:.1}z" fill="{BAR}"/>
<path d="M{left} {status:.1}H{right:.1}" stroke="{RULE}"/>
"##,
            end - EDGE,
            EDGE + 12.0,
            right - 12.0,
            end - 12.0,
            right - 12.0,
        );
        for (i, ink) in ["#f85149", "#e3b341", "#3fb950"].into_iter().enumerate() {
            let _ = writeln!(
                out,
                r#"<circle cx="{}" cy="31" r="6" fill="{ink}"/>"#,
                left + 26.0 + i as f64 * 20.0
            );
        }
        // What a box covers recedes, so the box is what the picture is about.
        let boxed = !self.boxes().is_empty();
        if boxed {
            out.push_str("<g opacity=\"0.4\">\n");
        }
        self.layer(&mut out, left, &tops, false);
        if boxed {
            out.push_str("</g>\n");
            for it in self.boxes() {
                let from = self.middle(&tops, it.left, it.top);
                let last = usize::from(it.top + it.height) - 1;
                let to = (tops[last] + tops[last + 1]) / 2.0;
                let _ = writeln!(
                    out,
                    r#"<rect x="{:.1}" y="{from:.1}" width="{:.1}" height="{:.1}" rx="4" fill="{PANEL}"/>"#,
                    left + (f64::from(it.left) + 0.5) * W,
                    f64::from(it.width - 1) * W,
                    to - from
                );
            }
            self.layer(&mut out, left, &tops, true);
        }
        let _ = writeln!(
            out,
            r#"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="12" fill="none" stroke="{FRAME_INK}"/>"#,
            left + 0.5,
            EDGE + 0.5,
            w - 1.0,
            end - EDGE - 1.0
        );
        out
    }

    /// Everything in the boxes, or everything behind them.
    fn layer(&self, out: &mut String, left: f64, tops: &[f64], over: bool) {
        self.grounds(out, left, tops, over);
        self.lines(out, left, tops, over);
        let half = self.halves();
        for y in 0..self.buf.area.height {
            self.inks(out, left, tops, y, if y == 0 { half } else { 0 }, over);
        }
        if !over {
            for bar in [self.laid.list, self.laid.diff] {
                self.scrollbar(out, left, tops, bar);
            }
        }
    }

    /// The soft tints behind changed rows, each with its narrow edge.
    fn grounds(&self, out: &mut String, left: f64, tops: &[f64], over: bool) {
        let edges = [theme().added_bar, theme().removed_bar].map(|bar| hex(bar.bg, PAGE));
        let width = self.buf.area.width;
        for y in 0..self.buf.area.height {
            // A tint runs on under a box, whose edge is drawn halfway down its row.
            let ground = |x: u16| {
                if over {
                    let ground = paints(self.buf[(x, y)].style()).1;
                    ground.filter(|_| self.covered(x, y))
                } else {
                    let over = self.boxes().into_iter().find(|it| {
                        (it.left..it.left + it.width).contains(&x)
                            && (it.top..it.top + it.height).contains(&y)
                    });
                    // Column 0 is the row's edge, so past a box that starts after it.
                    let x = over.map_or(x, |it| match it.left {
                        0 | 1 => (it.left + it.width).min(width - 1),
                        left => left - 1,
                    });
                    paints(self.bare[(x, y)].style()).1
                }
            };
            let edge = ground(0).filter(|it| edges.contains(it));
            let under = |x: u16| {
                if x == 0 && edge.is_some() {
                    ground(1)
                } else {
                    ground(x)
                }
            };
            let top = tops[usize::from(y)] + 1.0;
            let tall = tops[usize::from(y) + 1] - 1.0 - top;
            let mut x = 0;
            while x < width {
                let (from, fill) = (x, under(x));
                while x < width && under(x) == fill {
                    x += 1;
                }
                // The caret in a box is a block of its own, drawn with the text.
                let Some(fill) = fill else { continue };
                let (mut start, mut end) = self.span(left, y, from, x);
                if over {
                    (start, end) = (start + 3.0, end - 3.0);
                }
                let _ = writeln!(
                    out,
                    r#"<rect x="{start:.1}" y="{top:.1}" width="{:.1}" height="{tall:.1}"{} fill="{fill}"/>"#,
                    end - start,
                    if over { " rx=\"3\"" } else { "" }
                );
            }
            if let Some(edge) = edge {
                let _ = writeln!(
                    out,
                    r#"<rect x="{left}" y="{top:.1}" width="3" height="{tall:.1}" fill="{edge}"/>"#
                );
            }
        }
    }

    /// Whether `(x, y)` is in a scrollbar, which is drawn whole.
    fn barred(&self, x: u16, y: u16) -> bool {
        [self.laid.list, self.laid.diff].iter().any(|it| {
            it.bar == Some(x)
                && (it.top..it.top + it.rows).contains(&y)
                && !self.boxes().iter().any(|over| {
                    (over.left..over.left + over.width).contains(&x)
                        && (over.top..over.top + over.height).contains(&y)
                })
        })
    }

    /// Rules, and boxes as one path for each ink.
    fn lines(&self, out: &mut String, left: f64, tops: &[f64], over: bool) {
        let (width, height) = (self.buf.area.width, self.buf.area.height);
        let mut pieces: Vec<(String, Vec<Point>)> = Vec::new();
        let mut add = |ink: &str, piece: Vec<Point>| pieces.push((ink.to_owned(), piece));
        let dim = hex(theme().chrome_dim.fg, INK);
        let ink = |x: u16, y: u16| {
            let ink = paints(self.buf[(x, y)].style()).0;
            if ink == dim { BOX.to_owned() } else { ink }
        };
        // A tab in the header's left half moves with its words, past the dots, so
        // it and the menu's top line are drawn together below.
        let moved = self.tab().filter(|(from, _)| *from < self.halves());
        let arm = |x: u16, y: u16| {
            arms(self.glyph(x, y)).filter(|_| {
                !self.barred(x, y)
                    && self.covered(x, y) == over
                    && !(over && y == 1 && moved.is_some())
            })
        };
        for y in 0..height {
            let within = |x: u16| self.covered(x, y);
            let mut x = 0;
            while x < width {
                let Some(sides) = arm(x, y) else {
                    x += 1;
                    continue;
                };
                let at = left + f64::from(x) * W;
                let half = self.middle(tops, x, y);
                // The tab's own corners are drawn with it.
                if y == 0 {
                    x += 1;
                    continue;
                }
                // A corner, rounded whatever glyph the pane spelled it with.
                if (sides[0] != sides[1]) && (sides[2] != sides[3]) {
                    let mid = at + W / 2.0;
                    let (side, end) = (
                        if sides[1] { at + W } else { at },
                        tops[usize::from(y) + usize::from(sides[3])],
                    );
                    add(&ink(x, y), vec![(side, half), (mid, half), (mid, end)]);
                    x += 1;
                    continue;
                }
                if !sides[0] && !sides[1] {
                    x += 1;
                    continue;
                }
                let (from, colour) = (x, ink(x, y));
                while x < width && self.glyph(x, y) == '─' && within(x) == within(from) {
                    x += 1;
                }
                if x == from {
                    let mid = at + W / 2.0;
                    let start = if sides[0] { at } else { mid };
                    let end = if sides[1] { at + W } else { mid };
                    add(&colour, vec![(start, half), (end, half)]);
                    if sides[2] && !sides[3] {
                        add(&colour, vec![(mid, tops[usize::from(y)]), (mid, half)]);
                    }
                    x += 1;
                    continue;
                }
                let (mut start, mut end) = self.span(left, y, from, x);
                if self.is_rule(y) && !within(from) {
                    if y == height - 2 && !self.boxes().iter().any(|it| it.top + it.height > y) {
                        continue;
                    }
                    // A rule reaches both edges of the window, or the box over it.
                    if from <= 2 {
                        start = left;
                    }
                    if x >= width - 2 {
                        end = left + f64::from(width) * W;
                    }
                    add(RULE, vec![(start, half), (end, half)]);
                } else {
                    add(&colour, vec![(start, half), (end, half)]);
                }
            }
        }
        for x in 0..width {
            let mid = left + (f64::from(x) + 0.5) * W;
            let heavy = |y: u16| self.glyph(x, y) == '┃' && self.covered(x, y) == over;
            for from in (0..height).filter(|y| heavy(*y) && (*y == 0 || !heavy(*y - 1))) {
                let rows = (from..height).take_while(|y| heavy(*y)).count();
                let (top, end) = (tops[usize::from(from)], tops[usize::from(from) + rows]);
                let _ = writeln!(
                    out,
                    r#"<rect x="{:.1}" y="{top:.1}" width="3" height="{:.1}" fill="{}"/>"#,
                    mid - 1.5,
                    end - top,
                    ink(x, from)
                );
            }
            let mut y = 0;
            while y < height {
                let from = y;
                while y < height
                    && arm(x, y).is_some_and(|it| it[2] && it[3])
                    && ink(x, y) == ink(x, from)
                {
                    y += 1;
                }
                if y == from {
                    y += 1;
                    continue;
                }
                add(
                    &ink(x, from),
                    vec![(mid, tops[usize::from(from)]), (mid, tops[usize::from(y)])],
                );
            }
        }
        // A tab joins the list to the words it opened from.
        if let Some((from, to)) = self.tab().filter(|_| over) {
            let join = self.middle(tops, from, 1) + 1.0;
            let past = if moved.is_some() { DOTS } else { 0.0 };
            let side = |x: u16| left + (f64::from(x) + 0.5) * W;
            let [from, to] = [from, to].map(|x| side(x) + past * W);
            let (top, foot) = (EDGE + 9.0, tops[1]);
            let _ = writeln!(
                out,
                r#"<rect x="{from:.1}" y="{top:.1}" width="{:.1}" height="{:.1}" rx="{ROUND}" fill="{PANEL}"/>"#,
                to - from,
                join - top
            );
            let mut line = vec![(from, foot), (from, top), (to, top), (to, foot)];
            if moved.is_some() {
                let hung = self.boxes()[0];
                let (near, far) = (side(hung.left), side(hung.left + hung.width - 1));
                line.splice(0..0, [(near, tops[2]), (near, foot)]);
                line.extend([(far, foot), (far, tops[2])]);
            }
            add(BOX, line);
        }
        for (ink, line) in joined(pieces) {
            let _ = writeln!(
                out,
                r#"<path d="{}" fill="none" stroke="{ink}"/>"#,
                outline(&line)
            );
        }
    }

    /// One scrollbar: a rounded track and a rounded thumb.
    fn scrollbar(&self, out: &mut String, left: f64, tops: &[f64], region: Region) {
        let Some(x) = region.bar else { return };
        let rows: Vec<u16> = (region.top..region.top + region.rows)
            .filter(|y| self.barred(x, *y))
            .collect();
        let thumb: Vec<u16> = rows
            .iter()
            .copied()
            .filter(|y| self.glyph(x, *y) == '█')
            .collect();
        for (rows, ink) in [(rows, RULE), (thumb, THUMB)] {
            let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
                continue;
            };
            let (from, to) = (tops[usize::from(*first)], tops[usize::from(*last) + 1]);
            let _ = writeln!(
                out,
                r#"<rect x="{:.1}" y="{:.1}" width="6" height="{:.1}" rx="3" fill="{ink}"/>"#,
                left + f64::from(x) * W + 1.0,
                from + 2.0,
                to - from - 4.0
            );
        }
    }

    /// Row `y`'s marks and words; those left of `half` clear the dots.
    fn inks(&self, out: &mut String, left: f64, tops: &[f64], y: u16, half: u16, over: bool) {
        let title = hex(theme().chrome.fg, INK);
        let track = hex(theme().spark_track.fg, INK);
        let at = |x: u16| left + (f64::from(x) + if x < half { DOTS } else { 0.0 }) * W;
        let drawn = |x: u16| {
            let glyph = self.glyph(x, y);
            let (ink, _) = paints(self.buf[(x, y)].style());
            if arms(glyph).is_some() || self.barred(x, y) {
                return Some(String::new());
            }
            mark(glyph, at(x), self.line(tops, x, y), &ink, ink == track)
        };
        let width = self.buf.area.width;
        let mut x = 0;
        while x < width {
            let cell = &self.buf[(x, y)];
            let hidden = self.covered(x, y) != over || (!over && y > 0 && self.cut(x, y));
            if self.glyph(x, y) == ' ' || hidden {
                x += 1;
                continue;
            }
            if let Some(mark) = drawn(x) {
                out.push_str(&mark);
                x += 1;
                continue;
            }
            let (from, style) = (x, cell.style());
            let ink = paints(style).0;
            let mut word = String::new();
            while x < width
                && self.glyph(x, y) != ' '
                && drawn(x).is_none()
                && paints(self.buf[(x, y)].style()).0 == ink
                && self.buf[(x, y)].style().add_modifier == style.add_modifier
                && (from < half) == (x < half)
                && self.covered(x, y) == over
            {
                word.push(self.glyph(x, y));
                x += 1;
            }
            // The title bar's words are the window's title, not an accent.
            let ink = if y == 0 && ink == title {
                INK
            } else {
                ink.as_str()
            };
            text(
                out,
                at(from),
                self.line(tops, from, y),
                &word,
                x - from,
                ink,
                style.add_modifier,
            );
        }
    }
}

type Point = (f64, f64);

/// The pieces that meet end to end, as whole lines.
fn joined(mut pieces: Vec<(String, Vec<Point>)>) -> Vec<(String, Vec<Point>)> {
    let meets = |a: Point, b: Point| (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01;
    let mut whole = Vec::new();
    while let Some((ink, mut line)) = pieces.pop() {
        while let Some(at) = pieces.iter().position(|(other, piece)| {
            let (first, last) = (piece[0], piece[piece.len() - 1]);
            *other == ink
                && [line[0], line[line.len() - 1]]
                    .iter()
                    .any(|end| meets(*end, first) || meets(*end, last))
        }) {
            let mut next = pieces.swap_remove(at).1;
            if !meets(line[line.len() - 1], next[0])
                && !meets(line[line.len() - 1], next[next.len() - 1])
            {
                line.reverse();
            }
            if !meets(line[line.len() - 1], next[0]) {
                next.reverse();
            }
            line.extend(next.into_iter().skip(1));
        }
        whole.push((ink, line));
    }
    whole.reverse();
    whole
}

/// How far from its corner a line starts to turn.
const ROUND: f64 = 4.0;

/// A line through `points`, its corners rounded, closed where it ends at its start.
fn outline(points: &[Point]) -> String {
    let mut points = points.to_vec();
    points.dedup_by(|a, b| (a.0 - b.0).abs() + (a.1 - b.1).abs() < 0.01);
    let straight = |a: Point, b: Point, c: Point| {
        (a.0 - b.0).abs() + (b.0 - c.0).abs() < 0.01 || (a.1 - b.1).abs() + (b.1 - c.1).abs() < 0.01
    };
    let mut turns: Vec<Point> = Vec::new();
    for (i, point) in points.iter().enumerate() {
        let inner = i > 0 && i + 1 < points.len();
        if !inner || !straight(points[i - 1], *point, points[i + 1]) {
            turns.push(*point);
        }
    }
    let toward = |from: Point, to: Point| {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let length = dx.hypot(dy);
        let step = ROUND.min(length / 2.0) / length;
        (from.0 + dx * step, from.1 + dy * step)
    };
    let (first, last) = (turns[0], turns[turns.len() - 1]);
    let mut path = format!("M{:.1} {:.1}", first.0, first.1);
    for i in 1..turns.len() - 1 {
        let (into, away) = (
            toward(turns[i], turns[i - 1]),
            toward(turns[i], turns[i + 1]),
        );
        let _ = write!(
            path,
            "L{:.1} {:.1}Q{:.1} {:.1} {:.1} {:.1}",
            into.0, into.1, turns[i].0, turns[i].1, away.0, away.1
        );
    }
    if (first.0 - last.0).abs() < 0.01 && (first.1 - last.1).abs() < 0.01 {
        path.push('Z');
    } else {
        let _ = write!(path, "L{:.1} {:.1}", last.0, last.1);
    }
    path
}

/// A word whose width the grid sets, whatever the reader's font is.
fn text(out: &mut String, x: f64, middle: f64, word: &str, columns: u16, ink: &str, how: Modifier) {
    let mut more = String::new();
    if how.contains(Modifier::BOLD) {
        more.push_str(r#" font-weight="700""#);
    }
    if how.contains(Modifier::UNDERLINED) {
        more.push_str(r#" text-decoration="underline""#);
    }
    let word = word
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let _ = writeln!(
        out,
        r#"<text x="{x:.1}" y="{:.1}" textLength="{:.1}" lengthAdjust="spacingAndGlyphs" fill="{ink}"{more}>{word}</text>"#,
        middle + 4.8,
        f64::from(columns) * W,
    );
}

/// A glyph that is a mark rather than a letter, so no font has to carry it.
fn mark(glyph: char, x: f64, middle: f64, ink: &str, track: bool) -> Option<String> {
    let mid = x + W / 2.0;
    let line = |d: String| {
        Some(format!(
            "<path d=\"{d}\" fill=\"none\" stroke=\"{ink}\" stroke-width=\"1.2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>\n"
        ))
    };
    let block = |x: f64, y: f64, w: f64, h: f64, r: f64| {
        Some(format!(
            "<rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{w:.1}\" height=\"{h:.1}\" rx=\"{r}\" fill=\"{ink}\"/>\n"
        ))
    };
    let solid = |d: String| Some(format!("<path d=\"{d}\" fill=\"{ink}\"/>\n"));
    // A sparkline's bars stand on one line, and the tall ones rise above the row.
    let floor = middle + 4.0;
    match glyph {
        '_' if track => block(x + 0.5, floor - 1.0, 7.0, 1.0, 0.5),
        '▁'..='█' => {
            let level = f64::from(u32::from(glyph) - 0x2580);
            let tall = 2.0 + (level - 1.0) * 18.0 / 7.0;
            block(
                x + 0.5,
                floor - tall,
                7.0,
                tall,
                if level > 1.0 { 1.5 } else { 1.0 },
            )
        }
        // Drawn with the lines, a run of them as one bar.
        '┃' => Some(String::new()),
        '╎' => line(format!(
            "M{mid:.1} {:.1}v4.6m0 4v4.6m0 4v4.6",
            middle - 10.9
        )),
        '■' => block(x + 0.5, middle - 4.0, 7.0, 8.0, 2.0),
        '●' => Some(format!(
            "<circle cx=\"{mid:.1}\" cy=\"{middle:.1}\" r=\"4\" fill=\"{ink}\"/>\n"
        )),
        '▎' => block(x, middle - ROW / 2.0, 2.0, ROW, 1.0),
        '▸' | '▶' => solid(format!("M{:.1} {:.1}v7l5.4 -3.5z", x + 1.4, middle - 3.5)),
        '▾' | '▼' => solid(format!("M{:.1} {:.1}h6.4l-3.2 4.6z", x + 0.9, middle - 2.0)),
        '▴' | '▲' => solid(format!(
            "M{:.1} {:.1}h6.4l-3.2 -4.6z",
            x + 0.9,
            middle + 2.4
        )),
        '↳' => line(format!(
            "M{:.1} {:.1}v5h5m-2.2 -2.3l2.3 2.3l-2.3 2.3",
            x + 1.4,
            middle - 4.5
        )),
        '✕' => line(format!("M{:.1} {:.1}l5 6m0 -6l-5 6", x + 1.5, middle - 3.0)),
        '✓' => line(format!("M{:.1} {middle:.1}l2 3l4 -6.5", x + 1.1)),
        '✎' => line(format!(
            "M{:.1} {:.1}l5 -6.2l1.6 1.4l-5 6.2l-2 .6z",
            x + 0.9,
            middle + 3.4
        )),
        '↑' => line(format!(
            "M{mid:.1} {:.1}v-8.4m-2.4 2.6l2.4 -2.6l2.4 2.6",
            middle + 4.2
        )),
        '↓' => line(format!(
            "M{mid:.1} {:.1}v8.4m-2.4 -2.6l2.4 2.6l2.4 -2.6",
            middle - 4.2
        )),
        // The same two with a broken stem.
        '⇡' => line(format!(
            "M{mid:.1} {:.1}v-1.4m0 -2.2v-4.8m-2.4 2.6l2.4 -2.6l2.4 2.6",
            middle + 4.2
        )),
        '⇣' => line(format!(
            "M{mid:.1} {:.1}v1.4m0 2.2v4.8m-2.4 -2.6l2.4 2.6l2.4 -2.6",
            middle - 4.2
        )),
        '←' => line(format!(
            "M{:.1} {middle:.1}h-6.4m2.4 -2.4l-2.4 2.4l2.4 2.4",
            x + 7.2
        )),
        '→' => line(format!(
            "M{:.1} {middle:.1}h6.4m-2.4 -2.4l2.4 2.4l-2.4 2.4",
            x + 0.9
        )),
        _ => None,
    }
}

/// Wider than a page, so every picture is shown at the page's whole width.
const SHOWN: f64 = 1012.0;

fn document(width: f64, height: f64, label: &str, inner: &str) -> String {
    let tall = SHOWN * height / width;
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {width:.0} {height:.0}\" width=\"{SHOWN:.0}\" height=\"{tall:.0}\" role=\"img\"\n     aria-label=\"{label}\">\n<g font-family=\"{FONT}\" font-size=\"13.5\">\n{inner}</g>\n</svg>\n"
    )
}

fn framed(shot: &Shot, label: &str) -> String {
    let tops = shot.tops();
    document(
        f64::from(shot.buf.area.width) * W + 2.0 * EDGE,
        tops[tops.len() - 1] + EDGE,
        label,
        &shot.window(EDGE),
    )
}

const WATCH: &str = "src/watch.rs";
const FRAME: &str = "src/frame.rs";

const WATCH_OLD: &str = r#"//! Turns a burst of file events into one frame.

use std::time::{Duration, Instant};

use crate::{Event, Frame};

/// How long the files must stay quiet before a frame.
const DEBOUNCE: Duration = Duration::from_millis(10);

/// The events of one burst, until it ends.
pub struct Watch {
    pending: Vec<Event>,
    deadline: Instant,
}

impl Watch {
    pub fn new(now: Instant) -> Self {
        Self {
            pending: Vec::new(),
            deadline: now,
        }
    }

    /// Whether a burst is still being collected.
    pub fn is_open(&self) -> bool {
        !self.pending.is_empty()
    }

    /// The frame for a burst that has gone quiet.
    pub fn due(&mut self, now: Instant) -> Option<Frame> {
        if now < self.deadline {
            return None;
        }
        self.flush()
    }

    /// Adds one event to the burst.
    fn coalesce(&mut self, ev: Event) -> Option<Frame> {
        self.deadline = ev.at;
        self.pending.push(ev);
        None
    }

    fn flush(&mut self) -> Option<Frame> {
        let events = std::mem::take(&mut self.pending);
        Frame::of(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_event_waits() {
        let now = Instant::now();
        let mut watch = Watch::new(now);
        assert!(watch.coalesce(Event::write("a.rs")).is_none());
        assert!(watch.is_open());
    }
}
"#;

const FRAME_OLD: &str = r#"//! One frame: the rows a burst of events changed.

use crate::{Event, Row, Screen};

/// The rows to draw, top to bottom.
pub struct Frame {
    rows: Vec<Row>,
}

impl Frame {
    /// The frame for `events`, or nothing when no row moved.
    pub fn of(events: Vec<Event>) -> Option<Self> {
        let mut rows = Vec::new();
        for event in events {
            rows.extend(event.rows());
        }
        Self::some(rows)
    }

    fn some(rows: Vec<Row>) -> Option<Self> {
        (!rows.is_empty()).then_some(Self { rows })
    }

    /// Draws the rows that changed since `last`.
    pub fn draw(&self, last: &Screen, screen: &mut Screen) {
        for (at, row) in self.rows.iter().enumerate() {
            if last.row(at) == Some(row) {
                continue;
            }
            screen.put(at, row.clone());
        }
    }
}
"#;

const CARGO_OLD: &str = r#"[package]
name = "pane"
version = "0.3.0"
edition = "2024"

[dependencies]
notify = "8"
ratatui = "0.30"

[dev-dependencies]
tempfile = "3"

[profile.release]
lto = "thin"
"#;

const CARGO: &str = "Cargo.toml";

/// A repository with three files edited.
fn repository() -> Scratch {
    let swapped = |text: &str, pairs: &[(&str, &str)]| {
        pairs.iter().fold(text.to_owned(), |text, (old, new)| {
            assert_eq!(text.matches(old).count(), 1, "{old:?}");
            text.replace(old, new)
        })
    };
    let scratch = Scratch::new("pictures");
    scratch.write(WATCH, WATCH_OLD);
    scratch.write(FRAME, FRAME_OLD);
    scratch.write(CARGO, CARGO_OLD);
    scratch.commit_all("base");
    let watch = swapped(
        WATCH_OLD,
        &[
            ("from_millis(10)", "from_millis(40)"),
            (
                "        self.deadline = ev.at;\n",
                "        if self.pending.is_empty() {\n            self.deadline = Instant::now() + DEBOUNCE;\n        }\n",
            ),
        ],
    );
    assert_eq!(
        watch.lines().nth(39),
        Some("            self.deadline = Instant::now() + DEBOUNCE;")
    );
    scratch.write(WATCH, watch);
    let frame = swapped(
        FRAME_OLD,
        &[(
            "        let mut rows = Vec::new();\n        for event in events {\n            rows.extend(event.rows());\n        }\n",
            "        let mut rows = Event::rows_of(&events);\n        rows.dedup();\n",
        )],
    );
    scratch.write(FRAME, frame);
    let cargo = swapped(
        CARGO_OLD,
        &[
            (
                "ratatui = \"0.30\"\n",
                "ratatui = \"0.30\"\ntachyonfx = \"0.25\"\n",
            ),
            (
                "[dev-dependencies]\n",
                "[dev-dependencies]\ninsta = \"1.48\"\n",
            ),
        ],
    );
    scratch.write(CARGO, cargo);
    scratch
}

/// Writes over the last two minutes, the newest to `newest`.
fn writes(newest: &str) -> History {
    let now = Instant::now();
    let ago = |seconds| {
        now.checked_sub(Duration::from_secs(seconds))
            .expect("uptime")
    };
    let mut history = History::starting_at(ago(119));
    // How many writes fell in each slice of the two minutes, oldest first.
    let mut at: Vec<(u64, &str)> = Vec::new();
    let early = if newest == WATCH { CARGO } else { WATCH };
    for (path, counts) in [
        (early, [3, 0, 4, 1, 1, 0, 0, 0, 0, 0, 0, 0]),
        (FRAME, [0, 1, 1, 4, 0, 2, 0, 0, 0, 0, 0, 0]),
        (newest, [0, 0, 0, 0, 0, 0, 0, 5, 5, 1, 0, 1]),
    ] {
        for (slice, count) in counts.into_iter().enumerate() {
            let oldest = 118 - slice as u64 * 10;
            at.extend((0..count).map(|n| (oldest - n * 8 / count, path)));
        }
    }
    at.sort_by_key(|it| std::cmp::Reverse(it.0));
    for (seconds, path) in at {
        history.record([path], ago(seconds));
    }
    history
}

/// The pane over `worktree`, after `stage` has set it up.
fn pane(
    scratch: &Scratch,
    worktree: &Worktree,
    size: (u16, u16),
    reading: &str,
    stage: impl FnOnce(&mut App, &mut vigia_core::Frame),
) -> Shot {
    pane_on("main", scratch, worktree, size, reading, stage)
}

/// [`pane`], with `branch` in its header.
fn pane_on(
    branch: &str,
    scratch: &Scratch,
    worktree: &Worktree,
    (width, height): (u16, u16),
    reading: &str,
    stage: impl FnOnce(&mut App, &mut vigia_core::Frame),
) -> Shot {
    let mut frame = worktree.frame();
    materialise(&mut frame);
    let history = writes(reading);
    let highlighter = Highlighter::new();
    let paths = [WATCH, FRAME, CARGO].map(str::to_owned).to_vec();
    highlighter
        .warm_ahead(scratch.root().to_owned(), paths, None)
        .join()
        .expect("warm");
    let mut highlighter = highlighter;
    let mut app = App::past_first_paint();
    app.follow(reading, &frame);
    stage(&mut app, &mut frame);
    let area = Rect::new(0, 0, width, height);
    let chrome = |app: &App| Chrome {
        frame: Some(Duration::from_micros(2400)),
        pulse: app.worktrees_open().then(|| vigia::Beat {
            cells: "▂▃▅▂".to_owned(),
            hot: true,
        }),
        memory: Some(24 * 1024 * 1024),
        ..app.chrome(
            "vigia",
            Some(branch),
            vigia::Stood {
                standing: &Standing::Current,
                now: 0,
            },
            Pointing::default(),
            Default::default(),
            "",
        )
    };
    let (mut files, mut listed) = (6, 6);
    let (mut buf, mut bare, mut laid) =
        (Buffer::empty(area), Buffer::empty(area), Regions::default());
    for _ in 0..4 {
        app.settle_notes_list();
        let body = body_layout(area, &chrome(&app), files, listed);
        let view = app
            .view(&mut frame, &mut highlighter, &history, body)
            .expect("view");
        let chrome = chrome(&app);
        buf = Buffer::empty(area);
        let mut inks = theme();
        if app.worktrees_open() {
            // The history menu's ink for its own selected row.
            inks.path_current = inks.path_current.fg(rgb(0x39c5cf));
        }
        render(&mut buf, area, &view, &inks, Glyphs::Block, &chrome);
        laid = regions(area, &chrome, &view);
        if let Some(cells) = &laid.notes {
            app.notes_list_drawn(cells);
        }
        (files, listed) = (view.files, view.list.len());
        let open = Chrome {
            sheet: None,
            menu: None,
            positions: None,
            worktrees: None,
            notes_list: None,
            ..chrome
        };
        bare = Buffer::empty(area);
        render(&mut bare, area, &view, &theme(), Glyphs::Block, &open);
    }
    Shot { buf, bare, laid }
}

fn anchor() -> Anchor {
    Anchor {
        path: WATCH.to_owned(),
        side: Side::New,
        line: 40,
        text: "            self.deadline = Instant::now() + DEBOUNCE;".to_owned(),
        first: None,
        origin: vigia_core::Origin::Unstaged,
    }
}

fn agent() -> Agent {
    Agent {
        id: "1".to_owned(),
        name: "session1".to_owned(),
        elsewhere: None,
        outdated: false,
    }
}

const ASKED: &str = "should this reset on every event, or just the first?";

fn entry(id: &str, path: &str, line: u32, text: &str, body: &str, status: Status) -> Entry {
    Entry {
        note: Note {
            id: id.to_owned(),
            path: path.to_owned(),
            side: Side::New,
            line,
            text: text.to_owned(),
            first: None,
            body: body.to_owned(),
            status,
            reply: None,
            written: UNIX_EPOCH + Duration::from_secs(u64::from(line)),
        },
        post: Post::With {
            agent: Holder {
                session: "1".to_owned(),
                name: "session1".to_owned(),
            },
            ended: false,
        },
    }
}

fn fill(app: &mut App, entries: Vec<Entry>) {
    app.set_notes(entries.iter().map(|it| it.note.clone()).collect());
    app.outbox_mut().fill(entries, vec![agent()]);
}

/// The list open from the header: two notes to send and two sent.
fn notes_list(app: &mut App, scratch: &Scratch) {
    let line = |path: &str, text: &str| {
        let file = std::fs::read_to_string(scratch.path_of(path)).expect("read");
        let at = file
            .lines()
            .position(|line| line.contains(text))
            .expect("the line");
        u32::try_from(at + 1).expect("a line number")
    };
    let noted = |id: &str, path: &str, text: &str, body: &str, status| {
        entry(id, path, line(path, text), text, body, status)
    };
    let held = |mut it: Entry| {
        it.post = Post::Held;
        it
    };
    fill(
        app,
        vec![
            held(noted(
                "n1",
                WATCH,
                "from_millis(40)",
                "is 40ms enough on Windows?",
                Status::Open,
            )),
            held(noted(
                "n2",
                WATCH,
                "        None",
                "say why this is None",
                Status::Open,
            )),
            noted(
                "n3",
                FRAME,
                "rows.dedup()",
                "can a row come twice?",
                Status::Seen,
            ),
            noted(
                "n4",
                FRAME,
                "rows_of",
                "does this copy the rows?",
                Status::Open,
            ),
        ],
    );
}

/// The config menu on its Notes tab, with Claude Code set up.
fn claude(app: &mut App, frame: &mut vigia_core::Frame) {
    let tab = TABS
        .iter()
        .position(|(name, _)| *name == "Notes")
        .expect("a Notes tab");
    let row = TABS[tab]
        .1
        .iter()
        .position(|row| *row == vigia::menu::Row::Claude)
        .expect("its row");
    for action in [
        Action::ToggleMenu,
        Action::MenuTabTo(tab),
        Action::MenuMove(isize::try_from(row).expect("a row")),
    ] {
        app.apply(action, frame, 10).expect("the menu");
    }
    let asked = app.ask_claude();
    let mut setup = Setup::default();
    [setup.reads, setup.reaches, setup.mentions, setup.follows] = [true; 4];
    app.set_claude(asked, setup, None);
}

/// Every state a note can be in under a line.
fn states(app: &mut App) {
    let mut answered = entry("n1", WATCH, 40, &anchor().text, ASKED, Status::Seen);
    answered.note.reply = Some("just the first, or a steady stream never draws".to_owned());
    fill(
        app,
        vec![
            answered,
            entry(
                "n2",
                WATCH,
                43,
                "        None",
                "say why this is None",
                Status::Open,
            ),
            entry(
                "n3",
                WATCH,
                42,
                "        self.pending.insert(ev);",
                "can this be a push?",
                Status::Open,
            ),
            entry(
                "n4",
                WATCH,
                25,
                "    pub fn len(&self) -> usize {",
                "who calls this?",
                Status::Open,
            ),
        ],
    );
}

/// The repository with one change in `src/watch.rs`.
fn one_hunk() -> Scratch {
    let scratch = repository();
    let edited = std::fs::read_to_string(scratch.path_of(WATCH)).expect("read");
    scratch.write(WATCH, edited.replace("from_millis(40)", "from_millis(10)"));
    scratch
}

/// The repository with one change staged and another made to the same file after.
fn staged() -> Scratch {
    let scratch = repository();
    let edited = std::fs::read_to_string(scratch.path_of(WATCH)).expect("read");
    scratch.write(WATCH, edited.replace("from_millis(40)", "from_millis(10)"));
    scratch.git(&["add", WATCH, CARGO]);
    scratch.write(WATCH, edited);
    scratch
}

/// The repository with `src/frame.rs` renamed, then edited.
fn renamed() -> Scratch {
    let scratch = repository();
    let edited = std::fs::read_to_string(scratch.path_of(FRAME)).expect("read");
    scratch.remove(FRAME);
    scratch.write("src/draw.rs", edited);
    scratch
}

/// A binary file, a conflict and a rename with no edit.
fn no_diffs() -> Scratch {
    let scratch = Scratch::new("pictures-no-diff");
    scratch.write(WATCH, WATCH_OLD);
    scratch.write(FRAME, FRAME_OLD);
    scratch.write("assets/logo.png", [0x89, b'P', b'N', b'G', 0, 1]);
    scratch.commit_all("base");
    scratch.git(&["checkout", "-q", "-b", "longer"]);
    scratch.write(
        WATCH,
        WATCH_OLD.replace("from_millis(10)", "from_millis(40)"),
    );
    scratch.commit_all("longer");
    scratch.git(&["checkout", "-q", "-"]);
    scratch.write(
        WATCH,
        WATCH_OLD.replace("from_millis(10)", "from_millis(25)"),
    );
    scratch.commit_all("shorter");
    scratch.git_may_fail(&["merge", "longer"]);
    scratch.write("assets/logo.png", [0x89, b'P', b'N', b'G', 0, 2]);
    scratch.remove(FRAME);
    scratch.write("src/draw.rs", FRAME_OLD);
    scratch
}

fn self_first_file(shot: &Shot) -> u16 {
    shot.laid.list.top
}

/// The glance picture, with a name beside each part of the pane.
fn glance(shot: &Shot, label: &str) -> String {
    let (margin, tops) = (72.0, shot.tops());
    let (width, height) = (f64::from(shot.buf.area.width) * W, tops[tops.len() - 1]);
    let left = margin + EDGE;
    let mut inner = format!(
        "<rect x=\"0.5\" y=\"0.5\" width=\"{:.1}\" height=\"{:.1}\" rx=\"16\" fill=\"#010409\" stroke=\"{FRAME_INK}\"/>\n",
        left + width + EDGE - 1.0,
        height + EDGE - 1.0
    );
    inner.push_str(&shot.window(left));
    let row = |said: &str| {
        (0..shot.buf.area.height)
            .find(|y| shot.row(*y).contains(said))
            .expect("a labelled row")
    };
    let parts = [
        ("header", 0),
        ("list", self_first_file(shot)),
        ("diff", row("@@")),
        ("status", shot.buf.area.height - 1),
    ];
    for (name, y) in parts {
        let middle = (tops[usize::from(y)] + tops[usize::from(y) + 1]) / 2.0;
        let columns = u16::try_from(name.len()).expect("a short name");
        let from = margin - 12.0 - f64::from(columns) * W;
        text(
            &mut inner,
            from,
            middle,
            name,
            columns,
            INK,
            Modifier::empty(),
        );
        let _ = writeln!(
            inner,
            "<path d=\"M{:.1} {middle:.1}H{left:.1}\" stroke=\"#6e7681\"/>",
            margin - 7.0
        );
    }
    document(left + width + EDGE, height + EDGE, label, &inner)
}

/// Glyphs past ASCII that a picture may leave as text: every common monospace
/// font carries them.
const TEXT: &str = "·…";

/// Each picture and its alt text, which every page that shows it repeats.
const LABELS: &[(&str, &str)] = &[
    (
        "frame-history.svg",
        "The vigia pane with the history menu open from the header. The first row is what is not committed yet, then four commits with their age, id, subject, file count and line counts, then the point where the branch began. The cursor is on the second commit, with its three files listed under it. A bar down the left runs from now to that commit, and the line at the bottom says whether to show everything since it, as here, or only that commit.",
    ),
    (
        "frame-worktrees.svg",
        "The vigia pane with the worktree menu open from the header. It lists four worktrees with the agent in three of them, how recently each was written, its commits and its line counts. Marks after three of the branches say how far each is from its upstream. The cursor is on wrap, where an agent is writing now, with its three changed files listed under it.",
    ),
    (
        "preview.svg",
        "The vigia interface: a pinned list of three changed files, each row with a status letter, a path, a heat strip, a sparkline and line counts, a caret on the file being read and a dot on the one written last; under it that file's syntax highlighted diff, with a note box open under a changed line and the sentence for the agent typed in it, a scrollbar down the side, and a status bar with key hints, frame time, memory and the follow state.",
    ),
    (
        "frame-glance.svg",
        "The vigia pane, labelled down its left side: the header naming the worktree and how many files changed; the list of changed files with their status letters, paths, sparklines and line counts, the newest marked by a pulse, and heat strips showing where in each file the changes sit; the diff of the file being read, with its heading, hunk and lines; and the status bar with key hints, frame time, memory and position.",
    ),
    (
        "frame-note-states.svg",
        "The vigia pane with one changed file carrying four notes: one whose line has left the diff, drawn under the file's heading and marked gone; one the agent has answered, marked answered with its reply under it; one on the changed line, marked sent; and one whose line was edited under it, marked changed.",
    ),
    (
        "frame-note-box.svg",
        "The vigia pane with the note box open under a changed line, titled with the file and line it is about, holding a half-typed sentence, with Enter sends and Esc cancels along its bottom edge.",
    ),
    (
        "frame-sheet.svg",
        "The vigia pane with the gestures sheet open over it: every key in one column and every mouse gesture in the next, each beside what it does.",
    ),
    (
        "frame-menu.svg",
        "The vigia pane with the config menu open over it: every setting with where it stands, under the tabs View, Look, Pictures, Notes and App.",
    ),
    (
        "frame-claude.svg",
        "The vigia pane with the config menu open on the Notes tab. The Claude Code row reads ready, and the four lines under it each read yes: the agent can read your notes, a note reaches a running session, open notes are mentioned at each prompt, and notes follow the agent to its worktree.",
    ),
    (
        "frame-notes-list.svg",
        "The vigia pane with the notes list open from the header. The first row sends the two notes that wait to the agent named at its right end. Under it are four notes with their file and line, two to send, one seen and one sent, then the settings to show notes in the code and to send each note as it is written.",
    ),
    (
        "frame-rename.svg",
        "The vigia pane listing a renamed and edited file as its new path, an arrow and its old path, above its diff.",
    ),
    (
        "frame-staged.svg",
        "The vigia pane with staged changes shown: an unstaged run and a staged run, each under its own labelled rule, one file appearing in both.",
    ),
    (
        "frame-no-diff.svg",
        "The vigia pane with three files that have no line diff: a binary file and an unresolved conflict, each saying so under its name, and a rename with no edit, which names both paths.",
    ),
];

/// The history menu: a branch with four commits, the cursor on the second.
fn history(app: &mut App, frame: &mut vigia_core::Frame) {
    const HOUR: i64 = 3600;
    let facts = |files, added, removed| vigia::Facts {
        files,
        added,
        removed,
    };
    // Real commits for their ids. What a row says is fixed here, so the picture
    // does not change with the day it is drawn.
    let deep = Scratch::new("pictures-history");
    for nth in 0..5 {
        deep.write("step.txt", format!("{nth}\n"));
        deep.commit_all("step");
    }
    let mut commits = deep
        .worktree()
        .commits_from(None, 5)
        .expect("commits")
        .commits;
    let point = commits.pop().expect("the branch point");
    let mut counted = std::collections::HashMap::new();
    for (commit, (named, subject, ago, facts, rows)) in commits.iter_mut().zip([
        (
            "8c41d2",
            "Group the events by burst",
            HOUR / 3,
            facts(2, 31, 6),
            vec![("src/frame.rs", 9, 2), ("src/watch.rs", 22, 4)],
        ),
        (
            "e07b95",
            "Skip unchanged frames",
            2 * HOUR,
            facts(3, 24, 9),
            vec![
                ("src/frame.rs", 12, 6),
                ("src/rows.rs", 10, 2),
                ("src/watch.rs", 2, 1),
            ],
        ),
        (
            "3fa68b",
            "Give the watcher a deadline",
            5 * HOUR,
            facts(1, 18, 1),
            vec![("src/watch.rs", 18, 1)],
        ),
        (
            "b92e17",
            "Name the event types",
            26 * HOUR,
            facts(2, 14, 8),
            vec![("src/event.rs", 11, 5), ("src/watch.rs", 3, 3)],
        ),
    ]) {
        named.clone_into(&mut commit.named);
        subject.clone_into(&mut commit.subject);
        commit.when = -ago;
        let rows = rows
            .into_iter()
            .map(|(path, added, removed)| vigia::commits::CommitFile {
                path: path.to_owned(),
                churn: Some((added, removed)),
            })
            .collect();
        counted.insert(
            commit.id.to_string(),
            vigia::commits::Counted {
                facts,
                rows,
                more: 0,
            },
        );
    }
    let since = Standing::Since {
        at: point.id,
        named: "main".to_owned(),
    };
    app.set_places(vigia::Places {
        commits,
        current: Some(facts(3, 8, 6)),
        point: Some((since, Some(facts(6, 95, 30)))),
        counted,
        ..Default::default()
    });
    app.apply(Action::TogglePositions, frame, 10).expect("open");
    app.apply(Action::PositionsMove(2), frame, 10)
        .expect("down");
}

/// The worktree menu: two agents at work in other worktrees, one quiet.
fn worktrees(app: &mut App, frame: &mut vigia_core::Frame) {
    let now = Instant::now();
    let row = |name: &str, agent: Option<&str>| vigia::worktrees::MenuRow {
        key: std::path::PathBuf::from(name),
        name: name.to_owned(),
        reason: None,
        sessions: agent.map(str::to_owned).into_iter().collect(),
        activity: None,
        tally: None,
        drift: None,
        uncounted: false,
        own: false,
    };
    let busy = |name, agent, cells, ago, (ahead, files, added, removed)| {
        let mut row = row(name, agent);
        row.activity = Some(vigia_core::Activity {
            cells,
            last: now.checked_sub(Duration::from_secs(ago)),
        });
        row.tally = Some(vigia_core::Tally {
            added,
            removed,
            ahead,
            files,
        });
        row
    };
    let mut own = row("main", Some("session1"));
    own.own = true;
    own.tally = Some(vigia_core::Tally {
        added: 8,
        removed: 6,
        ahead: 0,
        files: 3,
    });
    app.set_listable(true);
    app.set_worktree_rows(
        vec![
            own,
            busy(
                "docs",
                Some("session2"),
                [0, 2, 3, 1, 0, 0, 0, 0],
                180,
                (2, 1, 15, 3),
            ),
            busy(
                "wrap",
                Some("session3"),
                [1, 2, 3, 2, 3, 5, 4, 5],
                0,
                (1, 3, 42, 11),
            ),
            busy("theme", None, [0; 8], 2400, (3, 1, 4, 4)),
        ]
        .into_iter()
        .zip([(0, 0), (2, 0), (1, 1), (0, 4)])
        .map(|(mut row, (ahead, behind))| {
            row.drift = Some(vigia_core::Drift::counted(&row.name, ahead, behind));
            row
        })
        .collect(),
        now,
    );
    app.apply(Action::ToggleWorktrees, frame, 10).expect("open");
    let file = |path: &str, kind, added, removed| vigia_core::FileRow {
        path: path.to_owned(),
        kind,
        churn: Some((added, removed)),
    };
    app.set_worktree_files(Some(vigia_core::Files {
        key: std::path::PathBuf::from("wrap"),
        rows: vec![
            file("src/wrap.rs", vigia_core::ChangeKind::Added, 30, 0),
            file("src/rows.rs", vigia_core::ChangeKind::Modified, 9, 8),
            file("src/frame.rs", vigia_core::ChangeKind::Modified, 3, 3),
        ],
        more: 0,
    }));
}

/// Every picture, as `(file, alt text, svg)`.
fn pictures() -> Vec<(&'static str, &'static str, String)> {
    let scratch = repository();
    let worktree = scratch.worktree();
    let mut drawn = Vec::new();
    let mut save = |file: &'static str, draw: &dyn Fn(&str) -> String| {
        let label = LABELS.iter().find(|it| it.0 == file).expect("a label").1;
        drawn.push((file, label, draw(label)));
    };
    let list = pane(&scratch, &worktree, (90, 18), CARGO, |app, frame| {
        app.apply(Action::ToggleSingle, frame, 10)
            .expect("one file");
        notes_list(app, &scratch);
        app.apply(Action::ToggleAutoSend, frame, 10).expect("off");
        app.apply(Action::ToggleNotesList, frame, 10).expect("open");
        // Opening asks for the agents again, and here is the answer.
        app.outbox_mut().set_agents(vec![agent()]);
    });
    save("frame-notes-list.svg", &|label| framed(&list, label));
    let menu = pane(&scratch, &worktree, (90, 21), CARGO, |app, frame| {
        claude(app, frame);
    });
    save("frame-claude.svg", &|label| framed(&menu, label));
    let menu = pane(&scratch, &worktree, (90, 21), CARGO, |app, frame| {
        app.apply(Action::ToggleMenu, frame, 10).expect("the menu");
    });
    save("frame-menu.svg", &|label| framed(&menu, label));
    let sheet = pane(&scratch, &worktree, (90, 29), CARGO, |app, frame| {
        app.apply(Action::ToggleSheet, frame, 20)
            .expect("the sheet");
    });
    save("frame-sheet.svg", &|label| framed(&sheet, label));
    let glanced = pane(&scratch, &worktree, (84, 19), WATCH, |_, _| {});
    save("frame-glance.svg", &|label| glance(&glanced, label));
    let boxed = pane(&scratch, &worktree, (90, 22), WATCH, |app, _| {
        app.open_box(anchor(), None);
        app.set_box_sessions(vec![vigia::Recipient {
            id: "1".to_owned(),
            label: "session1".to_owned(),
        }]);
        app.box_paste("should this reset on every event, or just the fir");
    });
    save("frame-note-box.svg", &|label| framed(&boxed, label));
    let shot = pane_on("burst", &scratch, &worktree, (90, 20), CARGO, history);
    save("frame-history.svg", &|label| framed(&shot, label));
    let shot = pane(&scratch, &worktree, (90, 18), CARGO, worktrees);
    save("frame-worktrees.svg", &|label| framed(&shot, label));
    let answered = one_hunk();
    let worktree = answered.worktree();
    let preview = pane(&answered, &worktree, (90, 23), WATCH, |app, _| {
        let mut why = entry(
            "n2",
            FRAME,
            14,
            "        rows.dedup();",
            "why?",
            Status::Seen,
        );
        why.note.reply = Some("two events can name one row".to_owned());
        fill(app, vec![why]);
        app.open_box(anchor(), None);
        app.set_box_sessions(vec![vigia::Recipient {
            id: "1".to_owned(),
            label: "session1".to_owned(),
        }]);
        app.box_paste(ASKED);
    });
    save("preview.svg", &|label| framed(&preview, label));
    let noted = pane(&answered, &worktree, (90, 32), WATCH, |app, frame| {
        app.apply(Action::ToggleSingle, frame, 10)
            .expect("one file");
        states(app);
    });
    save("frame-note-states.svg", &|label| framed(&noted, label));
    for (file, scratch, size, reading) in [
        ("frame-staged.svg", staged(), (90, 24), FRAME),
        ("frame-rename.svg", renamed(), (90, 21), "src/draw.rs"),
        ("frame-no-diff.svg", no_diffs(), (90, 16), "assets/logo.png"),
    ] {
        let worktree = scratch.worktree();
        let shot = pane(&scratch, &worktree, size, reading, |app, frame| {
            if file == "frame-staged.svg" {
                app.apply(Action::ToggleStaged, frame, 10)
                    .expect("the staged run");
            }
        });
        save(file, &|label| framed(&shot, label));
    }
    drawn
}

fn root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &std::path::Path) -> String {
    std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
        .replace("\r\n", "\n")
}

/// Every run of text in `svg`, as its tag and its words.
fn runs(svg: &str) -> Vec<(&str, &str)> {
    svg.split("<text")
        .skip(1)
        .map(|it| {
            let (tag, rest) = it.split_once('>').expect("a closed tag");
            (tag, rest.split("</text>").next().unwrap_or_default())
        })
        .collect()
}

fn number(tag: &str, name: &str) -> Option<f64> {
    tag.split_once(&format!(" {name}=\""))?
        .1
        .split('"')
        .next()?
        .parse()
        .ok()
}

/// Each picture is what the pane draws today.
#[test]
fn pictures_match() {
    let write = std::env::var_os("PICTURES").is_some_and(|it| it == "write");
    for (file, _, svg) in pictures() {
        let path = root().join("assets").join(file);
        if write {
            std::fs::write(&path, &svg).expect("write");
        }
        assert!(
            read(&path) == svg,
            "{file} is not what the pane draws today; run `PICTURES=write cargo test -p vigia --test frames`"
        );
    }
}

/// A viewer's font cannot move a word off the grid: every run has a fixed width
/// that ends inside the picture, and only glyphs most fonts carry are text.
#[test]
fn text_holds_its_place() {
    for (file, _) in LABELS {
        let svg = read(&root().join("assets").join(file));
        let wide: f64 = svg
            .split_once("viewBox=\"0 0 ")
            .and_then(|it| it.1.split(' ').next()?.parse().ok())
            .expect("a viewBox");
        let runs = runs(&svg);
        assert!(!runs.is_empty(), "{file} has no text");
        for (tag, words) in runs {
            let (Some(x), Some(length)) = (number(tag, "x"), number(tag, "textLength")) else {
                panic!("{file} draws {words:?} with no fixed width");
            };
            assert!(
                x >= 0.0 && x + length <= wide,
                "{file} draws {words:?} past its edge"
            );
            if let Some(c) = words.chars().find(|c| !c.is_ascii() && !TEXT.contains(*c)) {
                panic!("{file} draws {c:?} as text, where it needs a shape");
            }
        }
    }
}

/// Every picture in `assets/` is drawn here, and every page that shows one
/// gives it its alt text.
#[test]
fn pages_name_pictures() {
    for entry in std::fs::read_dir(root().join("assets")).expect("assets/") {
        let name = entry.expect("an entry").file_name();
        let name = name.to_string_lossy();
        assert!(
            !name.starts_with("frame-") || LABELS.iter().any(|it| it.0 == name),
            "assets/{name} is a picture nothing draws"
        );
    }
    let hosted = "https://raw.githubusercontent.com/breferrari/vigia/main/assets/";
    let readme = read(&root().join("README.md"));
    assert_eq!(
        readme.matches("assets/frame-").count(),
        readme.matches(&format!("{hosted}frame-")).count(),
        "README.md links a picture by a relative path, which crates.io cannot load"
    );
    let mut pages = vec![("README.md".to_owned(), readme, hosted)];
    for entry in std::fs::read_dir(root().join("docs")).expect("docs/") {
        let path = entry.expect("an entry").path();
        if path.extension().is_some_and(|it| it == "md") {
            pages.push((path.display().to_string(), read(&path), "../assets/"));
        }
    }
    for (file, label) in LABELS {
        let mut shown = 0;
        for (page, text, prefix) in &pages {
            for (at, _) in text.match_indices(&format!("({prefix}{file})")) {
                let alt = text[..at].rsplit("![").next().unwrap_or_default();
                assert_eq!(
                    alt.trim_end_matches(']'),
                    *label,
                    "{page} shows {file} with other alt text"
                );
                shown += 1;
            }
            let shows = format!("<img src=\"{prefix}{file}\" alt=\"{label}\"");
            shown += text.matches(&shows).count();
        }
        assert!(shown > 0, "no page shows {file}");
    }
}
