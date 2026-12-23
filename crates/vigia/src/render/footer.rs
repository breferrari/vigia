//! The footer: the key hints, the notice, and which of them gets the row.

use std::borrow::Cow;

use ratatui::layout::Rect;
use ratatui::style::Style;

use super::header::{CELL_GAP, diagnostic_rungs, position_of, position_rungs, state_rungs};
use super::layout::{MIN_BODY, margins_of};
use super::text::{widest_fitting, width_of};
use super::{Chrome, Painter};
use crate::app::Voice;
use crate::theme::Theme;
use crate::view::View;

/// The footer's left-hand side when there is nothing wrong, widest rung first.
const HINT_RUNGS: [&str; 5] = [
    "q quit · f follow · m config · ? keys",
    "q quit · f follow · ? keys",
    "f follow · ? keys",
    "f follow",
    "",
];

/// The rung whose fit decides whether the footer takes a second line.
///
/// One below the widest, because `m config` is a **bonus**: drawn where the line
/// has room to spare and never where it would cost the body a row. It is why the
/// bar gives `m config` up before `q quit` too: `? keys` is still on the line at
/// that rung, and the sheet is where `m` is written down.
const HINT_BASELINE: usize = 1;

/// What joins two hints.
pub const HINT_SEPARATOR: &str = " · ";

/// What the footer will draw, and how many rows it needs.
pub(super) struct Footer<'a> {
    /// One, or two when a single line cannot hold both halves. Zero on a screen
    /// with no room for a footer at all.
    pub(super) rows: u16,
    /// Columns the state may take on its line.
    reserved: usize,
    /// The hints rung, or the notice.
    pub(super) left: Cow<'a, str>,
    /// Whether `left` is a notice, which is what decides its colour.
    voice: Option<Voice>,
    /// Whether a rule is drawn above the footer's text.
    rule: bool,
    /// The frame-time and memory cells, already narrowed to what is left after
    /// the hints and the state have taken theirs.
    diagnostics: String,
}

impl<'a> Footer<'a> {
    /// Rows the footer takes off the pane, its rule included.
    pub(super) fn height(&self) -> u16 {
        self.rows + u16::from(self.rule)
    }

    /// Decide the footer's shape from the width, the state, and the file count.
    pub(super) fn plan(area: Rect, chrome: &'a Chrome, files: usize) -> Self {
        // The room the footer's glyphs actually get, which is the pane less its inset
        // on both sides: chrome has no scrollbar reserve standing in for the right-hand
        // half the way a glance row does.
        let (leading, trailing) = margins_of(area.width);
        let width = usize::from(area.width.saturating_sub(leading).saturating_sub(trailing));
        if area.height < 2 {
            return Self {
                rows: 0,
                reserved: 0,
                left: Cow::Borrowed(""),
                voice: None,
                rule: false,
                diagnostics: String::new(),
            };
        }

        // The last file's position is the widest this count can produce, since
        // no position numbers higher than the count itself.
        let widest = position_of(files.saturating_sub(1), files);
        // Whether the footer grows is decided without the notes count: the count
        // moves on a collect, after the layout was taken from this plan, so a
        // count that bought a second line would leave the body a row shorter than
        // the rows collected for it.
        let bare = width_of(widest_fitting(
            &position_rungs(chrome.following, &widest),
            width,
        ));
        let reserved = width_of(widest_fitting(
            &state_rungs(chrome.following, &widest, chrome.notes),
            width,
        ));
        // The gap keeps the state from touching the hints, and is only owed when
        // there is a state to keep away from them.
        let gap = |state: usize| {
            if state == 0 {
                0
            } else {
                state + CELL_GAP.len()
            }
        };
        let taken = gap(reserved);

        // A second line is worth taking only if it buys something: there has to be a
        // state to move up to it, and a body still worth showing underneath.
        let grows = width_of(HINT_RUNGS[HINT_BASELINE]) + gap(bare) > width
            && bare > 0
            // And a hint to fill the line the state leaves, or the row is spent on
            // nothing.
            && !widest_fitting(&HINT_RUNGS, width).is_empty()
            && area.height >= 3 + MIN_BODY;
        let rows = if grows { 2 } else { 1 };
        // Charged the way the second footer line is, against the same floor: one
        // header, the footer's own rows, the rule, and a body still worth showing under
        // it.
        let rule = area.height >= 1 + rows + 1 + MIN_BODY;

        let room = if grows {
            width
        } else {
            width.saturating_sub(taken)
        };
        // A notice is one token: it takes whatever room the line gives it and
        // marks the cut. The hints are a list, so they drop whole rungs instead.
        let hints = widest_fitting(&HINT_RUNGS, room);
        // Last, and out of what is left over, which is the whole design.
        let occupied = taken + CELL_GAP.len() + if grows { 0 } else { width_of(hints) };
        let diagnostics = widest_fitting(
            &diagnostic_rungs(chrome.frame, chrome.memory),
            width.saturating_sub(occupied),
        )
        .to_owned();

        // The readouts are sized beside the hints, so they can leave less.
        let beside = match width_of(&diagnostics) {
            readouts if grows || readouts == 0 => room,
            readouts => room.saturating_sub(readouts + CELL_GAP.len()),
        };
        let (left, voice) = match (&chrome.notice, &chrome.notice_narrow) {
            (Some(notice), narrow) => {
                let narrow = narrow.as_ref().filter(|_| width_of(notice) > room);
                let left = crate::post::next_step_within(notice, beside).map_or_else(
                    || Cow::Borrowed(narrow.unwrap_or(notice).as_str()),
                    Cow::Owned,
                );
                (left, chrome.voice)
            }
            (None, _) => (Cow::Borrowed(hints), None),
        };

        Self {
            rows,
            reserved,
            left,
            voice,
            rule,
            diagnostics,
        }
    }
}

/// The style a message of `voice` settles in: three colours already in the
/// palette, none invented. Shared with the transition, which fades toward
/// exactly this. §11.1.
#[must_use]
pub fn voice_style(voice: Voice, theme: &Theme) -> Style {
    match voice {
        Voice::Said => theme.chrome,
        Voice::Arrived => theme.note,
        Voice::Alert => theme.alert,
    }
}

/// The footer's right-hand token: the readouts and the position, as one string.
/// One placement rather than two, and shared with [`notice_area`](super::layout::notice_area), whose answer
/// is what this leaves.
pub(super) fn footer_right(footer: &Footer<'_>, chrome: &Chrome, view: &View) -> String {
    let position = position_of(view.top.file, view.files);
    // Clamped to what was reserved, not to the width.
    let rungs = state_rungs(chrome.following, &position, chrome.notes);
    let state = widest_fitting(&rungs, footer.reserved);
    match (footer.diagnostics.as_str(), state) {
        ("", state) => state.to_owned(),
        (diagnostics, "") => diagnostics.to_owned(),
        (diagnostics, state) => format!("{diagnostics}{CELL_GAP}{state}"),
    }
}

impl Painter<'_> {
    /// The footer, on the bottom one or two rows of `area`.
    pub(super) fn footer(&mut self, area: Rect, view: &View, chrome: &Chrome, footer: &Footer<'_>) {
        let right = footer_right(footer, chrome, view);

        let style = footer.voice.map_or(self.theme.chrome_dim, |voice| {
            voice_style(voice, self.theme)
        });
        let bottom = Rect {
            y: area.y + area.height - 1,
            height: 1,
            ..area
        };

        // Above the footer's own rows, and full bleed like the one over the diff.
        if footer.rule {
            self.rule(Rect {
                y: bottom.y - footer.rows,
                height: 1,
                ..area
            });
        }

        // Where `put_right` will place that string, and how much of its head the
        // readouts occupy. Computed from the same two strings it is drawn from,
        // so the tint below cannot address a column the text does not.
        let text = self.text_area(bottom);
        let placed = text.x + text.width - width_of(&right).min(usize::from(text.width)) as u16;
        let readouts = width_of(&footer.diagnostics);

        if footer.rows == 2 {
            // State above, hints below. The hints keep the bottom row they had
            // at eighty columns, so narrowing a pane moves the new line in
            // rather than moving the old one out from under the reader.
            let upper = Rect {
                y: bottom.y - 1,
                ..bottom
            };
            self.status_line(
                upper,
                &[""],
                self.theme.chrome_dim,
                &[(right.as_str(), self.theme.chrome_dim)],
            );
            // The inset row for the reason `placed` uses one: the walk is bounded
            // by its `row`'s right edge, and the text's edge is not the pane's.
            self.tint_readouts(Rect { y: upper.y, ..text }, placed, readouts);
            self.status_line(bottom, &[footer.left.as_ref()], style, &[]);
        } else {
            self.status_line(
                bottom,
                &[footer.left.as_ref()],
                style,
                &[(right.as_str(), self.theme.chrome_dim)],
            );
            self.tint_readouts(text, placed, readouts);
        }
    }
}
