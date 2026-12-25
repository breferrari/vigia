//! Drives the real pane without a terminal. One [`Pane::turn`] is one call of
//! [`visit`]: its channel has already hung up, so the loop takes what is queued,
//! paints and returns. What a gesture sends goes to a channel of the pane's own.

use std::io;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;
use vigia_core::{Frame, Registry, Store, Worktree};

use super::super::visit::{Leave, visit};
use super::super::wake::{DRAIN_CAP, TreeWakes, Wake, writer_wakes};
use super::super::{Opened, Shell, arm_frame, hand_over};
use crate::motion::ARRIVING_FRAME;
use crate::pager::tests::Scratch;
use crate::terminal::Session;
use crate::{Config, Glyphs, Theme, pictures, writer};

const AREA: Rect = Rect::new(0, 0, 100, 30);
const PATIENCE: Duration = Duration::from_secs(20);
/// What ratatui writes at the end of each frame.
const FRAME_END: &str = "\x1b[?25l";

#[derive(Clone, Default)]
struct Wire(Arc<Mutex<Vec<u8>>>);

impl writer::Out for Wire {
    fn write_some(&mut self, bytes: &[u8], _: Duration) -> io::Result<usize> {
        self.0.lock().expect("wire").extend_from_slice(bytes);
        Ok(bytes.len())
    }
}

impl Wire {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().expect("wire").clone()).expect("the wire is UTF-8")
    }

    fn rows(&self) -> Vec<String> {
        let mut cells = vec![vec![" ".to_owned(); AREA.width.into()]; AREA.height.into()];
        let (mut column, mut row) = (0, 0);
        let text = self.text();
        let mut chars = text.chars();
        while let Some(ch) = chars.next() {
            if ch != '\x1b' {
                let symbol = ch.to_string();
                let wide = crate::render::width_of(&symbol);
                if wide == 0 {
                    continue;
                }
                cells[row][column] = symbol;
                column += wide;
                continue;
            }
            match chars.next() {
                Some('[') => {
                    let mut asked = String::new();
                    let end = chars.by_ref().find(|&ch| {
                        let ends = ('@'..='~').contains(&ch);
                        if !ends {
                            asked.push(ch);
                        }
                        ends
                    });
                    if end == Some('H') {
                        let (to_row, to_column) = asked.split_once(';').expect("a place");
                        row = to_row.parse::<usize>().expect("a row") - 1;
                        column = to_column.parse::<usize>().expect("a column") - 1;
                    }
                }
                Some(']') => {
                    let mut last = ' ';
                    chars.by_ref().find(|&ch| {
                        let before = std::mem::replace(&mut last, ch);
                        ch == '\x07' || (before, ch) == ('\x1b', '\\')
                    });
                }
                other => panic!("an escape the grid does not read: {other:?}"),
            }
        }
        cells.into_iter().map(|row| row.concat()).collect()
    }
}

struct Bed {
    worktree: Worktree,
    store: Store,
    registry: Registry,
    // Last: Windows removes no folder a repository still has open.
    _scratch: Scratch,
}

impl Bed {
    /// A worktree with one changed line, `after`, and nothing in its store.
    fn new(name: &str) -> Self {
        let scratch = Scratch::new(name);
        scratch.write(".gitignore", "state\n");
        scratch.write("code.txt", "before\n");
        scratch.git(&["add", "."]);
        scratch.git(&["commit", "-q", "-m", "start"]);
        scratch.write("code.txt", "after\n");
        let worktree = scratch.worktree();
        let state = worktree.workdir().join("state");
        let store = Store::open(&state, worktree.workdir()).expect("store");
        let registry = Registry::open(&state, worktree.workdir()).expect("registry");
        Self {
            worktree,
            store,
            registry,
            _scratch: scratch,
        }
    }

    fn pane(&self) -> Pane<'_> {
        let config = Config::default();
        let theme = Theme::default();
        let mut frame = self.worktree.frame();
        arm_frame(&mut frame, &config);
        frame.advance().expect("walk");
        let (tx, rx) = mpsc::channel();
        let wire = Wire::default();
        let mut shell = Shell::new(
            Opened {
                worktree: &self.worktree,
                session: Session::over(wire.clone(), AREA, writer_wakes(&tx)).expect("session"),
                pictures: pictures::Pictures::unpicked(
                    pictures::Inks::of(&theme, None, false),
                    Box::new(|| {}),
                ),
                theme,
                glyphs: Glyphs::default(),
                config: &config,
                config_path: None,
                store: Some(self.store.clone()),
                registry: Some(self.registry.clone()),
            },
            &tx,
        );
        shell.reload_notes(Instant::now());
        hand_over(&mut frame, TreeWakes::new(&tx, shell.visit));
        shell
            .draw(&mut frame, &self.worktree, Instant::now())
            .expect("the first frame");
        let mut pane = Pane {
            worktree: &self.worktree,
            frame,
            shell,
            tx,
            rx,
            wire,
        };
        pane.settle();
        pane
    }
}

struct Pane<'w> {
    worktree: &'w Worktree,
    frame: Frame<'w>,
    shell: Shell,
    tx: Sender<Wake>,
    rx: Receiver<Wake>,
    wire: Wire,
}

impl Pane<'_> {
    /// Answers [`Leave::Quit`] for a plain turn too, since the channel hangs up.
    fn turn(&mut self, wakes: impl IntoIterator<Item = Wake>) -> Leave {
        let leave = self.visit(wakes);
        self.settle();
        leave
    }

    fn visit(&mut self, wakes: impl IntoIterator<Item = Wake>) -> Leave {
        let (once, queued) = mpsc::channel();
        for wake in wakes {
            once.send(wake).expect("queue");
        }
        drop(once);
        visit(
            &mut self.shell,
            self.worktree,
            &mut self.frame,
            &self.tx,
            &queued,
            &mut Vec::with_capacity(DRAIN_CAP),
        )
        .expect("a turn")
    }

    /// Everything drawn is on the wire, a frame held back for the writer too.
    fn settle(&mut self) {
        loop {
            assert!(
                self.shell.session.writer().drain(PATIENCE),
                "the writer is stuck"
            );
            if self.shell.held_since.is_none() {
                return;
            }
            self.visit([Wake::Cells]);
        }
    }

    /// Takes the wakes as they come until a post answers, and says its words.
    fn posted(&mut self) -> String {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let wake = self.rx.recv_timeout(left).expect("a post answers");
            let said = match &wake {
                Wake::Posted(0, said) => Some(said.clone()),
                _ => None,
            };
            self.turn([wake]);
            if let Some(said) = said {
                return said;
            }
        }
    }

    fn click_gutter(&mut self, line: &str) {
        let rows = self.wire.rows();
        let row = rows
            .iter()
            .rposition(|row| row.contains(line))
            .unwrap_or_else(|| panic!("no row shows {line}: {rows:#?}"));
        let row = u16::try_from(row).expect("a row");
        let column = (0..AREA.width)
            .find(|&column| self.shell.regions.gutter_at(column, row).is_some())
            .expect("a gutter");
        for kind in [MouseEventKind::Down, MouseEventKind::Up] {
            self.turn([Wake::Input(Event::Mouse(MouseEvent {
                kind: kind(MouseButton::Left),
                column,
                row,
                modifiers: KeyModifiers::NONE,
            }))]);
        }
    }

    fn keys(&mut self, text: &str) {
        self.turn(text.chars().map(|ch| key(KeyCode::Char(ch))));
    }

    fn enter(&mut self) {
        self.turn([key(KeyCode::Enter)]);
    }

    /// Takes turns until a row shows `text`, which an entrance may still cover.
    fn draws(&mut self, text: &str) {
        let deadline = Instant::now() + PATIENCE;
        while !self.wire.rows().iter().any(|row| row.contains(text)) {
            assert!(
                Instant::now() < deadline,
                "no row shows {text}: {:#?}",
                self.wire.rows()
            );
            std::thread::sleep(ARRIVING_FRAME);
            self.turn([Wake::Cells]);
        }
    }

    fn says(&self, text: &str) {
        let footer = self.wire.rows().pop().expect("a last row");
        assert!(footer.contains(text), "the footer says {footer}");
    }
}

fn key(code: KeyCode) -> Wake {
    Wake::Input(Event::Key(KeyEvent::new(code, KeyModifiers::NONE)))
}

#[test]
fn batch_paints_once() {
    let bed = Bed::new("drive-batch");
    let mut pane = bed.pane();
    let before = pane.wire.text();
    pane.turn([]);
    assert_eq!(pane.wire.text(), before, "a turn with no wakes drew");

    pane.turn([key(KeyCode::Char('?')), Wake::Cells]);
    let drawn = pane.wire.text().split_off(before.len());
    assert_eq!(drawn.matches(FRAME_END).count(), 1, "one batch, one frame");
    pane.draws("quit, after asking");
}

#[test]
fn unsent_note_saved() {
    let bed = Bed::new("drive-unsent");
    let mut pane = bed.pane();
    pane.click_gutter("after");
    pane.keys("look here");
    pane.enter();
    assert_eq!(bodies(&bed.store), ["look here"]);

    let said = pane.posted();
    assert!(said.starts_with("saved"), "{said}");
    pane.says("saved");
    assert!(!pane.shell.app.box_open(), "the box stayed");
    pane.draws("look here");
}

fn bodies(store: &Store) -> Vec<String> {
    let listing = store.list().expect("list");
    listing.notes.into_iter().map(|note| note.body).collect()
}

#[cfg(unix)]
mod socket {
    use std::io::Read;
    use std::os::unix::net::UnixListener;
    use std::path::PathBuf;
    use std::time::SystemTime;

    use vigia_core::Registration;

    use super::*;

    /// One connection: what the store held as it opened, and what it was sent.
    struct Taken {
        stored: Vec<String>,
        sent: String,
    }

    struct Listener {
        path: PathBuf,
        taken: Receiver<Taken>,
    }

    impl Listener {
        fn on(bed: &Bed, name: &str) -> Self {
            // Short: macOS takes 104 bytes, which its temporary folder nearly fills.
            let path = PathBuf::from(format!("/tmp/vigia-{name}-{}.sock", std::process::id()));
            let _ = std::fs::remove_file(&path);
            let listener = UnixListener::bind(&path).expect("bind");
            let (tx, taken) = mpsc::channel();
            let store = bed.store.clone();
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let stored = bodies(&store);
                    let mut sent = String::new();
                    stream
                        .expect("accept")
                        .read_to_string(&mut sent)
                        .expect("read");
                    if tx.send(Taken { stored, sent }).is_err() {
                        return;
                    }
                }
            });
            bed.registry
                .put(&Registration {
                    session: "aaaa-1111".to_owned(),
                    socket: path.to_string_lossy().into_owned(),
                    token: "token".to_owned(),
                    written: SystemTime::now(),
                })
                .expect("register");
            Self { path, taken }
        }

        fn next(&self) -> Taken {
            self.taken.recv_timeout(PATIENCE).expect("a post")
        }
    }

    impl Drop for Listener {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    #[test]
    fn sent_note_order() {
        let bed = Bed::new("drive-sent");
        let listener = Listener::on(&bed, "sent");
        let mut pane = bed.pane();
        pane.click_gutter("after");
        pane.keys("look here");
        pane.enter();

        let taken = listener.next();
        assert_eq!(taken.stored, ["look here"], "posted before it was stored");
        assert!(taken.sent.contains("look here"), "{}", taken.sent);
        assert_eq!(pane.posted(), "sent");
        pane.says("sent");
        assert!(!pane.shell.app.box_open(), "the box stayed");
        pane.draws("look here");
    }

    #[test]
    fn refused_note_unsent() {
        let bed = Bed::new("drive-refused");
        let listener = Listener::on(&bed, "refused");
        let mut pane = bed.pane();
        pane.click_gutter("after");
        pane.keys("first");
        let folder = bed.store.dir();
        std::fs::create_dir_all(folder.parent().expect("a parent")).expect("create");
        std::fs::write(folder, "in the way").expect("write");
        pane.enter();
        pane.says("could not save the note");
        pane.draws("first");

        std::fs::remove_file(folder).expect("remove");
        pane.keys(" second");
        pane.enter();
        assert_eq!(pane.posted(), "sent");
        let taken = listener.next();
        assert_eq!(taken.stored, ["first second"]);
        assert!(taken.sent.contains("first second"), "{}", taken.sent);
        assert!(
            listener.taken.try_recv().is_err(),
            "the refused note was posted too"
        );
    }
}
