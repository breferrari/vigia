//! The scene bed: a throwaway repository holding every picture state beside
//! ordinary code edits, for a reader to run `vigia` on. `SPEC.md` §7.
//!
//! `cargo run -p xtask --bin scene -- static` writes every change at once.
//! `cargo run -p xtask --bin scene -- replay` writes them in bursts, the way
//! an agent does.

// Shared with the tests, which use generators this binary does not.
#[path = "../../../crates/vigia-core/tests/support/assets.rs"]
#[allow(dead_code)]
mod assets;
#[path = "../scene.rs"]
mod scene;

use std::path::PathBuf;
use std::process::{Command, ExitCode};

use scene::{RASTERS, Scene};

const USAGE: &str = "usage: cargo run -p xtask --bin scene -- static|replay";

fn main() -> ExitCode {
    let mode = std::env::args().nth(1);
    let replay = match mode.as_deref() {
        Some("static") => false,
        Some("replay") => true,
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    if Command::new("git").arg("--version").output().is_err() {
        eprintln!("scene: no `git` on PATH, and the bed is a git repository");
        return ExitCode::FAILURE;
    }
    let dir = match fresh_dir() {
        Ok(dir) => dir,
        Err(error) => {
            eprintln!("scene: cannot make a directory under the temp dir: {error}");
            return ExitCode::FAILURE;
        }
    };
    let scene = Scene::new(&dir);
    scene.baseline();
    println!("vigia {}", dir.display());
    println!();
    if replay {
        println!("Start vigia there, then press Enter to begin.");
        let mut enter = String::new();
        if !matches!(std::io::stdin().read_line(&mut enter), Ok(read) if read > 0) {
            println!("(stdin is closed, so it begins now)");
        }
        scene.replay(1.0, |line| println!("{line}"));
    } else {
        scene.changes();
        for (path, shows) in states() {
            println!("{path:<28} {shows}");
        }
    }
    ExitCode::SUCCESS
}

/// A directory under the system temp dir that did not exist before.
fn fresh_dir() -> std::io::Result<PathBuf> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let base = std::env::temp_dir();
    for n in 0.. {
        let dir = base.join(format!("vigia-scene-{}-{stamp}-{n}", std::process::id()));
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    unreachable!("the counter does not end")
}

/// The five states each raster format is written in, and what they show.
const RASTER_STATES: [(&str, &str); 5] = [
    ("added", "added: one panel"),
    ("deleted", "deleted: one panel"),
    ("modified", "modified, same size: three panels"),
    ("resized", "resized: old and new"),
    ("after", "a staged rename (press a), then changed"),
];

/// Every state `static` writes, by path, and what the pane shows for it.
fn states() -> Vec<(String, &'static str)> {
    let mut states: Vec<(String, &'static str)> = [
        ("src/added.rs", "added source"),
        ("src/deleted.rs", "deleted source"),
        ("src/small.rs", "a one-line hunk"),
        ("src/medium.rs", "an eight-line hunk"),
        ("src/large.rs", "a forty-line hunk"),
        (
            "src/huge.rs",
            "every line of 60,000: dim or … while it is read",
        ),
    ]
    .into_iter()
    .map(|(path, shows)| (path.to_owned(), shows))
    .collect();
    for raster in &RASTERS {
        for (name, shows) in RASTER_STATES {
            states.push((raster.file(name), shows));
        }
    }
    states.extend(
        [
            ("png/one-pixel.png", "1 px changed"),
            (
                "png/moved.png",
                "renamed and changed, unstaged: old and new",
            ),
            ("png/profile.png", "colour profile changed"),
            ("gif/animated.gif", "first frames compared"),
            (
                "broken/truncated.png",
                "cut in its pixels: could not be decoded",
            ),
            ("broken/truncated-header.png", "cut in its header: binary"),
            ("broken/corrupt.png", "pixels garbled: could not be decoded"),
            (
                "broken/too-large.png",
                "claims 20000×20000: could not be decoded",
            ),
            ("lfs/pointer.png", "an LFS pointer, drawn from its object"),
            (
                "lfs/missing.png",
                "an LFS pointer whose object is missing: binary",
            ),
            ("bin/blob.dat", "binary"),
            ("svg/icon.svg", "SVG, shapes changed"),
            ("svg/label.svg", "SVG, only its text changed"),
            (
                "svg/costly.svg",
                "SVG refused for cost: could not be decoded",
            ),
            ("pdf/modified.pdf", "PDF, its one page changed"),
            ("pdf/added.pdf", "PDF added: one panel"),
            ("pdf/deleted.pdf", "PDF deleted: one panel"),
            (
                "pdf/page-three.pdf",
                "page 3 of 12 drawn, the page that changed",
            ),
            ("pdf/pages.pdf", "12 → 13 pages: page 13 alone, as added"),
            ("pdf/fewer.pdf", "13 → 12 pages: page 13 alone, as removed"),
            ("pdf/cut.pdf", "cut short: binary"),
            ("pdf/locked.pdf", "needs a password: binary"),
            (
                "pdf/heavy.pdf",
                "a page too costly to draw: could not be decoded",
            ),
            (
                "pdf/large.pdf",
                "4 MiB: its bytes first, its size from the worker",
            ),
        ]
        .into_iter()
        .map(|(path, shows)| (path.to_owned(), shows)),
    );
    states
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::path::Path;
    use std::time::Duration;

    use crate::scene::HUGE;

    use image::ImageFormat;
    use vigia::pictures::Kind;
    use vigia_core::{ChangeKind, Origin, Worktree};

    /// What the core lists for one changed path.
    #[derive(Debug)]
    struct Listed {
        kind: ChangeKind,
        binary: bool,
        before: bool,
        after: bool,
        added: u32,
    }

    /// A scene's directory, removed when its test passes and kept when it
    /// fails.
    struct Cleaned(PathBuf);

    impl Drop for Cleaned {
        fn drop(&mut self) {
            if std::thread::panicking() {
                eprintln!("the scene is kept for a look: {}", self.0.display());
            } else {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    impl std::ops::Deref for Cleaned {
        type Target = Path;
        fn deref(&self) -> &Path {
            &self.0
        }
    }

    fn cleaned() -> Cleaned {
        Cleaned(fresh_dir().expect("a scene directory"))
    }

    /// The unchanged LFS pointer's index entry is racily clean.
    fn assert_racy(dir: &Path) {
        let modified = |rela: &str| {
            std::fs::metadata(dir.join(rela))
                .and_then(|meta| meta.modified())
                .expect("read a timestamp")
        };
        assert_eq!(
            modified("lfs/unchanged.png"),
            modified(".git/index"),
            "the unchanged LFS pointer is not racily clean"
        );
    }

    /// The static scene, built in a fresh directory.
    fn built() -> Cleaned {
        let dir = cleaned();
        let scene = Scene::new(&dir);
        scene.baseline();
        scene.changes();
        dir
    }

    /// A path keyed by the run it is in.
    fn keyed(origin: Origin, path: &str) -> String {
        match origin {
            Origin::Staged => format!("staged:{path}"),
            Origin::Unstaged => path.to_owned(),
        }
    }

    /// Both runs of the repository at `dir`, as the core lists them.
    fn listed(dir: &Path) -> BTreeMap<String, Listed> {
        let worktree = Worktree::discover(dir).expect("the scene is a repository");
        let mut frame = worktree.frame();
        frame.show_staged(true);
        frame.advance().expect("advance");
        (0..frame.files().len())
            .map(|index| {
                let (change, diff) = frame.diff(index).expect("diff");
                let picture = diff.picture;
                (
                    keyed(change.origin, &change.path),
                    Listed {
                        kind: change.kind.clone(),
                        binary: diff.binary,
                        before: picture.is_some_and(|picture| picture.before.is_some()),
                        after: picture.is_some_and(|picture| picture.after.is_some()),
                        added: diff.added,
                    },
                )
            })
            .collect()
    }

    #[test]
    fn scene_static_states() {
        let dir = built();
        let found = listed(&dir);
        assert!(states().len() > 20, "the scene lists almost no states");
        for (path, _) in states() {
            assert!(
                found.contains_key(&path),
                "the printed list names {path}, which the scene did not change"
            );
        }
        let at = |path: &str| {
            found
                .get(path)
                .unwrap_or_else(|| panic!("{path} is not listed: {:?}", found.keys()))
        };
        assert_eq!(at("src/added.rs").kind, ChangeKind::Added);
        assert_eq!(at("src/deleted.rs").kind, ChangeKind::Removed);
        let missing = at("lfs/missing.png");
        assert!(
            missing.binary && !missing.before,
            "a pointer whose object is missing drew its old side: {missing:?}"
        );
        for (path, count) in [
            ("src/small.rs", 1),
            ("src/medium.rs", 8),
            ("src/large.rs", 40),
            ("src/huge.rs", HUGE as u32),
        ] {
            assert_eq!(at(path).added, count, "{path} has the wrong hunk");
        }
        for raster in &RASTERS {
            let sides = |name: &str| {
                let listed = at(&raster.file(name));
                (listed.before, listed.after)
            };
            assert_eq!(sides("added"), (false, true), "{}", raster.file("added"));
            assert_eq!(
                sides("deleted"),
                (true, false),
                "{}",
                raster.file("deleted")
            );
            assert_eq!(
                sides("modified"),
                (true, true),
                "{}",
                raster.file("modified")
            );
            assert_eq!(sides("resized"), (true, true), "{}", raster.file("resized"));
            assert_eq!(
                at(&format!("staged:{}", raster.file("after"))).kind,
                ChangeKind::Renamed {
                    from: raster.file("before")
                },
                "{} is not a staged rename",
                raster.file("after")
            );
            assert_eq!(sides("after"), (true, true), "{}", raster.file("after"));
        }
        assert_eq!(
            at("png/moved.png").kind,
            ChangeKind::Renamed {
                from: "png/original.png".to_owned()
            },
            "png/moved.png is not an unstaged rename"
        );
        let moved = at("png/moved.png");
        assert!(
            moved.before && moved.after,
            "png/moved.png has no size line: {moved:?}"
        );
        for path in [
            "png/one-pixel.png",
            "png/profile.png",
            "gif/animated.gif",
            "broken/truncated.png",
            "broken/corrupt.png",
            "broken/too-large.png",
            "lfs/pointer.png",
            "svg/icon.svg",
            "svg/label.svg",
            "svg/costly.svg",
        ] {
            let listed = at(path);
            assert!(
                listed.before && listed.after,
                "{path} has no size line: {listed:?}"
            );
        }
        for path in [
            "pdf/modified.pdf",
            "pdf/page-three.pdf",
            "pdf/pages.pdf",
            "pdf/fewer.pdf",
            "pdf/heavy.pdf",
            "pdf/large.pdf",
        ] {
            let listed = at(path);
            assert!(
                listed.before && listed.after,
                "{path} has no size line: {listed:?}"
            );
        }
        let sides = |path: &str| (at(path).before, at(path).after);
        assert_eq!(sides("pdf/added.pdf"), (false, true));
        assert_eq!(sides("pdf/deleted.pdf"), (true, false));
        for path in [
            "broken/truncated-header.png",
            "bin/blob.dat",
            "pdf/cut.pdf",
            "pdf/locked.pdf",
        ] {
            let listed = at(path);
            assert!(
                listed.binary && !listed.before && !listed.after,
                "{path} is not plain binary: {listed:?}"
            );
        }
    }

    /// What the pane drew for one file, over every view that showed it.
    #[derive(Debug, Default)]
    struct Drawn {
        /// Its size line, the panels it was given, and what the built
        /// picture said after the line.
        sized: Option<(String, Kind, Option<String>)>,
        picture_rows: usize,
        reasons: Vec<String>,
        hunks: usize,
        /// The path a rename's heading names it from.
        from: Option<String>,
    }

    /// The static scene drawn by `vigia`'s own view at `width` by `height`,
    /// with the staged run beside the unstaged one when `staged`, one view
    /// per file and every picture built while it is on screen. Each view is
    /// also painted into a buffer.
    fn draw_scene(dir: &Path, width: u16, height: u16, staged: bool) -> BTreeMap<String, Drawn> {
        use ratatui::buffer::Buffer;
        use ratatui::layout::Rect;
        use vigia::pictures::{Inks, Pictures};
        use vigia::{Action, App, Glyphs, Pointing, Row, Theme, body_layout, render};
        use vigia_core::{Highlighter, History, Standing};

        let worktree = Worktree::discover(dir).expect("the scene is a repository");
        let mut frame = worktree.frame();
        frame.advance().expect("advance");
        let mut app = App::new();
        app.draw_pictures(true);
        let mut pictures = Pictures::new(
            Inks {
                canvas: (0x0d, 0x11, 0x17),
                changed: (0xf8, 0x51, 0x49),
            },
            ratatui_image::picker::Picker::halfblocks(),
            Box::new(|| {}),
        );
        let mut highlighter = Highlighter::eager();
        let history = History::new();
        let area = Rect::new(0, 0, width, height);
        let chrome = |app: &App| {
            app.chrome(
                "scene",
                None,
                vigia::Stood {
                    standing: &Standing::Current,
                    now: 0,
                },
                Pointing::default(),
                Default::default(),
                "",
            )
        };
        if staged {
            app.apply(Action::ToggleStaged, &mut frame, usize::from(height))
                .expect("show the staged run");
            assert!(app.staged(), "the staged run is not shown");
        }
        let mut found: BTreeMap<String, Drawn> = BTreeMap::new();
        for _ in 0..frame.files().len() {
            let chrome = chrome(&app);
            let body = body_layout(
                area,
                &chrome,
                frame.files().len(),
                vigia::list_rows_wanted(frame.files()),
            );
            // Queued, built, and drawn again; as the shell does, a size the
            // worker found is given to the frame, and drawn once more.
            let view = loop {
                let mut drawn = app
                    .view(&mut frame, &mut highlighter, &history, body)
                    .expect("view");
                pictures.attach(&mut drawn.rows, &frame);
                assert!(
                    pictures.settle(Duration::from_secs(60)),
                    "the pictures were not built"
                );
                let mut drawn = app
                    .view(&mut frame, &mut highlighter, &history, body)
                    .expect("view");
                pictures.attach(&mut drawn.rows, &frame);
                let sizes = pictures.found_sizes();
                if sizes.is_empty() {
                    break drawn;
                }
                for (stamp, width, height) in sizes {
                    frame.learn_size(stamp, width, height);
                }
            };
            render(
                &mut Buffer::empty(area),
                area,
                &view,
                &Theme::dark(),
                Glyphs::default(),
                &chrome,
            );
            let key_of = |file: usize| {
                let change = &frame.files()[file];
                keyed(change.origin, &change.path)
            };
            let mut heading: Option<String> = None;
            for row in &view.rows {
                match row {
                    Row::File(entry) => {
                        let key = keyed(entry.origin, &entry.path);
                        found.entry(key.clone()).or_default().from = entry.from.clone();
                        heading = Some(key);
                    }
                    Row::Sized {
                        line,
                        file,
                        key,
                        ready,
                        ..
                    } => {
                        let suffix = ready.as_ref().and_then(|ready| ready.0.suffix());
                        found.entry(key_of(*file)).or_default().sized =
                            Some((line.clone(), key.shape.kind, suffix));
                    }
                    Row::Picture { file, .. } => {
                        found.entry(key_of(*file)).or_default().picture_rows += 1
                    }
                    Row::Reason(reason) => {
                        if let Some(key) = &heading {
                            found
                                .entry(key.clone())
                                .or_default()
                                .reasons
                                .push(reason.clone());
                        }
                    }
                    Row::Hunk { .. } => {
                        if let Some(key) = &heading {
                            found.entry(key.clone()).or_default().hunks += 1;
                        }
                    }
                    _ => {}
                }
            }
            app.apply(Action::File(1), &mut frame, body.diff)
                .expect("next file");
        }
        found
    }

    #[test]
    fn scene_renders() {
        let dir = built();
        assert_racy(&dir);
        for (width, height) in [(120, 40), (80, 24)] {
            let found = draw_scene(&dir, width, height, false);
            let at = |path: &str| {
                found.get(path).unwrap_or_else(|| {
                    panic!(
                        "{path} was never drawn at {width}x{height}: {:?}",
                        found.keys()
                    )
                })
            };
            let sized = |path: &str| {
                at(path).sized.clone().unwrap_or_else(|| {
                    panic!(
                        "{path} drew no size line at {width}x{height}: {:?}",
                        at(path)
                    )
                })
            };
            let said = |path: &str| sized(path).2.unwrap_or_default();
            for raster in &RASTERS {
                for (name, panels) in [
                    ("added", &[Kind::Added][..]),
                    ("deleted", &[Kind::Deleted][..]),
                    ("modified", &[Kind::Three, Kind::Mask][..]),
                    ("resized", &[Kind::Pair, Kind::New][..]),
                    ("after", &[Kind::Three, Kind::Mask][..]),
                ] {
                    let path = raster.file(name);
                    let kind = sized(&path).1;
                    assert!(
                        panels.contains(&kind),
                        "{path} drew {kind:?} at {width}x{height}"
                    );
                    assert!(
                        at(&path).picture_rows > 0,
                        "{path} drew no picture at {width}x{height}"
                    );
                }
            }
            for path in [
                "png/one-pixel.png",
                "gif/animated.gif",
                "lfs/pointer.png",
                "svg/icon.svg",
                "svg/label.svg",
            ] {
                assert!(
                    said(path).contains("px changed"),
                    "{path} at {width}x{height}: {:?}",
                    at(path)
                );
                assert!(
                    at(path).picture_rows > 0,
                    "{path} drew no picture at {width}x{height}"
                );
            }
            assert!(
                !found.contains_key("lfs/unchanged.png"),
                "an unchanged LFS pointer the walk read again was listed at {width}x{height}"
            );
            // Old and new both drawn, so the old side came from the object.
            assert!(
                matches!(sized("lfs/pointer.png").1, Kind::Three | Kind::Mask),
                "the LFS pointer did not draw its object as the old side: {:?}",
                at("lfs/pointer.png")
            );
            assert!(
                said("png/one-pixel.png").starts_with("1 px changed"),
                "{:?}",
                at("png/one-pixel.png")
            );
            assert_eq!(said("png/profile.png"), "colour profile changed");
            for path in [
                "broken/truncated.png",
                "broken/corrupt.png",
                "broken/too-large.png",
                "svg/costly.svg",
            ] {
                assert_eq!(
                    said(path),
                    "could not be decoded",
                    "{path} at {width}x{height}"
                );
            }
            for path in [
                "broken/truncated-header.png",
                "bin/blob.dat",
                "pdf/cut.pdf",
                "pdf/locked.pdf",
            ] {
                // A file near the end can be in two views.
                let reasons = &at(path).reasons;
                assert!(
                    !reasons.is_empty() && reasons.iter().all(|reason| reason == "binary"),
                    "{path} at {width}x{height}: {reasons:?}"
                );
            }
            for path in [
                "pdf/modified.pdf",
                "pdf/page-three.pdf",
                "pdf/pages.pdf",
                "pdf/fewer.pdf",
                "pdf/large.pdf",
            ] {
                assert!(
                    at(path).picture_rows > 0,
                    "{path} drew no picture at {width}x{height}"
                );
            }
            assert!(
                said("pdf/page-three.pdf").starts_with("page 3 of 12 · "),
                "{:?}",
                at("pdf/page-three.pdf")
            );
            assert!(
                said("pdf/pages.pdf").starts_with("page 13 of 13 added · 12 → 13 pages"),
                "{:?}",
                at("pdf/pages.pdf")
            );
            assert!(
                said("pdf/fewer.pdf").starts_with("page 13 of 13 removed · 13 → 12 pages"),
                "{:?}",
                at("pdf/fewer.pdf")
            );
            assert_eq!(
                said("pdf/heavy.pdf"),
                "could not be decoded",
                "at {width}x{height}"
            );
            assert!(
                sized("pdf/large.pdf").0.starts_with("PDF 24×24 pt"),
                "the worker's size never reached the line: {:?}",
                at("pdf/large.pdf")
            );
            for path in [
                "src/added.rs",
                "src/deleted.rs",
                "src/small.rs",
                "src/medium.rs",
                "src/large.rs",
            ] {
                assert!(
                    at(path).hunks > 0,
                    "{path} drew no hunk at {width}x{height}"
                );
            }
        }
        // The unstaged run draws a binary moved and changed as a rename too.
        let unstaged = draw_scene(&dir, 120, 40, false);
        let moved = unstaged
            .get("png/moved.png")
            .unwrap_or_else(|| panic!("png/moved.png was never drawn: {:?}", unstaged.keys()));
        assert_eq!(
            moved.from.as_deref(),
            Some("png/original.png"),
            "png/moved.png is not drawn as a rename"
        );
        assert!(moved.picture_rows > 0, "png/moved.png drew no picture");
        // The staged run draws each rename as one, with its pictures.
        let found = draw_scene(&dir, 120, 40, true);
        for raster in &RASTERS {
            let key = format!("staged:{}", raster.file("after"));
            let drawn = found
                .get(&key)
                .unwrap_or_else(|| panic!("{key} was never drawn: {:?}", found.keys()));
            assert_eq!(
                drawn.from.as_deref(),
                Some(raster.file("before").as_str()),
                "{key} is not drawn as a rename"
            );
            assert!(drawn.picture_rows > 0, "{key} drew no picture");
        }
    }

    #[test]
    fn scene_replay_ends() {
        let dir = cleaned();
        let scene = Scene::new(&dir);
        scene.baseline();
        assert_racy(&dir);
        let mut said = Vec::new();
        scene.replay(0.0, |line| said.push(line.to_owned()));
        assert_eq!(said.last().map(String::as_str), Some("done"), "{said:?}");
        let found = listed(&dir);
        let at = |path: &str| {
            found
                .get(path)
                .unwrap_or_else(|| panic!("{path} is not listed: {:?}", found.keys()))
        };
        assert_eq!(
            at("src/feature.rs").added,
            12,
            "the agent's file is not whole"
        );
        let modified = at("png/modified.png");
        assert!(
            modified.before && modified.after,
            "the rewrite did not draw: {modified:?}"
        );
        assert_eq!(at("svg/new.svg").kind, ChangeKind::Added);
        assert_eq!(
            at("staged:png/after.png").kind,
            ChangeKind::Renamed {
                from: "png/before.png".to_owned()
            }
        );
        assert_eq!(at("png/after.png").kind, ChangeKind::Modified);
        assert_eq!(at("jpeg/deleted.jpg").kind, ChangeKind::Removed);
        assert_eq!(at("src/deleted.rs").kind, ChangeKind::Removed);
        let flaky = at("broken/flaky.png");
        assert!(flaky.after, "the fixed image does not size: {flaky:?}");
        let arrived = at("lfs/missing.png");
        assert!(
            arrived.before,
            "the landed object does not size: {arrived:?}"
        );
        assert_eq!(at("gif/animated.gif").kind, ChangeKind::Modified);
    }

    #[test]
    fn scene_temp_only() {
        let dir = cleaned();
        let scene = Scene::new(&dir);
        // A real file beside the scene, which no escape may write or remove.
        let name = format!(
            "{}-outside.txt",
            dir.file_name().expect("a name").to_string_lossy()
        );
        let outside = dir.parent().expect("under the temp dir").join(&name);
        std::fs::write(&outside, "kept").expect("write beside the scene");
        let absolute = outside.to_string_lossy().into_owned();
        for escape in [format!("../{name}"), format!("png/../../{name}"), absolute] {
            for (verb, touch) in [
                ("written", &(|| scene.write(&escape, "x")) as &dyn Fn()),
                ("removed", &|| scene.remove(&escape)),
            ] {
                let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(touch));
                assert!(refused.is_err(), "{escape} was {verb}");
                assert_eq!(
                    std::fs::read_to_string(&outside).ok().as_deref(),
                    Some("kept"),
                    "{escape} was {verb}"
                );
            }
        }
        let _ = std::fs::remove_file(&outside);
    }
}
