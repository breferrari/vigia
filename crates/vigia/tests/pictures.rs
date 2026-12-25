//! A changed image draws pictures under its size line. Spec §11.1.

#[path = "../../vigia-core/tests/support/mod.rs"]
mod support;

use std::assert_matches;
use std::io::Cursor;
use std::time::{Duration, Instant};

use image::{ImageEncoder, ImageFormat, Rgba, RgbaImage};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui_image::picker::{Picker, ProtocolType};
use support::{Scratch, animated_gif, claimed_png, png};
use vigia::kitty::PLACEHOLDER;
use vigia::pictures::{Inks, Kind, Pictures};
use vigia::{Action, App, Glyphs, Pointing, Position, Row, Theme, View, body_layout, render};
use vigia_core::{Frame, Highlighter, History, Standing};

/// The dark palette's pane and its removed bar.
const INKS: Inks = Inks {
    canvas: (0x0d, 0x11, 0x17),
    changed: (0xf8, 0x51, 0x49),
};

/// What a reader's pane holds: the app, the built pictures, and its size.
struct Pane {
    app: App,
    pictures: Pictures,
    highlighter: Highlighter,
    history: History,
    width: u16,
    height: u16,
    /// The Kitty transmits handed out since [`Pane::sent`] last took them.
    sent: String,
}

impl Pane {
    fn new(width: u16, height: u16) -> Self {
        Self::drawn_by(width, height, ProtocolType::Halfblocks)
    }

    /// A pane whose pictures are encoded for `protocol` at a 10x20 cell.
    fn drawn_by(width: u16, height: u16, protocol: ProtocolType) -> Self {
        let mut app = App::new();
        app.draw_pictures(true);
        let mut picker = Picker::halfblocks();
        picker.set_protocol_type(protocol);
        Self {
            app,
            pictures: Pictures::new(INKS, picker, Box::new(|| {})),
            highlighter: Highlighter::eager(),
            history: History::new(),
            width,
            height,
            sent: String::new(),
        }
    }

    fn chrome(&self) -> vigia::Chrome {
        self.app.chrome(
            "fixture",
            None,
            vigia::Stood {
                standing: &Standing::Current,
                now: 0,
            },
            Pointing::default(),
            Default::default(),
            "",
        )
    }

    fn body(&self, frame: &Frame) -> vigia::Body {
        body_layout(
            Rect::new(0, 0, self.width, self.height),
            &self.chrome(),
            frame.files().len(),
            vigia::list_rows_wanted(frame.files()),
        )
    }

    /// One frame: the view, with the pictures attached as the shell attaches them.
    fn view(&mut self, frame: &mut Frame) -> View {
        let mut view = self.unsent(frame);
        // What the shell's writer does with an upload, at once: write it whole.
        let uploads = self.pictures.written_at_once();
        if !uploads.is_empty() {
            for upload in uploads {
                self.sent.push_str(&upload.data);
            }
            self.pictures.attach(&mut view.rows, &view.near, frame);
        }
        view
    }

    /// [`Pane::view`] with no upload written.
    fn unsent(&mut self, frame: &mut Frame) -> View {
        let body = self.body(frame);
        let mut view = self
            .app
            .view(frame, &mut self.highlighter, &self.history, body)
            .expect("view");
        self.pictures.attach(&mut view.rows, &view.near, frame);
        view
    }

    /// The Kitty transmits handed out since the last call.
    fn sent(&mut self) -> String {
        std::mem::take(&mut self.sent)
    }

    /// Wait for every picture asked for, with no frame drawn.
    fn build_all(&mut self) {
        let limit = support::ceiling(Duration::from_secs(60));
        assert!(self.pictures.settle(limit), "the pictures were not built");
    }

    /// A frame after every queued picture is built.
    fn settled(&mut self, frame: &mut Frame) -> View {
        self.view(frame);
        self.build_all();
        self.view(frame)
    }

    fn scroll(&mut self, frame: &mut Frame, rows: isize) {
        let height = self.body(frame).diff;
        self.app
            .apply(Action::Scroll(rows), frame, height)
            .expect("scroll");
    }

    fn draw(&self, view: &View) -> TestBackend {
        self.draw_with(view, &self.chrome())
    }

    fn draw_with(&self, view: &View, chrome: &vigia::Chrome) -> TestBackend {
        let mut terminal =
            Terminal::new(TestBackend::new(self.width, self.height)).expect("terminal");
        terminal
            .draw(|f| {
                let area = f.area();
                render(
                    f.buffer_mut(),
                    area,
                    view,
                    &Theme::dark(),
                    Glyphs::default(),
                    chrome,
                );
            })
            .expect("draw");
        terminal.backend().clone()
    }
}

/// Each picture row on screen as `(part, built)`.
fn picture_rows(view: &View) -> Vec<(u16, bool)> {
    view.rows
        .iter()
        .filter_map(|row| match row {
            Row::Picture { part, ready, .. } => Some((*part, ready.is_some())),
            _ => None,
        })
        .collect()
}

/// The size line and what its pictures came to.
fn sized(view: &View) -> Option<(String, Option<String>, Kind, usize)> {
    view.rows.iter().find_map(|row| match row {
        Row::Sized {
            line, key, ready, ..
        } => Some((
            line.clone(),
            ready.as_ref().and_then(|ready| ready.0.suffix()),
            key.shape.kind,
            ready.as_ref().map_or(0, |ready| ready.0.panels.len()),
        )),
        _ => None,
    })
}

fn encode(image: &RgbaImage, format: ImageFormat) -> Vec<u8> {
    support::encode_image(image, format)
}

/// A screen-like picture: bands of colour and a box in the middle.
fn screen_like(width: u32, height: u32, accent: [u8; 3]) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, y| {
        let band = (y * 6 / height) as u8;
        if (width / 4..width * 3 / 4).contains(&x) && (height / 3..height / 2).contains(&y) {
            Rgba([accent[0], accent[1], accent[2], 255])
        } else {
            Rgba([200 - band * 20, 210 - band * 10, 220, 255])
        }
    })
}

/// A repository with `path` committed as `old` and rewritten as `new`.
fn changed(name: &str, path: &str, old: &[u8], new: &[u8]) -> Scratch {
    let scratch = Scratch::new(name);
    scratch.write(path, old);
    scratch.commit_all("baseline");
    scratch.write(path, new);
    scratch
}

#[test]
fn three_panels_drawn() {
    let scratch = changed(
        "pictures-three",
        "screen.png",
        &encode(&screen_like(120, 260, [40, 90, 200]), ImageFormat::Png),
        &encode(&screen_like(120, 260, [200, 90, 40]), ImageFormat::Png),
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut pane = Pane::new(100, 30);

    let first = pane.view(&mut frame);
    let reserved = picture_rows(&first);
    assert!(!reserved.is_empty(), "no rows were held for the pictures");
    assert!(
        reserved.iter().all(|(_, built)| !built),
        "a picture was ready before anything built it"
    );

    let view = pane.settled(&mut frame);
    assert_eq!(
        picture_rows(&view).len(),
        reserved.len(),
        "the layout moved when the picture arrived"
    );
    assert!(picture_rows(&view).iter().all(|(_, built)| *built));
    let (line, found, kind, panels) = sized(&view).expect("a size line");
    assert!(line.starts_with("PNG 120×260"), "the line reads {line:?}");
    assert_eq!((kind, panels), (Kind::Three, 3));
    assert!(
        found.is_some_and(
            |found| found.ends_with("px changed (6.73%)") || found.contains("px changed")
        ),
        "the line does not say how many pixels changed"
    );
    // Drawn as half-blocks under the line.
    let drawn = pane.draw(&view);
    let halves = drawn
        .buffer()
        .content()
        .iter()
        .filter(|cell| matches!(cell.symbol(), "▀" | "▄"))
        .count();
    assert!(halves > 100, "{halves} half-block cells were drawn");
}

#[test]
fn no_pictures_below_truecolour() {
    let scratch = changed(
        "pictures-no-truecolour",
        "screen.png",
        &png(120, 260, 1),
        &png(120, 260, 2),
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut pane = Pane::new(100, 30);
    pane.app.draw_pictures(false);

    let view = pane.view(&mut frame);
    assert!(
        picture_rows(&view).is_empty(),
        "pictures drew below truecolour"
    );
    assert!(
        view.rows
            .iter()
            .any(|row| matches!(row, Row::Reason(line) if line.starts_with("PNG"))),
        "the size line is gone"
    );
}

#[test]
fn no_pictures_short() {
    let scratch = changed(
        "pictures-short",
        "screen.png",
        &png(120, 260, 1),
        &png(120, 260, 2),
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut pane = Pane::new(100, 9);

    let view = pane.view(&mut frame);
    assert!(
        picture_rows(&view).is_empty(),
        "pictures drew on a 9-row pane"
    );
}

#[test]
fn pixels_unchanged_line() {
    let image = screen_like(64, 64, [40, 90, 200]);
    let fast = {
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new_with_quality(
            &mut bytes,
            image::codecs::png::CompressionType::Fast,
            image::codecs::png::FilterType::NoFilter,
        )
        .write_image(image.as_raw(), 64, 64, image::ExtendedColorType::Rgba8)
        .expect("encode");
        bytes
    };
    let best = {
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new_with_quality(
            &mut bytes,
            image::codecs::png::CompressionType::Best,
            image::codecs::png::FilterType::Paeth,
        )
        .write_image(image.as_raw(), 64, 64, image::ExtendedColorType::Rgba8)
        .expect("encode");
        bytes
    };
    assert_ne!(fast, best, "the fixture's two encodings are the same bytes");
    let scratch = changed("pictures-unchanged", "icon.png", &fast, &best);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut pane = Pane::new(100, 30);

    let view = pane.settled(&mut frame);
    assert_eq!(
        sized(&view).and_then(|(_, found, _, _)| found).as_deref(),
        Some("pixels unchanged")
    );
}

#[test]
fn changed_count_line() {
    let old = screen_like(100, 100, [40, 90, 200]);
    let mut new = old.clone();
    new.put_pixel(50, 10, Rgba([0, 0, 0, 255]));
    let scratch = changed(
        "pictures-count",
        "icon.png",
        &encode(&old, ImageFormat::Png),
        &encode(&new, ImageFormat::Png),
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut pane = Pane::new(100, 30);

    let view = pane.settled(&mut frame);
    assert_eq!(
        sized(&view).and_then(|(_, found, _, _)| found).as_deref(),
        Some("1 px changed (0.01%)")
    );
}

/// The first frame only, and nothing scheduled after it.
#[test]
fn gif_first_frame() {
    let first = screen_like(40, 40, [40, 90, 200]);
    let gif = |second: &RgbaImage| animated_gif(&[first.clone(), second.clone()]);
    let scratch = changed(
        "pictures-gif",
        "spinner.gif",
        &gif(&screen_like(40, 40, [10, 10, 10])),
        &gif(&screen_like(40, 40, [250, 250, 250])),
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut pane = Pane::new(100, 30);

    let view = pane.settled(&mut frame);
    assert_eq!(
        sized(&view).and_then(|(_, found, _, _)| found).as_deref(),
        Some("pixels unchanged"),
        "a frame past the first was compared"
    );
    // The built picture itself, not the process-wide decode count, which tests
    // running beside this one move.
    let ready = |view: &View| {
        view.rows.iter().find_map(|row| match row {
            Row::Sized { ready, .. } => ready.clone(),
            _ => None,
        })
    };
    let built = ready(&view).expect("a built picture");
    for _ in 0..5 {
        let again = pane.view(&mut frame);
        assert_eq!(
            ready(&again),
            Some(built.clone()),
            "a settled pane built again"
        );
    }
}

#[test]
fn added_and_deleted_bars() {
    let scratch = Scratch::new("pictures-bars");
    scratch.write("gone.png", png(120, 260, 1));
    scratch.commit_all("baseline");
    scratch.remove("gone.png");
    scratch.write("new.png", png(120, 260, 2));
    scratch.git(&["add", "-N", "new.png"]);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut pane = Pane::new(100, 60);

    let view = pane.settled(&mut frame);
    let kinds: Vec<Kind> = view
        .rows
        .iter()
        .filter_map(|row| match row {
            Row::Sized { key, .. } => Some(key.shape.kind),
            _ => None,
        })
        .collect();
    assert!(
        kinds.contains(&Kind::Added) && kinds.contains(&Kind::Deleted),
        "{kinds:?}"
    );
    let drawn = pane.draw(&view);
    let theme = Theme::dark();
    let bars: Vec<_> = drawn
        .buffer()
        .content()
        .iter()
        .filter_map(|cell| {
            (cell.bg == theme.added_bar.bg.expect("a bar"))
                .then_some("added")
                .or((cell.bg == theme.removed_bar.bg.expect("a bar")).then_some("removed"))
        })
        .collect();
    assert!(
        bars.contains(&"added") && bars.contains(&"removed"),
        "the bars were not drawn"
    );
}

/// An image drawn last in a long diff can be scrolled to whole.
#[test]
fn picture_at_end_reachable() {
    let scratch = Scratch::new("pictures-end");
    scratch.write("a.txt", support::numbered_lines(80));
    scratch.write("z.png", png(120, 260, 1));
    scratch.commit_all("baseline");
    scratch.write("a.txt", support::numbered_lines(160));
    scratch.write("z.png", png(120, 260, 2));
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut pane = Pane::new(100, 30);
    for _ in 0..40 {
        pane.scroll(&mut frame, 10);
        pane.view(&mut frame);
    }

    let view = pane.view(&mut frame);
    let rows = picture_rows(&view);
    let held = view
        .rows
        .iter()
        .find_map(|row| match row {
            Row::Picture { key, .. } => Some(key.shape.rows),
            _ => None,
        })
        .expect("the picture is on screen at the end");
    assert_eq!(
        rows.last().map(|(part, _)| *part),
        Some(held - 1),
        "the picture's last row cannot be reached"
    );
}

/// A picture partly above the window draws its visible rows, as they are in
/// the whole picture.
#[test]
fn picture_partly_off() {
    let scratch = Scratch::new("pictures-partly");
    scratch.write("a.png", png(1200, 2600, 1));
    scratch.write("z.txt", support::numbered_lines(10));
    scratch.commit_all("baseline");
    scratch.write("a.png", png(1200, 2600, 2));
    scratch.write("z.txt", support::numbered_lines(13));
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut pane = Pane::new(100, 30);
    let whole = pane.settled(&mut frame);
    let whole_drawn = pane.draw(&whole);
    let first_at = whole
        .rows
        .iter()
        .position(|row| matches!(row, Row::Picture { part: 0, .. }))
        .expect("the picture is on screen");

    for _ in 0..40 {
        pane.scroll(&mut frame, 10);
        pane.view(&mut frame);
    }
    let scrolled = pane.settled(&mut frame);
    let (at, part) = scrolled
        .rows
        .iter()
        .enumerate()
        .find_map(|(at, row)| match row {
            Row::Picture { part, .. } => Some((at, *part)),
            _ => None,
        })
        .expect("part of the picture is still on screen");
    assert!(part > 0, "the window did not cut into the picture");
    let scrolled_drawn = pane.draw(&scrolled);

    // The body starts at the same row on both screens, so a row's offset in the
    // view is its offset from the body's top.
    let top = |drawn: &TestBackend, view: &View| -> u16 {
        let body = (0..drawn.buffer().area.height)
            .find(|y| {
                (0..drawn.buffer().area.width)
                    .any(|x| matches!(drawn.buffer()[(x, *y)].symbol(), "▀" | "▄"))
            })
            .expect("a drawn picture");
        let first = view
            .rows
            .iter()
            .position(|row| matches!(row, Row::Picture { .. }))
            .expect("a picture row");
        body - first as u16
    };
    let (whole_top, scrolled_top) = (top(&whole_drawn, &whole), top(&scrolled_drawn, &scrolled));
    for x in 0..pane.width {
        let want = &whole_drawn.buffer()[(x, whole_top + (first_at as u16) + part)];
        let got = &scrolled_drawn.buffer()[(x, scrolled_top + at as u16)];
        if matches!(want.symbol(), "▀" | "▄") {
            assert_eq!(
                (got.symbol(), got.fg, got.bg),
                (want.symbol(), want.fg, want.bg),
                "column {x} of the picture's row {part} is not what the whole picture draws there"
            );
        }
    }
}

/// Only the pictures on screen are kept.
#[test]
fn kept_equals_on_screen() {
    let scratch = Scratch::new("pictures-kept");
    scratch.write("a.png", png(120, 260, 1));
    scratch.write("m.txt", support::numbered_lines(120));
    scratch.write("z.png", png(120, 260, 3));
    scratch.commit_all("baseline");
    scratch.write("a.png", png(120, 260, 2));
    scratch.write("m.txt", support::numbered_lines(200));
    scratch.write("z.png", png(120, 260, 4));
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut pane = Pane::new(100, 30);

    pane.settled(&mut frame);
    assert_eq!(pane.pictures.kept(), 1, "a picture off screen was kept");
    for _ in 0..40 {
        pane.scroll(&mut frame, 10);
        pane.view(&mut frame);
    }
    let view = pane.settled(&mut frame);
    let shown: Vec<&str> = view
        .rows
        .iter()
        .filter_map(|row| match row {
            Row::Sized { key, .. } => Some(key.path.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        shown,
        ["z.png"],
        "the fixture did not scroll to the other image"
    );
    assert_eq!(
        pane.pictures.kept(),
        1,
        "the picture scrolled away was kept"
    );
}

/// A picture asked for at one size and then another is kept at the second.
#[test]
fn resize_mid_decode() {
    let scratch = changed(
        "pictures-resize",
        "screen.png",
        &png(120, 260, 1),
        &png(120, 260, 2),
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut pane = Pane::new(100, 30);
    pane.view(&mut frame);
    pane.width = 140;
    pane.height = 40;

    let view = pane.settled(&mut frame);
    assert_eq!(
        pane.pictures.kept(),
        1,
        "the picture for the old size was kept"
    );
    assert!(picture_rows(&view).iter().all(|(_, built)| *built));
}

/// A PNG whose header claims 30000 by 30000: the limits refuse its decode, and
/// the line says so.
#[test]
fn decompression_bomb_refused() {
    let bomb = claimed_png(30_000, 30_000);
    let scratch = changed("pictures-bomb", "bomb.png", &png(120, 260, 1), &bomb);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut pane = Pane::new(100, 30);

    let view = pane.settled(&mut frame);
    assert!(
        sized(&view).is_some_and(|(line, found, _, _)| line.contains("30000×30000")
            && found.as_deref() == Some("could not be decoded")),
        "{:?}",
        sized(&view)
    );
    assert!(
        picture_rows(&view).is_empty(),
        "rows of a refused picture are still held"
    );
}

/// Sixteen-bit, grey with alpha, and fully transparent pictures all build.
#[test]
fn unusual_pixels_build() {
    let deep = image::DynamicImage::ImageRgba16(image::ImageBuffer::from_pixel(
        80,
        80,
        image::Rgba([60_000u16, 2_000, 30_000, 65_535]),
    ));
    let grey = image::DynamicImage::ImageLumaA8(image::ImageBuffer::from_pixel(
        80,
        80,
        image::LumaA([120u8, 200]),
    ));
    let clear =
        image::DynamicImage::ImageRgba8(RgbaImage::from_pixel(80, 80, Rgba([255, 0, 0, 0])));
    for (name, image) in [("deep", deep), ("grey", grey), ("clear", clear)] {
        let mut bytes = Cursor::new(Vec::new());
        image
            .write_to(&mut bytes, ImageFormat::Png)
            .expect("encode");
        let scratch = changed(
            &format!("pictures-{name}"),
            "x.png",
            &png(80, 80, 9),
            &bytes.into_inner(),
        );
        let worktree = scratch.worktree();
        let mut frame = worktree.frame();
        frame.advance().expect("advance");
        let mut pane = Pane::new(100, 30);
        let view = pane.settled(&mut frame);
        assert!(
            sized(&view).is_some_and(|(_, _, _, panels)| panels > 0),
            "the {name} picture did not build"
        );
    }
}

/// The cells of a tiny known pair, colours and all.
#[test]
fn tiny_pair_cells() {
    let old = RgbaImage::from_fn(16, 32, |x, y| {
        Rgba([(x * 16) as u8, (y * 8) as u8, 128, 255])
    });
    let mut new = old.clone();
    new.put_pixel(4, 4, Rgba([0, 0, 0, 255]));
    let scratch = changed(
        "pictures-tiny",
        "tiny.png",
        &encode(&old, ImageFormat::Png),
        &encode(&new, ImageFormat::Png),
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut pane = Pane::new(100, 30);
    let view = pane.settled(&mut frame);
    let drawn = pane.draw(&view);
    let buffer = drawn.buffer();
    let cells: Vec<String> = (0..buffer.area.height)
        .filter_map(|y| {
            let row: Vec<String> = (0..buffer.area.width)
                .filter_map(|x| {
                    let cell = &buffer[(x, y)];
                    matches!(cell.symbol(), "▀" | "▄").then(|| {
                        let hex = |c: ratatui::style::Color| match c {
                            ratatui::style::Color::Rgb(r, g, b) => format!("{r:02x}{g:02x}{b:02x}"),
                            other => format!("{other:?}"),
                        };
                        format!("{}{}/{}", cell.symbol(), hex(cell.fg), hex(cell.bg))
                    })
                })
                .collect();
            (!row.is_empty()).then(|| row.join(" "))
        })
        .collect();
    insta::assert_snapshot!(cells.join("\n"));
}

/// Moving to an image lands on its heading.
#[test]
fn landing_on_heading() {
    let scratch = Scratch::new("pictures-landing");
    scratch.write("a.txt", support::numbered_lines(80));
    scratch.write("b.png", png(120, 260, 1));
    scratch.commit_all("baseline");
    scratch.write("a.txt", support::numbered_lines(160));
    scratch.write("b.png", png(120, 260, 2));
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut pane = Pane::new(100, 30);
    pane.view(&mut frame);
    let height = pane.body(&frame).diff;
    pane.app
        .apply(Action::File(1), &mut frame, height)
        .expect("next file");

    let view = pane.view(&mut frame);
    assert_eq!(
        (view.top.file, view.top.row),
        (1, 0),
        "moving to the image did not land on its heading"
    );
    assert_matches!(
        view.rows.first(), Some(Row::File(entry)) if entry.path == "b.png",
        "the image's heading is not the first row"
    );
}

/// A picture scrolled off screen before a builder reaches it is not built.
#[test]
fn worker_skips_hidden() {
    let scratch = Scratch::new("pictures-skip");
    let names: Vec<String> = (0..12).map(|n| format!("s{n}.png")).collect();
    for (n, name) in names.iter().enumerate() {
        scratch.write(name, png(120, 260, n as u8));
    }
    scratch.commit_all("baseline");
    for (n, name) in names.iter().enumerate() {
        scratch.write(name, png(120, 260, 100 + n as u8));
    }
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    // Tall enough for every picture to be queued at once.
    let mut pane = Pane::new(100, 800);
    // Each builder waits after its first picture until the screen has been cleared.
    let (release, held) = std::sync::mpsc::channel::<()>();
    let held = std::sync::Mutex::new(held);
    pane.pictures = Pictures::new(
        INKS,
        Picker::halfblocks(),
        Box::new(move || {
            let _ = held.lock().map(|held| held.recv());
        }),
    );
    let decoded = pane.pictures.decodes();
    let queued = pane.view(&mut frame);
    let shown = queued
        .rows
        .iter()
        .filter(|row| matches!(row, Row::Sized { .. }))
        .count();
    assert_eq!(
        shown,
        names.len(),
        "the fixture did not put every picture on screen"
    );
    let started = std::time::Instant::now();
    while pane.pictures.decodes() - decoded < 2 {
        assert!(
            started.elapsed() < support::ceiling(Duration::from_secs(60)),
            "the first picture was never built"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut nothing: Vec<Row> = Vec::new();
    pane.pictures.attach(&mut nothing, &[], &frame);
    drop(release);
    assert!(
        pane.pictures
            .settle(support::ceiling(Duration::from_secs(60))),
        "the builders never finished"
    );

    // Two sides each for the four builders at most.
    let decoded = pane.pictures.decodes() - decoded;
    assert!(
        (2..=8).contains(&decoded),
        "{decoded} sides of pictures nobody could see were decoded"
    );
    assert_eq!(pane.pictures.kept(), 0, "a picture off screen was kept");
}

#[test]
fn rewritten_while_building() {
    // Rewritten twice with no wait: only the last version is kept.
    let scratch = changed(
        "pictures-rewritten",
        "a.png",
        &png(600, 600, 1),
        &png(600, 600, 2),
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let mut pane = Pane::new(100, 30);
    for size in [610, 620] {
        frame.advance().expect("advance");
        pane.view(&mut frame);
        scratch.write("a.png", png(size, 600, 3));
    }
    frame.advance().expect("advance");
    let view = pane.settled(&mut frame);
    let (line, ..) = sized(&view).expect("a size line");
    assert!(line.contains("620"), "an older version was drawn: {line}");
    assert!(picture_rows(&view).iter().all(|(_, built)| *built));
    assert_eq!(pane.pictures.kept(), 1, "an older version was kept");
}

/// A settled pane drawing a modified screen image in `protocol`.
fn protocol_pane(name: &str, protocol: ProtocolType) -> (Scratch, Pane) {
    let scratch = changed(
        name,
        "screen.png",
        // Larger than the pane at either cell, so it is scaled to the room.
        &encode(&screen_like(600, 1300, [40, 90, 200]), ImageFormat::Png),
        &encode(&screen_like(600, 1300, [200, 90, 40]), ImageFormat::Png),
    );
    (scratch, Pane::drawn_by(100, 30, protocol))
}

/// Cells whose symbol contains `needle`.
fn cells_with(backend: &TestBackend, needle: &str) -> usize {
    backend
        .buffer()
        .content()
        .iter()
        .filter(|cell| cell.symbol().contains(needle))
        .count()
}

#[test]
fn kitty_placement() {
    let (scratch, mut pane) = protocol_pane("pictures-kitty", ProtocolType::Kitty);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let view = pane.settled(&mut frame);
    let (_, _, kind, panels) = sized(&view).expect("a size line");
    assert_eq!((kind, panels), (Kind::Three, 3));
    let first = pane.draw(&view);
    assert_eq!(
        kitty_ids(&pane.sent()).len(),
        3,
        "each panel's image is not sent once"
    );
    assert_eq!(cells_with(&first, "\x1b_G"), 0, "a cell carried a transmit");
    let placed = cells_with(&first, &PLACEHOLDER.to_string());
    let slots: usize = sized_slots(&view).iter().map(|(w, r)| w * r).sum();
    assert!(
        placed >= slots * 9 / 10 && placed <= slots,
        "{placed} placeholders for {slots} cells of panels"
    );
    assert_eq!(
        cells_with(&first, "\u{2580}"),
        0,
        "a Kitty pane drew half-blocks"
    );
    let next = pane.view(&mut frame);
    let again = pane.draw(&next);
    assert_eq!(pane.sent(), "", "an image already sent was sent again");
    assert_eq!(cells_with(&again, &PLACEHOLDER.to_string()), placed);
}

#[test]
fn placed_after_upload() {
    // Built but not yet in the terminal: the picture is held as one building.
    // Once its uploads are written whole, it draws.
    let (scratch, mut pane) = protocol_pane("pictures-kitty-upload", ProtocolType::Kitty);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    pane.settled(&mut frame);
    pane.pictures.refresh();
    pane.pictures.retired();
    let mut view = pane.unsent(&mut frame);
    assert!(
        pane.pictures
            .settle(support::ceiling(Duration::from_secs(60))),
        "the pictures were not built"
    );
    pane.pictures.attach(&mut view.rows, &view.near, &frame);
    assert!(
        picture_rows(&view).iter().all(|(_, built)| !built),
        "a Kitty picture drew before the terminal held it"
    );
    let (uploads, _) = pane.pictures.uploads();
    assert_eq!(uploads.len(), 3, "three uploads were not handed out");
    for upload in uploads {
        upload.ticket.written();
    }
    pane.pictures.attach(&mut view.rows, &view.near, &frame);
    assert!(
        picture_rows(&view).iter().all(|(_, built)| *built),
        "the picture did not draw once its uploads were written"
    );
    let drawn = pane.draw(&view);
    assert!(
        cells_with(&drawn, &PLACEHOLDER.to_string()) > 0 && cells_with(&drawn, "\x1b_G") == 0,
        "the placed picture's cells carried a transmit, or none was placed"
    );
}

#[test]
fn upload_stopped_away() {
    // An upload whose picture scrolls off before it is written is stopped,
    // and handed out again when the picture comes back.
    let scratch = Scratch::new("pictures-kitty-stopped");
    scratch.write("a.png", png(120, 260, 1));
    scratch.write("z.txt", support::numbered_lines(10));
    scratch.commit_all("baseline");
    scratch.write("a.png", png(120, 260, 2));
    scratch.write("z.txt", support::numbered_lines(200));
    let mut pane = Pane::drawn_by(100, 30, ProtocolType::Kitty);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    pane.unsent(&mut frame);
    assert!(
        pane.pictures
            .settle(support::ceiling(Duration::from_secs(60))),
        "the pictures were not built"
    );
    pane.unsent(&mut frame);
    let (uploads, _) = pane.pictures.uploads();
    let ids: Vec<u32> = uploads.iter().map(|upload| upload.id).collect();
    assert_eq!(ids.len(), 3, "three uploads were not handed out");

    pane.scroll(&mut frame, 150);
    pane.unsent(&mut frame);
    let (again, mut stopped) = pane.pictures.uploads();
    stopped.sort_unstable();
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    assert!(
        again.is_empty(),
        "an upload went out for a picture off screen"
    );
    assert_eq!(
        stopped, sorted,
        "the uploads of a picture that left were not stopped"
    );

    pane.scroll(&mut frame, -150);
    pane.unsent(&mut frame);
    let (back, stopped) = pane.pictures.uploads();
    assert!(stopped.is_empty(), "an upload on screen was stopped");
    assert_eq!(
        back.len(),
        3,
        "the picture that came back was not sent again"
    );
}

/// Two changed pictures, `a.png` above `b.png`, and a Kitty pane for them.
fn two_pictures(name: &str) -> (Scratch, Pane) {
    let scratch = Scratch::new(name);
    scratch.write("a.png", png(60, 40, 1));
    scratch.write("b.png", png(60, 40, 3));
    scratch.commit_all("baseline");
    scratch.write("a.png", png(60, 40, 2));
    scratch.write("b.png", png(60, 40, 4));
    (scratch, Pane::drawn_by(100, 60, ProtocolType::Kitty))
}

/// Build what is on screen and hand out none of its uploads.
fn built_unsent(pane: &mut Pane, frame: &mut Frame) -> View {
    pane.unsent(frame);
    assert!(
        pane.pictures
            .settle(support::ceiling(Duration::from_secs(60))),
        "the pictures were not built"
    );
    pane.unsent(frame)
}

/// The Kitty ids of the picture of `path` on screen.
fn ids_of(pane: &Pane, view: &View, path: &str) -> Vec<u32> {
    view.rows
        .iter()
        .find_map(|row| match row {
            Row::Sized { key, .. } if key.path == path => pane.pictures.get(key),
            _ => None,
        })
        .map(|ready| ready.0.kitty.clone())
        .unwrap_or_default()
}

#[test]
fn screen_order() {
    // Of two pictures waiting, the one higher on the screen goes first.
    let (scratch, mut pane) = two_pictures("pictures-order");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let view = built_unsent(&mut pane, &mut frame);
    let (top, below) = (ids_of(&pane, &view, "a.png"), ids_of(&pane, &view, "b.png"));
    assert!(
        !top.is_empty() && !below.is_empty(),
        "both pictures were not on screen"
    );
    let (first, _) = pane.pictures.uploads();
    assert!(
        top.contains(&first[0].id),
        "the lower picture went first: {} not among {top:?}",
        first[0].id
    );
}

#[test]
fn scrolled_kitty_placement() {
    let scratch = Scratch::new("pictures-kitty-scrolled");
    scratch.write("a.png", png(1200, 2600, 1));
    scratch.write("z.txt", support::numbered_lines(10));
    scratch.commit_all("baseline");
    scratch.write("a.png", png(1200, 2600, 2));
    scratch.write("z.txt", support::numbered_lines(13));
    let mut pane = Pane::drawn_by(100, 30, ProtocolType::Kitty);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let whole = pane.settled(&mut frame);
    let rows = picture_rows(&whole).len();
    pane.scroll(&mut frame, 4);
    let view = pane.settled(&mut frame);
    let shown = picture_rows(&view);
    assert!(
        shown.first().is_some_and(|(part, _)| *part > 0) && shown.len() < rows,
        "the picture is not cut by the top of the pane: {shown:?}"
    );
    let drawn = pane.draw(&view);
    assert_eq!(
        kitty_ids(&pane.sent()).len(),
        3,
        "a picture cut by the top was not sent"
    );
    let placed_rows = drawn
        .buffer()
        .content()
        .chunks(usize::from(pane.width))
        .filter(|row| row.iter().any(|cell| cell.symbol().contains(PLACEHOLDER)))
        .count();
    assert_eq!(
        placed_rows,
        shown.len(),
        "placeholders on {placed_rows} rows"
    );
}

#[test]
fn sixel_placement() {
    let (scratch, mut pane) = protocol_pane("pictures-sixel", ProtocolType::Sixel);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let view = pane.settled(&mut frame);
    let drawn = pane.draw(&view);
    assert_eq!(
        cells_with(&drawn, "\x1bP"),
        3,
        "each panel is not one Sixel sequence in its first cell"
    );
    assert_eq!(
        cells_with(&drawn, "\u{2580}"),
        0,
        "a Sixel pane drew half-blocks"
    );
}

#[test]
fn iterm2_placement() {
    let (scratch, mut pane) = protocol_pane("pictures-iterm2", ProtocolType::Iterm2);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let view = pane.settled(&mut frame);
    let drawn = pane.draw(&view);
    let rows: usize = sized_slots(&view).iter().map(|(_, r)| r).sum();
    let images = cells_with(&drawn, "1337;File=");
    assert!(
        images > 0 && images <= rows,
        "{images} iTerm2 images for {rows} panel rows"
    );
}

/// Each panel's slot as `(width, rows)`.
fn sized_slots(view: &View) -> Vec<(usize, usize)> {
    view.rows
        .iter()
        .find_map(|row| match row {
            Row::Sized { key, .. } => Some(
                key.shape
                    .slots
                    .iter()
                    .map(|slot| (usize::from(slot.width), usize::from(slot.rows)))
                    .collect(),
            ),
            _ => None,
        })
        .unwrap_or_default()
}

/// The id each Kitty transmit in `sent` names, from its `i=` key.
fn kitty_ids(sent: &str) -> Vec<u32> {
    sent.split("i=")
        .skip(1)
        .filter_map(|rest| {
            let (id, after) = rest.split_once(',')?;
            after.starts_with("a=T").then(|| id.parse().ok())?
        })
        .collect()
}

#[test]
fn kitty_kept_off_screen() {
    let scratch = Scratch::new("pictures-kitty-kept");
    scratch.write("a.png", png(120, 260, 1));
    scratch.write("z.txt", support::numbered_lines(10));
    scratch.commit_all("baseline");
    scratch.write("a.png", png(120, 260, 2));
    scratch.write("z.txt", support::numbered_lines(200));
    let mut pane = Pane::drawn_by(100, 30, ProtocolType::Kitty);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    pane.settled(&mut frame);
    assert_eq!(
        kitty_ids(&pane.sent()).len(),
        3,
        "three images were not sent"
    );

    pane.scroll(&mut frame, 150);
    let away = pane.settled(&mut frame);
    assert!(
        picture_rows(&away).is_empty(),
        "the picture is still on screen"
    );
    pane.draw(&away);
    assert_eq!(
        pane.pictures.retired(),
        "",
        "an image off screen was deleted"
    );
    assert!(
        pane.pictures.uploads().1.is_empty(),
        "an image written whole was stopped when it scrolled off"
    );
    assert_eq!(
        pane.pictures.kept(),
        1,
        "the picture off screen was dropped"
    );

    pane.scroll(&mut frame, -150);
    let back = pane.settled(&mut frame);
    let drawn = pane.draw(&back);
    assert_eq!(pane.sent(), "", "a picture that came back was sent again");
    assert!(
        cells_with(&drawn, &PLACEHOLDER.to_string()) > 0,
        "the picture that came back is not placed"
    );

    // Off screen again, then the pane leaves: every image it kept goes.
    pane.scroll(&mut frame, 150);
    pane.settled(&mut frame);
    pane.pictures.retire_all();
    let deletes = pane.pictures.retired();
    assert_eq!(
        deletes.matches("a=d").count(),
        3,
        "a kept image outlived the pane: {deletes:?}"
    );
}

#[test]
fn kitty_deleted_on_leave() {
    let (scratch, mut pane) = protocol_pane("pictures-kitty-leave", ProtocolType::Kitty);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    pane.settled(&mut frame);
    let sent = kitty_ids(&pane.sent());
    assert_eq!(sent.len(), 3, "three images were not sent: {sent:?}");

    // The image is reverted, so its file leaves the diff.
    scratch.checkout("screen.png");
    frame.advance().expect("advance");
    pane.view(&mut frame);
    let deletes = pane.pictures.retired();
    for id in &sent {
        assert!(
            deletes.contains(&format!("a=d,d=I,i={id},q=2")),
            "image {id} outlived its file in the diff: {deletes:?}"
        );
    }
}

#[test]
fn kitty_deleted_on_edit() {
    let (scratch, mut pane) = protocol_pane("pictures-kitty-edit", ProtocolType::Kitty);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    pane.settled(&mut frame);
    let sent = kitty_ids(&pane.sent());
    assert_eq!(sent.len(), 3, "three images were not sent: {sent:?}");
    assert_eq!(
        pane.pictures.retired(),
        "",
        "a delete was owed while on screen"
    );

    // Edited again, so the same path shows a new picture.
    scratch.write(
        "screen.png",
        encode(&screen_like(120, 260, [90, 200, 40]), ImageFormat::Png),
    );
    frame.advance().expect("advance");
    let edited = pane.settled(&mut frame);
    pane.draw(&edited);
    let deletes = pane.pictures.retired();
    for id in &sent {
        assert!(
            deletes.contains(&format!("a=d,d=I,i={id},q=2")),
            "image {id} was not deleted: {deletes:?}"
        );
    }
    assert_eq!(pane.pictures.retired(), "", "a delete was owed twice");
}

#[test]
fn protocol_hidden_under_sheet() {
    // A Kitty image's cells are its placeholders; a Sixel image's, its escape.
    let placeholder = PLACEHOLDER.to_string();
    for (protocol, sequence) in [
        (ProtocolType::Kitty, placeholder.as_str()),
        (ProtocolType::Sixel, "\x1bP"),
    ] {
        let (scratch, mut pane) = protocol_pane(&format!("pictures-sheet-{protocol:?}"), protocol);
        let worktree = scratch.worktree();
        let mut frame = worktree.frame();
        frame.advance().expect("advance");
        let view = pane.settled(&mut frame);
        let mut chrome = pane.chrome();
        chrome.overlay = Some(vigia::Overlay::Sheet(0));
        let covered = pane.draw_with(&view, &chrome);
        assert_eq!(
            cells_with(&covered, sequence),
            0,
            "a {protocol:?} image was drawn under the sheet, which cannot hide it"
        );
        let open = pane.draw(&view);
        let drawn = cells_with(&open, sequence);
        assert!(
            if protocol == ProtocolType::Kitty {
                drawn > 3
            } else {
                drawn == 3
            },
            "the {protocol:?} images were not drawn once the sheet closed: {drawn}"
        );
    }
}

#[test]
fn built_after_pick() {
    let scratch = changed(
        "pictures-unpicked",
        "screen.png",
        &png(120, 260, 1),
        &png(120, 260, 2),
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut pane = Pane::new(100, 30);
    pane.pictures = Pictures::unpicked(INKS, Box::new(|| {}));
    let first = pane.view(&mut frame);
    assert!(
        !picture_rows(&first).is_empty(),
        "no rows were held for the pictures"
    );
    assert!(
        !pane.pictures.settle(Duration::from_millis(300)),
        "a picture was built before the picker was given"
    );
    assert_eq!(
        pane.pictures.kept(),
        0,
        "a picture was kept before the picker was given"
    );
    pane.pictures.pick(Picker::halfblocks());
    let view = pane.settled(&mut frame);
    assert!(
        picture_rows(&view).iter().all(|(_, built)| *built),
        "the held picture was not built once the picker was given"
    );
}

#[test]
fn kitty_deleted_on_quit() {
    let (scratch, mut pane) = protocol_pane("pictures-kitty-quit", ProtocolType::Kitty);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    pane.settled(&mut frame);
    let sent = kitty_ids(&pane.sent());
    assert_eq!(sent.len(), 3, "three images were not sent: {sent:?}");
    pane.pictures.retire_all();
    let deletes = pane.pictures.retired();
    for id in &sent {
        assert!(
            deletes.contains(&format!("a=d,d=I,i={id},q=2")),
            "image {id} was left in the terminal on quit: {deletes:?}"
        );
    }
}

/// A changed image above a changed text file, settled in `protocol`.
fn stacked(name: &str, protocol: ProtocolType, height: u16) -> (Scratch, Pane) {
    let scratch = Scratch::new(name);
    scratch.write(
        "a.png",
        encode(&screen_like(120, 260, [40, 90, 200]), ImageFormat::Png),
    );
    scratch.write("z.txt", support::numbered_lines(10));
    scratch.commit_all("baseline");
    scratch.write(
        "a.png",
        encode(&screen_like(120, 260, [200, 90, 40]), ImageFormat::Png),
    );
    // Long enough that the bottom clamp never reaches the picture.
    scratch.write("z.txt", support::numbered_lines(90));
    (scratch, Pane::drawn_by(100, height, protocol))
}

#[test]
fn picture_rows_step() {
    let (scratch, mut pane) = stacked("pictures-step", ProtocolType::Halfblocks, 30);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let whole = pane.settled(&mut frame);
    let rows = picture_rows(&whole).len();
    assert!(rows > 3, "the picture holds {rows} rows");
    // The heading, then the size line.
    pane.scroll(&mut frame, 1);
    for part in 0..3u16 {
        pane.scroll(&mut frame, 1);
        let view = pane.settled(&mut frame);
        assert_eq!(
            view.top.under,
            usize::from(part) + 1,
            "step {part} did not move one row into the picture"
        );
        assert_matches!(
            view.rows[0], Row::Picture { part: at, .. } if at == part,
            "step {part} did not open the screen on picture row {part}: {:?}",
            view.rows[0]
        );
    }
}

#[test]
fn picture_rows_step_back() {
    let (scratch, mut pane) = stacked("pictures-step-back", ProtocolType::Halfblocks, 30);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let whole = pane.settled(&mut frame);
    let rows = picture_rows(&whole).len();
    let height = pane.body(&frame).diff;
    pane.app
        .apply(Action::File(1), &mut frame, height)
        .expect("next file");
    pane.settled(&mut frame);
    // The image's gap, then the picture's last row.
    pane.scroll(&mut frame, -1);
    pane.settled(&mut frame);
    pane.scroll(&mut frame, -1);
    let view = pane.settled(&mut frame);
    assert_eq!(view.top.under, rows, "a step up passed over the picture");
    let last = u16::try_from(rows - 1).expect("rows");
    assert_matches!(
        view.rows[0], Row::Picture { part, .. } if part == last,
        "a step up did not open on the picture's last row: {:?}",
        view.rows[0]
    );
}

/// The pane drawn whole from the size line, and drawn again cut by the top by
/// `cut` picture rows, with the screen row the diff starts on.
fn cut_by_top(
    name: &str,
    protocol: ProtocolType,
    cut: u16,
) -> (TestBackend, TestBackend, View, u16) {
    let (scratch, mut pane) = stacked(name, protocol, 30);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    pane.settled(&mut frame);
    // The heading, then onto the size line.
    pane.scroll(&mut frame, 1);
    let whole = pane.settled(&mut frame);
    let uncut = pane.draw(&whole);
    pane.scroll(&mut frame, isize::from(u8::try_from(cut).expect("cut")) + 1);
    let view = pane.settled(&mut frame);
    assert_matches!(
        view.rows[0], Row::Picture { part, .. } if part == cut,
        "the screen does not open on picture row {cut}: {:?}",
        view.rows[0]
    );
    // The size line opens the uncut screen, so its row is the diff's first.
    let top = (0..uncut.buffer().area.height)
        .find(|&y| row_of(&uncut, y).concat().contains("PNG 120"))
        .expect("the size line is drawn");
    let cut = pane.draw(&view);
    for y in 0..top {
        assert_eq!(
            row_of(&cut, y),
            row_of(&uncut, y),
            "screen row {y}, above the diff, changed when the picture was cut by the top"
        );
    }
    (uncut, cut, view, top)
}

/// Screen row `y` of a drawing, as its cells' symbols, short of the scrollbar,
/// whose thumb moves with the scroll.
fn row_of(backend: &TestBackend, y: u16) -> Vec<String> {
    let width = backend.buffer().area.width - 2;
    (0..width)
        .map(|x| backend.buffer()[(x, y)].symbol().to_owned())
        .collect()
}

/// The screen rows whose cells hold `needle`.
fn rows_with(backend: &TestBackend, needle: &str) -> Vec<u16> {
    let area = backend.buffer().area;
    (0..area.height)
        .filter(|&y| row_of(backend, y).iter().any(|cell| cell.contains(needle)))
        .collect()
}

#[test]
fn top_cut_halfblocks() {
    let (uncut, cut, view, top) =
        cut_by_top("pictures-cut-halfblocks", ProtocolType::Halfblocks, 2);
    let shown = picture_rows(&view).len();
    // Uncut, the size line is on `top` and picture row `p` on `top + 1 + p`.
    for at in 0..shown {
        let at = u16::try_from(at).expect("rows");
        assert_eq!(
            row_of(&cut, top + at),
            row_of(&uncut, top + 1 + 2 + at),
            "screen row {at} of the cut picture is not picture row {} drawn whole",
            2 + at
        );
    }
}

#[test]
fn top_cut_kitty() {
    let (_, cut, view, top) = cut_by_top("pictures-cut-kitty", ProtocolType::Kitty, 2);
    let placed = rows_with(&cut, &PLACEHOLDER.to_string());
    let shown = picture_rows(&view).len();
    assert_eq!(
        placed,
        (top..top + u16::try_from(shown).expect("rows")).collect::<Vec<_>>(),
        "the cut picture's placeholders are not on the rows its parts hold"
    );
}

/// The raster height a Sixel sequence declares, from `"Pan;Pad;Ph;Pv`.
fn sixel_heights(backend: &TestBackend) -> Vec<u32> {
    sixel_sizes(backend)
        .into_iter()
        .map(|(_, height)| height)
        .collect()
}

#[test]
fn top_cut_sixel() {
    let cut_rows = 2u16;
    let (uncut, cut, _, top) = cut_by_top("pictures-cut-sixel", ProtocolType::Sixel, cut_rows);
    assert_eq!(
        rows_with(&cut, "\x1bP"),
        vec![top],
        "the cut picture's sequences are not on the diff's first row"
    );
    let (whole, part) = (sixel_heights(&uncut), sixel_heights(&cut));
    assert_eq!(
        (whole.len(), part.len()),
        (3, 3),
        "not one sequence per panel"
    );
    // The test picker's cell is 20 pixels tall.
    let skipped = u32::from(cut_rows) * 20;
    for (whole, part) in whole.iter().zip(&part) {
        let lost = whole - part;
        assert!(
            (skipped..=skipped + 5).contains(&lost),
            "a panel {whole}px tall drew {part}px cut by {cut_rows} rows, losing {lost}px \
             where its six-row bands allow {skipped} to {}",
            skipped + 5
        );
    }
}

#[test]
fn top_cut_iterm2() {
    let (uncut, cut, view, top) = cut_by_top("pictures-cut-iterm2", ProtocolType::Iterm2, 2);
    let shown = u16::try_from(picture_rows(&view).len()).expect("rows");
    let drawn = rows_with(&cut, "1337;File=");
    assert_eq!(
        drawn.first(),
        Some(&top),
        "the cut picture does not start on the diff's first row"
    );
    assert!(
        drawn.iter().all(|&y| y < top + shown),
        "the cut picture drew below its rows: {drawn:?}"
    );
    // Row `p` of a cut picture is the same image row `p` was drawn whole.
    for &y in &drawn {
        assert_eq!(
            row_of(&cut, y),
            row_of(&uncut, y + 1 + 2),
            "screen row {y} of the cut picture is not the row two below it drawn whole"
        );
    }
}

#[test]
fn resize_clamps_under() {
    let (scratch, mut pane) = stacked("pictures-resize", ProtocolType::Halfblocks, 40);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let tall = pane.settled(&mut frame);
    let rows = picture_rows(&tall).len();
    pane.scroll(&mut frame, isize::try_from(rows).expect("rows") + 1);
    let deep = pane.settled(&mut frame);
    assert_eq!(
        deep.top.under, rows,
        "the setup did not reach the picture's last row"
    );
    pane.height = 20;
    let short = pane.settled(&mut frame);
    let Some(Row::Picture { part, .. }) = short.rows.first() else {
        panic!(
            "the resized screen does not open on the picture: {:?}",
            short.rows.first()
        );
    };
    assert_eq!(
        short.top.under,
        usize::from(*part) + 1,
        "the offset and the row the screen opens on disagree"
    );
    assert!(
        short.top.under < rows,
        "a resize that shrank the picture kept an offset past its rows"
    );
}

#[test]
fn step_up_from_end() {
    let scratch = Scratch::new("pictures-end-step");
    scratch.write("a.txt", support::numbered_lines(10));
    scratch.write(
        "z.png",
        encode(&screen_like(120, 260, [40, 90, 200]), ImageFormat::Png),
    );
    scratch.commit_all("baseline");
    scratch.write("a.txt", support::numbered_lines(16));
    scratch.write(
        "z.png",
        encode(&screen_like(120, 260, [200, 90, 40]), ImageFormat::Png),
    );
    let mut pane = Pane::new(100, 30);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    pane.settled(&mut frame);
    pane.scroll(&mut frame, 200);
    let end = pane.settled(&mut frame);
    assert!(end.ended, "the setup did not reach the end of the diff");
    assert!(
        picture_rows(&end).len() > 3,
        "the end of the diff is not the picture"
    );
    pane.scroll(&mut frame, -1);
    let up = pane.settled(&mut frame);
    assert_eq!(
        up.rows[1], end.rows[0],
        "one step up from the end of the diff did not move the screen one row"
    );
}

#[test]
fn steps_up_past_end() {
    let scratch = Scratch::new("pictures-end-steps");
    scratch.write("a.txt", support::numbered_lines(10));
    scratch.write(
        "z.png",
        encode(&screen_like(120, 260, [40, 90, 200]), ImageFormat::Png),
    );
    scratch.commit_all("baseline");
    scratch.write("a.txt", support::numbered_lines(40));
    scratch.write(
        "z.png",
        encode(&screen_like(120, 260, [200, 90, 40]), ImageFormat::Png),
    );
    let mut pane = Pane::new(100, 26);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    pane.settled(&mut frame);
    pane.scroll(&mut frame, 500);
    let end = pane.settled(&mut frame);
    assert!(end.ended, "the setup did not reach the end of the diff");
    let rows = picture_rows(&end).len();
    let mut last = end.rows[0].clone();
    for step in 0..rows + 4 {
        pane.scroll(&mut frame, -1);
        let up = pane.settled(&mut frame);
        assert_eq!(
            up.rows[1], last,
            "step {step} up from the end of the diff did not move the screen one row"
        );
        last = up.rows[0].clone();
    }
}

/// A pane drawing one added image over 4 MB of pixels, on a terminal that
/// `heard` its cell size asked.
fn large_pane(name: &str, heard: bool) -> (Scratch, Pane) {
    let scratch = Scratch::new(name);
    scratch.write("keep.txt", "x\n");
    scratch.commit_all("baseline");
    scratch.write("screen.png", png(1400, 1800, 1));
    let mut pane = Pane::new(150, 110);
    let mut picker = Picker::halfblocks();
    picker.set_protocol_type(ProtocolType::Kitty);
    pane.pictures = Pictures::unpicked(INKS, Box::new(|| {}));
    pane.pictures.cell_reported(heard, heard);
    pane.pictures.pick(picker);
    (scratch, pane)
}

#[test]
fn large_sent_as_strips() {
    let (scratch, mut pane) = large_pane("pictures-strips", true);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let view = pane.settled(&mut frame);
    let sent = kitty_ids(&pane.sent());
    assert!(sent.len() > 1, "10 MB of pixels went as one image");
    let drawn = pane.draw(&view);
    let slots: usize = sized_slots(&view).iter().map(|(w, r)| w * r).sum();
    let placed = cells_with(&drawn, &PLACEHOLDER.to_string());
    assert!(
        placed >= slots * 9 / 10 && placed <= slots,
        "{placed} placeholders for {slots} cells"
    );
    pane.view(&mut frame);
    assert_eq!(pane.sent(), "", "a strip was sent again");
    pane.pictures.retire_all();
    let deletes = pane.pictures.retired();
    for id in &sent {
        assert!(
            deletes.contains(&format!("a=d,d=I,i={id},q=2")),
            "strip {id} was left in the terminal"
        );
    }
}

#[test]
fn strips_wait_for_all() {
    // Drawn only once the terminal holds every strip.
    let (scratch, mut pane) = large_pane("pictures-strips-part", true);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut view = built_unsent(&mut pane, &mut frame);
    let (mut uploads, _) = pane.pictures.uploads();
    let last = uploads.pop().expect("a strip");
    for upload in uploads {
        upload.ticket.written();
    }
    pane.pictures.attach(&mut view.rows, &view.near, &frame);
    assert!(
        picture_rows(&view).iter().all(|(_, built)| !built),
        "it drew with a strip missing"
    );
    last.ticket.written();
    pane.pictures.attach(&mut view.rows, &view.near, &frame);
    assert!(picture_rows(&view).iter().all(|(_, built)| *built));
}

#[test]
fn unheard_sent_whole() {
    let (scratch, mut pane) = large_pane("pictures-strips-unheard", false);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    pane.settled(&mut frame);
    assert_eq!(kitty_ids(&pane.sent()).len(), 1, "it was cut at a guess");
}

#[test]
fn zoomed_sent_whole() {
    // A cell scaled from the window can be a pixel off the terminal's own.
    let (scratch, mut pane) = large_pane("pictures-strips-zoomed", true);
    pane.pictures.window_sized(window(150, 110, 1500, 2200));
    assert!(pane.pictures.window_sized(window(150, 110, 1650, 2420)));
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    pane.settled(&mut frame);
    assert_eq!(kitty_ids(&pane.sent()).len(), 1, "it was cut at a guess");
}

#[test]
fn kitty_resent_on_refresh() {
    let (scratch, mut pane) = protocol_pane("pictures-kitty-refresh", ProtocolType::Kitty);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    pane.settled(&mut frame);
    let mut sent = kitty_ids(&pane.sent());
    assert_eq!(sent.len(), 3, "three images were not sent: {sent:?}");
    assert!(
        kitty_ids(&pane.sent()).is_empty(),
        "a second draw sent the images again"
    );
    let mut every: Vec<u32> = sent.clone();
    for press in 0..5 {
        // Twice before a paint, which owes each delete once.
        pane.pictures.refresh();
        pane.pictures.refresh();
        let deletes = pane.pictures.retired();
        for id in &sent {
            assert_eq!(
                deletes.matches(&format!("a=d,d=I,i={id},q=2")).count(),
                1,
                "press {press}: image {id} was not deleted once: {deletes:?}"
            );
        }
        pane.settled(&mut frame);
        sent = kitty_ids(&pane.sent());
        assert_eq!(
            sent.len(),
            3,
            "press {press}: three images were not sent again"
        );
        assert!(
            sent.iter().all(|id| !every.contains(id)),
            "press {press}: an id was sent twice: {sent:?} after {every:?}"
        );
        every.extend(&sent);
        assert_eq!(pane.pictures.kept(), 1, "press {press}: pictures piled up");
    }
}

#[test]
fn other_protocols_redrawn() {
    for (protocol, sequence) in [
        (ProtocolType::Sixel, "\x1bP"),
        (ProtocolType::Iterm2, "1337;File="),
    ] {
        let (scratch, mut pane) =
            protocol_pane(&format!("pictures-refresh-{protocol:?}"), protocol);
        let worktree = scratch.worktree();
        let mut frame = worktree.frame();
        frame.advance().expect("advance");
        let view = pane.settled(&mut frame);
        pane.pictures.refresh();
        assert_eq!(
            pane.pictures.retired(),
            "",
            "{protocol:?} owed a Kitty delete"
        );
        assert_eq!(pane.pictures.kept(), 1, "{protocol:?} was built again");
        let mut terminal = Terminal::new(Written::new(pane.width, pane.height)).expect("terminal");
        let draw = |terminal: &mut Terminal<Written>| {
            terminal
                .draw(|f| {
                    let area = f.area();
                    render(
                        f.buffer_mut(),
                        area,
                        &view,
                        &Theme::dark(),
                        Glyphs::default(),
                        &pane.chrome(),
                    );
                })
                .expect("draw");
            std::mem::take(&mut terminal.backend_mut().written)
        };
        assert!(
            draw(&mut terminal).iter().any(|s| s.contains(sequence)),
            "{protocol:?} was not written at first"
        );
        assert!(
            !draw(&mut terminal).iter().any(|s| s.contains(sequence)),
            "{protocol:?} was written again with nothing changed"
        );
        terminal.clear().expect("clear");
        assert!(
            draw(&mut terminal).iter().any(|s| s.contains(sequence)),
            "{protocol:?} was not written again after a clear"
        );
    }
}

/// A test terminal that keeps each symbol a draw writes.
struct Written {
    inner: TestBackend,
    written: Vec<String>,
}

impl Written {
    fn new(width: u16, height: u16) -> Self {
        Self {
            inner: TestBackend::new(width, height),
            written: Vec::new(),
        }
    }
}

impl ratatui::backend::Backend for Written {
    type Error = <TestBackend as ratatui::backend::Backend>::Error;

    fn draw<'a, I>(&mut self, content: I) -> Result<(), Self::Error>
    where
        I: Iterator<Item = (u16, u16, &'a ratatui::buffer::Cell)>,
    {
        let cells: Vec<_> = content.collect();
        self.written
            .extend(cells.iter().map(|(_, _, cell)| cell.symbol().to_owned()));
        self.inner.draw(cells.into_iter())
    }
    fn hide_cursor(&mut self) -> Result<(), Self::Error> {
        self.inner.hide_cursor()
    }
    fn show_cursor(&mut self) -> Result<(), Self::Error> {
        self.inner.show_cursor()
    }
    fn get_cursor_position(&mut self) -> Result<ratatui::layout::Position, Self::Error> {
        self.inner.get_cursor_position()
    }
    fn set_cursor_position<P: Into<ratatui::layout::Position>>(
        &mut self,
        position: P,
    ) -> Result<(), Self::Error> {
        self.inner.set_cursor_position(position)
    }
    fn clear(&mut self) -> Result<(), Self::Error> {
        self.inner.clear()
    }
    fn clear_region(&mut self, clear: ratatui::backend::ClearType) -> Result<(), Self::Error> {
        self.inner.clear_region(clear)
    }
    fn size(&self) -> Result<ratatui::layout::Size, Self::Error> {
        self.inner.size()
    }
    fn window_size(&mut self) -> Result<ratatui::backend::WindowSize, Self::Error> {
        self.inner.window_size()
    }
    fn flush(&mut self) -> Result<(), Self::Error> {
        self.inner.flush()
    }
}

#[test]
fn refresh_without_pictures() {
    // With no picture held, `Ctrl+L` owes no delete and builds nothing.
    let scratch = changed("pictures-refresh-none", "a.txt", b"a\n", b"b\n");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let (_, mut pane) = protocol_pane("pictures-refresh-none-pane", ProtocolType::Kitty);
    pane.settled(&mut frame);
    pane.pictures.refresh();
    assert_eq!(
        pane.pictures.retired(),
        "",
        "a delete was owed with no picture"
    );
    assert_eq!(
        pane.pictures.kept(),
        0,
        "a picture was kept with none on screen"
    );
}

/// A window of `columns` by `rows` cells and `width` by `height` pixels.
fn window(columns: u16, rows: u16, width: u16, height: u16) -> vigia::pictures::Window {
    vigia::pictures::Window {
        rows,
        columns,
        width,
        height,
    }
}

/// The pixel size each Sixel image on screen declares, from its raster attributes.
fn sixel_sizes(backend: &TestBackend) -> Vec<(u32, u32)> {
    backend
        .buffer()
        .content()
        .iter()
        .filter_map(|cell| {
            let at = cell.symbol().find("\"1;1;")?;
            let mut parts = cell.symbol()[at + 5..].split(|c: char| !c.is_ascii_digit());
            Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
        })
        .collect()
}

#[test]
fn cell_follows_resize() {
    let (scratch, mut pane) = protocol_pane("pictures-cell-resize", ProtocolType::Sixel);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    // The picker's cell is 10 by 20, measured in a window of 100 by 30 cells.
    assert!(!pane.pictures.window_sized(window(100, 30, 1000, 600)));
    let view = pane.settled(&mut frame);
    let small = sixel_sizes(&pane.draw(&view));
    assert!(
        pane.pictures.window_sized(window(100, 30, 2000, 1200)),
        "a doubled cell changed nothing"
    );
    assert_eq!(
        pane.pictures.kept(),
        0,
        "the pictures at the old cell were kept"
    );
    let view = pane.settled(&mut frame);
    let large = sixel_sizes(&pane.draw(&view));
    assert_eq!(small.len(), 3, "three panels were not drawn: {small:?}");
    for (small, large) in small.iter().zip(&large) {
        assert_eq!(
            (large.0, large.1),
            (small.0 * 2, small.1 * 2),
            "a panel was not built at the doubled cell"
        );
    }
}

#[test]
fn resize_round_trip() {
    // Always scaled from the window the cell was queried in, so a size gone and
    // come back is the queried one, with no drift from rounding.
    let (scratch, mut pane) = protocol_pane("pictures-cell-trip", ProtocolType::Sixel);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    pane.pictures.window_sized(window(100, 30, 1000, 600));
    let view = pane.settled(&mut frame);
    let queried = sixel_sizes(&pane.draw(&view));
    // A chained scale would come back at 9 by 21.
    assert!(pane.pictures.window_sized(window(100, 30, 333, 200)));
    pane.settled(&mut frame);
    assert!(pane.pictures.window_sized(window(100, 30, 1000, 600)));
    let view = pane.settled(&mut frame);
    assert_eq!(
        sixel_sizes(&pane.draw(&view)),
        queried,
        "the round trip drifted"
    );
}

#[test]
fn same_cell_rebuilds_nothing() {
    let (scratch, mut pane) = protocol_pane("pictures-cell-same", ProtocolType::Sixel);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    pane.pictures.window_sized(window(100, 30, 1000, 600));
    pane.settled(&mut frame);
    for (columns, rows, width, height, why) in [
        (200, 60, 2000, 1200, "a bigger window at the same cell"),
        (100, 30, 0, 0, "a window that reports no pixels"),
    ] {
        assert!(
            !pane
                .pictures
                .window_sized(window(columns, rows, width, height)),
            "{why} changed the cell"
        );
        assert_eq!(pane.pictures.kept(), 1, "{why} rebuilt the picture");
    }
}

#[test]
fn halfblocks_ignore_cell() {
    let (scratch, mut pane) = protocol_pane("pictures-cell-halfblocks", ProtocolType::Halfblocks);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    pane.pictures.window_sized(window(100, 30, 1000, 600));
    pane.settled(&mut frame);
    assert!(!pane.pictures.follows_cell(), "half-blocks read the window");
    assert!(!pane.pictures.window_sized(window(100, 30, 2000, 1200)));
    assert_eq!(
        pane.pictures.kept(),
        1,
        "half-blocks were rebuilt for a cell they do not use"
    );
}

#[test]
fn stale_build_dropped() {
    // A build sent before the cell changed lands at the old cell, and is asked
    // for again rather than drawn.
    let (scratch, mut pane) = protocol_pane("pictures-cell-stale", ProtocolType::Sixel);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    pane.pictures.window_sized(window(100, 30, 1000, 600));
    let view = pane.settled(&mut frame);
    let small = sixel_sizes(&pane.draw(&view));
    pane.pictures.retire_all();
    pane.view(&mut frame);
    assert!(pane.pictures.window_sized(window(100, 30, 2000, 1200)));
    // The stale build lands and is dropped; its wake asks for it again.
    pane.settled(&mut frame);
    let view = pane.settled(&mut frame);
    let large = sixel_sizes(&pane.draw(&view));
    assert_eq!(large.len(), small.len());
    for (small, large) in small.iter().zip(&large) {
        assert_eq!(
            (large.0, large.1),
            (small.0 * 2, small.1 * 2),
            "a build from before the resize was drawn"
        );
    }
}

#[test]
fn unsized_baseline_waits() {
    // A window with no pixels at the query is no baseline: the first that
    // reports them is, and the cell follows from there.
    let (scratch, mut pane) = protocol_pane("pictures-cell-unsized", ProtocolType::Sixel);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    assert!(!pane.pictures.window_sized(window(100, 30, 0, 0)));
    pane.settled(&mut frame);
    assert!(!pane.pictures.window_sized(window(100, 30, 1000, 600)));
    assert_eq!(
        pane.pictures.kept(),
        1,
        "the first sized window rebuilt the picture"
    );
    assert!(
        pane.pictures.window_sized(window(100, 30, 2000, 1200)),
        "the cell no longer follows the window"
    );
}

#[test]
fn prepick_build_stale() {
    // A job sent before the picker was given is built at the queried cell, and
    // a resize before it lands makes it stale like any other.
    let (scratch, mut pane) = protocol_pane("pictures-cell-prepick", ProtocolType::Sixel);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let view = pane.settled(&mut frame);
    let small = sixel_sizes(&pane.draw(&view));
    pane.pictures = Pictures::unpicked(INKS, Box::new(|| {}));
    pane.view(&mut frame);
    let mut picker = Picker::halfblocks();
    picker.set_protocol_type(ProtocolType::Sixel);
    pane.pictures.pick(picker);
    pane.pictures.window_sized(window(100, 30, 1000, 600));
    assert!(pane.pictures.window_sized(window(100, 30, 2000, 1200)));
    pane.settled(&mut frame);
    let view = pane.settled(&mut frame);
    let large = sixel_sizes(&pane.draw(&view));
    assert_eq!(large.len(), small.len());
    for (small, large) in small.iter().zip(&large) {
        assert_eq!(
            (large.0, large.1),
            (small.0 * 2, small.1 * 2),
            "a build sent before the picker was drawn at the old cell"
        );
    }
}

/// The most cells of any one column that carry a scrollbar's thumb.
fn thumb_length(backend: &TestBackend) -> usize {
    let buffer = backend.buffer();
    let area = buffer.area;
    (0..area.width)
        .map(|x| {
            (0..area.height)
                .filter(|&y| buffer[(x, y)].symbol() == "█")
                .count()
        })
        .max()
        .unwrap_or(0)
}

#[test]
fn picture_rows_display() {
    // A picture's rows hang under its size line and count toward nothing.
    let (scratch, mut pane) = stacked("pictures-display", ProtocolType::Halfblocks, 30);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let view = pane.settled(&mut frame);
    let pictures = picture_rows(&view).len();
    assert!(pictures > 3, "the picture holds {pictures} rows");
    assert!(
        view.rows.iter().any(|row| matches!(row, Row::Sized { .. })),
        "no size line on screen"
    );
    assert_eq!(
        view.shown(),
        view.rows.len() - pictures,
        "the picture's rows were counted as rows of the diff"
    );
}

#[test]
fn thumb_reaches_end() {
    // Scrolled a row at a time over images in a row to the end: the thumb
    // only moves down, and its bottom ends at the track's.
    let scratch = Scratch::new("pictures-thumb-end");
    scratch.write("a.txt", support::numbered_lines(40));
    for name in ["b.png", "c.png", "d.png"] {
        scratch.write(name, png(600, 1300, 1));
    }
    scratch.commit_all("baseline");
    scratch.write("a.txt", support::numbered_lines(44));
    for name in ["b.png", "c.png", "d.png"] {
        scratch.write(name, png(600, 1300, 2));
    }
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut pane = Pane::new(100, 30);
    let mut reached = Vec::new();
    let mut totals = std::collections::BTreeSet::new();
    let mut last = None;
    for _ in 0..400 {
        let view = pane.settled(&mut frame);
        let at = (view.top, view.bar_above() + view.region, view.bar_total());
        if last == Some(at) {
            break;
        }
        totals.insert(at.2);
        reached.push(at.1);
        last = Some(at);
        pane.scroll(&mut frame, 1);
    }
    assert!(
        reached.windows(2).all(|pair| pair[0] <= pair[1]),
        "the thumb moved back while scrolling down: {reached:?}"
    );
    assert_eq!(
        totals.len(),
        1,
        "the bar's total changed while scrolling, which moves the drawn thumb: {totals:?}"
    );
    let (_, bottom, total) = last.expect("a frame");
    assert_eq!(
        bottom, total,
        "at the end the thumb stops short of the bottom"
    );
}

#[test]
fn thumb_steady() {
    // Scrolled over a picture and the text after it, the thumb keeps one
    // length: it is the screen's share of the diff, pictures counted.
    let (scratch, mut pane) = stacked("pictures-thumb", ProtocolType::Halfblocks, 30);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut lengths = Vec::new();
    let mut over_picture = false;
    for _ in 0..12 {
        let view = pane.settled(&mut frame);
        over_picture |= !picture_rows(&view).is_empty();
        lengths.push(thumb_length(&pane.draw(&view)));
        pane.scroll(&mut frame, 6);
    }
    assert!(over_picture, "no screen held the picture");
    let (least, most) = (lengths.iter().min(), lengths.iter().max());
    assert!(
        most.zip(least)
            .is_some_and(|(most, least)| most - least <= 1),
        "the thumb changed length while scrolling: {lengths:?}"
    );
}

#[test]
fn drag_reaches_end() {
    let (scratch, mut pane) = stacked("pictures-drag", ProtocolType::Halfblocks, 30);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    pane.settled(&mut frame);
    let height = pane.body(&frame).diff;
    pane.app
        .apply(Action::DiffTo(vigia::TRACK_SCALE), &mut frame, height)
        .expect("drag");
    let view = pane.settled(&mut frame);
    let drawn = pane.draw(&view);
    let text: String = drawn
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(
        text.contains("line 90"),
        "a drag to the end left the last line off screen"
    );
}

#[test]
fn position_ignores_pictures() {
    // The footer's position counts files, so a picture on screen moves it no
    // more than the bar.
    let (scratch, mut pane) = stacked("pictures-position", ProtocolType::Halfblocks, 30);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let view = pane.settled(&mut frame);
    assert_eq!(
        view.top.file, 0,
        "the pane does not open on the picture's file"
    );
    pane.app.draw_pictures(false);
    let plain = pane.view(&mut frame);
    assert_eq!(plain.top.file, view.top.file);
    assert_eq!(plain.files, view.files);
}

/// A changed image between two long text files, and a pane for them.
fn near_pane(name: &str, path: &str, sides: [&[u8]; 2], protocol: ProtocolType) -> (Scratch, Pane) {
    let scratch = Scratch::new(name);
    for (path, bytes) in [("a.txt", &b""[..]), (path, sides[0]), ("z.txt", b"")] {
        scratch.write(path, bytes);
    }
    scratch.commit_all("baseline");
    scratch.write("a.txt", support::numbered_lines(NEAR_LINES));
    scratch.write(path, sides[1]);
    scratch.write("z.txt", support::numbered_lines(NEAR_LINES));
    (scratch, Pane::drawn_by(100, 30, protocol))
}

/// Lines of each text file around the image.
const NEAR_LINES: usize = 200;

/// Move from the top to the last screen before the image's heading.
fn rest_above(pane: &mut Pane, frame: &mut Frame) {
    pane.view(frame);
    let height = isize::try_from(pane.body(frame).diff).expect("small");
    // A heading, a hunk's header, the lines and the blank.
    pane.scroll(frame, 3 + NEAR_LINES as isize - height);
    let view = pane.view(frame);
    assert!(sized(&view).is_none(), "the image is on screen already");
    assert_eq!(view.near.len(), 1, "the image is not near the screen");
}

fn step(pane: &mut Pane, frame: &mut Frame, action: Action) -> View {
    let height = pane.body(frame).diff;
    pane.app.apply(action, frame, height).expect("a step");
    pane.view(frame)
}

#[test]
fn ahead_ready() {
    let sides = [&png(120, 260, 1)[..], &png(120, 260, 2)];
    let (scratch, mut pane) = near_pane("ahead", "m.png", sides, ProtocolType::Halfblocks);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    rest_above(&mut pane, &mut frame);
    pane.build_all();

    let view = step(&mut pane, &mut frame, Action::Page(1));
    let rows = picture_rows(&view);
    assert!(
        !rows.is_empty() && rows.iter().all(|(_, built)| *built),
        "the first frame that draws the image left its rows blank: {rows:?}"
    );

    // Past it and back up, which has let it go in between.
    pane.scroll(&mut frame, 100);
    pane.settled(&mut frame);
    assert_eq!(pane.pictures.kept(), 0, "a picture far away was kept");
    // Its last row is a quarter of a screen above.
    let view = pane.view(&mut frame);
    let up = isize::try_from(view.top.row).expect("small") - 5;
    let view = step(&mut pane, &mut frame, Action::Scroll(-up));
    assert!(sized(&view).is_none(), "the image is on screen already");
    pane.build_all();
    let view = step(&mut pane, &mut frame, Action::HalfPage(-1));
    let rows = picture_rows(&view);
    assert!(
        !rows.is_empty() && rows.iter().all(|(_, built)| *built),
        "coming back up, its rows were blank: {rows:?}"
    );
}

#[test]
fn ahead_svg_refused() {
    // Refused by the same limit, and known before it shows.
    let blurs = (0..3_000).fold(String::new(), |blurs, _| {
        blurs + r#"<g filter="url(#b)"><path d="M0 0h400v400H0z"/></g>"#
    });
    let blur = r#"<filter id="b"><feGaussianBlur stdDeviation="9"/></filter>"#;
    let sides = [
        &wrapped("")[..],
        &wrapped(&format!("{blur}{blurs}{blurs}{blurs}")),
    ];
    let (scratch, mut pane) = near_pane("ahead-refused", "m.svg", sides, ProtocolType::Halfblocks);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.draw_svg(true);
    frame.advance().expect("advance");
    rest_above(&mut pane, &mut frame);
    pane.build_all();
    assert_eq!(pane.pictures.kept(), 1, "it was not tried before it showed");
    let view = step(&mut pane, &mut frame, Action::Page(1));
    let (_, found, ..) = sized(&view).expect("a size line");
    assert_eq!(found.as_deref(), Some("could not be decoded"));
}

#[test]
fn ahead_dropped() {
    let sides = [&png(120, 260, 1)[..], &png(120, 260, 2)];
    let (scratch, mut pane) = near_pane("ahead-dropped", "m.png", sides, ProtocolType::Kitty);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    rest_above(&mut pane, &mut frame);
    pane.build_all();
    assert_eq!(pane.pictures.kept(), 1, "it was not built ahead");
    pane.view(&mut frame);
    assert_eq!(pane.sent(), "", "a picture off screen was sent");

    let view = step(&mut pane, &mut frame, Action::Top);
    assert!(view.near.is_empty());
    assert_eq!(pane.pictures.kept(), 0, "it was kept once it was far away");
    assert_eq!(
        pane.pictures.retired(),
        "",
        "the terminal was told to delete an image it never had"
    );
}

#[test]
fn ahead_sent_when_shown() {
    let sides = [&png(120, 260, 1)[..], &png(120, 260, 2)];
    let (scratch, mut pane) = near_pane("ahead-sent", "m.png", sides, ProtocolType::Kitty);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    rest_above(&mut pane, &mut frame);
    pane.build_all();
    let decoded = pane.pictures.decodes();
    let height = pane.body(&frame).diff;
    pane.app
        .apply(Action::Page(1), &mut frame, height)
        .expect("a page");
    pane.unsent(&mut frame);
    let (uploads, stopped) = pane.pictures.uploads();
    assert_eq!(
        uploads.len(),
        3,
        "it was not sent on the frame that shows it"
    );
    assert!(stopped.is_empty());
    assert_eq!(pane.pictures.decodes(), decoded, "it was built again");
}

#[test]
fn ahead_rewritten() {
    let sides = [&png(120, 260, 1)[..], &png(120, 260, 2)];
    let (scratch, mut pane) = near_pane("ahead-new", "m.png", sides, ProtocolType::Halfblocks);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    rest_above(&mut pane, &mut frame);
    pane.build_all();
    scratch.write("m.png", png(130, 260, 3));
    frame.advance().expect("advance");
    pane.view(&mut frame);
    pane.build_all();
    assert_eq!(pane.pictures.kept(), 1, "the older version was kept");
    let view = step(&mut pane, &mut frame, Action::Page(1));
    let (line, ..) = sized(&view).expect("a size line");
    assert!(line.contains("130"), "the older version was drawn: {line}");
    assert!(picture_rows(&view).iter().all(|(_, built)| *built));
}

#[test]
fn ahead_during_count() {
    // New files the worker counts do not drop a picture built ahead.
    let sides = [&png(120, 260, 1)[..], &png(120, 260, 2)];
    let (scratch, mut pane) = near_pane("ahead-count", "m.png", sides, ProtocolType::Halfblocks);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.hand_to(vigia::rediff_in(scratch.root().to_path_buf(), || {}));
    frame.count_for(std::time::Duration::from_secs(60));
    frame.advance().expect("advance");
    let until = std::time::Instant::now() + support::ceiling(std::time::Duration::from_secs(60));
    while pane.view(&mut frame).counting || frame.picture(1).is_none() {
        assert!(std::time::Instant::now() < until, "never counted");
        std::thread::yield_now();
    }
    rest_above(&mut pane, &mut frame);
    pane.build_all();
    assert_eq!(pane.pictures.kept(), 1);
    (0..9).for_each(|at| scratch.write(&format!("n{at}.txt"), "new\n"));
    frame.worker().expect("a worker").hold(true);
    frame.count_for(std::time::Duration::ZERO);
    frame.advance().expect("advance");
    let view = pane.view(&mut frame);
    assert!(view.counting);
    assert_eq!((view.near.len(), pane.pictures.kept()), (1, 1));
}

#[test]
fn ahead_reads_no_put_off() {
    // Below the screen and near enough to be measured, but not counted yet.
    let scratch = Scratch::new("ahead-put-off");
    scratch.write("a.txt", support::numbered_lines(38));
    (0..9).for_each(|at| scratch.write(&format!("n{at}.txt"), "new\n"));
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.hand_to(vigia::rediff_in(scratch.root().to_path_buf(), || {}));
    frame.worker().expect("a worker").hold(true);
    frame.count_for(std::time::Duration::ZERO);
    frame.advance().expect("advance");
    let viewport = vigia::Viewport {
        diff_rows: 30,
        width: 90,
        measured: true,
        pictures: Some((10, 20)),
        ..Default::default()
    };
    let mut highlighter = Highlighter::eager();
    let view = View::collect(&mut frame, &mut highlighter, &History::new(), viewport);
    assert!(view.expect("view").counting);
    let read = frame.stats().computed + frame.stats().measured;
    assert_eq!(read, 1, "files off the screen were read");
}

#[test]
fn ahead_reads_nothing() {
    // What is past the window is counted and not diffed.
    let scratch = Scratch::new("ahead-text");
    for path in ["a.txt", "b.txt", "z.txt"] {
        scratch.write(path, "");
    }
    scratch.write("m.png", png(120, 260, 1));
    scratch.commit_all("baseline");
    scratch.write("a.txt", support::numbered_lines(38));
    scratch.write("b.txt", support::numbered_lines(5));
    scratch.write("m.png", png(120, 260, 2));
    scratch.write("z.txt", support::numbered_lines(200));
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let view = View::collect(
        &mut frame,
        &mut Highlighter::eager(),
        &History::new(),
        vigia::Viewport {
            diff_rows: 30,
            width: 90,
            measured: true,
            pictures: Some((10, 20)),
            ..Default::default()
        },
    )
    .expect("view");
    let near: Vec<&str> = view
        .near
        .iter()
        .map(|near| near.key.path.as_str())
        .collect();
    assert_eq!(near, ["m.png"]);
    assert_eq!(frame.stats().computed, 1, "a file off the screen was read");
}

/// The images near a 30-row screen opened at `position`, nearest first.
fn near_of(frame: &mut Frame, position: Position, wrap: bool, highlight: bool) -> Vec<String> {
    let viewport = vigia::Viewport {
        position,
        diff_rows: 30,
        width: 90,
        measured: true,
        wrap,
        highlight,
        pictures: Some((10, 20)),
        ..Default::default()
    };
    let mut highlighter = Highlighter::eager();
    let view = View::collect(frame, &mut highlighter, &History::new(), viewport);
    let near = view.expect("view").near;
    near.iter().map(|near| near.key.path.clone()).collect()
}

#[test]
fn ahead_window() {
    // A screen below is as far as it looks, and forty lines that wrap to three
    // rows each are farther than that.
    let wide = format!("{}\n", "word ".repeat(40));
    for (name, text, wrap, highlight, near) in [
        ("on", support::numbered_lines(5), false, true, false),
        ("last", support::numbered_lines(55), false, true, true),
        ("past", support::numbered_lines(56), false, true, false),
        ("first", support::numbered_lines(55), false, false, false),
        ("unwrapped", wide.repeat(40), false, true, true),
        ("wrapped", wide.repeat(40), true, true, false),
    ] {
        let scratch = Scratch::new(&format!("ahead-window-{name}"));
        scratch.write("a.txt", "");
        scratch.write("m.png", png(120, 260, 1));
        scratch.commit_all("baseline");
        scratch.write("a.txt", text);
        scratch.write("m.png", png(120, 260, 2));
        let worktree = scratch.worktree();
        let mut frame = worktree.frame();
        frame.advance().expect("advance");
        let found = near_of(&mut frame, Position::default(), wrap, highlight);
        assert_eq!(!found.is_empty(), near, "{name}");
    }
}

#[test]
fn ahead_nearest_first() {
    let scratch = Scratch::new("ahead-order");
    scratch.write("b.txt", "");
    for path in ["a.png", "c.png"] {
        scratch.write(path, png(120, 260, 1));
    }
    scratch.commit_all("baseline");
    scratch.write("b.txt", support::numbered_lines(40));
    for path in ["a.png", "c.png"] {
        scratch.write(path, png(120, 260, 2));
    }
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let below = Position {
        file: 1,
        ..Default::default()
    };
    let found = near_of(&mut frame, below, false, true);
    assert_eq!(found, ["a.png", "c.png"], "one row above, and 14 below");
}

#[test]
fn frame_takes_built() {
    // As the shell runs it: only frames, and nothing that waits for the pool.
    let sides = [&png(120, 260, 1)[..], &png(120, 260, 2)];
    let (scratch, mut pane) = near_pane("taken", "m.png", sides, ProtocolType::Halfblocks);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    rest_above(&mut pane, &mut frame);
    let until = Instant::now() + support::ceiling(Duration::from_secs(60));
    while pane.pictures.kept() == 0 {
        assert!(Instant::now() < until, "no frame took the picture");
        std::thread::sleep(Duration::from_millis(5));
        pane.view(&mut frame);
    }
}

#[test]
fn ahead_not_past_pin() {
    let sides = [&png(120, 260, 1)[..], &png(120, 260, 2)];
    let (scratch, mut pane) = near_pane("ahead-pin", "m.png", sides, ProtocolType::Halfblocks);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    rest_above(&mut pane, &mut frame);
    let view = step(&mut pane, &mut frame, Action::ToggleSingle);
    assert!(view.near.is_empty(), "a pinned file has no neighbours");
}

/// An SVG of `paths` short paths, coloured from `seed`.
fn paths_svg(paths: usize, seed: usize) -> Vec<u8> {
    let mut svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="400">"#.to_owned();
    for n in 0..paths {
        let fill = ["red", "blue"][(n + seed) % 2];
        svg += &format!(
            r#"<path d="M{} {}l4 1 1 4z" fill="{fill}"/>"#,
            n % 390,
            n / 390
        );
    }
    (svg + "</svg>").into_bytes()
}

/// An SVG of `layers` layers of the page's size, none inside another.
fn layers_svg(layers: usize, seed: usize) -> Vec<u8> {
    let fill = ["red", "blue"][seed];
    let layer = format!(
        r#"<g opacity="0.5"><path d="M0 0h400v400H0z" fill="{fill}"/><path d="M0 0h9v9z"/></g>"#
    );
    wrapped(&layer.repeat(layers))
}

/// An SVG holding a flat PNG of `side` by `side`.
fn embed_svg(side: usize, seed: usize) -> Vec<u8> {
    let mut png = Vec::new();
    image::GrayImage::from_pixel(side as u32, side as u32, image::Luma([seed as u8 * 99]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("encode");
    wrapped(&format!(
        r#"<image width="400" height="400" href="data:image/png;base64,{}"/>"#,
        base64_simd::STANDARD.encode_to_string(png)
    ))
}

/// An SVG of `fills` gradients of the page's size.
fn gradient_svg(fills: usize, seed: usize) -> Vec<u8> {
    let stops = r#"<stop stop-color="red"/><stop offset="1" stop-color="blue"/>"#;
    let fill = format!(r#"<path d="M{seed} 0h390v400h-390z" fill="url(#g)"/>"#);
    let fills = fill.repeat(fills);
    wrapped(&format!(
        r#"<linearGradient id="g">{stops}</linearGradient>{fills}"#
    ))
}

/// An SVG of one path that crosses the page `times` over.
fn crossed_svg(times: usize, seed: usize) -> Vec<u8> {
    let lines: String = (0..times)
        .map(|n| format!("L{} {}", (n * 7 + seed) % 400, n % 2 * 400))
        .collect();
    wrapped(&format!(r#"<path d="M0 0{lines}z" fill-rule="evenodd"/>"#))
}

/// An SVG of `stamps` images of two pixels, each drawn over the whole page.
fn stamps_svg(stamps: usize, seed: usize) -> Vec<u8> {
    let png = String::from_utf8(embed_svg(2, seed)).expect("text");
    let (start, end) = (png.find("<image"), png.find("</svg>"));
    let stamp = &png[start.expect("an image")..end.expect("an end")];
    wrapped(&stamp.repeat(stamps))
}

/// An SVG of one gradient of `stops`.
fn stops_svg(stops: usize, seed: usize) -> Vec<u8> {
    let stops: String = (0..stops)
        .map(|n| {
            let fill = ["red", "blue"][(n + seed) % 2];
            let at = n as f64 / stops as f64;
            format!(r#"<stop offset="{at}" stop-color="{fill}"/>"#)
        })
        .collect();
    let fill = r#"<path d="M0 0h400v400H0z" fill="url(#g)"/>"#;
    wrapped(&format!(
        r#"<linearGradient id="g">{stops}</linearGradient>{fill}"#
    ))
}

/// An SVG of one line cut into `dashes`.
fn dashes_svg(dashes: usize, seed: usize) -> Vec<u8> {
    let dash = 200.0 / dashes as f64;
    let line = format!(r#"d="M{} 0V400" stroke="red""#, 9 + seed * 9);
    wrapped(&format!(r#"<path {line} stroke-dasharray="{dash}"/>"#))
}

/// A page cut by the path of [`crossed_svg`], given at a hundredth of its size.
fn clipped_svg(times: usize, seed: usize) -> Vec<u8> {
    let lines: String = (0..times)
        .map(|n| format!("L{} {}", ((n * 7 + seed) % 400) as f64 / 100.0, n % 2 * 4))
        .collect();
    let cut = format!(r#"<path transform="scale(100)" d="M0 0{lines}z"/>"#);
    let page = r#"<path d="M0 0h400v400H0z" clip-path="url(#c)"/>"#;
    wrapped(&format!(r#"<clipPath id="c">{cut}</clipPath>{page}"#))
}

/// A path that crosses the page `times` over, given on its side and a hundredth
/// of its height.
fn turned_svg(times: usize, seed: usize) -> Vec<u8> {
    let lines: String = (0..times)
        .map(|n| format!("L{} {}", n % 2 * 4, (n + seed) as f64 / 100.0))
        .collect();
    let turn = r#"transform="matrix(0 100 -1 0 400 0)""#;
    wrapped(&format!(r#"<path {turn} d="M0 0{lines}z"/>"#))
}

/// An SVG of `fills` of a small pattern, each over the whole page.
fn pattern_svg(fills: usize, seed: usize) -> Vec<u8> {
    let tile = format!(r#"<path d="M{seed} 0h3v3z"/>"#);
    let tile = format!(
        r#"<pattern id="p" width="7" height="7" patternUnits="userSpaceOnUse">{tile}</pattern>"#
    );
    let fill = r#"<path d="M0 0h400v400H0z" fill="url(#p)"/>"#;
    wrapped(&(tile + &fill.repeat(fills)))
}

fn wrapped(body: &str) -> Vec<u8> {
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="400">{body}</svg>"#)
        .into_bytes()
}

#[test]
fn slow_svg_waits() {
    type Svg = fn(usize, usize) -> Vec<u8>;
    let paths: Svg = paths_svg;
    for (n, svg, count, ahead) in [
        (0, paths, 100, 1),
        (1, paths, 6_000, 0),
        (2, layers_svg, 4, 1),
        (3, layers_svg, 40, 0),
        (4, embed_svg, 400, 1),
        (5, embed_svg, 3_000, 0),
        (6, gradient_svg, 4, 1),
        (7, gradient_svg, 80, 0),
        (8, crossed_svg, 100, 1),
        (9, crossed_svg, 8_000, 0),
        (10, stamps_svg, 1, 1),
        (11, stamps_svg, 9, 0),
        (12, stops_svg, 9, 1),
        (13, stops_svg, 9_000, 0),
        (14, dashes_svg, 200, 1),
        (15, dashes_svg, 40_000, 0),
        (16, clipped_svg, 100, 1),
        (17, clipped_svg, 8_000, 0),
        (18, turned_svg, 100, 1),
        (19, turned_svg, 8_000, 0),
        (20, pattern_svg, 1, 1),
        (21, pattern_svg, 9, 0),
    ] {
        let sides = [&svg(count, 0)[..], &svg(count, 1)];
        let name = format!("ahead-svg-{n}");
        let (scratch, mut pane) = near_pane(&name, "m.svg", sides, ProtocolType::Halfblocks);
        let worktree = scratch.worktree();
        let mut frame = worktree.frame();
        frame.draw_svg(true);
        frame.advance().expect("advance");
        rest_above(&mut pane, &mut frame);
        pane.build_all();
        assert_eq!(pane.pictures.kept(), ahead, "{name}, before it shows");
        step(&mut pane, &mut frame, Action::Page(1));
        let view = pane.settled(&mut frame);
        let (_, _, _, panels) = sized(&view).expect("a size line");
        assert_eq!(panels, 3, "{name}, on screen");
    }
}
