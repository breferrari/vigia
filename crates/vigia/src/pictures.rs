//! The pictures of a changed image: where they go on the pane, and how they are
//! built off the paint and kept while they are on or near the screen. Spec §11.1.

use std::collections::{HashMap, HashSet, VecDeque};
#[cfg(test)]
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use image::{DynamicImage, ImageFormat, RgbImage, RgbaImage};
use ratatui::buffer::Buffer;
use ratatui::layout::{Rect, Size};
use ratatui::widgets::Widget;
use ratatui_image::picker::{Picker, ProtocolType};
use ratatui_image::protocol::halfblocks::Halfblocks;
use ratatui_image::sliced::SlicedProtocol;
use vigia_core::{Format, ImageSide, Picture, Source, Sources};

use crate::view::{Near, Row};

#[doc(hidden)]
pub mod fuzz;
mod nesting;
mod pool;
mod price;
mod visits;

use pool::{Finished, Leave, Look, Pool, Stop, panel_pixels};

#[cfg(feature = "pdf")]
mod pdf;

/// Without PDF support the core makes no PDF picture, so neither is reached.
#[cfg(not(feature = "pdf"))]
mod pdf {
    use super::{Built, Job, Leave, PdfDrawn, Stop};

    pub(super) fn sized(_: &Job, _: &Leave<'_>) -> Result<Built, Stop> {
        Err(Stop::Undrawn)
    }

    pub(super) fn drawn(_: &Job, _: &Leave<'_>) -> Result<PdfDrawn, Stop> {
        Err(Stop::Undrawn)
    }
}

/// Columns between two panels.
pub const GAP: u16 = 2;
/// The narrowest a picture scaled down may be and still be drawn.
pub const MIN_WIDTH: u16 = 8;
/// The cell pictures are laid out at until the terminal's is known.
pub const BEFORE_CELL: Cell = (10, 20);

/// Which pictures a changed image draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Old, new, and the mask.
    Three,
    /// The mask alone, where three do not fit.
    Mask,
    /// Old and new, for an image whose size changed.
    Pair,
    /// The new picture alone, where a pair does not fit.
    New,
    /// The new picture of an added image, after the added bar.
    Added,
    /// The old picture of a deleted image, dimmed, after the removed bar.
    Deleted,
}

/// Which bar stands in a picture's first column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bar {
    /// An added image's.
    Added,
    /// A deleted image's.
    Removed,
}

/// Which side of the change a panel draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Side {
    Old,
    New,
}

impl Kind {
    /// The bar in the first column, if this kind has one.
    pub fn bar(self) -> Option<Bar> {
        match self {
            Self::Added => Some(Bar::Added),
            Self::Deleted => Some(Bar::Removed),
            _ => None,
        }
    }

    /// Each panel's side and paint, left to right.
    fn paints(self) -> &'static [(Side, Paint)] {
        match self {
            Self::Three => &[
                (Side::Old, Paint::Plain),
                (Side::New, Paint::Plain),
                (Side::New, Paint::Mask),
            ],
            Self::Mask => &[(Side::New, Paint::Mask)],
            Self::Pair => &[(Side::Old, Paint::Plain), (Side::New, Paint::Plain)],
            Self::New | Self::Added => &[(Side::New, Paint::Plain)],
            Self::Deleted => &[(Side::Old, Paint::Dim)],
        }
    }
}

/// One panel's place: columns from the picture's left edge, and its size in cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Slot {
    /// Columns from the left edge of the picture.
    pub x: u16,
    /// Columns wide.
    pub width: u16,
    /// Rows tall.
    pub rows: u16,
}

/// Where a changed image's pictures go.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Shape {
    /// Which pictures.
    pub kind: Kind,
    /// Rows the tallest panel takes, which is what the view reserves.
    pub rows: u16,
    /// The panels, left to right.
    pub slots: Vec<Slot>,
}

/// An image's size in cells of `cell` device pixels: its own size, or scaled
/// down to fit `width` columns by `rows` rows, keeping its aspect. `None` when
/// it had to be scaled under [`MIN_WIDTH`] columns.
fn fit(side: &ImageSide, width: u16, rows: u16, cell: Cell) -> Option<(u16, u16)> {
    if side.width == 0 || side.height == 0 || width == 0 || rows == 0 || cell.0 == 0 || cell.1 == 0
    {
        return None;
    }
    let (cell_width, cell_height) = (f64::from(cell.0), f64::from(cell.1));
    let (image_width, image_height) = (f64::from(side.width), f64::from(side.height));
    let scale = (f64::from(width) * cell_width / image_width)
        .min(f64::from(rows) * cell_height / image_height)
        .min(1.0);
    // Clamped, since the side that binds can round a hair past the room.
    let columns = ((image_width * scale / cell_width).ceil() as u16).clamp(1, width);
    let tall = ((image_height * scale / cell_height).ceil() as u16).clamp(1, rows);
    (scale >= 1.0 || columns >= MIN_WIDTH).then_some((columns, tall))
}

/// Panels of these fitted sizes laid out from the left, [`GAP`] apart.
fn row_of(kind: Kind, start: u16, sizes: &[(u16, u16)]) -> Shape {
    let mut x = start;
    let slots: Vec<Slot> = sizes
        .iter()
        .map(|&(width, rows)| {
            let slot = Slot { x, width, rows };
            x += width + GAP;
            slot
        })
        .collect();
    Shape {
        kind,
        rows: slots.iter().map(|slot| slot.rows).max().unwrap_or(0),
        slots,
    }
}

/// Where a changed image's pictures go in `width` columns and `rows` rows of
/// `cell` device pixels, or `None` when nothing fits or the terminal cannot
/// draw a half-block's colours.
pub fn shape(
    picture: &Picture,
    width: u16,
    rows: u16,
    cell: Cell,
    truecolour: bool,
) -> Option<Shape> {
    if !truecolour {
        return None;
    }
    // A side no builder has sized yet reserves nothing, and still asks for it.
    if [picture.before, picture.after]
        .iter()
        .flatten()
        .any(|side| !side.sized())
    {
        return Some(Shape {
            kind: Kind::New,
            rows: 0,
            slots: Vec::new(),
        });
    }
    let third = width.saturating_sub(2 * GAP) / 3;
    let one = |kind: Kind, side: &ImageSide| {
        // The bar takes the first column.
        fit(side, width.saturating_sub(1), rows, cell).map(|size| row_of(kind, 1, &[size]))
    };
    match (&picture.before, &picture.after) {
        (Some(old), Some(new)) if (old.width, old.height) == (new.width, new.height) => {
            if let Some(size) = fit(new, third, rows, cell) {
                return Some(row_of(Kind::Three, 0, &[size, size, size]));
            }
            fit(new, width, rows, cell).map(|size| row_of(Kind::Mask, 0, &[size]))
        }
        (Some(old), Some(new)) => {
            let half = width.saturating_sub(GAP) / 2;
            if let (Some(left), Some(right)) =
                (fit(old, half, rows, cell), fit(new, half, rows, cell))
            {
                return Some(row_of(Kind::Pair, 0, &[left, right]));
            }
            fit(new, width, rows, cell).map(|size| row_of(Kind::New, 0, &[size]))
        }
        (None, Some(new)) => one(Kind::Added, new),
        (Some(old), None) => one(Kind::Deleted, old),
        (None, None) => None,
    }
}

/// What names one built picture: the file, its sides' contents, and its shape.
/// A change to any of them is a different picture.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Key {
    /// Repository-relative path.
    pub path: String,
    /// The old side's stamp.
    pub before: Option<u64>,
    /// The new side's stamp.
    pub after: Option<u64>,
    /// Where the panels go.
    pub shape: Shape,
}

impl Key {
    /// The key of `picture` at `path` drawn in `shape`.
    pub fn of(path: &str, picture: &Picture, shape: Shape) -> Self {
        Self {
            path: path.to_owned(),
            before: picture.before.map(|side| side.stamp),
            after: picture.after.map(|side| side.stamp),
            shape,
        }
    }
}

/// What the comparison of the two sides found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// One side only, or two of different sizes: nothing to count.
    Uncompared,
    /// This many pixels of this many differ.
    Changed {
        /// Pixels that differ.
        pixels: u64,
        /// Pixels compared.
        total: u64,
    },
    /// The two decode to the same pixels.
    Unchanged,
    /// A side did not decode, so there is nothing to draw.
    Undecoded,
}

/// One panel, encoded for the terminal.
pub enum Panel {
    /// Kitty images, which this pane encodes itself: one, or strips of one from
    /// top to bottom.
    Kitty(Vec<crate::kitty::Image>),
    /// Anything else, which `ratatui-image` encodes.
    Sliced(SlicedProtocol),
}

impl Panel {
    /// Whether the terminal paints it over the cells, so an overlay drawn on
    /// top would not hide it.
    pub fn drawn_by_terminal(&self) -> bool {
        !matches!(self, Self::Sliced(SlicedProtocol::Halfblocks(_)))
    }

    /// Its Kitty images, from top to bottom.
    fn strips(&self) -> &[crate::kitty::Image] {
        match self {
            Self::Kitty(strips) => strips,
            Self::Sliced(_) => &[],
        }
    }

    /// Draw it into `area`, its first `above` rows scrolled off the top.
    pub fn render(&self, area: Rect, buf: &mut Buffer, above: u16) {
        match self {
            Self::Kitty(strips) => {
                let mut top = 0;
                for image in strips {
                    let rows = image.size().height;
                    let down = top.max(above) - above;
                    if top + rows > above && down < area.height {
                        let room = Rect {
                            y: area.y + down,
                            height: area.height - down,
                            ..area
                        };
                        image.render(room, buf, above.saturating_sub(top));
                    }
                    top += rows;
                }
            }
            Self::Sliced(protocol) => {
                let above = i16::try_from(above).unwrap_or(i16::MAX);
                ratatui_image::sliced::SlicedImage::new(protocol, (0, -above).into())
                    .render(area, buf);
            }
        }
    }
}

/// A picture built and encoded, ready to draw.
pub struct Built {
    /// Each panel's place and its encoded cells.
    pub panels: Vec<(Slot, Panel)>,
    /// What the comparison found.
    pub verdict: Verdict,
    /// Whether the two sides carry different colour profiles.
    pub profiles_differ: bool,
    /// The ids of its Kitty images, which the terminal holds until told to drop them.
    pub kitty: Vec<u32>,
    /// Bytes those images hold: their unpacked pixels in the terminal, or, sent
    /// uncompressed, the larger base64 transmit this process keeps for each.
    pub stored: u64,
    /// Which page of a PDF was drawn, and whether the page count changed.
    pub page_note: Option<String>,
    /// The sizes found for sides the frame path left unsized, by their stamp.
    pub sizes: Vec<(u64, u32, u32)>,
    /// A bar the picture draws in place of its shape's: a PDF page one side
    /// added or removed.
    pub bar: Option<Bar>,
}

impl Built {
    /// Whether every Kitty image of it is in the terminal, so its cells place
    /// it.
    pub fn placed(&self) -> bool {
        self.panels
            .iter()
            .flat_map(|(_, panel)| panel.strips())
            .all(crate::kitty::Image::uploaded)
    }

    /// The Kitty images to delete once it goes: not those never handed to the
    /// writer, as when it was built ahead and never shown.
    fn deletes(&self) -> impl Iterator<Item = u32> {
        let unsent = |id: u32| {
            let mut strips = self.panels.iter().flat_map(|(_, panel)| panel.strips());
            strips.any(|image| image.id() == id && !image.handed())
        };
        self.kitty.iter().copied().filter(move |&id| !unsent(id))
    }

    /// What the size line adds once the comparison is done.
    pub fn suffix(&self) -> Option<String> {
        let found = self.found();
        match (&self.page_note, found) {
            (Some(page), Some(found)) => Some(format!("{page} · {found}")),
            (page, found) => page.clone().or(found),
        }
    }

    /// What the comparison found, without the page it was found on.
    fn found(&self) -> Option<String> {
        if self.profiles_differ {
            return Some("colour profile changed".to_owned());
        }
        match self.verdict {
            Verdict::Uncompared => None,
            Verdict::Unchanged => Some("pixels unchanged".to_owned()),
            Verdict::Undecoded => Some("could not be decoded".to_owned()),
            Verdict::Changed { pixels, total } => {
                let share = pixels as f64 * 100.0 / total.max(1) as f64;
                Some(format!("{pixels} px changed ({share:.2}%)"))
            }
        }
    }
}

/// A built picture as a row of the view holds it. Compared by identity, since
/// two builds of one key are the same picture.
#[derive(Clone)]
pub struct Ready(pub Arc<Built>);

impl PartialEq for Ready {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Ready {}

impl std::fmt::Debug for Ready {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Ready")
    }
}

/// The colours a picture is built in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Inks {
    /// What a transparent pixel shows, and what the mask dims toward: the pane.
    pub canvas: (u8, u8, u8),
    /// A changed pixel in the mask.
    pub changed: (u8, u8, u8),
}

impl Inks {
    /// The pane's colour as the terminal said it is, or as dark or light as it
    /// said, and the theme's picture mask colour.
    pub fn of(theme: &crate::Theme, pane: Option<(u8, u8, u8)>, light: bool) -> Self {
        // Unanswered, the palette says which: a light one washes rows light.
        let washed_light = matches!(
            theme.removed_row.bg,
            Some(ratatui::style::Color::Rgb(r, g, b)) if crate::Background::of((r, g, b)) == crate::Background::Light
        );
        let canvas = pane.unwrap_or(if light || washed_light {
            (255, 255, 255)
        } else {
            (0, 0, 0)
        });
        // A pixel needs a real colour, so a named one falls through.
        let rgb = |colour: Option<ratatui::style::Color>| match colour {
            Some(ratatui::style::Color::Rgb(r, g, b)) => Some((r, g, b)),
            _ => None,
        };
        let changed = rgb(theme.picture_changed.bg)
            .or_else(|| rgb(theme.picture_changed.fg))
            .or_else(|| rgb(theme.removed_bar.bg))
            .unwrap_or((0xf8, 0x51, 0x49));
        Self { canvas, changed }
    }
}

/// Environment variable that overrides the protocol outright.
pub const PICTURES_VAR: &str = "VIGIA_PICTURES";

/// A [`PICTURES_VAR`] this does not understand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PicturesError {
    /// What was found in the variable.
    pub value: String,
}

impl std::fmt::Display for PicturesError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{PICTURES_VAR}: {:?} is not one of {}",
            self.value,
            crate::config::PICTURES.join(", ")
        )
    }
}

impl std::error::Error for PicturesError {}

/// What the terminal said it can draw, and whether its cell size in pixels is
/// known from the answer or from the terminal's own size.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Answer {
    /// It answered the Kitty graphics query.
    pub kitty: bool,
    /// Its device attributes include Sixel.
    pub sixel: bool,
    /// Its cell size in pixels is known.
    pub cell: bool,
    /// It answered with its cell size, so a protocol it did not claim is absent.
    pub heard: bool,
}

/// The protocol a word of [`crate::config::PICTURES`] names, or `None` for `auto`.
#[must_use]
pub const fn named(at: usize) -> Option<ProtocolType> {
    match at {
        1 => Some(ProtocolType::Kitty),
        2 => Some(ProtocolType::Sixel),
        3 => Some(ProtocolType::Iterm2),
        4 => Some(ProtocolType::Halfblocks),
        _ => None,
    }
}

/// The protocol [`PICTURES_VAR`] names, or `None` for `auto` or unset.
pub fn forced(
    lookup: &impl Fn(&str) -> Option<String>,
) -> Result<Option<ProtocolType>, PicturesError> {
    let Some((raw, value)) = crate::colour::override_of(lookup, PICTURES_VAR) else {
        return Ok(None);
    };
    crate::config::PICTURES
        .iter()
        .position(|word| *word == value)
        .map(named)
        .ok_or(PicturesError { value: raw })
}

/// The protocol the answer and the table give, without the override.
pub fn detected(answer: Answer, lookup: &impl Fn(&str) -> Option<String>) -> ProtocolType {
    if answer.kitty {
        return ProtocolType::Kitty;
    }
    if answer.sixel {
        return ProtocolType::Sixel;
    }
    // A protocol drawn at a guessed cell size spills past its slot.
    if !answer.cell {
        return ProtocolType::Halfblocks;
    }
    match protocol_by_name(lookup) {
        // Kitty and Sixel answer for themselves; only iTerm2 images cannot.
        Some(ProtocolType::Kitty | ProtocolType::Sixel) if answer.heard => ProtocolType::Halfblocks,
        Some(protocol) => protocol,
        None => ProtocolType::Halfblocks,
    }
}

/// Whether pictures are drawn at all: a half-block is a background, which is
/// dropped below truecolour, and a protocol's pixels are not.
pub fn drawn(truecolour: bool, protocol: ProtocolType) -> bool {
    truecolour || protocol != ProtocolType::Halfblocks
}

/// What `auto` picked: a protocol, or nothing this terminal can draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picked {
    /// Pictures are drawn with this protocol.
    Drawn(ProtocolType),
    /// Half-blocks below truecolour: pictures show as text.
    Nothing,
}

impl Picked {
    /// What `auto` picks on this terminal.
    #[must_use]
    pub fn of(truecolour: bool, protocol: ProtocolType) -> Self {
        if drawn(truecolour, protocol) {
            Self::Drawn(protocol)
        } else {
            Self::Nothing
        }
    }

    /// The Protocol row's word on `auto`.
    #[must_use]
    pub const fn auto_word(self) -> &'static str {
        match self {
            Self::Drawn(ProtocolType::Kitty) => "auto (kitty)",
            Self::Drawn(ProtocolType::Sixel) => "auto (sixel)",
            Self::Drawn(ProtocolType::Iterm2) => "auto (iterm2)",
            Self::Drawn(ProtocolType::Halfblocks) => "auto (halfblocks)",
            Self::Nothing => "auto (none)",
        }
    }
}

/// Whether the terminal can be sent `o=z`: Ghostty up to 1.3 inflates with
/// Zig 0.15's flate, which crashes on valid streams. A Ghostty that gives no
/// version is not trusted with it.
fn inflates_safely(lookup: &impl Fn(&str) -> Option<String>) -> bool {
    let program = lookup("TERM_PROGRAM")
        .map(|p| p.trim().to_ascii_lowercase())
        .unwrap_or_default();
    program != "ghostty"
        || lookup("TERM_PROGRAM_VERSION")
            .and_then(|raw| crate::glyphs::version_of(&raw))
            .is_some_and(|version| version > (1, 3))
}

/// The protocol a terminal is known to draw, from its environment.
fn protocol_by_name(lookup: &impl Fn(&str) -> Option<String>) -> Option<ProtocolType> {
    use crate::colour::names;
    let set = |key: &str| lookup(key).is_some_and(|value| !value.trim().is_empty());
    let term = lookup("TERM").unwrap_or_default().to_ascii_lowercase();
    let program = lookup("TERM_PROGRAM")
        .map(|p| p.trim().to_ascii_lowercase())
        .unwrap_or_default();
    if term.starts_with("tmux") || program == "tmux" {
        // Only the hints that outlive the multiplexer: a kitty inside tmux is
        // found by its answer, and its own variables go stale.
        return (set("ITERM_SESSION_ID") || set("WEZTERM_EXECUTABLE"))
            .then_some(ProtocolType::Iterm2);
    }
    if term.starts_with("screen") {
        return None;
    }
    if program == "wezterm"
        || program == "iterm.app"
        || set("WEZTERM_EXECUTABLE")
        || lookup("LC_TERMINAL").is_some_and(|t| t.contains("iTerm"))
    {
        return Some(ProtocolType::Iterm2);
    }
    if program == "ghostty"
        || names(&term, "xterm-ghostty")
        || names(&term, "xterm-kitty")
        || set("KITTY_WINDOW_ID")
    {
        return Some(ProtocolType::Kitty);
    }
    // Inherited by whatever Windows Terminal starts, so only a bare one counts.
    if names(&term, "foot") || (program.is_empty() && set("WT_SESSION")) {
        return Some(ProtocolType::Sixel);
    }
    None
}

/// One picture to build.
struct Job {
    key: Arc<Key>,
    sources: Sources,
    /// The old side and the new, as their headers say.
    sides: (Option<ImageSide>, Option<ImageSide>),
    look: Look,
}

/// A cell's width and height in pixels.
pub type Cell = (u16, u16);

/// A window's size in cells and in pixels, as `crossterm::terminal::window_size`
/// reports it.
pub type Window = ratatui::crossterm::terminal::WindowSize;

/// Device pixels to a reported cell pixel: 2 on macOS when the cell was
/// measured from the window's size, which is in logical points there, and not
/// heard from the terminal.
pub fn density(heard: bool, measured: bool, macos: bool) -> u16 {
    if !heard && measured && macos { 2 } else { 1 }
}

/// The cell in `now`, from the cell `queried` in `then`, kept at `current`
/// unless it moved further than the windows' leftover pixels can explain. `None` when either reports no
/// pixels.
pub fn scaled_cell(queried: Cell, current: Cell, then: &Window, now: &Window) -> Option<Cell> {
    let axis = |cell: u16, at: u16, px_then: u16, cells_then: u16, px_now: u16, cells_now: u16| {
        if px_then == 0 || px_now == 0 || cells_then == 0 || cells_now == 0 {
            return None;
        }
        let (cell, at) = (f64::from(cell), f64::from(at));
        let scaled = cell * f64::from(px_now) * f64::from(cells_then)
            / (f64::from(px_then) * f64::from(cells_now));
        // Leftover in the window now can only raise `scaled`, and in the
        // query's window only lower it, by up to a cell each.
        let moved = scaled - at;
        if -at / f64::from(cells_then) <= moved && moved <= at / f64::from(cells_now) {
            return Some(at as u16);
        }
        Some(scaled.round().clamp(1.0, f64::from(u16::MAX)) as u16)
    };
    Some((
        axis(
            queried.0,
            current.0,
            then.width,
            then.columns,
            now.width,
            now.columns,
        )?,
        axis(
            queried.1,
            current.1,
            then.height,
            then.rows,
            now.height,
            now.rows,
        )?,
    ))
}

/// `base` at `cell`.
pub fn picker_at(base: &Picker, cell: Cell) -> Picker {
    // Deprecated in `ratatui-image` `=12.0.0-rc.3`, with no other way to a
    // size. It drops the queried capabilities and background: the pool reads
    // compression from the queried picker, shared memory stays off, Sixel and
    // iTerm2 read only the font size and tmux, and no background is set.
    #[allow(deprecated)]
    let mut picker = Picker::from_fontsize(cell.into());
    picker.set_protocol_type(base.protocol_type());
    picker
}

/// Built pictures, kept while their image is on screen, and the threads that
/// build them.
pub struct Pictures {
    built: HashMap<Arc<Key>, Ready>,
    /// What is on screen.
    shown: HashSet<Arc<Key>>,
    /// The same, top first.
    order: Vec<Arc<Key>>,
    /// What is near the screen, built before it is on it.
    near: HashSet<Arc<Key>>,
    pool: Pool,
    /// Kitty images whose picture is gone, waiting to be deleted.
    retired: Vec<u32>,
    /// When each kept picture was last on screen, in [`Pictures::keep`] calls.
    seen: HashMap<Arc<Key>, u64>,
    /// How many times [`Pictures::keep`] has run.
    tick: u64,
    /// The frame's walk that kept pictures were last checked against.
    walked: u64,
    /// Whether a delete has to pass through tmux.
    tmux: bool,
    /// How many pickers have been given, which tags what each one built.
    picked: u64,
    /// The picker as last given, for a protocol changed later to start from.
    given: Option<Picker>,
    /// The cell size pictures are built at now.
    cell: Option<Cell>,
    /// The cell the query found; `None` for half-blocks, whose grid is no cell's.
    queried: Option<Cell>,
    /// Device pixels to a cell pixel, from [`density`].
    density: u16,
    /// Whether the terminal reported its cell itself.
    heard: bool,
    /// The window the cell was queried in, once told.
    queried_in: Option<Window>,
    /// How many images this cache's builders have decoded.
    decoded: Arc<AtomicU64>,
    /// Sizes the builders found since [`Pictures::found_sizes`] last took them.
    found: Vec<(u64, u32, u32)>,
    /// Pairs listed to be scored as renames whose scores have not landed.
    asked: HashSet<vigia_core::PairKey>,
    /// Where they go: a thread beside the picture builders, which needs no picker
    /// and skips nothing scrolled away.
    /// Each goes with how many scores were collected when it was sent.
    pairs: mpsc::Sender<(Asked, u64)>,
    /// How many scores the pane has collected.
    collected: Arc<AtomicU64>,
    /// Each pair's score, and the sizes of each walk's sides, as they land.
    scores: mpsc::Receiver<Scored>,
    /// Pairs with the worker, listed or in a rest.
    waiting: usize,
    /// Walks whose sides were sent and whose sizes have not landed.
    sides_waiting: usize,
    /// Whether the rename thread still takes what is sent.
    renaming: bool,
    /// Sizes landed and not yet filed with the frame.
    sides_found: Vec<vigia_core::SideSizes>,
    /// Pairs answered while sides sent before them waited. A test seam.
    scored_before_sizes: usize,
    /// Pairs the worker skipped, or dropped with their rest for a newer one.
    dropped: Arc<AtomicUsize>,
    /// Whether pairs came back, answered or not, since the last
    /// [`Pictures::pair`].
    landed: bool,
    /// Sides the worker read to score pairs. A test seam.
    sides_read: Arc<AtomicU64>,
    /// Whether the rename thread waits for work, its sides dropped.
    #[cfg(test)]
    idle: Arc<AtomicBool>,
    /// Pairs held back while the worker has as many as the record holds.
    held: VecDeque<vigia_core::Candidate>,
    /// The most pairs the worker holds at once: the record's size.
    in_flight: usize,
}

/// A Kitty image id no other picture, nor another pane on the same terminal,
/// is likely to hold. Never 0, which the protocol does not accept.
fn kitty_id() -> u32 {
    use std::hash::{BuildHasher, Hasher};
    static NEXT: std::sync::OnceLock<std::sync::atomic::AtomicU32> = std::sync::OnceLock::new();
    let next = NEXT.get_or_init(|| {
        let seed = std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish();
        std::sync::atomic::AtomicU32::new(seed as u32)
    });
    loop {
        let id = next.fetch_add(1, Ordering::Relaxed);
        if id != 0 {
            return id;
        }
    }
}

std::thread_local! {
    /// Decodes on this thread since its builder last handed them to its cache.
    static DECODED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}
/// Pictures decoded anywhere but a builder, which is a paint paying for one.
static OFF_WORKER: AtomicU64 = AtomicU64::new(0);
/// What the rename thread is asked to score.
enum Asked {
    /// One pair a walk listed.
    Pair(vigia_core::Candidate),
    /// What a walk had room for past those, in place of the last walk's.
    Rest(vigia_core::Rest),
}

/// The rename thread's answers, numbered in the order it sends them. The pane
/// collects them in that order, so how many it had collected when it sent a pair
/// tells which it had yet to see.
#[derive(Default)]
struct Answered {
    count: u64,
    last: HashMap<vigia_core::PairKey, u64>,
}

impl Answered {
    fn push(&mut self, key: vigia_core::PairKey) {
        self.count += 1;
        self.last.insert(key, self.count);
    }

    fn on_its_way(&self, key: &vigia_core::PairKey, collected: u64) -> bool {
        self.last.get(key).is_some_and(|&at| at > collected)
    }

    fn forget(&mut self, collected: u64) {
        self.last.retain(|_, at| *at > collected);
        self.last.shrink_to_fit();
    }
}

/// What the rename thread sends back.
enum Scored {
    Pair(vigia_core::PairKey, u64),
    Sides(vigia_core::SideSizes),
}

/// Pairs of a rest scored between looks for newer work, and between wakes.
const REST_BATCH: usize = 256;

/// The builder threads' name, which is how a decode knows where it runs.
const WORKER: &str = "vigia-pictures";
/// The thread that scores renames.
const PAIRS: &str = "vigia-pairs";

pub use vigia_core::{Stage, panic_next};

/// How many images have been decoded on a thread that is not a builder.
pub fn decodes_off_worker() -> u64 {
    OFF_WORKER.load(Ordering::Relaxed)
}

/// What stands in for a picture that will not be drawn.
fn undecoded() -> Built {
    Built {
        panels: Vec::new(),
        verdict: Verdict::Undecoded,
        profiles_differ: false,
        kitty: Vec::new(),
        stored: 0,
        page_note: None,
        sizes: Vec::new(),
        bar: None,
    }
}

impl Pictures {
    /// A cache whose threads build in `inks`, encode for `picker`, and call
    /// `wake` after each picture.
    pub fn new(inks: Inks, picker: Picker, wake: Box<dyn Fn() + Send>) -> Self {
        let mut pictures = Self::unpicked(inks, wake);
        pictures.pick(picker);
        pictures
    }

    /// A cache whose pool holds every job until [`Pictures::pick`] says how
    /// to encode, so nothing is built twice.
    pub fn unpicked(inks: Inks, wake: Box<dyn Fn() + Send>) -> Self {
        let wake: Arc<Mutex<Box<dyn Fn() + Send>>> = Arc::new(Mutex::new(wake));
        let (pairs, asked) = mpsc::channel::<(Asked, u64)>();
        let (scored, scores) = mpsc::channel();
        let woken = Arc::clone(&wake);
        let dropped = Arc::new(AtomicUsize::new(0));
        let dropping = Arc::clone(&dropped);
        let collected = Arc::new(AtomicU64::new(0));
        let collecting = Arc::clone(&collected);
        let sides_read = Arc::new(AtomicU64::new(0));
        let reading = Arc::clone(&sides_read);
        #[cfg(test)]
        let idle = Arc::new(AtomicBool::new(false));
        #[cfg(test)]
        let idling = Arc::clone(&idle);
        let _ = std::thread::Builder::new()
            .name(PAIRS.to_owned())
            .spawn(move || {
                let score = |scorer: &mut vigia_core::Scorer,
                             answered: &mut Answered,
                             candidate: &vigia_core::Candidate| {
                    answered.push(candidate.key);
                    let before = scorer.reads();
                    let score = vigia_core::caught(|| scorer.score(candidate));
                    reading.fetch_add(scorer.reads() - before, Ordering::Relaxed);
                    let score = score.unwrap_or_else(|| {
                        // Not trusted after a panic inside it.
                        *scorer = vigia_core::Scorer::default();
                        0
                    });
                    vigia_core::armed(Stage::Pairs);
                    scored.send(Scored::Pair(candidate.key, score)).is_ok()
                };
                // The rest in hand, the answers collected when it was sent, and
                // how far into it.
                let mut rest: Option<(vigia_core::Rest, u64, usize)> = None;
                let mut answered = Answered::default();
                // What the pairs in hand share, kept only while there are some.
                let mut scorer = vigia_core::Scorer::default();
                loop {
                    // Read before the queue is found empty: whatever comes after
                    // was sent with at least this many collected.
                    let collected = collecting.load(Ordering::Acquire);
                    let first = match asked.try_recv() {
                        Ok(ask) => Some(ask),
                        Err(mpsc::TryRecvError::Empty) if rest.is_some() => None,
                        Err(mpsc::TryRecvError::Empty) => {
                            scorer = vigia_core::Scorer::default();
                            answered.forget(collected);
                            #[cfg(test)]
                            idling.store(true, Ordering::Release);
                            let Ok(ask) = asked.recv() else { return };
                            #[cfg(test)]
                            idling.store(false, Ordering::Relaxed);
                            Some(ask)
                        }
                        Err(mpsc::TryRecvError::Disconnected) => return,
                    };
                    // Sizes first, with their own wake, since the next walk
                    // waits on them; then everything queued, then a batch of
                    // the rest, then one wake.
                    let mut sent = false;
                    let mut listed = Vec::new();
                    let asks: Vec<(Asked, u64)> =
                        first.into_iter().chain(asked.try_iter()).collect();
                    // Only the newest walk's sides are read; an older one's
                    // are answered empty, so the pane counts them back.
                    let newest = asks
                        .iter()
                        .rposition(|ask| matches!(ask, (Asked::Rest(rest), _) if rest.has_sides()));
                    for (at, (ask, collected)) in asks.into_iter().enumerate() {
                        match ask {
                            Asked::Pair(candidate)
                                if answered.on_its_way(&candidate.key, collected) =>
                            {
                                dropping.fetch_add(1, Ordering::Relaxed);
                                sent = true;
                            }
                            Asked::Pair(candidate) => listed.push(candidate),
                            Asked::Rest(newer) => {
                                answered.forget(collected);
                                if let Some((older, _, at)) = rest.take() {
                                    dropping.fetch_add(older.len() - at, Ordering::Relaxed);
                                    // The pane counts them back on a wake.
                                    sent |= older.len() > at;
                                }
                                if newer.has_sides() {
                                    let sizes = if Some(at) == newest {
                                        vigia_core::caught(|| newer.size_sides())
                                            .unwrap_or_default()
                                    } else {
                                        vigia_core::SideSizes::default()
                                    };
                                    vigia_core::armed(Stage::Pairs);
                                    // One that found nothing owes no wake.
                                    let found = !sizes.is_empty();
                                    if scored.send(Scored::Sides(sizes)).is_err() {
                                        return;
                                    }
                                    if found && let Ok(wake) = woken.lock() {
                                        wake();
                                    }
                                }
                                rest = (!newer.is_empty()).then_some((newer, collected, 0));
                            }
                        }
                    }
                    for candidate in &listed {
                        if !score(&mut scorer, &mut answered, candidate) {
                            return;
                        }
                        sent = true;
                    }
                    if let Some((held, collected, at)) = &mut rest {
                        let end = (*at + REST_BATCH).min(held.len());
                        let mut scored = 0;
                        for candidate in (*at..end).filter_map(|n| held.candidate(n)) {
                            if answered.on_its_way(&candidate.key, *collected) {
                                continue;
                            }
                            if !score(&mut scorer, &mut answered, &candidate) {
                                return;
                            }
                            scored += 1;
                        }
                        dropping.fetch_add(end - *at - scored, Ordering::Relaxed);
                        sent = true;
                        *at = end;
                        if end == held.len() {
                            rest = None;
                        }
                    }
                    if sent && let Ok(wake) = woken.lock() {
                        wake();
                    }
                }
            });
        let decoded = Arc::new(AtomicU64::new(0));
        let counted = Arc::clone(&decoded);
        let trusted = inflates_safely(&|key: &str| std::env::var(key).ok());
        let pool = Pool::new(
            Box::new(move |job, base, leave| {
                let queried = (base.font_size().width, base.font_size().height);
                // Read here: a picker resized for a zoom has lost what the query found.
                let compress = trusted
                    && base
                        .capabilities()
                        .contains(&ratatui_image::picker::Capability::KittyCompression);
                let resized = job
                    .look
                    .cell
                    .filter(|cell| *cell != queried)
                    .map(|cell| picker_at(base, cell));
                let encode = Encode {
                    picker: resized.as_ref().unwrap_or(base),
                    compress,
                    exact: job.look.exact,
                };
                let built = build(job, inks, &encode, leave);
                // Before the picture is handed over, so a caller that has it
                // sees what it cost.
                counted.fetch_add(DECODED.take(), Ordering::Relaxed);
                built
            }),
            Box::new(move || {
                if let Ok(wake) = wake.lock() {
                    wake();
                }
            }),
        );
        Self {
            built: HashMap::new(),
            shown: HashSet::new(),
            order: Vec::new(),
            near: HashSet::new(),
            pool,
            retired: Vec::new(),
            seen: HashMap::new(),
            tick: 0,
            walked: 0,
            tmux: false,
            given: None,
            picked: 0,
            cell: None,
            queried: None,
            density: 1,
            heard: false,
            queried_in: None,
            decoded,
            found: Vec::new(),
            asked: HashSet::new(),
            pairs,
            collected,
            scores,
            waiting: 0,
            sides_waiting: 0,
            renaming: true,
            sides_found: Vec::new(),
            scored_before_sizes: 0,
            dropped,
            landed: false,
            sides_read,
            #[cfg(test)]
            idle,
            held: VecDeque::new(),
            in_flight: usize::MAX,
        }
    }

    /// Send the pairs `frame` could not afford to score to be scored, but for
    /// those whose scores have yet to land.
    pub fn score_pairs(&mut self, frame: &vigia_core::Frame<'_>) {
        frame.hand_sides(self.renaming);
        self.in_flight = frame.pairs_kept();
        for candidate in frame.take_unscored() {
            if self.asked.insert(candidate.key) {
                self.held.push_back(candidate);
            }
        }
        // Once a walk, ahead of those listed, so its sides are sized first:
        // what it had room for past them, in place of the last walk's.
        if let Some(rest) = frame.take_rest() {
            let (len, sides) = (rest.len(), rest.has_sides());
            if self.ask(Asked::Rest(rest)) {
                self.waiting += len;
                self.sides_waiting += usize::from(sides);
            } else {
                // No thread to size them: settle walks do.
                self.renaming = false;
                frame.hand_sides(false);
            }
        }
        self.send_held();
    }

    /// Whether the rename thread is there to take `ask`.
    fn ask(&self, ask: Asked) -> bool {
        let collected = self.collected.load(Ordering::Relaxed);
        self.pairs.send((ask, collected)).is_ok()
    }

    /// Send the pairs held back, while the worker holds fewer than the record.
    fn send_held(&mut self) {
        while self.waiting < self.in_flight
            && let Some(candidate) = self.held.pop_front()
        {
            if !self.ask(Asked::Pair(candidate)) {
                self.held.clear();
                self.asked.clear();
                return;
            }
            self.waiting += 1;
        }
    }

    /// Pairs sent to be scored whose scores have not come back. A test seam.
    #[doc(hidden)]
    pub fn pairs_waiting(&self) -> usize {
        self.waiting + self.held.len()
    }

    /// Walks whose sides were sent to be sized and have not come back. A test
    /// seam.
    #[doc(hidden)]
    pub fn sides_waiting(&self) -> usize {
        self.sides_waiting
    }

    /// Pairs answered while sides sent before them waited. A test seam.
    #[doc(hidden)]
    pub fn scored_before_sizes(&self) -> usize {
        self.scored_before_sizes
    }

    /// Sides read to score the pairs sent. A test seam.
    #[doc(hidden)]
    pub fn sides_read(&self) -> u64 {
        self.sides_read.load(Ordering::Relaxed)
    }

    /// Pairs held back until the worker has room for them. A test seam.
    #[doc(hidden)]
    pub fn pairs_held(&self) -> usize {
        self.held.len()
    }

    /// The rename scores found since the last call, for
    /// [`vigia_core::Frame::learn_pair`].
    pub fn found_pairs(&mut self) -> Vec<(vigia_core::PairKey, u64)> {
        let mut found = Vec::new();
        for answer in self.scores.try_iter() {
            match answer {
                Scored::Pair(key, score) => {
                    self.scored_before_sizes += usize::from(self.sides_waiting > 0);
                    self.asked.remove(&key);
                    found.push((key, score));
                }
                Scored::Sides(sizes) => {
                    self.sides_waiting = self.sides_waiting.saturating_sub(1);
                    self.sides_found.push(sizes);
                }
            }
        }
        let dropped = self.dropped.swap(0, Ordering::Relaxed);
        self.collected
            .fetch_add(found.len() as u64, Ordering::Release);
        // One answered in a rest while it was held.
        self.held
            .retain(|candidate| self.asked.contains(&candidate.key));
        let back = found.len() + dropped;
        self.landed |= back > 0;
        self.waiting = self.waiting.saturating_sub(back);
        self.send_held();
        found
    }

    /// File `found` with `frame`, and walk once more when one of them pairs, or
    /// when the last of those sent landed and the frame has more to list;
    /// whether it walked.
    ///
    /// # Errors
    ///
    /// The walk fails.
    pub fn pair(
        &mut self,
        frame: &mut vigia_core::Frame<'_>,
        found: Vec<(vigia_core::PairKey, u64)>,
    ) -> vigia_core::Result<bool> {
        let pairs = found.iter().any(|&(_, score)| vigia_core::pairs(score));
        let drained = std::mem::take(&mut self.landed) && self.pairs_waiting() == 0;
        for (key, score) in found {
            frame.learn_pair(key, score);
        }
        let mut sized = false;
        for sizes in self.sides_found.drain(..) {
            sized |= frame.learn_sides(sizes);
        }
        // A score that pairs nothing changes nothing a walk would show, unless
        // the last walk left pairs for want of room the answers may have made.
        let walk = pairs || sized || (drained && frame.pairs_unlisted());
        if walk {
            frame.advance()?;
        }
        Ok(walk)
    }

    /// The sizes the builders found for sides the frame path left unsized, by
    /// stamp, since the last call. The frame takes them with
    /// [`vigia_core::Frame::learn_size`].
    pub fn found_sizes(&mut self) -> Vec<(u64, u32, u32)> {
        std::mem::take(&mut self.found)
    }

    /// How many images this cache's builders have decoded, every picture it has
    /// handed back counted.
    pub fn decodes(&self) -> u64 {
        self.decoded.load(Ordering::Relaxed)
    }

    /// Say how the terminal's cell size was found, before [`Pictures::pick`]:
    /// one measured from the window on macOS is in logical points, and pictures
    /// are sized and encoded at twice them.
    pub fn cell_reported(&mut self, heard: bool, measured: bool) {
        self.density = density(heard, measured, cfg!(target_os = "macos"));
        self.heard = heard;
    }

    /// The cell pictures are sized at, in device pixels.
    pub fn device_cell(&self) -> Cell {
        self.scaled(self.cell.unwrap_or(BEFORE_CELL))
    }

    /// The device cell pictures are built at, once the picker is given.
    fn built_cell(&self) -> Option<Cell> {
        self.cell.map(|cell| self.scaled(cell))
    }

    /// What a picture asked for now is encoded for.
    fn look(&self) -> Look {
        Look {
            cell: self.built_cell(),
            exact: self.heard && self.cell == self.queried,
            picked: self.picked,
        }
    }

    fn scaled(&self, (width, height): Cell) -> Cell {
        (width * self.density, height * self.density)
    }

    /// Say how pictures are encoded, which starts the held jobs. Once only.
    pub fn pick(&mut self, picker: Picker) {
        if self.given.is_none() {
            self.tmux = picker.tmux_detected();
            let cell = (picker.font_size().width, picker.font_size().height);
            self.cell = Some(cell);
            // Jobs queued before the cell was known are for a layout that is
            // not drawn: dropped as off screen, and the next frame asks again.
            let stale = self.device_cell() != BEFORE_CELL;
            self.give(picker, stale);
        }
    }

    /// Hand `picker` to the pool, dropping every job queued while `stale`.
    fn give(&mut self, picker: Picker, stale: bool) {
        let cell = (picker.font_size().width, picker.font_size().height);
        self.queried = (picker.protocol_type() != ProtocolType::Halfblocks).then_some(cell);
        if stale {
            self.shown.clear();
            self.near.clear();
            self.pool.clear();
        }
        self.given = Some(picker.clone());
        self.picked += 1;
        self.pool.pick(picker, self.look());
    }

    /// Draw every picture again with `protocol`, from the picker [`Self::pick`]
    /// was given. Nothing before that.
    pub fn repick(&mut self, protocol: ProtocolType) {
        let Some(mut picker) = self.given.clone() else {
            return;
        };
        if picker.protocol_type() == protocol {
            return;
        }
        picker.set_protocol_type(protocol);
        self.retire_all();
        self.give(picker, true);
    }

    /// Whether a window size can move the cell: not for half-blocks.
    pub fn follows_cell(&self) -> bool {
        self.queried.is_some()
    }

    /// Whether the cell changed with the window: the first call after
    /// [`Pictures::pick`] is the window the cell was queried in, and each later
    /// one rebuilds the pictures on screen when the cell it scales to differs.
    /// Always scaled from that first window, so a size gone and come back is the
    /// queried one.
    pub fn window_sized(&mut self, window: Window) -> bool {
        let Some(queried) = self.queried else {
            return false;
        };
        let Some(then) = &self.queried_in else {
            // A window with no pixels is no baseline; the first that has them is.
            if window.width > 0 && window.height > 0 {
                self.queried_in = Some(window);
            }
            return false;
        };
        let current = self.cell.unwrap_or(queried);
        let Some(cell) = scaled_cell(queried, current, then, &window) else {
            return false;
        };
        if Some(cell) == self.cell {
            return false;
        }
        self.cell = Some(cell);
        self.retire_all();
        true
    }

    /// Keep the pictures in `shown`, those near the screen, and the Kitty
    /// pictures that left it while the terminal still holds them, so coming back
    /// sends nothing. One whose side is shown under a newer picture is stale, and goes.
    fn keep(&mut self, shown: &HashSet<Arc<Key>>) {
        self.tick += 1;
        for key in shown {
            if self.built.contains_key(key) {
                self.seen.insert(Arc::clone(key), self.tick);
            }
        }
        // A file's staged and unstaged pictures share neither side. An edit
        // keeps the old side, and staging keeps the new.
        let wanted = || shown.iter().chain(&self.near);
        let olds: HashSet<(&str, Option<u64>)> = wanted()
            .map(|key| (key.path.as_str(), key.before))
            .collect();
        let news: HashSet<(&str, Option<u64>)> =
            wanted().map(|key| (key.path.as_str(), key.after)).collect();
        let doomed: HashSet<Arc<Key>> = self
            .built
            .iter()
            .filter(|(key, ready)| {
                !shown.contains(*key)
                    && !self.near.contains(*key)
                    && (ready.0.kitty.is_empty()
                        // Never on screen, so nothing of it is in the terminal.
                        || !self.seen.contains_key(*key)
                        || olds.contains(&(key.path.as_str(), key.before))
                        || news.contains(&(key.path.as_str(), key.after)))
            })
            .map(|(key, _)| Arc::clone(key))
            .collect();
        if !doomed.is_empty() {
            self.retire_where(|key, _| doomed.contains(key));
        }
        self.evict(shown);
    }

    fn keep_shown(&mut self) {
        let shown = std::mem::take(&mut self.shown);
        self.keep(&shown);
        self.shown = shown;
    }

    /// Retire the Kitty pictures off screen that were shown longest ago, until
    /// what the terminal holds for this pane is within [`KITTY_HELD`]. One never
    /// on screen was not sent, so it is not counted.
    fn evict(&mut self, shown: &HashSet<Arc<Key>>) {
        let sent = |key: &Arc<Key>| shown.contains(key) || self.seen.contains_key(key);
        let of_sent = self.built.iter().filter(|(key, _)| sent(key));
        let mut held: u64 = of_sent.map(|(_, ready)| ready.0.stored).sum();
        if held <= KITTY_HELD {
            return;
        }
        let mut off: Vec<(u64, u64, Arc<Key>)> = self
            .built
            .iter()
            .filter(|(key, ready)| !shown.contains(*key) && sent(key) && ready.0.stored > 0)
            .map(|(key, ready)| {
                let seen = self.seen.get(key).copied().unwrap_or(0);
                (seen, ready.0.stored, Arc::clone(key))
            })
            .collect();
        off.sort_unstable_by_key(|(seen, _, _)| *seen);
        let mut doomed = HashSet::new();
        for (_, stored, key) in off {
            if held <= KITTY_HELD {
                break;
            }
            held -= stored;
            doomed.insert(key);
        }
        self.retire_where(|key, _| doomed.contains(key));
    }

    /// Drop each picture `doomed` names, and owe the deletes of its Kitty images.
    fn retire_where(&mut self, doomed: impl Fn(&Arc<Key>, &Built) -> bool) {
        let (retired, seen) = (&mut self.retired, &mut self.seen);
        self.built.retain(|key, ready| {
            let dropped = doomed(key, &ready.0);
            if dropped {
                retired.extend(ready.0.deletes());
                seen.remove(key);
            }
            !dropped
        });
    }

    /// Retire every kept picture, for a pane about to leave the terminal.
    pub fn retire_all(&mut self) {
        self.retire_where(|_, _| true);
    }

    /// Retire every kept Kitty picture, so it is built again and sent under a
    /// new id: a terminal attached since it was sent never received it. Each
    /// call decodes every such picture again.
    pub fn refresh(&mut self) {
        self.retire_where(|_, built| !built.kitty.is_empty());
    }

    /// For a test with no writer: hand out the uploads due and take each as
    /// written whole at once.
    #[doc(hidden)]
    pub fn written_at_once(&mut self) -> Vec<crate::writer::Upload> {
        let (mut uploads, _) = self.uploads();
        for upload in &mut uploads {
            upload.ticket.written();
        }
        uploads
    }

    /// The Kitty deletes owed since the last call, as escapes, for a test to
    /// read. Empty for any other protocol.
    pub fn retired(&mut self) -> String {
        self.retired_ids()
            .into_iter()
            .map(|id| crate::kitty::delete(id, self.tmux))
            .collect()
    }

    /// The Kitty images to delete since the last call, each cancelled first in
    /// case its upload is still going.
    pub fn retired_ids(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.retired)
    }

    /// Whether Kitty escapes pass through tmux.
    pub fn tmux(&self) -> bool {
        self.tmux
    }

    /// The uploads of on-screen Kitty images to hand the writer, top first,
    /// and the images off screen whose upload has to stop.
    pub fn uploads(&mut self) -> (Vec<crate::writer::Upload>, Vec<u32>) {
        let mut stopped = Vec::new();
        for (key, ready) in &self.built {
            if self.shown.contains(key) {
                continue;
            }
            // Sent again if it comes back.
            stopped.extend(
                ready
                    .0
                    .panels
                    .iter()
                    .flat_map(|(_, panel)| panel.strips())
                    .filter(|image| image.unsent())
                    .map(crate::kitty::Image::id),
            );
        }
        let mut uploads = Vec::new();
        for key in &self.order {
            let Some(ready) = self.built.get(key) else {
                continue;
            };
            uploads.extend(
                ready
                    .0
                    .panels
                    .iter()
                    .flat_map(|(_, panel)| panel.strips())
                    .filter_map(crate::kitty::Image::upload),
            );
        }
        (uploads, stopped)
    }

    /// Take in what the pool built since the last call.
    fn collect(&mut self) {
        let now = self.look();
        for Finished {
            key, look, built, ..
        } in self.pool.done()
        {
            // Built at a cell the window has since left, or with a protocol since
            // changed: asked for again.
            if look != now {
                continue;
            }
            self.found.extend(&built.sizes);
            self.built.insert(key, Ready(Arc::new(built)));
        }
    }

    /// The built picture for `key`, if it is ready.
    pub fn get(&self, key: &Key) -> Option<Ready> {
        self.built.get(key).cloned()
    }

    /// How many built pictures are kept.
    pub fn kept(&self) -> usize {
        self.built.len()
    }

    /// Bring `rows`' pictures up to date with the pool, and have those of `near`
    /// built ahead. No other image is read past its header.
    pub fn attach(&mut self, rows: &mut [Row], near: &[Near], frame: &vigia_core::Frame<'_>) {
        // One entry per picture: its rows share one key, side by side.
        let mut hung: Vec<(&Arc<Key>, usize, &Picture)> = Vec::new();
        for row in rows.iter() {
            if let Row::Sized {
                key, file, picture, ..
            }
            | Row::Picture {
                key, file, picture, ..
            } = row
                && hung
                    .last()
                    .is_none_or(|(last, _, _)| !Arc::ptr_eq(last, key))
            {
                hung.push((key, *file, picture));
            }
        }
        self.order = hung.iter().map(|(key, _, _)| Arc::clone(key)).collect();
        self.shown = self.order.iter().cloned().collect();
        let near = self.kept_near(near);
        self.near = near.iter().map(|near| Arc::clone(&near.key)).collect();
        // Before any job is sent, or the pool can drop one as not on screen.
        let look = self.look();
        let ahead: Vec<_> = near.iter().map(|near| Arc::clone(&near.key)).collect();
        self.pool.want(&self.order, &ahead, look);
        // After, for one built ahead and done by then woke nothing.
        self.collect();
        // Once per walk, since this reads every file in the diff.
        let walks = frame.stats().walks;
        if walks != self.walked {
            self.walked = walks;
            let mut away: HashSet<&str> = self
                .built
                .keys()
                .filter(|key| !self.shown.contains(*key))
                .map(|key| key.path.as_str())
                .collect();
            if !away.is_empty() {
                for file in frame.files() {
                    away.remove(file.path.as_str());
                }
                let gone: HashSet<String> = away.into_iter().map(str::to_owned).collect();
                self.retire_where(|key, _| gone.contains(&key.path));
            }
        }
        self.keep_shown();
        let near = near
            .iter()
            .map(|near| (&near.key, near.file, &near.picture));
        for (key, file, picture) in hung.into_iter().chain(near) {
            if self.built.contains_key(&**key) || self.pool.holds(key) {
                continue;
            }
            let job = Job {
                key: Arc::clone(key),
                sources: frame.image_sources(file),
                sides: (picture.before, picture.after),
                look,
            };
            if !self.pool.push(job) && self.shown.contains(key) {
                // No thread to build it, so it is drawn as one that failed.
                self.built
                    .insert(Arc::clone(key), Ready(Arc::new(undecoded())));
            }
        }
        for row in rows.iter_mut() {
            if let Row::Sized { key, ready, .. } | Row::Picture { key, ready, .. } = row {
                // A Kitty picture draws once the terminal holds all of it.
                *ready = self.get(key).filter(|ready| ready.0.placed());
            }
        }
        // Blank where a picture did not decode, in place: the rows below are
        // indexed by where they stand. The line says why.
        for row in rows.iter_mut() {
            if matches!(row, Row::Picture { ready: Some(ready), .. } if ready.0.panels.is_empty()) {
                *row = Row::Gap;
            }
        }
    }

    /// Those of `near` whose panels are kept before they are on screen: the
    /// nearest, while they take [`NEAR_HELD`] at most. One the terminal holds
    /// is kept for that and takes nothing more.
    fn kept_near<'n>(&self, near: &'n [Near]) -> Vec<&'n Near> {
        let look = self.look();
        let mut held = 0u64;
        near.iter()
            .filter(|near| {
                let sent = self.seen.contains_key(&near.key)
                    && (self.built.get(&near.key)).is_some_and(|ready| !ready.0.kitty.is_empty());
                let takes = if sent {
                    0
                } else {
                    // Four bytes a pixel, and four of base64 for each three.
                    panel_pixels(&near.key.shape, look) * 16 / 3
                };
                let kept = held + takes <= NEAR_HELD;
                if kept {
                    held += takes;
                }
                kept
            })
            .collect()
    }

    /// Wait up to `limit` for every queued picture, for a caller that cannot
    /// take a wake. `false` when some are still being built.
    pub fn settle(&mut self, limit: std::time::Duration) -> bool {
        let until = std::time::Instant::now() + limit;
        loop {
            self.collect();
            let done = self.pool.idle();
            if done || std::time::Instant::now() >= until {
                self.keep_shown();
                return done;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

/// The most a pane's kept Kitty pictures may hold, by [`Built::stored`].
/// kitty and Ghostty each store 320 MB of image data per screen and evict the
/// oldest past it, which would leave a kept picture blank.
const KITTY_HELD: u64 = 64 * 1024 * 1024;

/// The most the pictures built ahead and not yet shown may take, encoded.
const NEAR_HELD: u64 = 64 * 1024 * 1024;

/// The most an image may be, in pixels on a side, before its decode is refused.
const MAX_SIDE: u32 = 16_384;
/// The most one decode may allocate.
const MAX_ALLOC: u64 = 512 * 1024 * 1024;

/// Whether an image of `width` by `height` is within what a decode may take.
fn decodable(width: u32, height: u32) -> bool {
    width <= MAX_SIDE && height <= MAX_SIDE && u64::from(width) * u64::from(height) * 4 <= MAX_ALLOC
}

fn image_format(format: Format) -> Option<ImageFormat> {
    Some(match format {
        Format::Png => ImageFormat::Png,
        Format::Jpeg => ImageFormat::Jpeg,
        Format::Gif => ImageFormat::Gif,
        Format::Webp => ImageFormat::WebP,
        Format::Bmp => ImageFormat::Bmp,
        Format::Ico => ImageFormat::Ico,
        Format::Tiff => ImageFormat::Tiff,
        Format::Qoi => ImageFormat::Qoi,
        Format::Tga => ImageFormat::Tga,
        Format::Svg | Format::Pdf => return None,
    })
}

/// The long side an SVG or a PDF page is rendered at, which every panel is
/// shrunk from, unless what it draws costs more than its budget there. Small in
/// a fuzz run, where the pixels would take the time the parser needs.
const LONG_SIDE: f32 = if cfg!(fuzzing) { 128.0 } else { 1024.0 };
/// The shortest long side one is rendered at before it is refused.
const SHORTEST_SIDE: f32 = 64.0;
/// SVG references to other files refused, since the process started.
static REFUSED: AtomicU64 = AtomicU64::new(0);

/// How many references to other files SVGs have asked for and been refused.
pub fn hrefs_refused() -> u64 {
    REFUSED.load(Ordering::Relaxed)
}

/// The system's fonts, loaded once on a builder for the first SVG that draws
/// text.
struct Fonts {
    faces: Arc<resvg::usvg::fontdb::Database>,
    choose: resvg::usvg::FontdbResolver,
}

fn fonts() -> &'static Fonts {
    static FONTS: std::sync::OnceLock<Fonts> = std::sync::OnceLock::new();
    FONTS.get_or_init(|| {
        let mut faces = resvg::usvg::fontdb::Database::new();
        faces.load_system_fonts();
        drop_last_resort(&mut faces);
        fallback_families(&mut faces);
        let faces = Arc::new(faces);
        let shared = Arc::clone(&faces);
        Fonts {
            faces,
            choose: resvg::usvg::FontdbResolver::new(move || shared),
        }
    })
}

/// macOS's Last Resort face maps every character to a box, so a fallback that
/// met it first would never reach the face that draws the character.
fn drop_last_resort(fonts: &mut resvg::usvg::fontdb::Database) {
    let boxes: Vec<_> = fonts
        .faces()
        .filter(|face| face.post_script_name.trim_start_matches('.') == "LastResort")
        .map(|face| face.id)
        .collect();
    for id in boxes {
        fonts.remove_face(id);
    }
}

/// [`fonts`] for one document, asked for only once text needs one.
#[derive(Default)]
struct LazyFonts(Mutex<Fallbacks>);

/// How many times one document may have every installed face searched for a
/// character. One search took 18ms with 1,000 faces.
const FALLBACK_SEARCHES: u64 = 64;

/// The faces found for characters the asked-for face lacks. `usvg` asks again
/// for every run of text.
#[derive(Default)]
struct Fallbacks {
    found: HashMap<(char, Vec<resvg::usvg::FontKey>), Option<resvg::usvg::FontKey>>,
    /// Faces read so far.
    read: u64,
}

impl Fallbacks {
    /// The answer of `search`, which reads the faces in order up to the one it
    /// returns, or all `count` of them.
    fn face(
        &mut self,
        ch: char,
        used: &[resvg::usvg::FontKey],
        count: u64,
        search: impl FnOnce() -> Option<resvg::usvg::FontKey>,
    ) -> Option<resvg::usvg::FontKey> {
        let asked = (ch, used.to_vec());
        if let Some(face) = self.found.get(&asked) {
            return *face;
        }
        if self.read >= FALLBACK_SEARCHES * count {
            return None;
        }
        let face = search();
        self.read += face.map_or(count, |key| key.0 + 1);
        self.found.insert(asked, face);
        face
    }
}

impl resvg::usvg::FontResolver for LazyFonts {
    fn select_font(&self, font: &resvg::usvg::Font) -> Option<resvg::usvg::FontKey> {
        fonts().choose.select_font(font)
    }

    fn select_fallback(
        &self,
        ch: char,
        font: &resvg::usvg::Font,
        used: &[resvg::usvg::FontKey],
    ) -> Option<resvg::usvg::FontKey> {
        let fonts = fonts();
        let mut fallbacks = self.0.lock().ok()?;
        fallbacks.face(ch, used, fonts.faces.len() as u64, || {
            fonts.choose.select_fallback(ch, font, used)
        })
    }

    /// Mapped while the document is held. `FontdbResolver` copies the file
    /// into memory instead, 190 MB for Apple's emoji.
    #[expect(unsafe_code, reason = "maps a font file")]
    fn load(&self, key: resvg::usvg::FontKey) -> Option<resvg::usvg::FontData> {
        // `FontdbResolver` numbers the faces in the database's own order.
        let face = fonts().faces.faces().nth(usize::try_from(key.0).ok()?)?;
        let mut one = resvg::usvg::fontdb::Database::new();
        let id = one.push_face_info(face.clone());
        // SAFETY: a font file truncated while it is mapped can stop the
        // process, as it can wherever `fontdb` maps one to read it. The spec
        // section 6 accepts that.
        let (data, index) = unsafe { one.make_shared_face_data(id) }?;
        Some(resvg::usvg::FontData { data, index })
    }
}

/// Stand-ins for the faces usvg's generic families name, metric-compatible
/// first: Times New Roman, Arial and Courier New.
const SERIF: &[&str] = &[
    "Liberation Serif",
    "Tinos",
    "Nimbus Roman",
    "DejaVu Serif",
    "Noto Serif",
];
const SANS: &[&str] = &[
    "Liberation Sans",
    "Arimo",
    "Nimbus Sans",
    "DejaVu Sans",
    "Noto Sans",
];
const MONO: &[&str] = &[
    "Liberation Mono",
    "Cousine",
    "Nimbus Mono PS",
    "DejaVu Sans Mono",
    "Noto Sans Mono",
];

/// Point `serif`, `sans-serif` and `monospace`, where one names no installed
/// face or one that draws no Latin text, at one that does. usvg falls back to
/// `serif`, Times New Roman, so without one a label draws nothing. A cursive
/// or fantasy label falls through to `serif`.
fn fallback_families(fonts: &mut resvg::usvg::fontdb::Database) {
    use resvg::usvg::fontdb::{Family, Query};
    let wanted: [Generic; 3] = [
        (Family::Serif, SERIF, serif_hint, |fonts, name| {
            fonts.set_serif_family(name)
        }),
        (Family::SansSerif, SANS, sans_hint, |fonts, name| {
            fonts.set_sans_serif_family(name)
        }),
        (Family::Monospace, MONO, mono_hint, |fonts, name| {
            fonts.set_monospace_family(name)
        }),
    ];
    let faces = faces_of(fonts);
    // Read once per face: a face is mapped to read it.
    let read = std::cell::RefCell::new(HashMap::new());
    let latin = |id| {
        *read
            .borrow_mut()
            .entry(id)
            .or_insert_with(|| fonts.with_face_data(id, covers_latin).unwrap_or(false))
    };
    let chosen: Vec<_> = wanted
        .into_iter()
        .filter(|(family, ..)| {
            let resolved = fonts.query(&Query {
                families: &[*family],
                ..Query::default()
            });
            !resolved.is_some_and(latin)
        })
        .filter_map(|(_, known, hinted, set)| {
            Some((set, fallback(&faces, known, hinted, |face| latin(face.id))?))
        })
        .collect();
    for (set, name) in chosen {
        set(fonts, name);
    }
}

/// A generic family, its known stand-ins, the faces its name hints at, and
/// how to point it.
type Generic = (
    resvg::usvg::fontdb::Family<'static>,
    &'static [&'static str],
    fn(&FaceInfo) -> bool,
    fn(&mut resvg::usvg::fontdb::Database, String),
);

fn serif_hint(face: &FaceInfo) -> bool {
    let mut words = face.name.split_whitespace();
    words.clone().any(|word| word == "Serif") && !words.any(|word| word == "Sans")
}

fn sans_hint(face: &FaceInfo) -> bool {
    face.name.split_whitespace().any(|word| word == "Sans") && !face.monospaced
}

fn mono_hint(face: &FaceInfo) -> bool {
    face.monospaced
}

/// What choosing a fallback reads of one installed face.
struct FaceInfo {
    id: resvg::usvg::fontdb::ID,
    name: String,
    monospaced: bool,
}

/// Every installed face, sorted by name.
fn faces_of(fonts: &resvg::usvg::fontdb::Database) -> Vec<FaceInfo> {
    let mut faces: Vec<FaceInfo> = fonts
        .faces()
        .filter_map(|face| {
            Some(FaceInfo {
                id: face.id,
                name: face.families.first()?.0.clone(),
                monospaced: face.monospaced,
            })
        })
        .collect();
    faces.sort_by(|a, b| a.name.cmp(&b.name));
    faces
}

/// The face to fall back to: the first of `known` installed, else one that
/// `hinted` picks, else any. Only a face `latin` passes is taken, and it is
/// read only when reached.
fn fallback(
    faces: &[FaceInfo],
    known: &[&str],
    hinted: impl Fn(&FaceInfo) -> bool,
    latin: impl Fn(&FaceInfo) -> bool,
) -> Option<String> {
    let by_name = known
        .iter()
        .flat_map(|name| faces.iter().filter(move |face| face.name == *name));
    by_name
        .chain(faces.iter().filter(|face| hinted(face)))
        .chain(faces.iter())
        .find(|face| latin(face))
        .map(|face| face.name.clone())
}

/// Whether the face at `index` in `data` maps every ASCII letter and digit
/// to a glyph of its own.
fn covers_latin(data: &[u8], index: u32) -> bool {
    use skrifa::MetadataProvider;
    let Ok(font) = skrifa::FontRef::from_index(data, index) else {
        return false;
    };
    let charmap = font.charmap();
    // A symbol map puts its pictures where the ASCII letters would be.
    if charmap.is_symbol() {
        return false;
    }
    ('a'..='z')
        .chain('A'..='Z')
        .chain('0'..='9')
        .all(|ch| charmap.map(ch).is_some())
}

/// The most encoded bytes one SVG's embedded images may hold, every `<use>`
/// copy counted, before the document is refused.
const EMBEDDED_BUDGET: u64 = 32 * 1024 * 1024;
/// The most pixels they may decode to, as many as the largest single image.
/// resvg decodes every copy.
const DECODED_BUDGET: u64 = MAX_ALLOC / 4;

/// What an embedded image's pixel takes while it is drawn: measured, 7.
const EMBEDDED_PIXEL: u64 = 8;

/// What one SVG's embedded images may still hold, and what they came to.
struct Embeds {
    left: AtomicU64,
    /// One was over a limit.
    over: std::sync::atomic::AtomicBool,
    /// The most pixels in one. They are decoded one at a time.
    largest: AtomicU64,
}

/// An embedded image, as usvg reads it, once its share of the budget and its
/// size are known to fit. One with no raster size is left out, as usvg leaves
/// out one it cannot read: a nested SVG is, with its own million nodes. Over
/// the budget or the size limits sets `over`.
fn embedded(
    mime: &str,
    data: std::sync::Arc<Vec<u8>>,
    options: &resvg::usvg::Options,
    resolvers: &resvg::usvg::Resolvers,
    embeds: &Embeds,
) -> Option<resvg::usvg::ImageKind> {
    let refuse = || {
        embeds.over.store(true, Ordering::Relaxed);
        None
    };
    let size = data.len() as u64;
    if embeds
        .left
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
            left.checked_sub(size)
        })
        .is_err()
    {
        return refuse();
    }
    let (width, height) = image::ImageReader::new(std::io::Cursor::new(&**data))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()?;
    if !decodable(width, height) {
        return refuse();
    }
    // resvg decodes a GIF at its first frame's size, whatever its screen's.
    if gif_frame(&data).is_some_and(|(across, down)| across > width || down > height) {
        return None;
    }
    embeds
        .largest
        .fetch_max(u64::from(width) * u64::from(height), Ordering::Relaxed);
    (resvg::usvg::ImageHrefResolver::default_data_resolver())(mime, data, options, resolvers)
}

/// The longest side, up to [`LONG_SIDE`], at which a render of `cells` a pixel
/// costs no more than [`price::BUDGET`], or `None` when even
/// [`SHORTEST_SIDE`] costs more.
fn long_side(cells: f64) -> Option<f32> {
    let long = (price::BUDGET / cells).sqrt().floor() as f32;
    (long >= SHORTEST_SIDE).then_some(long.min(LONG_SIDE))
}

/// The size of a GIF's first frame, or `None` when `data` is no GIF.
fn gif_frame(data: &[u8]) -> Option<(u32, u32)> {
    // The bytes of the colour table a packed field announces.
    let table = |packed: u8| {
        if packed & 0x80 == 0 {
            0
        } else {
            3 << ((packed & 7) + 1)
        }
    };
    if !data.starts_with(b"GIF8") {
        return None;
    }
    let mut at = 13 + table(*data.get(10)?);
    loop {
        match *data.get(at)? {
            0x2c => {
                let size = data.get(at + 5..at + 9)?;
                let side = |at: usize| u32::from(u16::from_le_bytes([size[at], size[at + 1]]));
                return Some((side(0), side(2)));
            }
            0x21 => {
                at += 2;
                while let length @ 1.. = *data.get(at)? {
                    at += usize::from(length) + 1;
                }
                at += 1;
            }
            _ => return None,
        }
    }
}

/// One SVG side parsed, with only what the document carries, and the most
/// pixels one image in it holds.
fn svg_tree(bytes: &[u8]) -> Option<(resvg::usvg::Tree, u64)> {
    use resvg::usvg::{ImageHrefResolver, Options, Resolvers, Tree};
    let embeds = Arc::new(Embeds {
        left: AtomicU64::new(EMBEDDED_BUDGET),
        over: std::sync::atomic::AtomicBool::new(false),
        largest: AtomicU64::new(0),
    });
    let met = Arc::clone(&embeds);
    let resolvers = Resolvers {
        // A reference to any other file is refused, so a changed SVG cannot
        // make the pane open one.
        image_href: ImageHrefResolver {
            resolve_data: Box::new(move |mime, data, options, resolvers| {
                embedded(mime, data, options, resolvers, &met)
            }),
            resolve_string: Box::new(|_, _, _| {
                REFUSED.fetch_add(1, Ordering::Relaxed);
                None
            }),
        },
        font: &LazyFonts::default(),
    };
    let document = nesting::document(std::str::from_utf8(bytes).ok()?)?;
    if visits::multiplied(&document) {
        return None;
    }
    let tree = Tree::from_xmltree(&document, &Options::default(), &resolvers).ok()?;
    (!embeds.over.load(Ordering::Relaxed)).then(|| (tree, embeds.largest.load(Ordering::Relaxed)))
}

/// One SVG side rendered, its long side at `long`.
fn render_svg(tree: &resvg::usvg::Tree, long: f32) -> Option<RgbaImage> {
    let size = tree.size();
    let scale = long / size.width().max(size.height());
    let width = (size.width() * scale).ceil().max(1.0) as u32;
    let height = (size.height() * scale).ceil().max(1.0) as u32;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    RgbaImage::from_raw(width, height, pixmap.take_demultiplied())
}

/// A changed SVG's sides, kept to be drawn again at each panel's size.
struct SvgDrawn {
    old: Option<resvg::usvg::Tree>,
    new: Option<resvg::usvg::Tree>,
    /// The longest side either may render at.
    long: f32,
    /// Whether it may be drawn before it is on screen.
    cheap: bool,
}

/// Each side of a changed SVG rendered at its own size, no larger than the
/// price allows, so the two compare at the document's pixels.
fn svg_sides(
    job: &Job,
    leave: &Leave<'_>,
) -> Result<(Option<Decoded>, Option<Decoded>, SvgDrawn), Stop> {
    let (mut own, mut long, mut taken, mut layered, mut largest) =
        (1.0_f32, LONG_SIDE, pool::SVG_BASE, 0, 0);
    let mut both = price::Price::default();
    let mut tree = |source: &Option<Source>| -> Result<Option<resvg::usvg::Tree>, Stop> {
        let Some(source) = source else {
            return Ok(None);
        };
        leave.wanted()?;
        let (tree, image) = read_counted(source)
            .and_then(|bytes| svg_tree(&bytes))
            .ok_or(Stop::Undrawn)?;
        let price = price::Price::of(&tree);
        if price.decoded > DECODED_BUDGET {
            return Err(Stop::Undrawn);
        }
        let side = price.long_side().ok_or(Stop::Undrawn)?;
        long = long.min(side);
        // Both trees are kept, and one side is drawn at a time.
        taken += price.tree_bytes();
        layered = layered.max(price.layer_bytes(side));
        largest = largest.max(image);
        leave.afford(taken + layered + largest * EMBEDDED_PIXEL)?;
        both = both.with(&price);
        own = own.max(tree.size().width()).max(tree.size().height());
        Ok(Some(tree))
    };
    let (old, new) = (tree(&job.sources.before)?, tree(&job.sources.after)?);
    let compared = long.min(own.ceil());
    // Each side is drawn to be compared and again for its panel.
    let panel = pool::panel_side(&job.key.shape, job.look) as f32;
    let cheap = both.early([compared, panel.min(long)]);
    let render = |tree: &Option<resvg::usvg::Tree>| -> Result<Option<Decoded>, Stop> {
        let Some(tree) = tree else { return Ok(None) };
        leave.wanted()?;
        leave.cheap(cheap)?;
        let image = render_svg(tree, compared).ok_or(Stop::Undrawn)?;
        Ok(Some((image, None)))
    };
    let (before, after) = (render(&old)?, render(&new)?);
    let drawn = SvgDrawn {
        old,
        new,
        long,
        cheap,
    };
    Ok((before, after, drawn))
}

/// What a builder draws of a changed PDF.
struct PdfDrawn {
    pub(crate) old: Option<Decoded>,
    pub(crate) new: Option<Decoded>,
    /// What the line says about the page.
    pub(crate) note: Option<String>,
    /// The bar of a page one side added or removed, drawn alone.
    pub(crate) alone: Option<Bar>,
}

/// A side decoded, and its colour profile.
type Decoded = (RgbaImage, Option<Vec<u8>>);

/// A side's bytes, counted as one decode.
fn read_counted(source: &Source) -> Option<Vec<u8>> {
    let bytes = source.read()?;
    vigia_core::armed(Stage::Decode);
    if std::thread::current().name() == Some(WORKER) {
        DECODED.update(|v| v + 1);
    } else {
        OFF_WORKER.fetch_add(1, Ordering::Relaxed);
    }
    Some(bytes)
}

/// Whether both the pixels as stored and their RGBA copy are within a decode's
/// limit. `ImageReader::into_decoder` checks neither.
fn fits(decoder: &impl image::ImageDecoder) -> bool {
    let (width, height) = decoder.dimensions();
    decodable(width, height) && decoder.total_bytes() <= MAX_ALLOC
}

/// One side decoded, with its colour profile. The first frame only.
fn decode(source: &Source, raster: ImageFormat) -> Option<Decoded> {
    use image::ImageDecoder;
    let bytes = read_counted(source)?;
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes));
    reader.set_format(raster);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    if !fits(&decoder) {
        return None;
    }
    let profile = decoder.icc_profile().ok().flatten();
    let image = DynamicImage::from_decoder(decoder).ok()?.into_rgba8();
    Some((image, profile))
}

/// `image` laid over the pane in place, so a transparent pixel shows what is
/// behind it.
fn flatten(image: &mut RgbaImage, canvas: (u8, u8, u8)) {
    let (r, g, b) = canvas;
    let under = [r, g, b].map(u16::from);
    for pixel in image.pixels_mut() {
        let alpha = u16::from(pixel.0[3]);
        for (channel, under) in pixel.0.iter_mut().zip(under) {
            *channel = ((u16::from(*channel) * alpha + under * (255 - alpha)) / 255) as u8;
        }
        pixel.0[3] = 255;
    }
}

/// Which pixels differ between two images of one size, alpha included.
fn changed(old: &RgbaImage, new: &RgbaImage) -> Vec<bool> {
    // Two pixels nobody can see are the same whatever colour they store.
    old.pixels()
        .zip(new.pixels())
        .map(|(a, b)| a != b && (a.0[3] != 0 || b.0[3] != 0))
        .collect()
}

/// `mask`, of an image `width` by `height`, shrunk to `to_width` by `to_height`:
/// a pixel is set when any pixel under it is.
fn shrink_mask(
    mask: &[bool],
    (width, height): (u32, u32),
    (to_width, to_height): (u32, u32),
) -> Vec<bool> {
    let mut out = vec![false; (to_width * to_height) as usize];
    for y in 0..height {
        let row = (y * to_height / height) * to_width;
        for x in 0..width {
            if mask[(y * width + x) as usize] {
                out[(row + x * to_width / width) as usize] = true;
            }
        }
    }
    out
}

/// How a panel's pixels are painted from the shrunk picture.
#[derive(Clone, Copy)]
enum Paint {
    /// As they are.
    Plain,
    /// Toward the pane, for a picture that is gone.
    Dim,
    /// Grey toward the pane, with a changed pixel in the changed ink.
    Mask,
}

/// How a panel is encoded for the terminal.
struct Encode<'a> {
    picker: &'a Picker,
    /// Whether the terminal takes a deflated image.
    compress: bool,
    /// Whether the picker's cell is the terminal's own, so a large Kitty panel
    /// can be cut into strips: with a cell a pixel off they would stand apart.
    exact: bool,
}

/// One panel: `image`, already shrunk to the slot's pixels, painted and encoded
/// as `encode` says.
fn panel(
    image: RgbImage,
    hit: Option<&Hits>,
    slot: Slot,
    paint: Paint,
    inks: Inks,
    encode: &Encode<'_>,
) -> Option<Panel> {
    let picker = encode.picker;
    let image = DynamicImage::ImageRgb8(painted(image, hit, paint, inks));
    let size = Size::new(slot.width, slot.rows);
    vigia_core::armed(Stage::Encode);
    // Direct, because the picker's fit would read the grid as font pixels.
    if picker.protocol_type() == ProtocolType::Halfblocks {
        return Some(Panel::Sliced(SlicedProtocol::Halfblocks(
            Halfblocks::new(image, size).ok()?,
        )));
    }
    if picker.protocol_type() == ProtocolType::Kitty {
        // Built here rather than by the picker, so the id is known for its delete.
        let font = picker.font_size();
        let cells = ratatui_image::Resize::natural_size(&image, font);
        let rgba = image.to_rgba8();
        let sent = |rgba: &RgbaImage, cells| {
            crate::kitty::Image::new(
                rgba.as_raw(),
                rgba.dimensions(),
                cells,
                kitty_id(),
                picker.tmux_detected(),
                encode.compress,
            )
        };
        let cell = (font.width, font.height);
        let strips = encode
            .exact
            .then(|| crate::kitty::strips(&rgba, cells, cell))
            .flatten();
        return Some(Panel::Kitty(match strips {
            Some(strips) => strips.map(|(rgba, cells)| sent(&rgba, cells)).collect(),
            None => vec![sent(&rgba, cells)],
        }));
    }
    let sliced =
        SlicedProtocol::new_with_resize(picker, image, size, ratatui_image::Resize::Fit(None))
            .ok()?;
    Some(Panel::Sliced(sliced))
}

/// A slot's half-block grid: two pixels to a cell's height.
fn grid_of(slot: Slot) -> (u32, u32) {
    (u32::from(slot.width), u32::from(slot.rows) * 2)
}

/// The pixels a slot is drawn at: its half-block grid, or for a protocol the
/// image fitted into the slot's real pixels. Fitted here rather than by the
/// crate because the mask is painted at these pixels.
fn pixels_of(slot: Slot, (width, height): (u32, u32), picker: &Picker) -> (u32, u32) {
    if picker.protocol_type() == ProtocolType::Halfblocks {
        return grid_of(slot);
    }
    let font = picker.font_size();
    let room = (
        u32::from(slot.width) * u32::from(font.width),
        u32::from(slot.rows) * u32::from(font.height),
    );
    let scaled = |side: u32, to: u32, by: u32, cap: u32| {
        ((u64::from(side) * u64::from(to) / u64::from(by)) as u32).clamp(1, cap)
    };
    // The side that binds is the room exactly, so the crate's own fit sees a
    // whole number of cells and does not resize again.
    if u64::from(room.0) * u64::from(height) <= u64::from(room.1) * u64::from(width) {
        (room.0, scaled(height, room.0, width, room.1))
    } else {
        (scaled(width, room.1, height, room.0), room.1)
    }
}

/// Which pixels of a grid `width` by `height` changed.
struct Hits {
    cells: Vec<bool>,
    width: u32,
    height: u32,
}

impl Hits {
    /// Whether the pixel at `i` of an image `width` by `height` lies in a changed
    /// cell, so a change is as wide on a protocol's pixels as on half-blocks.
    fn at(&self, i: usize, (width, height): (u32, u32)) -> bool {
        let (x, y) = (i as u32 % width, i as u32 / width);
        let cell = (y * self.height / height) * self.width + x * self.width / width;
        self.cells[cell as usize]
    }
}

/// `image`'s pixels in `paint`, with `hit` marking the changed ones for a mask.
fn painted(mut image: RgbImage, hit: Option<&Hits>, paint: Paint, inks: Inks) -> RgbImage {
    let dimensions = image.dimensions();
    let (cr, cg, cb) = inks.canvas;
    let canvas = [cr, cg, cb].map(f32::from);
    // Toward the pane and away from it by lightness, hard enough that a light
    // screen does not become a slab beside the changed ink.
    let toward = if crate::Background::of(inks.canvas) == crate::Background::Light {
        -38.0
    } else {
        38.0
    };
    for (i, pixel) in image.pixels_mut().enumerate() {
        let p = pixel.0.map(f32::from);
        pixel.0 = match paint {
            Paint::Plain => pixel.0,
            Paint::Dim => [0, 1, 2].map(|c| (p[c] * 0.45 + canvas[c] * 0.55) as u8),
            Paint::Mask if hit.is_some_and(|hit| hit.at(i, dimensions)) => {
                let (r, g, b) = inks.changed;
                [r, g, b]
            }
            Paint::Mask => {
                let light = (p[0] * 0.299 + p[1] * 0.587 + p[2] * 0.114) / 255.0;
                // Light stays light and dark stays dark on either pane.
                let step = if toward < 0.0 {
                    (1.0 - light) * toward
                } else {
                    light * toward
                };
                canvas.map(|c| (c + step).clamp(0.0, 255.0) as u8)
            }
        };
    }
    image
}

/// Build one picture: read and decode both sides, compare them, and encode each
/// panel. A side that does not decode builds nothing to draw. It ends early,
/// between steps, once nobody wants it.
fn build(job: &Job, inks: Inks, encode: &Encode<'_>, leave: &Leave<'_>) -> Result<Built, Stop> {
    let picker = encode.picker;
    let side = |source: &Option<Source>, side: Option<ImageSide>| {
        leave.wanted()?;
        match (source, side) {
            (Some(source), Some(side)) => image_format(side.format)
                .and_then(|format| decode(source, format))
                .map(Some)
                .ok_or(Stop::Undrawn),
            (None, None) => Ok(None),
            _ => Err(Stop::Undrawn),
        }
    };
    let vector = |format| {
        let sides = [job.sides.0, job.sides.1];
        sides
            .into_iter()
            .flatten()
            .any(|side| side.format == format)
    };
    if vector(Format::Pdf) && job.key.shape.slots.is_empty() {
        return pdf::sized(job, leave);
    }
    let (mut page, mut alone, mut vectors) = (None, None, None);
    let (old, new) = if vector(Format::Svg) {
        let (old, new, drawn) = svg_sides(job, leave)?;
        vectors = Some(drawn);
        (old, new)
    } else if vector(Format::Pdf) {
        let drawn = pdf::drawn(job, leave)?;
        (page, alone) = (drawn.note, drawn.alone);
        (drawn.old, drawn.new)
    } else {
        (
            side(&job.sources.before, job.sides.0)?,
            side(&job.sources.after, job.sides.1)?,
        )
    };
    leave.wanted()?;
    let profiles_differ = matches!((&old, &new), (Some((_, a)), Some((_, b))) if a != b);
    let (mut old, mut new) = (old.map(|(image, _)| image), new.map(|(image, _)| image));
    let mask = match (&old, &new) {
        (Some(old), Some(new)) if old.dimensions() == new.dimensions() => Some(changed(old, new)),
        _ => None,
    };
    for image in [old.as_mut(), new.as_mut()].into_iter().flatten() {
        flatten(image, inks.canvas);
    }
    let verdict = match &mask {
        Some(mask) => match mask.iter().filter(|hit| **hit).count() as u64 {
            0 => Verdict::Unchanged,
            pixels => Verdict::Changed {
                pixels,
                total: mask.len() as u64,
            },
        },
        None => Verdict::Uncompared,
    };
    // Each side shrunk once per panel size, so the new picture and its mask
    // share one pass.
    let mut shrunk: HashMap<(Side, u32, u32), RgbImage> = HashMap::new();
    let mut panels = Vec::new();
    let mut kitty = Vec::new();
    let mut stored = 0;
    // A page drawn alone takes the first slot, after its bar, as an added or
    // deleted image does.
    let (slots, paints): (Vec<Slot>, &[(Side, Paint)]) = match (alone, job.key.shape.slots.first())
    {
        (Some(bar), Some(first)) => (
            vec![Slot {
                x: first.x + 1,
                width: first.width.saturating_sub(1),
                rows: first.rows,
            }],
            match bar {
                Bar::Added => Kind::Added.paints(),
                Bar::Removed => Kind::Deleted.paints(),
            },
        ),
        _ => (job.key.shape.slots.clone(), job.key.shape.kind.paints()),
    };
    for (&slot, &(side, paint)) in slots.iter().zip(paints) {
        let image = match side {
            Side::Old => old.as_ref(),
            Side::New => new.as_ref(),
        };
        let image = image.ok_or(Stop::Undrawn)?;
        leave.wanted()?;
        if let Some(drawn) = &vectors {
            leave.cheap(drawn.cheap)?;
        }
        let tree = vectors.as_ref().and_then(|drawn| match side {
            Side::Old => drawn.old.as_ref().map(|tree| (tree, drawn.long)),
            Side::New => drawn.new.as_ref().map(|tree| (tree, drawn.long)),
        });
        let to = pixels_of(slot, image.dimensions(), picker);
        // A slot is whole cells, so its pixels can exceed the picture's: a
        // raster is drawn at its own pixels rather than enlarged to them.
        let to = if tree.is_none()
            && picker.protocol_type() != ProtocolType::Halfblocks
            && to.0 > image.width()
        {
            image.dimensions()
        } else {
            to
        };
        let small = shrunk
            .entry((side, to.0, to.1))
            .or_insert_with(|| {
                // An SVG is drawn again at the panel's pixels, so it is sharp
                // at the size it is shown.
                if let Some((tree, long)) = tree
                    && to != image.dimensions()
                    && let Some(mut drawn) = render_svg(tree, long.min(to.0.max(to.1) as f32))
                {
                    if drawn.dimensions() != to {
                        drawn = image::imageops::resize(
                            &drawn,
                            to.0,
                            to.1,
                            image::imageops::FilterType::Triangle,
                        );
                    }
                    flatten(&mut drawn, inks.canvas);
                    return DynamicImage::ImageRgba8(drawn).to_rgb8();
                }
                // Averaged on the way down; kept sharp on the way up, so an icon
                // smaller than its panel stays a picture of pixels.
                let filter = if to.0 < image.width() {
                    image::imageops::FilterType::Triangle
                } else {
                    image::imageops::FilterType::Nearest
                };
                DynamicImage::ImageRgba8(image::imageops::resize(image, to.0, to.1, filter))
                    .to_rgb8()
            })
            .clone();
        let hit = match (paint, &mask) {
            (Paint::Mask, Some(mask)) => {
                // At the panel's own pixels, pooled where they are fewer than
                // the picture's, so a change is marked as finely as it is drawn.
                let grid = (to.0.min(image.width()), to.1.min(image.height()));
                Some(Hits {
                    cells: shrink_mask(mask, image.dimensions(), grid),
                    width: grid.0,
                    height: grid.1,
                })
            }
            _ => None,
        };
        let protocol =
            panel(small, hit.as_ref(), slot, paint, inks, encode).ok_or(Stop::Undrawn)?;
        for image in protocol.strips() {
            kitty.push(image.id());
            stored += image.held();
        }
        panels.push((slot, protocol));
    }
    Ok(Built {
        panels,
        verdict,
        profiles_differ,
        kitty,
        stored,
        page_note: page,
        sizes: Vec::new(),
        bar: alone,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_on_their_way() {
        let mut answered = Answered::default();
        answered.push((1, 1));
        assert!(answered.on_its_way(&(1, 1), 0));
        assert!(
            !answered.on_its_way(&(1, 1), 1),
            "an answer the pane has collected is still awaited"
        );
    }

    /// Once every pair is scored the rename thread holds no side, so the next
    /// pair reads both of its own.
    #[test]
    fn idle_sides_dropped() {
        let dir = std::env::temp_dir().join(format!("vigia-sides-idle-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let side = |name: &str| {
            let path = dir.join(name);
            std::fs::write(&path, crate::kitty::noise(300 * 1024)).expect("write");
            Some(Source::File(path))
        };
        let inks = Inks {
            canvas: (0, 0, 0),
            changed: (255, 0, 0),
        };
        let pictures = Pictures::new(inks, Picker::halfblocks(), Box::new(|| {}));
        let (old, news) = (side("old"), [side("one"), side("two")]);
        for (nth, after) in (1..).zip(news) {
            let candidate = vigia_core::Candidate {
                key: (0, nth),
                sides: Sources {
                    before: old.clone(),
                    after,
                },
                differ_score: None,
            };
            assert!(pictures.ask(Asked::Pair(candidate)), "no rename thread");
            let wait = std::time::Duration::from_secs(60);
            assert!(pictures.scores.recv_timeout(wait).is_ok(), "never scored");
            assert_eq!(pictures.sides_read(), 2 * nth, "sides kept while idle");
            let began = std::time::Instant::now();
            while !pictures.idle.load(Ordering::Acquire) {
                assert!(began.elapsed() < wait, "the rename thread never went idle");
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn repick_drops_stale() {
        // A picture built with the protocol in use before a change is not drawn.
        let inks = Inks {
            canvas: (0, 0, 0),
            changed: (255, 0, 0),
        };
        let mut pictures = Pictures::new(inks, Picker::halfblocks(), Box::new(|| {}));
        let key = Arc::new(Key {
            path: "a.png".to_owned(),
            before: Some(1),
            after: Some(2),
            shape: Shape {
                kind: Kind::Three,
                rows: 1,
                slots: Vec::new(),
            },
        });
        pictures.pool.land(Finished {
            key: Arc::clone(&key),
            look: pictures.look(),
            built: undecoded(),
            held: 0,
        });
        pictures.repick(ProtocolType::Kitty);
        pictures.collect();
        assert!(
            pictures.get(&key).is_none(),
            "a picture built before the change was kept"
        );
    }

    #[test]
    fn repick_protocol() {
        let inks = Inks {
            canvas: (0, 0, 0),
            changed: (255, 0, 0),
        };
        let mut pictures = Pictures::new(inks, Picker::halfblocks(), Box::new(|| {}));
        assert!(!pictures.follows_cell(), "half-blocks follow a cell");
        pictures.repick(ProtocolType::Kitty);
        assert!(
            pictures.follows_cell(),
            "a protocol changed in the menu was not taken"
        );
        pictures.repick(ProtocolType::Halfblocks);
        assert!(!pictures.follows_cell(), "the change back was not taken");
    }

    #[test]
    fn kitty_sent_compressed() {
        #[allow(deprecated)]
        let mut picker = Picker::from_fontsize((10, 20).into());
        picker.set_protocol_type(ProtocolType::Kitty);
        let inks = Inks {
            canvas: (0, 0, 0),
            changed: (255, 0, 0),
        };
        let slot = Slot {
            x: 0,
            width: 4,
            rows: 2,
        };
        let sent = |compress| {
            let protocol = panel(
                RgbImage::new(40, 40),
                None,
                slot,
                Paint::Plain,
                inks,
                &Encode {
                    picker: &picker,
                    compress,
                    exact: false,
                },
            )
            .expect("a panel");
            let [image] = protocol.strips() else {
                panic!("a Kitty picker built another panel");
            };
            image.upload().expect("an upload").data.to_string()
        };
        assert!(sent(true).contains("o=z"), "asked to compress, it sent raw");
        assert!(!sent(false).contains("o=z"), "it compressed unasked");
    }

    #[test]
    fn photo_sent_raw() {
        // A picture no deflate shrinks goes uncompressed even to a terminal that
        // takes compression, and is counted as the base64 kept for it.
        #[allow(deprecated)]
        let mut picker = Picker::from_fontsize((10, 20).into());
        picker.set_protocol_type(ProtocolType::Kitty);
        let inks = Inks {
            canvas: (0, 0, 0),
            changed: (255, 0, 0),
        };
        let slot = Slot {
            x: 0,
            width: 100,
            rows: 50,
        };
        let noise = RgbImage::from_raw(1000, 1000, crate::kitty::noise(1000 * 1000 * 3))
            .expect("a whole image");
        let encode = Encode {
            picker: &picker,
            compress: true,
            exact: false,
        };
        let panel = panel(noise, None, slot, Paint::Plain, inks, &encode).expect("a panel");
        let [image] = panel.strips() else {
            panic!("a Kitty picker built another panel");
        };
        assert_eq!(
            image.held(),
            1000 * 1000 * 16 / 3,
            "noise was deflated though deflating it saves nothing, or not counted as its base64"
        );
    }

    /// A panel of 100x120 cells of 10x20 pixels, for a terminal whose cell is
    /// known when `exact`.
    fn tall_panel(exact: bool) -> Panel {
        #[allow(deprecated)]
        let mut picker = Picker::from_fontsize((10, 20).into());
        picker.set_protocol_type(ProtocolType::Kitty);
        let inks = Inks {
            canvas: (0, 0, 0),
            changed: (255, 0, 0),
        };
        let slot = Slot {
            x: 0,
            width: 100,
            rows: 120,
        };
        let encode = Encode {
            picker: &picker,
            compress: true,
            exact,
        };
        let image = RgbImage::new(1000, 2400);
        panel(image, None, slot, Paint::Plain, inks, &encode).expect("a panel")
    }

    #[test]
    fn strips_drawn_in_place() {
        let panel = tall_panel(true);
        let strips = panel.strips();
        assert_eq!(strips.len(), 3, "9.6 MB of pixels is not three strips");
        // Each row of the panel as its strip and the row within it.
        let rows: Vec<(u32, u16)> = strips
            .iter()
            .flat_map(|image| (0..image.size().height).map(|row| (image.id(), row)))
            .collect();
        assert_eq!(rows.len(), 120, "the strips do not cover the panel");
        // One row at a time gives each cell its strip and row.
        let row_at = |at: u16| {
            let area = Rect::new(0, 0, 100, 1);
            let mut buf = Buffer::empty(area);
            panel.render(area, &mut buf, at);
            buf
        };
        for (above, height) in [(0, 120), (0, 60), (30, 60), (49, 3), (50, 70), (119, 5)] {
            let area = Rect::new(0, 2, 100, height);
            let mut buf = Buffer::empty(Rect::new(0, 0, 100, height + 4));
            panel.render(area, &mut buf, above);
            for y in 0..height {
                let part = usize::from(above + y);
                let drawn = &buf[(0, 2 + y)];
                if let Some((id, _)) = rows.get(part) {
                    let [_, r, g, b] = id.to_be_bytes();
                    assert_eq!(
                        drawn.fg,
                        ratatui::style::Color::Rgb(r, g, b),
                        "row {part} drawn from {above} is another strip's"
                    );
                    assert_eq!(drawn.symbol(), row_at(above + y)[(0, 0)].symbol());
                } else {
                    assert_eq!(drawn.symbol(), " ", "row {part} is past the panel");
                }
            }
            for y in [0, 1, height + 2, height + 3] {
                assert_eq!(buf[(0, y)].symbol(), " ", "it drew outside its area");
            }
        }
        // The row a strip's cell names is counted from the strip's own top.
        let first = row_at(0)[(0, 0)].symbol().chars().nth(1);
        let top = strips[0].size().height;
        assert_eq!(row_at(top)[(0, 0)].symbol().chars().nth(1), first);
    }

    #[test]
    fn whole_at_guessed_cell() {
        assert_eq!(
            tall_panel(false).strips().len(),
            1,
            "a panel was cut though its cell is a guess"
        );
    }

    #[test]
    fn kitty_unsent_dropped() {
        let mut pictures = Pictures::unpicked(
            Inks {
                canvas: (0, 0, 0),
                changed: (255, 0, 0),
            },
            Box::new(|| {}),
        );
        let key = Arc::new(Key {
            path: "a.png".to_owned(),
            before: Some(1),
            after: Some(2),
            shape: Shape {
                kind: Kind::Three,
                rows: 1,
                slots: Vec::new(),
            },
        });
        // Built after it scrolled away, so never on screen.
        let built = Built {
            kitty: vec![7],
            stored: 1,
            ..undecoded()
        };
        pictures.built.insert(key, Ready(Arc::new(built)));
        pictures.keep(&HashSet::new());
        assert_eq!(pictures.kept(), 0, "a picture never on screen was kept");
    }

    #[test]
    fn near_held() {
        let mut pictures = Pictures::unpicked(
            Inks {
                canvas: (0, 0, 0),
                changed: (255, 0, 0),
            },
            Box::new(|| {}),
        );
        let mut picker = Picker::halfblocks();
        picker.set_protocol_type(ProtocolType::Kitty);
        pictures.pick(picker);
        // At a cell of 10x20, 26 MiB of base64 each, and a small one.
        let near: Vec<Near> = [128, 128, 128, 1]
            .into_iter()
            .enumerate()
            .map(|(file, rows)| Near {
                file,
                picture: both(10, 10),
                key: Arc::new(Key {
                    path: format!("{file}.png"),
                    before: None,
                    after: Some(1),
                    shape: Shape {
                        kind: Kind::Added,
                        rows,
                        slots: vec![Slot {
                            x: 0,
                            width: 200,
                            rows,
                        }],
                    },
                }),
            })
            .collect();
        let kept = |pictures: &Pictures| -> Vec<usize> {
            let kept = pictures.kept_near(&near);
            kept.iter().map(|near| near.file).collect()
        };
        assert_eq!(kept(&pictures), [0, 1, 3], "the nearest that fit");
        // One the terminal holds takes nothing more.
        let built = Built {
            kitty: vec![1],
            stored: 1,
            ..undecoded()
        };
        let sent = Arc::clone(&near[0].key);
        pictures
            .built
            .insert(Arc::clone(&sent), Ready(Arc::new(built)));
        pictures.keep(&HashSet::from([sent]));
        assert_eq!(kept(&pictures), [0, 1, 2, 3]);
    }

    #[test]
    fn kitty_stale_side() {
        let mut pictures = Pictures::unpicked(
            Inks {
                canvas: (0, 0, 0),
                changed: (255, 0, 0),
            },
            Box::new(|| {}),
        );
        let key = |before, after| {
            Arc::new(Key {
                path: "a.png".to_owned(),
                before: Some(before),
                after: Some(after),
                shape: Shape {
                    kind: Kind::Three,
                    rows: 1,
                    slots: Vec::new(),
                },
            })
        };
        let (staged, unstaged, edited) = (key(1, 2), key(2, 3), key(2, 4));
        for (id, key) in [(1, &staged), (2, &unstaged), (3, &edited)] {
            let built = Built {
                kitty: vec![id],
                stored: 1,
                ..undecoded()
            };
            pictures
                .built
                .insert(Arc::clone(key), Ready(Arc::new(built)));
        }
        pictures.keep(&HashSet::from([Arc::clone(&staged), Arc::clone(&unstaged)]));
        pictures.keep(&HashSet::from([Arc::clone(&unstaged)]));
        assert!(
            pictures.get(&staged).is_some(),
            "the staged picture of a shown path went"
        );
        pictures.keep(&HashSet::from([Arc::clone(&edited)]));
        assert!(
            pictures.get(&unstaged).is_none(),
            "the picture an edit replaced was kept"
        );
        assert!(
            pictures.get(&staged).is_some(),
            "an edit to the worktree dropped the staged picture"
        );
        // Staged: the edit's new side is now the staged picture's.
        let added = key(1, 4);
        for (id, key) in [(3, &edited), (4, &added)] {
            let built = Built {
                kitty: vec![id],
                stored: 1,
                ..undecoded()
            };
            pictures
                .built
                .insert(Arc::clone(key), Ready(Arc::new(built)));
        }
        pictures.keep(&HashSet::from([Arc::clone(&edited), Arc::clone(&added)]));
        assert!(pictures.get(&edited).is_some(), "a shown picture went");
        pictures.keep(&HashSet::from([Arc::clone(&added)]));
        assert!(
            pictures.get(&edited).is_none(),
            "the picture staging replaced was kept"
        );
    }

    #[test]
    fn kitty_evicted_oldest() {
        let mut pictures = Pictures::unpicked(
            Inks {
                canvas: (0, 0, 0),
                changed: (255, 0, 0),
            },
            Box::new(|| {}),
        );
        let key = |n: u64| {
            Arc::new(Key {
                path: format!("{n}.png"),
                before: Some(n),
                after: Some(n + 1),
                shape: Shape {
                    kind: Kind::Three,
                    rows: 1,
                    slots: Vec::new(),
                },
            })
        };
        // Three of 30 MiB each, shown one after another: 90 MiB off screen.
        for n in 0..3 {
            let built = Built {
                kitty: vec![u32::try_from(n + 1).expect("small")],
                stored: 30 * 1024 * 1024,
                ..undecoded()
            };
            pictures.built.insert(key(n), Ready(Arc::new(built)));
            pictures.keep(&HashSet::from([key(n)]));
        }
        assert_eq!(
            pictures.retired(),
            "\x1b_Ga=d,d=I,i=1,q=2\x1b\\",
            "not exactly the oldest went"
        );
        assert_eq!(pictures.kept(), 2, "more than the bound requires went");
        // Past the bound with only what is on screen: none of it goes.
        pictures.built.insert(
            key(9),
            Ready(Arc::new(Built {
                kitty: vec![9],
                stored: 70 * 1024 * 1024,
                ..undecoded()
            })),
        );
        pictures.keep(&HashSet::from([key(9)]));
        assert!(
            pictures.get(&key(9)).is_some(),
            "a picture on screen was evicted"
        );
    }

    #[test]
    fn scaled_cell_slack() {
        let window = |columns, rows, width, height| Window {
            rows,
            columns,
            width,
            height,
        };
        let then = window(100, 30, 1000, 600);
        let at = |now: &Window| scaled_cell((10, 20), (10, 20), &then, now);
        assert_eq!(at(&then), Some((10, 20)));
        // A zoom of one pixel a cell, and of twice.
        assert_eq!(at(&window(90, 27, 1000, 600)), Some((11, 22)));
        assert_eq!(at(&window(50, 15, 1000, 600)), Some((20, 40)));
        // A pane cut to fewer cells, or left with a partial row or column,
        // keeps its cell.
        assert_eq!(at(&window(20, 10, 208, 219)), Some((10, 20)));
        assert_eq!(
            scaled_cell(
                (10, 20),
                (10, 20),
                &window(100, 30, 1040, 619),
                &window(20, 10, 208, 200)
            ),
            Some((10, 20))
        );
        // A queried cell in another unit than the window's pixels.
        assert_eq!(
            scaled_cell(
                (10, 20),
                (10, 20),
                &window(100, 30, 500, 300),
                &window(50, 15, 250, 150)
            ),
            Some((10, 20))
        );
        // Rounded, not cut.
        assert_eq!(at(&window(85, 30, 1000, 600)), Some((12, 20)));
        // Gone and come back through windows with leftover pixels.
        let gone = scaled_cell(
            (10, 20),
            (10, 20),
            &window(100, 10, 1000, 200),
            &window(100, 40, 1000, 920),
        );
        assert_eq!(gone, Some((10, 23)));
        assert_eq!(
            scaled_cell(
                (10, 20),
                (10, 23),
                &window(100, 10, 1000, 200),
                &window(100, 10, 1000, 200)
            ),
            Some((10, 20)),
            "the query's own window kept the zoomed cell"
        );
        // Zoomed to twice, then widened: the query window's leftover lowers the
        // scaled cell, and the current one stays.
        assert_eq!(
            scaled_cell(
                (10, 20),
                (20, 40),
                &window(10, 30, 109, 600),
                &window(40, 15, 800, 600)
            ),
            Some((20, 40))
        );
        assert_eq!(at(&window(100, 30, 0, 0)), None);
        assert_eq!(
            scaled_cell((10, 20), (10, 20), &window(100, 30, 0, 600), &then),
            None
        );
        assert_eq!(at(&window(100, 30, 1, 1)), Some((1, 1)));
    }

    #[test]
    fn sixel_font_change() {
        // A Sixel picture built after the cell doubles is drawn at the new
        // cell's pixels, through the picker rebuilt at that size.
        let mut base = Picker::halfblocks();
        base.set_protocol_type(ProtocolType::Sixel);
        let inks = Inks {
            canvas: (0, 0, 0),
            changed: (255, 0, 0),
        };
        let slot = Slot {
            x: 0,
            width: 4,
            rows: 2,
        };
        let width = |cell: Cell| {
            let picker = picker_at(&base, cell);
            assert_eq!(
                picker.tmux_detected(),
                base.tmux_detected(),
                "the rebuild lost tmux"
            );
            let pixels = pixels_of(slot, (100, 100), &picker);
            let panel = panel(
                RgbImage::new(pixels.0, pixels.1),
                None,
                slot,
                Paint::Plain,
                inks,
                &Encode {
                    picker: &picker,
                    compress: false,
                    exact: false,
                },
            )
            .expect("a panel");
            let area = Rect::new(0, 0, 4, 2);
            let mut buf = Buffer::empty(area);
            panel.render(area, &mut buf, 0);
            let sent: String = buf.content().iter().map(|cell| cell.symbol()).collect();
            // The raster attributes: aspect, aspect, width, height.
            let raster = sent.split("\"1;1;").nth(1).expect("a Sixel image");
            raster
                .split(';')
                .next()
                .expect("a width")
                .parse::<u32>()
                .expect("a number")
        };
        assert_eq!(
            (width((10, 20)), width((20, 40))),
            (40, 80),
            "a Sixel picture was not drawn at the new cell's pixels"
        );
    }

    #[test]
    fn picker_parity() {
        // If `ratatui-image` drops `from_fontsize`, this and the build fail.
        for protocol in [
            ProtocolType::Kitty,
            ProtocolType::Sixel,
            ProtocolType::Iterm2,
        ] {
            let mut base = Picker::halfblocks();
            base.set_protocol_type(protocol);
            let at = picker_at(&base, (17, 33));
            assert_eq!(at.protocol_type(), base.protocol_type());
            assert_eq!(at.tmux_detected(), base.tmux_detected());
            assert_eq!((at.font_size().width, at.font_size().height), (17, 33));
        }
    }
    use image::Rgb;

    #[test]
    fn grey_over_limit_refused() {
        let mut tga = vec![0, 0, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        tga.extend([16384_u16, 8193].map(u16::to_le_bytes).concat());
        tga.extend([8, 0]);
        tga.extend([0xff, 0].repeat(16384 * 8193 / 128));
        let path = std::env::temp_dir().join(format!("vigia-grey-{}.tga", std::process::id()));
        std::fs::write(&path, tga).expect("write");
        let decoded = decode(&Source::File(path.clone()), ImageFormat::Tga);
        let _ = std::fs::remove_file(&path);
        assert!(decoded.is_none(), "decoded past {MAX_ALLOC} bytes");
    }

    #[test]
    fn wide_samples_refused() {
        struct Claims(image::ColorType, u32);
        impl image::ImageDecoder for Claims {
            fn dimensions(&self) -> (u32, u32) {
                (16384, self.1)
            }
            fn color_type(&self) -> image::ColorType {
                self.0
            }
            fn read_image(self, _: &mut [u8]) -> image::ImageResult<()> {
                unreachable!("only the header is asked")
            }
            fn read_image_boxed(self: Box<Self>, _: &mut [u8]) -> image::ImageResult<()> {
                unreachable!("only the header is asked")
            }
        }
        use image::ColorType::{L8, Rgba8, Rgba16};
        for (colour, rows, fit) in [
            (Rgba8, 8192, true),
            (L8, 8192, true),
            (L8, 8193, false),
            (Rgba16, 4096, true),
            (Rgba16, 4097, false),
        ] {
            assert_eq!(fits(&Claims(colour, rows)), fit, "{colour:?} by {rows}");
        }
    }

    #[test]
    fn gif_frame_read() {
        let gif = |screen: u16, frame: (u16, u16)| {
            let mut data = b"GIF89a".to_vec();
            data.extend([screen, screen].map(u16::to_le_bytes).concat());
            data.extend([0x80, 0, 0]);
            data.extend([0; 6]);
            // An extension of two blocks before the frame.
            data.extend([0x21, 0xfe, 2, 0x2c, 0x2c, 1, 0x2c, 0]);
            data.extend([0x2c, 0, 0, 0, 0]);
            data.extend([frame.0, frame.1].map(u16::to_le_bytes).concat());
            data.extend([0, 2, 0, 0x3b]);
            data
        };
        assert_eq!(gif_frame(&gif(9, (700, 8))), Some((700, 8)));
        assert_eq!(gif_frame(b"\x89PNG"), None);
        assert_eq!(gif_frame(&gif(9, (9, 9))[..12]), None);
        let decoded = |gif: &[u8]| {
            let href = base64_simd::STANDARD.encode_to_string(gif);
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="24" height="24"><image width="9" height="9" xlink:href="data:image/gif;base64,{href}"/></svg>"#
            );
            price::Price::of(&svg_tree(svg.as_bytes()).expect("a tree").0).decoded
        };
        assert_eq!(decoded(&gif(9, (9, 9))), 81);
        for frame in [(700, 9), (9, 700)] {
            assert_eq!(
                decoded(&gif(9, frame)),
                0,
                "a frame of {frame:?} past its screen was kept"
            );
        }
    }

    #[test]
    fn font_keys_name_faces() {
        use resvg::usvg::{FontKey, FontResolver};
        let count = fonts().faces.len() as u64;
        if count == 0 {
            eprintln!("note: this system has no fonts, so the key test proves nothing here");
            return;
        }
        for key in [0, count / 2, count - 1].map(FontKey) {
            let mapped = LazyFonts::default().load(key).expect("a face");
            let copied = fonts().choose.load(key).expect("a face");
            assert_eq!(mapped.index, copied.index, "{key:?} names another face");
            assert!(
                mapped.as_bytes() == copied.as_bytes(),
                "{key:?} names another file"
            );
        }
        assert!(LazyFonts::default().load(FontKey(count)).is_none());
    }

    #[test]
    fn font_files_mapped() {
        use resvg::usvg::fontdb::Source;
        use resvg::usvg::{FontKey, FontResolver};
        let size = |source: &Source| match source {
            Source::File(path) => std::fs::metadata(path).map_or(0, |file| file.len()),
            _ => 0,
        };
        let largest = (0..)
            .zip(fonts().faces.faces())
            .map(|(key, face)| (size(&face.source), FontKey(key)))
            .max_by_key(|(size, _)| *size);
        let Some((bytes, key)) = largest.filter(|(bytes, _)| *bytes > 8 * 1024 * 1024) else {
            eprintln!("note: no font file here is large enough to see in the memory readout");
            return;
        };
        let Some(before) = crate::memory::resident() else {
            return;
        };
        let held: Vec<_> = (0..4).map(|_| LazyFonts::default().load(key)).collect();
        let grown = crate::memory::resident()
            .expect("a second readout")
            .saturating_sub(before);
        assert!(held.iter().all(Option::is_some));
        assert!(
            grown < bytes,
            "holding a {bytes} byte font four times took {grown} bytes"
        );
    }

    #[test]
    fn fallback_searches_bounded() {
        use resvg::usvg::FontKey;
        let mut fallbacks = Fallbacks::default();
        let (count, mut searches) = (1000, 0);
        let mut ask = |ch: char, found: Option<FontKey>| {
            fallbacks.face(ch, &[FontKey(0)], count, || {
                searches += 1;
                found
            })
        };
        for _ in 0..1000 {
            assert_eq!(ask('a', Some(FontKey(9))), Some(FontKey(9)));
            assert_eq!(ask('b', None), None);
        }
        // Found early, so it costs little of what a document may search.
        for ch in ('\u{4e00}'..).take(1000) {
            assert_eq!(ask(ch, Some(FontKey(9))), Some(FontKey(9)));
        }
        for ch in ('\u{f0000}'..).take(1000) {
            assert_eq!(ask(ch, None), None);
        }
        assert!(
            searches <= 1002 + FALLBACK_SEARCHES,
            "{searches} searches for characters no face has"
        );
    }

    #[test]
    fn last_resort_dropped() {
        use resvg::usvg::fontdb::{Database, FaceInfo, ID, Source, Stretch, Style, Weight};
        let mut fonts = Database::new();
        for name in ["LastResort", "Arial", ".LastResort"] {
            fonts.push_face_info(FaceInfo {
                id: ID::dummy(),
                source: Source::Binary(Arc::new(Vec::<u8>::new())),
                index: 0,
                families: Vec::new(),
                post_script_name: name.to_owned(),
                style: Style::Normal,
                weight: Weight::NORMAL,
                stretch: Stretch::Normal,
                monospaced: false,
            });
        }
        drop_last_resort(&mut fonts);
        let left: Vec<_> = fonts
            .faces()
            .map(|face| face.post_script_name.as_str())
            .collect();
        assert_eq!(
            left,
            ["Arial"],
            "a label Arial cannot draw becomes a row of boxes"
        );
    }

    #[test]
    fn missing_family_falls_back() {
        use resvg::usvg::fontdb::{Database, Family, Query};
        let mut fonts = Database::new();
        fonts.load_system_fonts();
        if fonts.is_empty() {
            eprintln!("note: this system has no fonts, so the fallback test proves nothing here");
            return;
        }
        // As on a system without Times New Roman.
        fonts.set_serif_family("No Such Family");
        fallback_families(&mut fonts);
        let found = fonts.query(&Query {
            families: &[Family::Serif],
            ..Query::default()
        });
        assert!(
            found.is_some(),
            "serif names no installed face, so a label draws nothing"
        );
    }

    fn face(name: &str, monospaced: bool) -> FaceInfo {
        FaceInfo {
            id: resvg::usvg::fontdb::ID::dummy(),
            name: name.to_owned(),
            monospaced,
        }
    }

    #[test]
    fn fallback_draws_latin() {
        let faces = [
            face("Abyssinica SIL", false),
            face("Noto Sans Symbols", false),
            face("Ubuntu Sans", false),
        ];
        let latin =
            |face: &FaceInfo| face.name != "Noto Sans Symbols" && face.name != "Abyssinica SIL";
        assert_eq!(
            fallback(&faces, SANS, sans_hint, latin).as_deref(),
            Some("Ubuntu Sans"),
            "a face with no Latin glyphs was chosen, so a label draws nothing"
        );
        assert_eq!(
            fallback(&faces[..2], SANS, sans_hint, latin),
            None,
            "a face with no Latin glyphs was chosen as the last resort"
        );
    }

    #[test]
    fn fallback_prefers_known() {
        let faces = [face("DejaVu Serif", false), face("Liberation Serif", false)];
        assert_eq!(
            fallback(&faces, SERIF, serif_hint, |_| true).as_deref(),
            Some("Liberation Serif"),
            "Times New Roman's metric stand-in was passed over"
        );
    }

    #[test]
    fn fallback_follows_hints() {
        assert!(
            !sans_hint(&face("Sansita Swashed", false)),
            "a display face was hinted sans-serif for the letters in its name"
        );
        assert!(
            !serif_hint(&face("Serifa", false)),
            "a face was hinted serif for the letters in its name"
        );
        let serif = [face("Arimo", false), face("Gentium Serif", false)];
        assert_eq!(
            fallback(&serif, &[], serif_hint, |_| true).as_deref(),
            Some("Gentium Serif"),
            "serif fell back to a face its name does not call serif"
        );
        let sans = [face("Fira Sans Mono", true), face("Fira Sans", false)];
        assert_eq!(
            fallback(&sans, &[], sans_hint, |_| true).as_deref(),
            Some("Fira Sans"),
            "sans-serif fell back to a monospaced face"
        );
        let mono = [face("Hack", true), face("Monoton", false)];
        assert_eq!(
            fallback(&mono[1..], &[], mono_hint, |_| true).as_deref(),
            Some("Monoton"),
            "with no monospaced face, monospace found nothing"
        );
        assert_eq!(
            fallback(
                &[face("Monoton", false), face("Hack", true)],
                &[],
                mono_hint,
                |_| true
            )
            .as_deref(),
            Some("Hack"),
            "monospace fell back to a face that is not monospaced"
        );
    }

    #[test]
    fn latin_coverage_read() {
        assert!(
            !covers_latin(b"not a font", 0),
            "garbage read as a Latin face"
        );
        let mut fonts = resvg::usvg::fontdb::Database::new();
        fonts.load_system_fonts();
        if fonts.is_empty() {
            eprintln!("note: this system has no fonts, so the coverage test proves less here");
            return;
        }
        let read = |face: &FaceInfo| fonts.with_face_data(face.id, covers_latin);
        let faces = faces_of(&fonts);
        assert!(
            faces.iter().any(|face| read(face) == Some(true)),
            "no installed face reads as covering Latin"
        );
        // These emoji faces map digits but no letters (Segoe UI Emoji maps
        // both); symbol faces map pictures
        // onto the letters.
        let named = |names: &[&str]| -> Vec<&FaceInfo> {
            faces
                .iter()
                .filter(|face| names.contains(&face.name.as_str()))
                .collect()
        };
        for (kind, names) in [
            ("emoji", &["Apple Color Emoji", "Noto Color Emoji"][..]),
            (
                "symbol",
                &["Wingdings", "Webdings", "Symbol", "OpenSymbol", "D050000L"][..],
            ),
        ] {
            let found = named(names);
            if found.is_empty() {
                eprintln!("note: no {kind} face here");
            }
            for face in found {
                assert_eq!(
                    read(face),
                    Some(false),
                    "{} reads as covering Latin",
                    face.name
                );
            }
        }
    }

    #[test]
    fn generics_fall_back() {
        use resvg::usvg::fontdb::{Database, Family, Query};
        let mut fonts = Database::new();
        fonts.load_system_fonts();
        if fonts.is_empty() {
            eprintln!("note: this system has no fonts, so the fallback test proves nothing here");
            return;
        }
        // As on a system without the defaults, and with serif on a face that
        // draws no Latin.
        let emoji = faces_of(&fonts)
            .into_iter()
            .find(|face| face.name.contains("Emoji"))
            .map_or("No Such Family".to_owned(), |face| face.name);
        fonts.set_serif_family(emoji);
        fonts.set_sans_serif_family("No Such Family");
        fonts.set_monospace_family("No Such Family");
        fallback_families(&mut fonts);
        for (family, monospaced) in [
            (Family::Serif, None),
            (Family::SansSerif, Some(false)),
            (Family::Monospace, Some(true)),
        ] {
            let id = fonts
                .query(&Query {
                    families: &[family],
                    ..Query::default()
                })
                .unwrap_or_else(|| panic!("{family:?} names no installed face"));
            assert_eq!(
                fonts.with_face_data(id, covers_latin),
                Some(true),
                "{family:?} names a face that draws no Latin"
            );
            if let Some(monospaced) = monospaced {
                let face = fonts.face(id).expect("face");
                assert_eq!(
                    face.monospaced, monospaced,
                    "{family:?} points at {}",
                    face.families[0].0
                );
            }
        }
    }

    fn side(width: u32, height: u32) -> ImageSide {
        ImageSide {
            format: Format::Png,
            width,
            height,
            bytes: 0,
            stamp: 0,
        }
    }

    /// A cell of 10x20 pixels.
    const CELL: Cell = (10, 20);

    fn both(width: u32, height: u32) -> Picture {
        Picture {
            before: Some(side(width, height)),
            after: Some(side(width, height)),
        }
    }

    #[test]
    fn natural_size() {
        // A 24x24 icon at a reported 16x32 cell takes 2x1 cells however much
        // room there is: never enlarged.
        let added = |width, height| Picture {
            before: None,
            after: Some(side(width, height)),
        };
        let icon = shape(&added(24, 24), 200, 60, (16, 32), true).expect("a shape");
        assert_eq!((icon.slots[0].width, icon.slots[0].rows), (2, 1));
        // The same icon where only the window's logical size is known, on
        // macOS: the device cell is twice it, so the icon is the same size.
        let unheard = (
            8 * density(false, true, true),
            16 * density(false, true, true),
        );
        let same = shape(&added(24, 24), 200, 60, unheard, true).expect("a shape");
        assert_eq!(same.slots, icon.slots);
        // A full-screen snapshot beside it fills the height it is given.
        let snapshot = shape(&added(1170, 2532), 200, 60, (16, 32), true).expect("a shape");
        assert_eq!(snapshot.rows, 60);
        assert!(snapshot.slots[0].width > 10 * icon.slots[0].width);
    }

    #[test]
    fn wide_short_fits() {
        // A deleted 1070x198 screenshot in half a laptop screen, 104 columns
        // at a 16x32 cell: drawn across the width rather than hidden.
        let deleted = Picture {
            before: Some(side(1070, 198)),
            after: None,
        };
        let half = shape(&deleted, 104, 40, (16, 32), true).expect("a picture");
        assert_eq!(half.kind, Kind::Deleted);
        let slot = half.slots[0];
        assert_eq!((slot.x, slot.width), (1, 67), "{slot:?}");
        // Narrower than its own size: scaled down to the width there is.
        let narrow = shape(&deleted, 40, 40, (16, 32), true).expect("a picture");
        assert_eq!(narrow.slots[0].width, 39);
        assert_eq!(narrow.slots[0].rows, 4);
    }

    #[test]
    fn small_unscaled_drawn() {
        // Scaled down under 8 columns: too small to read. At its own size
        // under 8 columns: drawn.
        let added = |width, height| Picture {
            before: None,
            after: Some(side(width, height)),
        };
        assert_eq!(shape(&added(2000, 2000), 40, 3, CELL, true), None);
        assert!(shape(&added(24, 24), 40, 3, CELL, true).is_some());
    }

    #[test]
    fn retina_density() {
        assert_eq!(
            density(true, true, true),
            1,
            "a reported cell is device pixels"
        );
        assert_eq!(
            density(false, true, true),
            2,
            "macOS's window size is in points"
        );
        assert_eq!(
            density(false, false, true),
            1,
            "a guessed cell is not doubled"
        );
        assert_eq!(density(false, true, false), 1);
        assert_eq!(density(true, true, false), 1);
    }

    #[test]
    fn three_panels() {
        let shape = shape(&both(1242, 2688), 76, 19, CELL, true).expect("a shape");
        assert_eq!(shape.kind, Kind::Three);
        assert_eq!(shape.slots.len(), 3);
        let first = shape.slots[0];
        assert_eq!(
            shape.slots[1].x,
            first.width + GAP,
            "panels are not two columns apart"
        );
        assert!(first.width >= MIN_WIDTH);
    }

    #[test]
    fn mask_alone_narrow() {
        // A third is under 8 columns, so the mask takes the width.
        let shape = shape(&both(2000, 800), 26, 19, CELL, true).expect("a shape");
        assert_eq!(shape.kind, Kind::Mask);
        assert_eq!(shape.slots.len(), 1);
    }

    #[test]
    fn no_picture_short() {
        assert_eq!(shape(&both(1242, 2688), 76, 5, CELL, true), None);
    }

    #[test]
    fn no_picture_below_truecolour() {
        assert_eq!(shape(&both(1242, 2688), 120, 40, CELL, false), None);
    }

    #[test]
    fn added_and_deleted_one_panel() {
        let added = Picture {
            before: None,
            after: Some(side(1242, 2688)),
        };
        let shape_added = shape(&added, 76, 19, CELL, true).expect("a shape");
        assert_eq!(
            (shape_added.kind, shape_added.slots.len()),
            (Kind::Added, 1)
        );
        assert_eq!(
            shape_added.slots[0].x, 1,
            "the bar does not have the first column"
        );
        let three = shape(&both(1242, 2688), 76, 19, CELL, true).expect("a shape");
        assert!(
            shape_added.slots[0].width >= three.slots[0].width,
            "an added picture has less room than one of three"
        );
        let deleted = Picture {
            before: Some(side(1242, 2688)),
            after: None,
        };
        assert_eq!(
            shape(&deleted, 76, 19, CELL, true).map(|shape| shape.kind),
            Some(Kind::Deleted)
        );
    }

    #[test]
    fn resized_pair() {
        let picture = Picture {
            before: Some(side(1170, 2532)),
            after: Some(side(1179, 2556)),
        };
        assert_eq!(
            shape(&picture, 76, 19, CELL, true).map(|shape| shape.kind),
            Some(Kind::Pair)
        );
    }

    #[test]
    fn one_pixel_lights() {
        let old = RgbaImage::from_pixel(1000, 1000, image::Rgba([255, 255, 255, 255]));
        let mut new = old.clone();
        new.put_pixel(503, 497, image::Rgba([0, 0, 0, 255]));
        let mask = changed(&old, &new);
        let hit = shrink_mask(&mask, new.dimensions(), (20, 20));
        assert_eq!(
            hit.iter().filter(|hit| **hit).count(),
            1,
            "one changed pixel lit no cell, or more than one"
        );
    }

    #[test]
    fn every_change_counts() {
        let old = RgbaImage::from_pixel(3, 1, image::Rgba([100, 100, 100, 255]));
        let mut new = old.clone();
        new.put_pixel(0, 0, image::Rgba([101, 100, 100, 255]));
        new.put_pixel(1, 0, image::Rgba([100, 100, 100, 0]));
        assert_eq!(
            changed(&old, &new),
            [true, true, false],
            "a one-step shade or an alpha-only change went uncounted"
        );
    }

    #[test]
    fn invisible_pixels_equal() {
        let old = RgbaImage::from_pixel(1, 1, image::Rgba([10, 20, 30, 0]));
        let new = RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 0]));
        assert_eq!(
            changed(&old, &new),
            [false],
            "a re-encoded transparent pixel counted"
        );
    }

    #[test]
    fn mask_ink_defaults() {
        let changed = |theme: &crate::Theme| Inks::of(theme, None, false).changed;
        let colours = crate::terminal::Colours {
            background: (0x10, 0x10, 0x10),
            foreground: None,
            ansi: [Some((0xaa, 0x33, 0x33)); 16],
        };
        // Pinned by value, so a fallback that moved shows here.
        for (name, theme, today) in [
            ("ansi", crate::Theme::ansi(), (0xf8, 0x51, 0x49)),
            ("dark", crate::Theme::dark(), (0xf8, 0x51, 0x49)),
            ("light", crate::Theme::light(), (0xcf, 0x22, 0x2e)),
            ("system", crate::Theme::system(None), (0xf8, 0x51, 0x49)),
            (
                "system answered",
                crate::Theme::system(Some(&colours)),
                (0xf8, 0x51, 0x49),
            ),
        ] {
            assert_eq!(changed(&theme), today, "{name}'s mask changed colour");
            for depth in [
                crate::colour::Depth::Ansi256,
                crate::colour::Depth::Ansi16,
                crate::colour::Depth::None,
            ] {
                assert_eq!(
                    changed(&theme.resolve(depth)),
                    (0xf8, 0x51, 0x49),
                    "{name}'s mask changed colour at {depth:?}"
                );
            }
        }
    }

    #[test]
    fn mask_ink_key() {
        let changed = |source: &str| {
            let theme = crate::theme::parse(source).expect("theme parses");
            (Inks::of(&theme, None, false).changed, theme.removed_bar)
        };
        let dark = crate::Theme::dark().removed_bar;
        assert_eq!(
            changed("base = dark\npicture_changed = on #00ff00"),
            ((0x00, 0xff, 0x00), dark),
            "picture_changed did not move the mask alone"
        );
        assert_eq!(
            changed("base = dark\nremoved_bar = on #123456").0,
            (0x12, 0x34, 0x56),
            "an unset picture_changed did not follow the theme's removed_bar"
        );
        assert_eq!(
            changed("base = dark\nremoved_bar = on #123456\npicture_changed = on red").0,
            (0x12, 0x34, 0x56),
            "a named picture_changed hid the theme's removed_bar"
        );
        assert_eq!(
            changed("base = dark\npicture_changed = #00ff00").0,
            (0x00, 0xff, 0x00),
            "a foreground picture_changed was ignored"
        );
        let resolved = crate::theme::parse("base = dark\npicture_changed = on #00ff00")
            .expect("theme parses")
            .resolve(crate::colour::Depth::Ansi256);
        assert_eq!(
            Inks::of(&resolved, None, false).changed,
            (0x00, 0xff, 0x00),
            "picture_changed was dropped below truecolour"
        );
        let foreground = crate::theme::parse("base = dark\npicture_changed = #00ff00")
            .expect("theme parses")
            .resolve(crate::colour::Depth::None);
        assert_eq!(
            Inks::of(&foreground, None, false).changed,
            (0x00, 0xff, 0x00),
            "a foreground picture_changed was dropped without colour"
        );
    }

    #[test]
    fn mask_keeps_polarity() {
        let light = Inks {
            canvas: (255, 255, 255),
            changed: (0xcf, 0x22, 0x2e),
        };
        let image = RgbImage::from_fn(2, 1, |x, _| {
            if x == 0 {
                Rgb([255, 255, 255])
            } else {
                Rgb([0, 0, 0])
            }
        });
        let mask = painted(image, None, Paint::Mask, light);
        let (white, black) = (mask.get_pixel(0, 0).0[0], mask.get_pixel(1, 0).0[0]);
        assert!(
            white > black,
            "on a light pane the mask drew white as {white} and black as {black}"
        );
    }

    #[test]
    fn dim_and_mask_paints() {
        let inks = Inks {
            canvas: (0x0d, 0x11, 0x17),
            changed: (0xf8, 0x51, 0x49),
        };
        let image = RgbImage::from_pixel(2, 1, Rgb([200, 200, 200]));
        let dim = painted(image.clone(), None, Paint::Dim, inks);
        assert!(
            dim.get_pixel(0, 0).0.iter().all(|c| *c < 200),
            "a deleted picture was not dimmed toward the pane"
        );
        let hits = Hits {
            cells: vec![true, false],
            width: 2,
            height: 1,
        };
        let mask = painted(image, Some(&hits), Paint::Mask, inks);
        assert_eq!(
            mask.get_pixel(0, 0).0,
            [0xf8, 0x51, 0x49],
            "a changed pixel is not in the changed ink"
        );
        let quiet = mask.get_pixel(1, 0).0;
        assert!(
            quiet
                .iter()
                .zip([0x0d, 0x11, 0x17])
                .all(|(c, pane)| c.abs_diff(pane) <= 38),
            "an unchanged pixel of the mask is {quiet:?}, not near the pane"
        );
    }

    #[test]
    fn inflate_gate() {
        for (pairs, deflate) in [
            (
                &[
                    ("TERM_PROGRAM", "ghostty"),
                    ("TERM_PROGRAM_VERSION", "1.3.1"),
                ][..],
                false,
            ),
            (
                &[
                    ("TERM_PROGRAM", "ghostty"),
                    ("TERM_PROGRAM_VERSION", "1.3.0"),
                ][..],
                false,
            ),
            (
                &[
                    ("TERM_PROGRAM", "ghostty"),
                    ("TERM_PROGRAM_VERSION", "1.4.0"),
                ][..],
                true,
            ),
            (&[("TERM_PROGRAM", "ghostty")][..], false),
            (
                &[
                    ("TERM_PROGRAM", "WezTerm"),
                    ("TERM_PROGRAM_VERSION", "1.3.1"),
                ][..],
                true,
            ),
            (
                &[("TERM_PROGRAM", "tmux"), ("TERM_PROGRAM_VERSION", "3.5a")][..],
                true,
            ),
            (&[][..], true),
        ] {
            assert_eq!(
                inflates_safely(&env(pairs)),
                deflate,
                "{pairs:?} is sent o=z: {}",
                !deflate
            );
        }
    }

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let pairs: Vec<(String, String)> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |key| pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
    }

    /// The override then the answer, composed as `run` composes them.
    fn chosen(
        answer: Answer,
        lookup: impl Fn(&str) -> Option<String>,
    ) -> Result<ProtocolType, PicturesError> {
        Ok(forced(&lookup)?.unwrap_or_else(|| detected(answer, &lookup)))
    }

    const KNOWN: Answer = Answer {
        kitty: false,
        sixel: false,
        cell: true,
        heard: false,
    };

    #[test]
    fn override_wins() {
        let answer = Answer {
            kitty: true,
            ..KNOWN
        };
        for (value, want) in [
            (" Sixel ", ProtocolType::Sixel),
            ("halfblocks", ProtocolType::Halfblocks),
            ("iterm2", ProtocolType::Iterm2),
            ("KITTY", ProtocolType::Kitty),
        ] {
            assert_eq!(
                chosen(answer, env(&[(PICTURES_VAR, value)])),
                Ok(want),
                "{PICTURES_VAR}={value:?}"
            );
        }
        assert_eq!(
            chosen(answer, env(&[(PICTURES_VAR, "auto")])),
            Ok(ProtocolType::Kitty),
            "auto did not fall through to the answer"
        );
        assert_eq!(
            chosen(answer, env(&[(PICTURES_VAR, "  ")])),
            Ok(ProtocolType::Kitty),
            "a blank override was not taken as unset"
        );
    }

    #[test]
    fn override_refused() {
        assert_eq!(
            chosen(KNOWN, env(&[(PICTURES_VAR, "png")])),
            Err(PicturesError {
                value: "png".to_owned()
            })
        );
    }

    #[test]
    fn answer_wins() {
        let wezterm = env(&[("TERM_PROGRAM", "WezTerm")]);
        let kitty = Answer {
            kitty: true,
            sixel: true,
            cell: true,
            heard: true,
        };
        assert_eq!(chosen(kitty, &wezterm), Ok(ProtocolType::Kitty));
        let sixel = Answer {
            sixel: true,
            ..KNOWN
        };
        assert_eq!(chosen(sixel, &wezterm), Ok(ProtocolType::Sixel));
    }

    #[test]
    fn env_table() {
        for (pairs, want) in [
            (&[("TERM_PROGRAM", "WezTerm")][..], ProtocolType::Iterm2),
            (&[("TERM_PROGRAM", "iTerm.app")], ProtocolType::Iterm2),
            (&[("LC_TERMINAL", "iTerm2")], ProtocolType::Iterm2),
            (&[("TERM_PROGRAM", "ghostty")], ProtocolType::Kitty),
            (&[("TERM", "xterm-kitty")], ProtocolType::Kitty),
            (&[("TERM", "foot")], ProtocolType::Sixel),
            (&[("WT_SESSION", "abc")], ProtocolType::Sixel),
            (
                &[("TERM_PROGRAM", "WarpTerminal")],
                ProtocolType::Halfblocks,
            ),
            (&[("TERM_PROGRAM", "vscode")], ProtocolType::Halfblocks),
            (
                &[("TERM_PROGRAM", "Apple_Terminal")],
                ProtocolType::Halfblocks,
            ),
            (&[("TERM", "alacritty")], ProtocolType::Halfblocks),
            (
                &[("TERM", "screen-256color"), ("KITTY_WINDOW_ID", "1")],
                ProtocolType::Halfblocks,
            ),
        ] {
            assert_eq!(chosen(KNOWN, env(pairs)), Ok(want), "{pairs:?}");
        }
    }

    #[test]
    fn answer_denies_table() {
        let heard = Answer {
            heard: true,
            ..KNOWN
        };
        assert_eq!(
            chosen(heard, env(&[("WT_SESSION", "abc")])),
            Ok(ProtocolType::Halfblocks),
            "the table drew Sixel for a terminal that answered without it"
        );
        assert_eq!(
            chosen(heard, env(&[("TERM_PROGRAM", "WezTerm")])),
            Ok(ProtocolType::Iterm2),
            "an answer hid iTerm2 images, which no terminal reports"
        );
        assert_eq!(
            chosen(
                KNOWN,
                env(&[("WT_SESSION", "abc"), ("TERM_PROGRAM", "vscode")])
            ),
            Ok(ProtocolType::Halfblocks),
            "an inherited WT_SESSION drew Sixel in VS Code"
        );
    }

    #[test]
    fn tmux_outer_hint() {
        let stale_kitty = env(&[("TERM", "tmux-256color"), ("KITTY_WINDOW_ID", "3")]);
        assert_eq!(
            chosen(KNOWN, stale_kitty),
            Ok(ProtocolType::Halfblocks),
            "a kitty variable inside tmux was believed"
        );
        let iterm = env(&[("TERM_PROGRAM", "tmux"), ("ITERM_SESSION_ID", "w0")]);
        assert_eq!(chosen(KNOWN, iterm), Ok(ProtocolType::Iterm2));
    }

    #[test]
    fn unknown_cell_halfblocks() {
        let unknown = Answer {
            cell: false,
            ..KNOWN
        };
        assert_eq!(
            chosen(unknown, env(&[("TERM_PROGRAM", "WezTerm")])),
            Ok(ProtocolType::Halfblocks),
            "a protocol was picked with no cell size to fit it to"
        );
    }

    #[test]
    fn protocol_any_depth() {
        assert!(drawn(true, ProtocolType::Halfblocks));
        assert!(!drawn(false, ProtocolType::Halfblocks));
        for protocol in [
            ProtocolType::Kitty,
            ProtocolType::Sixel,
            ProtocolType::Iterm2,
        ] {
            assert!(
                drawn(false, protocol),
                "{protocol:?} was not drawn below truecolour"
            );
        }
    }

    #[test]
    fn protocol_pixels() {
        let mut picker = Picker::halfblocks();
        let slot = Slot {
            x: 0,
            width: 10,
            rows: 6,
        };
        assert_eq!(pixels_of(slot, (100, 200), &picker), (10, 12));
        picker.set_protocol_type(ProtocolType::Kitty);
        // 100x120 pixels of room at 10x20 cells; a 1:2 image is fitted by height.
        assert_eq!(pixels_of(slot, (100, 200), &picker), (60, 120));
        let tall = Slot { rows: 20, ..slot };
        assert_eq!(
            pixels_of(tall, (100, 300), &picker),
            (100, 300),
            "a width-bound panel was cut to its width in height"
        );
        assert_eq!(
            pixels_of(slot, (4, 4), &picker),
            (100, 100),
            "a small image was not fitted up to its slot"
        );
    }

    #[test]
    fn hits_span_cells() {
        let hits = Hits {
            cells: vec![false, true, false, false],
            width: 2,
            height: 2,
        };
        let (width, height) = (20u32, 40u32);
        let lit: Vec<(u32, u32)> = (0..width * height)
            .filter(|i| hits.at(*i as usize, (width, height)))
            .map(|i| (i % width, i / width))
            .collect();
        assert_eq!(lit.len(), 200, "one changed cell lit {} pixels", lit.len());
        assert!(
            lit.iter().all(|(x, y)| *x >= 10 && *y < 20),
            "a lit pixel is outside its cell"
        );
    }

    #[test]
    fn suffix_words() {
        let built = |verdict, profiles_differ| Built {
            panels: Vec::new(),
            verdict,
            profiles_differ,
            kitty: Vec::new(),
            stored: 0,
            page_note: None,
            sizes: Vec::new(),
            bar: None,
        };
        assert_eq!(
            built(
                Verdict::Changed {
                    pixels: 1409,
                    total: 3_338_496
                },
                false
            )
            .suffix()
            .as_deref(),
            Some("1409 px changed (0.04%)")
        );
        assert_eq!(
            built(Verdict::Unchanged, false).suffix().as_deref(),
            Some("pixels unchanged")
        );
        assert_eq!(
            built(Verdict::Unchanged, true).suffix().as_deref(),
            Some("colour profile changed")
        );
        assert_eq!(built(Verdict::Uncompared, false).suffix(), None);
    }
}
