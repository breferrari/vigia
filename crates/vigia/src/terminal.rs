//! Taking the terminal, and giving it back.

use std::io::{self, IsTerminal, Write, stdout};
use std::sync::Once;

use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::cursor::{Hide, Show};
#[cfg(unix)]
use ratatui::crossterm::event::{DisableBracketedPaste, EnableBracketedPaste};
use ratatui::crossterm::event::{
    DisableFocusChange, DisableMouseCapture, EnableFocusChange, EnableMouseCapture,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};

/// The terminal the shell draws on, through the terminal writer.
pub type Screen = Terminal<CrosstermBackend<crate::writer::Sink>>;

static HOOK: Once = Once::new();

/// One thing a session takes from the terminal and has to give back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// No line buffering, no echo, and no signal translation.
    RawMode,
    /// The alternate screen, so the reader's scrollback survives being watched.
    AlternateScreen,
    /// Mouse reporting, which spec §4 puts in scope for the wheel.
    MouseCapture,
    /// Focus reporting, so a mark drawn from pointer state can be cleared when
    /// the reader looks away.
    FocusChange,
    /// Bracketed paste, so a terminal marks a paste and it never runs as keys.
    /// Unix only: crossterm's Windows reader never reports a paste.
    BracketedPaste,
    /// The cursor, which a monitor never places anywhere meaningful.
    Cursor,
}

/// The order the terminal is taken in. Giving it back walks this backwards.
const TAKEOVER: [Step; 6] = [
    Step::RawMode,
    Step::AlternateScreen,
    Step::MouseCapture,
    Step::FocusChange,
    Step::BracketedPaste,
    Step::Cursor,
];

/// The terminal underneath a [`Session`], as something that can be swapped.
trait Console {
    /// Take one step, or report why it could not be taken.
    fn take(&mut self, step: Step) -> io::Result<()>;

    /// Give one step back.
    fn give_back(&mut self, step: Step);

    /// Before the steps are given back: end whatever a frame left half written.
    fn ready(&mut self) {}

    /// After [`Console::ready`], where no delete of the pane's may have gone
    /// out: delete the Kitty images it last sent.
    fn forget(&mut self) {}
}

/// The real console, over `crossterm`.
struct Crossterm<W: Rearm> {
    out: W,
}

impl Crossterm<crate::writer::Restore> {
    /// The console the shell actually runs on: the terminal opened again for
    /// this process, every write given up after a deadline.
    fn on_terminal() -> Self {
        Self {
            out: crate::writer::Restore::open(RESTORE_WAIT),
        }
    }
}

/// How long a restore waits for a terminal that is not reading.
const RESTORE_WAIT: std::time::Duration = std::time::Duration::from_millis(300);

/// A console's output that can be given a fresh deadline before a restore.
trait Rearm: Write {
    fn rearm(&mut self) {}
}

impl Rearm for crate::writer::Restore {
    fn rearm(&mut self) {
        self.arm(RESTORE_WAIT);
    }
}

impl Rearm for Vec<u8> {}

impl Rearm for std::fs::File {}

impl<W: Rearm> Console for Crossterm<W> {
    fn ready(&mut self) {
        self.out.rearm();
        let _ = self.out.write_all(crate::writer::STRING_END);
        // Closed and deleted before the alternate screen goes, in whose own
        // store kitty holds it.
        if let Some((id, tmux)) = crate::writer::open_image() {
            // tmux holds a passthrough until it ends, then forwards it whole:
            // the terminator above ends ours, and this one reaches the escape it
            // left open in the outer terminal (tmux 3.8 `input.c`, read).
            let ended = if tmux {
                crate::kitty::string_end(true)
            } else {
                String::new()
            };
            let closed = ended + &crate::kitty::cancel(tmux) + &crate::kitty::delete(id, tmux);
            let _ = self.out.write_all(closed.as_bytes());
        }
    }

    fn forget(&mut self) {
        let deletes: String = crate::writer::sent_images()
            .into_iter()
            .map(|(id, tmux)| crate::kitty::delete(id, tmux))
            .collect();
        let _ = self.out.write_all(deletes.as_bytes());
    }

    fn take(&mut self, step: Step) -> io::Result<()> {
        match step {
            Step::RawMode => enable_raw_mode(),
            Step::AlternateScreen => execute!(self.out, EnterAlternateScreen),
            Step::MouseCapture => execute!(self.out, EnableMouseCapture),
            Step::FocusChange => execute!(self.out, EnableFocusChange),
            #[cfg(unix)]
            Step::BracketedPaste => execute!(self.out, EnableBracketedPaste),
            #[cfg(not(unix))]
            Step::BracketedPaste => Ok(()),
            Step::Cursor => execute!(self.out, Hide),
        }
    }

    fn give_back(&mut self, step: Step) {
        let _ = match step {
            Step::RawMode => disable_raw_mode(),
            Step::AlternateScreen => execute!(self.out, LeaveAlternateScreen),
            Step::MouseCapture => execute!(self.out, DisableMouseCapture),
            Step::FocusChange => execute!(self.out, DisableFocusChange),
            #[cfg(unix)]
            Step::BracketedPaste => execute!(self.out, DisableBracketedPaste),
            #[cfg(not(unix))]
            Step::BracketedPaste => Ok(()),
            Step::Cursor => execute!(self.out, Show),
        };
    }
}

/// The terminal, taken. Gives itself back on drop.
struct Takeover<C: Console> {
    console: C,
    taken: usize,
}

impl<C: Console> Takeover<C> {
    /// Take every step of [`TAKEOVER`], giving back what succeeded if one fails.
    fn take(console: C) -> io::Result<Self> {
        let mut takeover = Self { console, taken: 0 };
        for step in TAKEOVER {
            takeover.console.take(step)?;
            // After the call, never before: a step that failed was not taken, and
            // giving it back would write the undo for something that never
            // happened.
            takeover.taken += 1;
        }
        Ok(takeover)
    }
}

impl<C: Console> Drop for Takeover<C> {
    fn drop(&mut self) {
        give_back_all(&mut self.console, self.taken, false);
    }
}

/// Give the first `taken` steps of [`TAKEOVER`] back, in reverse.
fn give_back_all<C: Console>(console: &mut C, taken: usize, forget: bool) {
    console.ready();
    if forget {
        console.forget();
    }
    for step in TAKEOVER[..taken].iter().rev() {
        console.give_back(*step);
    }
}

/// A taken terminal that gives itself back.
pub struct Session {
    /// Declared first, so it drops first and no live `Terminal` outlives the
    /// screen it draws on, even for the length of a drop.
    screen: Screen,
    /// Escapes outside a frame, on the writer's queue after the frames before.
    /// Before the writer, so its end of the queue is closed when the writer stops.
    sends: crate::writer::Sink,
    /// Then the writer: stopped, within its limit, before the terminal is given
    /// back, so the restore is never written in the middle of a frame.
    writer: crate::writer::Writer,
    /// Last, so the terminal goes back after the screen is gone and the
    /// writer has stopped. Never read; its whole job is its `Drop`.
    _takeover: Option<Takeover<Crossterm<crate::writer::Restore>>>,
}

impl Session {
    /// Enter the alternate screen, in raw mode, with the mouse reporting.
    ///
    /// # Errors
    ///
    /// A step of the takeover fails. Any step that already succeeded is undone first, so the
    /// terminal is never left half taken.
    pub fn enter(wakes: crate::writer::Wakes) -> io::Result<Self> {
        check_drawable(stdout().is_terminal())?;

        // Before anything is changed, so a panic between here and the first
        // frame still restores.
        install_hook();

        let takeover = Takeover::take(Crossterm::on_terminal())?;
        // On the `?`, `takeover` drops and gives the terminal back. That is the
        // whole reason the guard is built before the screen rather than beside
        // it.
        let writer = crate::writer::Writer::start(crate::writer::Tty::open()?, wakes);
        let screen = Terminal::new(CrosstermBackend::new(writer.sink()))?;

        Ok(Self {
            screen,
            sends: writer.sink(),
            writer,
            _takeover: Some(takeover),
        })
    }

    /// The terminal to draw through.
    pub fn screen(&mut self) -> &mut Screen {
        &mut self.screen
    }

    /// Clear the screen, so the next draw writes every cell. Not ratatui's own
    /// `clear`: it asks the terminal for the cursor, past the writer, and
    /// waits up to 2 s for an answer that comes behind everything unread.
    ///
    /// # Errors
    ///
    /// The terminal's size cannot be read, or the writer has stopped.
    pub fn clear(&mut self) -> io::Result<()> {
        let size = self.screen.size()?;
        self.screen.resize(size.into())
    }

    /// The writer the screen's bytes go through.
    pub fn writer(&self) -> &crate::writer::Writer {
        &self.writer
    }

    /// Put `sequence` on the wire, outside the buffer.
    ///
    /// For an escape that draws nothing and so owns no cell. It could not go
    /// through the painter in any case: `ratatui`'s `set_stringn` drops a
    /// grapheme containing a control character, which is spec §11.2 B8's
    /// finding. Queued on the writer after the frames before it, so it cannot
    /// interleave with one.
    ///
    /// # Errors
    ///
    /// The writer has stopped.
    pub fn send(&mut self, sequence: &str) -> io::Result<()> {
        self.sends.send(sequence.as_bytes())
    }

    /// Queue a Kitty image's chunks on the writer's graphics lane.
    ///
    /// # Errors
    ///
    /// The writer has stopped.
    pub fn upload(&mut self, upload: crate::writer::Upload) -> io::Result<()> {
        self.sends.upload(upload)
    }

    /// Delete Kitty image `id` with `bytes`, after stopping its upload.
    ///
    /// # Errors
    ///
    /// The writer has stopped.
    pub fn delete(&mut self, id: u32, bytes: String) -> io::Result<()> {
        self.sends.delete(id, bytes.into_bytes())
    }
}

/// Refuse a standard output that is not a terminal.
fn check_drawable(is_terminal: bool) -> io::Result<()> {
    if is_terminal {
        Ok(())
    } else {
        Err(io::Error::other(
            "standard output is not a terminal, so there is nothing to draw on",
        ))
    }
}

/// For a test in a child process: take the terminal, hand the writer a frame
/// that opens a Kitty image and never ends it, and panic while it is written.
#[doc(hidden)]
pub fn panic_mid_frame() {
    install_panic_hook();
    let mut session = Session::enter(crate::writer::Wakes::none()).expect("take the terminal");
    let mut frame = b"\x1b_Ga=t,f=32,s=400,v=400,i=77,q=2,m=1;".to_vec();
    frame.extend(std::iter::repeat_n(b'A', 300_000));
    let out = session.screen().backend_mut();
    out.write_all(&frame).expect("hand over the frame");
    out.flush().expect("hand over the frame");
    std::thread::sleep(std::time::Duration::from_millis(150));
    panic!("mid-frame on purpose");
}

/// For a test in a child process: take the terminal, start an upload of
/// Kitty image 4242 too large to go out at once, and panic while it is part sent.
#[doc(hidden)]
pub fn panic_mid_upload() {
    let rgba: Vec<u8> = (0..400u32 * 400 * 4)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    let _held = upload_and_wait(&rgba, (400, 400), 4242);
    panic!("mid-upload on purpose");
}

/// For a test in a child process: send Kitty image 4343 whole, then panic.
#[doc(hidden)]
pub fn panic_after_upload() {
    let session = upload_and_wait(&[7; 16 * 16 * 4], (16, 16), 4343);
    let _ = session.writer().drain(std::time::Duration::from_secs(2));
    panic!("after an upload on purpose");
}

/// Take the terminal with the panic hook in place, hand the writer `rgba` as
/// Kitty image `id`, and give it a moment.
fn upload_and_wait(rgba: &[u8], pixels: (u32, u32), id: u32) -> Session {
    install_panic_hook();
    let mut session = Session::enter(crate::writer::Wakes::none()).expect("take the terminal");
    let image = crate::kitty::Image::new(
        rgba,
        pixels,
        ratatui::layout::Size::new(40, 20),
        id,
        false,
        false,
    );
    session
        .upload(image.upload().expect("an upload"))
        .expect("hand over the upload");
    std::thread::sleep(std::time::Duration::from_millis(150));
    session
}

/// For a test: whether standard output is nonblocking before the writer opens
/// its own descriptor, and while it holds it.
///
/// # Panics
///
/// Standard output is not a terminal.
#[doc(hidden)]
#[cfg(unix)]
pub fn output_flags() -> (bool, bool) {
    let blocking = || {
        rustix::fs::fcntl_getfl(std::io::stdout())
            .expect("read stdout's flags")
            .contains(rustix::fs::OFlags::NONBLOCK)
    };
    let before = blocking();
    let session = Session::enter(crate::writer::Wakes::none()).expect("take the terminal");
    let during = blocking();
    drop(session);
    (before, during)
}

/// Chain a restore onto the panic hook, once per process.
fn install_hook() {
    // Under the pane's own, so the pane ends the process whoever started it.
    install_abort_hook();
    install_hook_in(&HOOK, || {
        crate::writer::poison();
        // A panic skips the drop that would have deleted the pane's images.
        give_back_all(&mut Crossterm::on_terminal(), TAKEOVER.len(), true);
    });
}

/// Chain `restore` onto the panic hook, at most once per `once`. A panic a
/// catch is waiting for is left to it.
fn install_hook_in(once: &Once, restore: impl Fn() + Send + Sync + 'static) {
    once.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if vigia_core::left_to_catch(info) {
                return;
            }
            on_panic(&restore, &previous, info);
        }));
    });
}

/// The panic hook every mode starts with: report the panic, then end the
/// process, unless a catch is waiting for it. The release build unwinds only for
/// those catches; a thread that died quietly would leave a process that looks
/// alive. It writes nothing to stdout, which `vigia mcp` speaks JSON on.
pub fn install_abort_hook() {
    static BASE: Once = Once::new();
    BASE.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if vigia_core::left_to_catch(info) {
                return;
            }
            previous(info);
            std::process::abort();
        }));
    });
}

/// The panic hook `run` installs, for a test that needs it in a child.
#[doc(hidden)]
pub fn install_panic_hook() {
    install_hook();
}

/// The order the panic path runs in: restore, then whatever hook was there.
fn on_panic<T>(restore: impl Fn(), previous: impl Fn(T), info: T) {
    restore();
    previous(info);
}

/// Which side of the luminance line the terminal's background sits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Background {
    /// Luminance at or below the line: the showcase dark palette fits.
    Dark,
    /// Above it: the light palette does.
    Light,
}

impl Background {
    /// Which side of the line `rgb` sits on.
    pub fn of((r, g, b): (u8, u8, u8)) -> Self {
        let luminance = 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b);
        if luminance > 127.5 {
            Self::Light
        } else {
            Self::Dark
        }
    }
}

/// The colours a terminal reported for itself: its background, its default
/// foreground, and the sixteen entries of its palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colours {
    /// OSC 11.
    pub background: (u8, u8, u8),
    /// OSC 10, when the terminal answered it.
    pub foreground: Option<(u8, u8, u8)>,
    /// OSC 4, by index, for each entry the terminal answered.
    pub ansi: [Option<(u8, u8, u8)>; 16],
}

/// The `rgb:` colour that follows `marker` in `text`, each channel scaled to a
/// byte whatever width the terminal wrote it at.
fn rgb_after(text: &str, marker: &str) -> Option<(u8, u8, u8)> {
    let at = text.find(marker)?;
    let body = text[at + marker.len()..].strip_prefix("rgb:")?;
    let end = body.find(['\u{7}', '\u{1b}']).unwrap_or(body.len());
    let mut channels = body[..end].split('/');
    let mut channel = || -> Option<u8> {
        let raw = channels.next()?.trim();
        if raw.is_empty() || raw.len() > 4 || !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let value = u32::from_str_radix(raw, 16).ok()?;
        let ceiling = 16u32.pow(raw.len() as u32) - 1;
        u8::try_from((value * 255 + ceiling / 2) / ceiling).ok()
    };
    Some((channel()?, channel()?, channel()?))
}

/// Classify an OSC 11 reply, or say it is not one.
pub fn background_of(reply: &[u8]) -> Option<Background> {
    let text = std::str::from_utf8(reply).ok()?;
    Some(Background::of(rgb_after(text, "]11;")?))
}

/// Every colour a terminal's reply carries, or `None` without a background.
pub fn colours_of(reply: &[u8]) -> Option<Colours> {
    let text = std::str::from_utf8(reply).ok()?;
    let mut ansi = [None; 16];
    for (index, entry) in ansi.iter_mut().enumerate() {
        *entry = rgb_after(text, &format!("]4;{index};"));
    }
    Some(Colours {
        background: rgb_after(text, "]11;")?,
        foreground: rgb_after(text, "]10;"),
        ansi,
    })
}

/// Whether `reply` holds a whole primary device attributes answer.
#[cfg(any(unix, test))]
fn attributes_in(reply: &[u8]) -> bool {
    reply
        .array_windows()
        .position(|w| w == b"\x1b[?")
        .is_some_and(|at| reply[at..].contains(&b'c'))
}

/// What to send: the background query, and with `palette` the foreground, the
/// sixteen entries and a device attributes query behind them.
#[cfg(any(unix, test))]
fn query(palette: bool) -> Vec<u8> {
    let mut query = b"\x1b]11;?\x1b\\".to_vec();
    if palette {
        query.extend_from_slice(b"\x1b]10;?\x1b\\");
        for index in 0..16 {
            query.extend_from_slice(format!("\x1b]4;{index};?\x1b\\").as_bytes());
        }
        query.extend_from_slice(b"\x1b[c");
    }
    query
}

/// Whether a reply to [`query`] is complete.
#[cfg(any(unix, test))]
fn answered(reply: &[u8], palette: bool) -> bool {
    if palette {
        // Every terminal answers device attributes, and in order, so a terminal
        // that ignored the colour queries costs one round trip, not the timeout.
        attributes_in(reply)
    } else {
        reply.contains(&0x07) || reply.array_windows().any(|w| w == b"\x1b\\")
    }
}

/// How long the background query waits for a first answer.
#[doc(hidden)]
pub const BACKGROUND_WAIT: std::time::Duration = std::time::Duration::from_millis(150);

/// Between reads of a terminal that `poll` cannot see.
#[cfg(unix)]
const UNPOLLED: std::time::Duration = std::time::Duration::from_millis(5);

/// How long a terminal that has begun answering the palette is given to finish.
#[doc(hidden)]
pub const ANSWERING: std::time::Duration = std::time::Duration::from_secs(1);

/// How long [`ask`] waits in all. A terminal that has begun answering the
/// palette is waited on to the end: an answer left unread reaches the event
/// reader as keystrokes.
#[cfg(any(unix, test))]
fn wait_limit(palette: bool, begun: bool, timeout: std::time::Duration) -> std::time::Duration {
    if palette && begun { ANSWERING } else { timeout }
}

/// Ask the terminal its background colour, and with `palette` its foreground
/// and sixteen entries too, waiting at most `timeout` for a first answer. The
/// raw reply.
#[cfg(unix)]
#[doc(hidden)]
pub fn ask(timeout: std::time::Duration, palette: bool) -> Vec<u8> {
    let mut reply = Vec::with_capacity(if palette { 512 } else { 64 });
    let Some((input, output)) = query_stdio() else {
        return reply;
    };
    let raw = ratatui::crossterm::terminal::is_raw_mode_enabled().unwrap_or(false);
    if !raw && ratatui::crossterm::terminal::enable_raw_mode().is_err() {
        return reply;
    }
    let _ = (|| {
        let query = query(palette);
        let mut sent = 0;
        while sent < query.len() {
            match rustix::io::retry_on_intr(|| rustix::io::write(&output, &query[sent..])) {
                Ok(0) | Err(_) => return None,
                Ok(wrote) => sent += wrote,
            }
        }
        // Cleared once `poll` cannot see the descriptor.
        let mut polling = true;
        let start = std::time::Instant::now();
        loop {
            let deadline = start + wait_limit(palette, !reply.is_empty(), timeout);
            let now = std::time::Instant::now();
            if now >= deadline {
                return Some(());
            }
            if polling {
                let mut fds = [rustix::event::PollFd::new(
                    &input,
                    rustix::event::PollFlags::IN,
                )];
                let wait = (deadline - now).try_into().ok()?;
                let waited =
                    rustix::io::retry_on_intr(|| rustix::event::poll(&mut fds, Some(&wait)))
                        .ok()?;
                if waited == 0 {
                    continue;
                }
                let revents = fds[0].revents();
                if revents.contains(rustix::event::PollFlags::NVAL) {
                    // macOS on `/dev/tty`: read without blocking instead. The
                    // flag is cleared again below, since stdin can share it.
                    rustix::io::ioctl_fionbio(&input, true).ok()?;
                    polling = false;
                    continue;
                }
                if !revents.contains(rustix::event::PollFlags::IN) {
                    return Some(());
                }
            }
            let mut buffer = [0u8; 256];
            let read = match rustix::io::retry_on_intr(|| rustix::io::read(&input, &mut buffer)) {
                Ok(0) => return Some(()),
                Ok(read) => read,
                Err(rustix::io::Errno::AGAIN) => {
                    std::thread::sleep(UNPOLLED.min(deadline - now));
                    continue;
                }
                Err(_) => return Some(()),
            };
            reply.extend_from_slice(&buffer[..read]);
            if answered(&reply, palette) {
                return Some(());
            }
        }
    })();
    let _ = rustix::io::ioctl_fionbio(&input, false);
    if !raw {
        let _ = ratatui::crossterm::terminal::disable_raw_mode();
    }
    reply
}

/// The Windows half: no query, no answer, today's posture.
#[cfg(not(unix))]
#[doc(hidden)]
pub fn ask(_timeout: std::time::Duration, _palette: bool) -> Vec<u8> {
    Vec::new()
}

/// Have the event reader told again of input that it left unread. Linux wakes who
/// waits on a terminal when its attributes are set, to the same ones too. Dropping
/// the input instead would leave half a character in the reader.
pub fn wake_unread() {
    #[cfg(unix)]
    if let Some((input, _)) = query_stdio()
        && rustix::io::ioctl_fionread(&input).is_ok_and(|unread| unread > 0)
        && let Ok(now) = rustix::termios::tcgetattr(&input)
    {
        let _ = rustix::termios::tcsetattr(&input, rustix::termios::OptionalActions::Now, &now);
    }
}

/// How long the picture query waits for the terminal's status answer, which
/// ends it. On Unix it asks only a terminal that answered the background query,
/// so it gives it `ANSWERING`, the wait a palette answer that has begun gets.
/// Windows asks blind, so it waits the background query's first wait.
pub const PICTURES_WAIT: std::time::Duration = if cfg!(unix) {
    ANSWERING
} else {
    BACKGROUND_WAIT
};

/// Ask the terminal which image protocol it draws and its cell size in pixels,
/// through `ratatui-image`'s own query, or with `ask` false give the half-blocks
/// answer without asking. Called in raw mode: the crate leaves its own on when
/// its query times out, and only the session's exit undoes it.
#[doc(hidden)]
pub fn picker(ask: bool) -> (ratatui_image::picker::Picker, crate::pictures::Answer) {
    use ratatui_image::picker::{Capability, Picker, cap_parser::QueryStdioOptions};
    let unknown = || (Picker::halfblocks(), crate::pictures::Answer::default());
    // On macOS the crate's query cannot read `/dev/tty`, so its answer would
    // be left for the event reader.
    let terminal = io::stdin().is_terminal() && stdout().is_terminal();
    if !ask || (cfg!(target_os = "macos") && !terminal) {
        return unknown();
    }
    debug_assert!(
        ratatui::crossterm::terminal::is_raw_mode_enabled().unwrap_or(false),
        "the picture query ran outside raw mode"
    );
    let options = QueryStdioOptions {
        timeout_ms: PICTURES_WAIT.as_millis() as i32,
        #[cfg(unix)]
        stdio: query_stdio(),
        // The terminal's parse of a transmit is what a scroll waits on, and the
        // deflate runs on a picture builder.
        kitty_compression: true,
        ..QueryStdioOptions::default()
    };
    let Ok(picker) = Picker::from_query_stdio_with_options(options) else {
        return unknown();
    };
    let font = picker.font_size();
    if font.width == 0 || font.height == 0 {
        return unknown();
    }
    let caps = picker.capabilities();
    // The terminal's own size in pixels, which the crate's fallback reads too.
    let sized = ratatui::crossterm::terminal::window_size()
        .is_ok_and(|size| size.width > 0 && size.height > 0 && size.columns > 0 && size.rows > 0);
    let heard = caps
        .iter()
        .any(|cap| matches!(cap, Capability::CellSize(Some(_))));
    let answer = crate::pictures::Answer {
        kitty: caps.contains(&Capability::Kitty),
        sixel: caps.contains(&Capability::Sixel),
        cell: sized || heard,
        heard,
    };
    (picker, answer)
}

/// The descriptors the startup queries read and write: the terminal's own when
/// both ends are one, else `/dev/tty`. macOS answers `poll` on `/dev/tty` with
/// `POLLNVAL`, which [`ask`] reads around and the picture query cannot.
#[cfg(unix)]
fn query_stdio() -> Option<(std::os::fd::OwnedFd, std::os::fd::OwnedFd)> {
    use std::os::fd::AsFd;
    let (stdin, stdout) = (io::stdin(), stdout());
    if stdin.is_terminal() && stdout.is_terminal() {
        return Some((
            stdin.as_fd().try_clone_to_owned().ok()?,
            stdout.as_fd().try_clone_to_owned().ok()?,
        ));
    }
    ratatui_image::picker::cap_parser::QueryStdioOptions::stdio_dev_tty().ok()
}

#[cfg(test)]
mod background_tests {
    use super::{ANSWERING, Background, answered, background_of, colours_of, query, wait_limit};

    #[test]
    fn every_reply_shape_the_matrix_saw_classifies() {
        // Four-digit channels, ESC-backslash terminated: the common shape.
        assert_eq!(
            background_of(b"\x1b]11;rgb:0d0d/1111/1717\x1b\\"),
            Some(Background::Dark)
        );
        // BEL terminated, light.
        assert_eq!(
            background_of(b"\x1b]11;rgb:ffff/ffff/eeee\x07"),
            Some(Background::Light)
        );
        // Two-digit channels scale by their own width.
        assert_eq!(
            background_of(b"\x1b]11;rgb:ff/ff/ff\x07"),
            Some(Background::Light)
        );
        assert_eq!(
            background_of(b"\x1b]11;rgb:00/00/00\x07"),
            Some(Background::Dark)
        );
        // The boundary leans dark: a gray at exactly one half is not light.
        assert_eq!(
            background_of(b"\x1b]11;rgb:8000/8000/8000\x07"),
            Some(Background::Light),
            "0x8000 of 0xffff is just past one half"
        );
    }

    #[test]
    fn garbage_and_truncation_answer_nothing() {
        assert_eq!(background_of(b""), None);
        assert_eq!(background_of(b"\x1b]11;rgb:"), None);
        assert_eq!(background_of(b"\x1b]11;rgb:zz/zz/zz\x07"), None);
        assert_eq!(
            background_of(b"\x1b]11;rgb:ff/ff\x07"),
            None,
            "two channels are not three"
        );
        assert_eq!(
            background_of(b"\x1b]10;rgb:ff/ff/ff\x07"),
            None,
            "OSC 10 is the foreground"
        );
        assert_eq!(background_of(b"hello"), None);
        assert_eq!(
            background_of(b"\x1b]11;rgb:fffff/ffff/ffff\x07"),
            None,
            "five digits is no channel the protocol has"
        );
    }

    #[test]
    fn palette_reply_parses() {
        let mut reply = b"\x1b]11;rgb:1e1e/1e1e/1e1e\x1b\\\x1b]10;rgb:cccc/cccc/cccc\x07".to_vec();
        reply.extend_from_slice(b"\x1b]4;1;rgb:cd/31/31\x07\x1b]4;2;rgb:0d0d/bcbc/7979\x1b\\");
        reply.extend_from_slice(b"\x1b]4;12;rgb:3b/8e/ea\x07\x1b[?62;22c");
        let palette = colours_of(&reply).expect("a background answered");

        assert_eq!(palette.background, (0x1e, 0x1e, 0x1e));
        assert_eq!(palette.foreground, Some((0xcc, 0xcc, 0xcc)));
        assert_eq!(palette.ansi[1], Some((0xcd, 0x31, 0x31)));
        assert_eq!(palette.ansi[2], Some((0x0d, 0xbc, 0x79)));
        assert_eq!(
            palette.ansi[12],
            Some((0x3b, 0x8e, 0xea)),
            "entry 12 was read as entry 1"
        );
        assert_eq!(
            palette.ansi[0], None,
            "an entry nobody answered has a colour"
        );
        assert!(
            answered(&reply, true),
            "the attributes answer did not end the wait"
        );
    }

    #[test]
    fn palette_needs_background() {
        assert_eq!(colours_of(b"\x1b]10;rgb:cc/cc/cc\x07\x1b[?1;2c"), None);
        assert_eq!(colours_of(b""), None);
    }

    #[test]
    fn palette_query_shape() {
        let asked = String::from_utf8(query(true)).expect("ascii");
        assert!(
            asked.starts_with("\x1b]11;?"),
            "the background is not asked first"
        );
        assert_eq!(asked.matches("\x1b]4;").count(), 16);
        assert!(asked.contains("\x1b]10;?"));
        assert!(
            asked.ends_with("\x1b[c"),
            "nothing marks the end of the answers"
        );
        assert_eq!(query(false), b"\x1b]11;?\x1b\\", "the default query grew");

        // The colour replies alone do not end a palette wait: more are coming.
        assert!(!answered(b"\x1b]11;rgb:00/00/00\x07", true));
        assert!(answered(b"\x1b]11;rgb:00/00/00\x07", false));
    }

    #[test]
    fn answering_is_waited() {
        let timeout = std::time::Duration::from_millis(150);
        assert_eq!(
            wait_limit(true, true, timeout),
            ANSWERING,
            "a half-read palette was cut off"
        );
        assert_eq!(
            wait_limit(true, false, timeout),
            timeout,
            "a silent terminal was waited on"
        );
        assert_eq!(
            wait_limit(false, true, timeout),
            timeout,
            "the default query grew a wait"
        );
    }
}

#[cfg(test)]
mod tests {
    //! I8, as the policy it is.

    use std::sync::{Arc, Mutex};

    use ratatui::crossterm::Command;

    use super::*;

    /// What a [`Recorder`] saw, in the order it happened.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Event {
        Took(Step),
        GaveBack(Step),
    }

    /// A console that records instead of acting, and can be told to fail.
    #[derive(Clone)]
    struct Recorder {
        log: Arc<Mutex<Vec<Event>>>,
        /// The index into [`TAKEOVER`] whose `take` fails, if any.
        fail_at: Option<usize>,
        /// Calls to [`Console::take`] so far, including the one that fails.
        attempts: usize,
    }

    impl Recorder {
        fn new() -> Self {
            Self {
                log: Arc::new(Mutex::new(Vec::new())),
                fail_at: None,
                attempts: 0,
            }
        }

        fn failing_at(index: usize) -> Self {
            Self {
                fail_at: Some(index),
                ..Self::new()
            }
        }

        fn events(&self) -> Vec<Event> {
            self.log.lock().expect("log").clone()
        }

        fn took(&self) -> Vec<Step> {
            self.events()
                .into_iter()
                .filter_map(|e| match e {
                    Event::Took(step) => Some(step),
                    Event::GaveBack(_) => None,
                })
                .collect()
        }

        fn gave_back(&self) -> Vec<Step> {
            self.events()
                .into_iter()
                .filter_map(|e| match e {
                    Event::GaveBack(step) => Some(step),
                    Event::Took(_) => None,
                })
                .collect()
        }
    }

    /// The message the injected failure carries, so a test can tell it apart from
    /// an error the code invented.
    const INJECTED: &str = "injected by the recorder";

    impl Session {
        /// A session that writes to `out` and takes no terminal. It has no size to
        /// ask for, so [`Session::clear`] fails.
        pub(crate) fn over(
            out: impl crate::writer::Out + Send + 'static,
            area: ratatui::layout::Rect,
            wakes: crate::writer::Wakes,
        ) -> io::Result<Self> {
            // Without a console crossterm writes no escapes on Windows.
            #[cfg(windows)]
            ensure_console();
            let writer = crate::writer::Writer::start(out, wakes);
            let options = ratatui::TerminalOptions {
                viewport: ratatui::Viewport::Fixed(area),
            };
            let screen = Terminal::with_options(CrosstermBackend::new(writer.sink()), options)?;
            Ok(Self {
                screen,
                sends: writer.sink(),
                writer,
                _takeover: None,
            })
        }
    }

    impl Console for Recorder {
        fn take(&mut self, step: Step) -> io::Result<()> {
            let at = self.attempts;
            self.attempts += 1;
            if self.fail_at == Some(at) {
                return Err(io::Error::other(INJECTED));
            }
            self.log.lock().expect("log").push(Event::Took(step));
            Ok(())
        }

        fn give_back(&mut self, step: Step) {
            self.log.lock().expect("log").push(Event::GaveBack(step));
        }
    }

    // ---- 1. The policy ----------------------------------------------------

    #[test]
    fn takeover_order_is_raw_mode_first_then_the_screen() {
        let recorder = Recorder::new();
        let takeover = Takeover::take(recorder.clone()).expect("take");

        assert_eq!(
            recorder.took(),
            TAKEOVER.to_vec(),
            "the takeover did not walk TAKEOVER in order"
        );
        assert_eq!(takeover.taken, TAKEOVER.len());
        assert!(
            recorder.gave_back().is_empty(),
            "a live takeover gave something back"
        );
    }

    #[test]
    fn giving_back_is_the_exact_reverse_of_taking() {
        let recorder = Recorder::new();
        let takeover = Takeover::take(recorder.clone()).expect("take");
        // Derived from what was actually taken rather than restated as a literal,
        // so adding a step to TAKEOVER cannot leave this test asserting the old
        // list while looking green.
        let mut expected = recorder.took();
        expected.reverse();
        assert!(!expected.is_empty(), "nothing was taken to give back");

        drop(takeover);

        assert_eq!(
            recorder.gave_back(),
            expected,
            "giving back is not the reverse of taking"
        );
    }

    #[test]
    fn a_failure_part_way_through_gives_back_only_what_was_taken() {
        // Every failure point, not one: the interesting bug is off by one, and a
        // single k can miss it in whichever direction k happens to sit.
        for k in 0..TAKEOVER.len() {
            let recorder = Recorder::failing_at(k);
            // `let ... else` rather than `expect_err`, which needs the `Ok` side
            // to be `Debug`: a `Takeover` owns a `Console`, and neither is.
            let Err(error) = Takeover::take(recorder.clone()) else {
                panic!("failure at {k} was not reported");
            };

            assert_eq!(
                error.to_string(),
                INJECTED,
                "failure at {k} reported an error the takeover invented"
            );
            assert_eq!(
                recorder.took(),
                TAKEOVER[..k].to_vec(),
                "failure at {k} took the wrong steps"
            );

            let mut expected = TAKEOVER[..k].to_vec();
            expected.reverse();
            assert_eq!(
                recorder.gave_back(),
                expected,
                "failure at {k} gave back the wrong steps"
            );
        }
    }

    #[test]
    fn nothing_is_given_back_when_nothing_was_taken() {
        let recorder = Recorder::failing_at(0);
        let Err(_) = Takeover::take(recorder.clone()) else {
            panic!("the first step was told to fail and did not");
        };

        assert!(
            recorder.events().is_empty(),
            "a takeover that never started still touched the terminal: {:?}",
            recorder.events()
        );
    }

    #[test]
    fn a_takeover_gives_the_terminal_back_exactly_once() {
        let recorder = Recorder::new();
        drop(Takeover::take(recorder.clone()).expect("take"));

        let gave_back = recorder.gave_back();
        assert_eq!(
            gave_back.len(),
            TAKEOVER.len(),
            "expected one give-back per step, got {gave_back:?}"
        );
        for step in TAKEOVER {
            assert_eq!(
                gave_back.iter().filter(|s| **s == step).count(),
                1,
                "{step:?} was not given back exactly once"
            );
        }
    }

    // ---- 2. The panic path ------------------------------------------------

    #[test]
    fn the_panic_hook_restores_before_it_defers_to_the_previous_hook() {
        let order = Arc::new(Mutex::new(Vec::new()));

        let restore = {
            let order = Arc::clone(&order);
            move || order.lock().expect("order").push("restore".to_owned())
        };
        let previous = {
            let order = Arc::clone(&order);
            move |what: &str| order.lock().expect("order").push(what.to_owned())
        };

        on_panic(restore, previous, "previous hook");

        // Restore first is not cosmetic: the previous hook is what prints the
        // panic message, and a message printed into the alternate screen in raw
        // mode is a message the reader never sees.
        assert_eq!(
            *order.lock().expect("order"),
            vec!["restore", "previous hook"]
        );
    }

    #[test]
    fn the_panic_hook_gives_back_everything_in_reverse() {
        // What the hook does, minus which console it writes to.
        let mut recorder = Recorder::new();
        give_back_all(&mut recorder, TAKEOVER.len(), false);

        let mut expected = TAKEOVER.to_vec();
        expected.reverse();
        assert_eq!(recorder.gave_back(), expected);
        assert!(
            recorder.took().is_empty(),
            "restoring took something instead"
        );
    }

    #[test]
    fn two_installs_leave_one_restore_on_the_panic_path() {
        // The only test that touches the process-global panic hook, and it is one
        // test for that reason: `set_hook` is process-wide, so splitting this
        // across two tests would have them racing each other under the default
        // parallel harness.
        let restores = Arc::new(Mutex::new(0usize));

        // Silence the hook that is already there *before* chaining onto it. The chain
        // defers to whatever it replaced, and what it replaced would print a backtrace
        // for a panic this test causes deliberately.
        let real = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));

        // Counted per thread, not per process. The hook is global for as long as this
        // test holds it, so a *different* test failing in that window would run this
        // restore too and report a second failure here, pointing at code that is fine.
        let me = std::thread::current().id();

        let once = Once::new();
        for _ in 0..2 {
            let restores = Arc::clone(&restores);
            install_hook_in(&once, move || {
                if std::thread::current().id() == me {
                    *restores.lock().expect("count") += 1;
                }
            });
        }

        let panicked = std::panic::catch_unwind(|| panic!("on purpose")).is_err();

        // The process's own hook goes back before anything is asserted. A failing
        // assertion below panics, and panicking while the chained hook is still
        // installed would run the restore counter again on the way out.
        std::panic::set_hook(real);

        // Read out, then assert.
        let count = *restores.lock().expect("count");

        assert!(panicked, "the panic did not happen, so nothing was proven");
        assert_eq!(
            count, 1,
            "a second install nested the restore inside itself"
        );
    }

    // ---- 3. The adapter ---------------------------------------------------

    fn ansi(command: &impl Command) -> String {
        let mut rendered = String::new();
        command.write_ansi(&mut rendered).expect("write_ansi");
        rendered
    }

    #[test]
    fn every_command_is_the_escape_sequence_it_is_named_for() {
        // The oracle is DEC's own private mode numbers, not crossterm restating itself:
        // 1049 is the alternate screen buffer, 25 is cursor visibility,
        // 1000/1002/1003/1015/1006 are the mouse reporting modes, and 1004 is focus
        // reporting.
        assert_eq!(ansi(&EnterAlternateScreen), "\x1b[?1049h");
        assert_eq!(ansi(&LeaveAlternateScreen), "\x1b[?1049l");
        assert_eq!(ansi(&Hide), "\x1b[?25l");
        assert_eq!(ansi(&Show), "\x1b[?25h");
        assert_eq!(
            ansi(&EnableMouseCapture),
            "\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1015h\x1b[?1006h"
        );
        assert_eq!(ansi(&EnableFocusChange), "\x1b[?1004h");
        assert_eq!(ansi(&DisableFocusChange), "\x1b[?1004l");
    }

    #[cfg(unix)]
    #[test]
    fn takes_bracketed_paste() {
        // A terminal marks a paste only for a program that asked, so without this
        // a paste arrives as keys and runs as commands.
        let mut console = Crossterm { out: Vec::new() };
        for step in TAKEOVER.iter().filter(|step| **step != Step::RawMode) {
            console.take(*step).expect("take");
        }
        let taken = String::from_utf8(console.out).expect("utf8");
        assert!(
            modes(&taken).contains(&(2004, true)),
            "the takeover does not ask for bracketed paste: {taken:?}"
        );
    }

    #[test]
    fn the_takeover_takes_every_step_there_is() {
        // The assertion no other gate here can make, and it is general on purpose.
        const EVERY: [Step; 6] = [
            Step::RawMode,
            Step::AlternateScreen,
            Step::MouseCapture,
            Step::FocusChange,
            Step::BracketedPaste,
            Step::Cursor,
        ];
        for step in EVERY {
            // Exhaustive by construction: adding a variant to `Step` without
            // adding it to `EVERY` is a non-exhaustive-match error right here.
            let named = match step {
                Step::RawMode => "raw mode, without which keys arrive line-buffered",
                Step::AlternateScreen => {
                    "the alternate screen, without which a reader loses scrollback"
                }
                Step::MouseCapture => "mouse reporting, which spec §4 puts in scope for the wheel",
                Step::FocusChange => "focus reporting, the middle rung of 11.1's clearing ladder",
                Step::BracketedPaste => "bracketed paste, without which a paste runs as keys",
                Step::Cursor => "the cursor, which a monitor never places anywhere meaningful",
            };
            assert!(
                TAKEOVER.contains(&step),
                "the takeover no longer takes {named}"
            );
        }
        assert_eq!(
            TAKEOVER.len(),
            EVERY.len(),
            "TAKEOVER takes a step twice, or takes something not in `Step`"
        );

        // Focus reporting sits with the mouse rather than after the cursor, so
        // the two modes that change how *input* is reported are taken together
        // and given back together.
        let at = |step| {
            TAKEOVER
                .iter()
                .position(|s| *s == step)
                .expect("asserted present above")
        };
        assert!(
            at(Step::MouseCapture) < at(Step::FocusChange),
            "focus reporting is no longer taken beside the mouse"
        );
        assert!(
            at(Step::FocusChange) < at(Step::Cursor),
            "focus reporting is taken after the cursor rather than with the \
             other input modes"
        );
    }

    #[test]
    fn the_mouse_disable_is_the_derived_inverse_of_the_enable() {
        // Derived from the actual enable rather than written out again, so the
        // two cannot be wrong in the same way twice. Mouse capture is the one
        // step that is five modes, which is where an incomplete undo would hide.
        let mut expected: Vec<String> = modes(&ansi(&EnableMouseCapture))
            .into_iter()
            .map(|(number, set)| {
                assert!(set, "the enable reset mode {number} instead of setting it");
                format!("\x1b[?{number}l")
            })
            .collect();
        expected.reverse();

        assert_eq!(ansi(&DisableMouseCapture), expected.concat());
    }

    /// Every `ESC [ ? <number> (h|l)` in `stream`, as `(number, is_set)`.
    fn modes(stream: &str) -> Vec<(u32, bool)> {
        stream
            .split('\x1b')
            .filter_map(|chunk| chunk.strip_prefix("[?"))
            .filter_map(|chunk| {
                let set = chunk.ends_with('h');
                if !set && !chunk.ends_with('l') {
                    return None;
                }
                chunk[..chunk.len() - 1].parse().ok().map(|n| (n, set))
            })
            .collect()
    }

    #[test]
    fn restore_order() {
        // On every platform, Windows included: the restore's first bytes end
        // an escape string a frame may have left open, and the modes follow.
        struct Modes(Crossterm<Vec<u8>>);
        impl Console for Modes {
            fn take(&mut self, step: Step) -> io::Result<()> {
                self.0.take(step)
            }
            fn give_back(&mut self, step: Step) {
                // Raw mode is the real terminal's, not the recorded bytes'.
                if step != Step::RawMode {
                    self.0.give_back(step);
                }
            }
            fn ready(&mut self) {
                self.0.ready();
            }
        }
        let mut console = Modes(Crossterm { out: Vec::new() });
        give_back_all(&mut console, TAKEOVER.len(), false);
        let out = String::from_utf8(console.0.out).expect("utf8");
        assert!(
            out.starts_with("\x1b\\"),
            "the restore did not begin with the string terminator: {out:?}"
        );
        assert!(
            out.len() > crate::writer::STRING_END.len(),
            "no mode was given back after the terminator, so this proves nothing: {out:?}"
        );
    }

    #[test]
    fn the_real_console_gives_back_every_mode_it_set() {
        // What layers 1 and 2 cannot see. A recorder is blind to which crossterm
        // command a step is wired to, so `Step::AlternateScreen` giving back
        // `EnterAlternateScreen` would pass every test above.
        let emitting = || TAKEOVER.iter().filter(|step| **step != Step::RawMode);

        let mut console = Crossterm { out: Vec::new() };
        for step in emitting() {
            console.take(*step).expect("take");
        }
        let taken = String::from_utf8(std::mem::take(&mut console.out)).expect("utf8");

        for step in emitting().rev() {
            console.give_back(*step);
        }
        let given_back = String::from_utf8(console.out).expect("utf8");

        let took = modes(&taken);

        // Non-vacuity. A platform that routed every one of these through a console API
        // would leave both streams empty, and every assertion below would hold over
        // nothing.
        assert!(
            !took.is_empty(),
            "the real console wrote no escape sequences at all, so this proves nothing"
        );

        // The wiring, which is the one thing neither of the other two layers can see.
        assert!(
            took.contains(&(1004, true)),
            "the takeover wrote no `?1004h`, so `Step::FocusChange` is wired to \
             something other than focus reporting: {took:?}"
        );

        // The inverse, derived from what was actually written rather than listed
        // again. Polarity flipped and order reversed, per mode.
        let expected: Vec<(u32, bool)> = took
            .iter()
            .rev()
            .map(|(number, set)| (*number, !set))
            .collect();

        assert_eq!(
            modes(&given_back),
            expected,
            "giving back is not the inverse of taking, mode for mode"
        );
    }

    // ---- The refusal, and the exits ---------------------------------------

    #[test]
    fn a_redirected_stdout_is_refused_and_the_message_says_why() {
        let error = check_drawable(false).expect_err("must refuse");
        assert!(
            error.to_string().contains("not a terminal"),
            "the message does not say why: {error}"
        );

        check_drawable(true).expect("a terminal is drawable");
    }

    /// Every source file the crate ships, for the scans below.
    const SOURCES: [(&str, &str); 80] = [
        ("lib.rs", include_str!("lib.rs")),
        ("main.rs", include_str!("main.rs")),
        ("app.rs", include_str!("app.rs")),
        ("bounded.rs", include_str!("bounded.rs")),
        ("clipboard.rs", include_str!("clipboard.rs")),
        ("colour.rs", include_str!("colour.rs")),
        ("commits.rs", include_str!("commits.rs")),
        ("config.rs", include_str!("config.rs")),
        ("drift.rs", include_str!("drift.rs")),
        ("escapes.rs", include_str!("escapes.rs")),
        ("glyphs.rs", include_str!("glyphs.rs")),
        ("icons.rs", include_str!("icons.rs")),
        ("input.rs", include_str!("input.rs")),
        ("kitty.rs", include_str!("kitty.rs")),
        ("limits.rs", include_str!("limits.rs")),
        ("mcp.rs", include_str!("mcp.rs")),
        ("memory.rs", include_str!("memory.rs")),
        ("menu.rs", include_str!("menu.rs")),
        ("motion.rs", include_str!("motion.rs")),
        ("notes.rs", include_str!("notes.rs")),
        ("pager.rs", include_str!("pager.rs")),
        ("notes_list.rs", include_str!("notes_list.rs")),
        ("quitting.rs", include_str!("quitting.rs")),
        (
            "render/overlay/question.rs",
            include_str!("render/overlay/question.rs"),
        ),
        ("outbox.rs", include_str!("outbox.rs")),
        (
            "render/overlay/notes_list.rs",
            include_str!("render/overlay/notes_list.rs"),
        ),
        ("pictures.rs", include_str!("pictures.rs")),
        ("pictures/pdf.rs", include_str!("pictures/pdf.rs")),
        ("pictures/fuzz.rs", include_str!("pictures/fuzz.rs")),
        ("pictures/nesting.rs", include_str!("pictures/nesting.rs")),
        ("pictures/pool.rs", include_str!("pictures/pool.rs")),
        ("pictures/price.rs", include_str!("pictures/price.rs")),
        ("pictures/visits.rs", include_str!("pictures/visits.rs")),
        ("positions.rs", include_str!("positions.rs")),
        ("post.rs", include_str!("post.rs")),
        ("probe.rs", include_str!("probe.rs")),
        ("process.rs", include_str!("process.rs")),
        ("quote.rs", include_str!("quote.rs")),
        ("render.rs", include_str!("render.rs")),
        ("render/body.rs", include_str!("render/body.rs")),
        ("render/footer.rs", include_str!("render/footer.rs")),
        ("render/header.rs", include_str!("render/header.rs")),
        ("render/layout.rs", include_str!("render/layout.rs")),
        ("render/list.rs", include_str!("render/list.rs")),
        ("render/marks.rs", include_str!("render/marks.rs")),
        ("render/notes.rs", include_str!("render/notes.rs")),
        ("render/overlay.rs", include_str!("render/overlay.rs")),
        (
            "render/overlay/history.rs",
            include_str!("render/overlay/history.rs"),
        ),
        (
            "render/overlay/menu.rs",
            include_str!("render/overlay/menu.rs"),
        ),
        (
            "render/overlay/sheet.rs",
            include_str!("render/overlay/sheet.rs"),
        ),
        (
            "render/overlay/worktrees.rs",
            include_str!("render/overlay/worktrees.rs"),
        ),
        ("render/scrollbar.rs", include_str!("render/scrollbar.rs")),
        ("render/text.rs", include_str!("render/text.rs")),
        ("shell.rs", include_str!("shell.rs")),
        ("shell/footer.rs", include_str!("shell/footer.rs")),
        ("shell/gestures.rs", include_str!("shell/gestures.rs")),
        ("shell/noting.rs", include_str!("shell/noting.rs")),
        ("shell/paint.rs", include_str!("shell/paint.rs")),
        ("shell/settings.rs", include_str!("shell/settings.rs")),
        ("shell/switch.rs", include_str!("shell/switch.rs")),
        ("shell/tests.rs", include_str!("shell/tests.rs")),
        ("shell/tests/drive.rs", include_str!("shell/tests/drive.rs")),
        ("shell/visit.rs", include_str!("shell/visit.rs")),
        ("shell/wake.rs", include_str!("shell/wake.rs")),
        ("signal.rs", include_str!("signal.rs")),
        ("setup.rs", include_str!("setup.rs")),
        ("state.rs", include_str!("state.rs")),
        ("terminal.rs", include_str!("terminal.rs")),
        ("theme.rs", include_str!("theme.rs")),
        ("update.rs", include_str!("update.rs")),
        ("view.rs", include_str!("view.rs")),
        ("view/anchor.rs", include_str!("view/anchor.rs")),
        ("view/blocks.rs", include_str!("view/blocks.rs")),
        ("view/collect.rs", include_str!("view/collect.rs")),
        ("view/heat.rs", include_str!("view/heat.rs")),
        ("view/list.rs", include_str!("view/list.rs")),
        ("view/notes.rs", include_str!("view/notes.rs")),
        ("view/position.rs", include_str!("view/position.rs")),
        ("worked.rs", include_str!("worked.rs")),
        ("worktrees.rs", include_str!("worktrees.rs")),
        ("writer.rs", include_str!("writer.rs")),
    ];

    #[test]
    fn no_stray_writes() {
        // Every byte after the takeover goes through the writer. These may touch
        // standard output themselves: `main.rs` before any takeover, `mcp.rs`,
        // which speaks JSON there and draws nothing, this file's takeover and
        // queries, and the writer.
        const ALLOWED: [&str; 4] = ["main.rs", "mcp.rs", "terminal.rs", "writer.rs"];
        let mut found = Vec::new();
        for (name, source) in SOURCES.iter().filter(|(name, _)| !ALLOWED.contains(name)) {
            // Tests may print: their output is the test runner's, not the pane's.
            let shipped = ["mod tests", "pub(crate) mod tests"]
                .into_iter()
                .filter_map(|tests| source.find(&format!("#[cfg(test)]\n{tests}")))
                .min()
                .map_or(*source, |end| &source[..end]);
            for (n, line) in shipped.lines().enumerate() {
                let code = line.split("//").next().unwrap_or_default();
                for banned in [
                    "stdout()",
                    "execute!(",
                    "print!(",
                    "println!(",
                    "eprint!(",
                    "eprintln!(",
                    // These ask the terminal for its cursor, and wait.
                    "screen().clear()",
                    "get_cursor_position(",
                    "cursor::position(",
                ] {
                    if code.contains(banned) {
                        found.push(format!("{name}:{}: {banned}", n + 1));
                    }
                }
            }
        }
        assert!(
            found.is_empty(),
            "these reach the terminal outside the writer, which can land inside a frame:\n{}",
            found.join("\n")
        );
    }

    #[test]
    fn no_exit_path_in_the_shell_skips_the_destructors() {
        // The structural half of "the terminal is restored on every exit". What makes
        // that true is that every exit drops `Shell`, which owns the `Session`.

        // The list above is checked against the modules each file declares rather
        // than trusted, so a module added later cannot be quietly exempt from the
        // scan.
        let mut declared = 0;
        for (name, source) in SOURCES {
            let folder = match name {
                "lib.rs" | "main.rs" => String::new(),
                _ => format!("{}/", name.strip_suffix(".rs").expect("a .rs file")),
            };
            for module in source
                .lines()
                .map(str::trim)
                // Any visibility counts, or `pub mod foo;` slips past the check that
                // keeps this list honest and the module is silently exempt from the
                // scan below. That is the one way this gate rots quietly.
                .filter_map(|line| line.split_once("mod "))
                .filter(|(seen, _)| seen.is_empty() || seen.starts_with("pub"))
                .filter_map(|(_, rest)| rest.strip_suffix(';'))
            {
                declared += 1;
                let file = format!("{folder}{module}.rs");
                assert!(
                    SOURCES.iter().any(|(name, _)| *name == file),
                    "`mod {module};` in {name} is not scanned; add {file} to SOURCES"
                );
            }
        }
        assert!(declared > 0, "no modules found");

        for (name, source) in SOURCES {
            // Only what ships.
            let shipped = source.split("#[cfg(test)]").next().expect("split");

            // Non-vacuity, per file rather than in aggregate: a path that read
            // nothing would satisfy every assertion below.
            assert!(
                shipped.contains("//!") && shipped.len() > 200,
                "{name} was not read, so scanning it proves nothing"
            );

            for skips in ["process::exit", "process::abort", "mem::forget"] {
                // One abort is the base panic hook's, which the pane's hook runs
                // only after it has restored the terminal.
                let allowed = usize::from(name == "terminal.rs" && skips == "process::abort");
                assert_eq!(
                    shipped.matches(skips).count(),
                    allowed,
                    "{name} calls {skips}, which skips the Drop that restores the terminal"
                );
            }
            if name == "terminal.rs" {
                let hook = shipped
                    .split("pub fn install_abort_hook()")
                    .nth(1)
                    .and_then(|rest| rest.split("\n}\n").next())
                    .expect("install_abort_hook");
                assert!(
                    hook.contains("process::abort"),
                    "the one abort is not in the base panic hook"
                );
            }
        }
    }

    // ---- Beside the layers: the signal, end to end ------------------------

    /// Where the parent tells the child to leave its evidence.
    const CHILD: &str = "VIGIA_SIGNAL_DIR";

    /// The child, by the name the harness selects it with.
    const CHILD_TEST: &str = "terminal::tests::signal_child";

    /// Tells the child to take the wake and then do nothing with it.
    const WEDGE: &str = "VIGIA_SIGNAL_WEDGE";

    /// The child gets a process group of its own, so a control event addressed
    /// to its process id reaches it and nothing else, above all not the runner.
    #[cfg(windows)]
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

    /// A process that arms the real handler, blocks the way the shell blocks, and
    /// leaves the real guard to restore.
    #[test]
    #[ignore = "the parent process delivers the signal this waits for"]
    fn signal_child() {
        let dir = std::env::var(CHILD).unwrap_or_else(|_| {
            panic!(
                "{CHILD} is not set, so this was run directly. It is the body of \
                 `an_external_signal_ends_the_loop_and_the_terminal_goes_back`, which \
                 delivers the signal it waits for; run that instead."
            )
        });
        let dir = std::path::PathBuf::from(dir);

        // The real adapter over a real file, so what lands in it is whatever this
        // platform actually emits rather than what a recorder was told to expect.
        let sink = std::fs::File::create(dir.join("restored")).expect("create the restore sink");

        // The expectation is derived here, in the child, and that placement is the
        // whole of it.
        let mut owed = Crossterm { out: Vec::new() };
        give_back_all(&mut owed, TAKEOVER.len(), false);

        // Non-vacuity, asserted where the fact lives rather than inferred across a
        // process boundary.
        assert!(
            !owed.out.is_empty(),
            "this console emits no escape sequences for the takeover, so the sink \
             would prove nothing"
        );
        std::fs::write(dir.join("owed"), &owed.out).expect("write what is owed");

        let (tx, rx) = std::sync::mpsc::channel();
        crate::signal::forward(tx).expect("arm the signal handler");

        {
            // Built rather than taken, and that is the one departure from the
            // production path. `Takeover::take` would enable raw mode on the console
            // running this test, which layer 3 above rules out in so many words.
            let _takeover = Takeover {
                console: Crossterm { out: sink },
                taken: TAKEOVER.len(),
            };

            // Last of all, so the parent can never signal a process that is not
            // listening yet, and after the guard exists so that what the signal
            // finds is a terminal already owed back.
            std::fs::write(dir.join("ready"), b"armed").expect("write the ready marker");

            // What this borrows from `run`'s loop, and all it borrows: block on the
            // channel, recognise the wake, leave. Everything else there is about
            // frames.
            match rx.recv() {
                Ok(crate::shell::Wake::Signalled) => {}
                Ok(_) => panic!("the forwarder sent a wake that was not the signal"),
                Err(e) => panic!("the forwarder hung up before any signal arrived: {e}"),
            }

            if std::env::var_os(WEDGE).is_some() {
                std::fs::write(dir.join("woke"), b"and did nothing").expect("write woke");
                // Never leaves this scope, so the guard never drops and the
                // terminal is never given back. Exactly the shell the second ask
                // is the floor under.
                loop {
                    std::thread::park();
                }
            }
        }

        // Reachable only once the guard above has dropped, which is what makes
        // this marker evidence about the *restore* rather than about a signal
        // merely arriving.
        std::fs::write(dir.join("dropped"), b"the takeover dropped").expect("write the marker");
    }

    #[test]
    fn an_external_signal_ends_the_loop_and_the_terminal_goes_back() {
        let dir = std::env::temp_dir().join(format!("vigia-signal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create the child's directory");

        // Before the child is spawned, because a child inherits whatever console
        // its parent had at the moment it started. A process with none can be
        // sent no control event, and neither can anything it spawns.
        #[cfg(windows)]
        ensure_console();

        let exe = std::env::current_exe().expect("this test binary's own path");
        let mut command = std::process::Command::new(&exe);
        command
            .args([CHILD_TEST, "--exact", "--ignored", "--nocapture"])
            .args(["--test-threads", "1"])
            .env(CHILD, &dir);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(CREATE_NEW_PROCESS_GROUP);
        }
        let mut child = command.spawn().expect("spawn the signal child");

        if !wait_for(&dir.join("ready")) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the child never armed its handler, so nothing could have been delivered to it");
        }

        if let Err(why) = deliver(child.id()) {
            // A printed skip rather than a pass.
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_dir_all(&dir);
            println!("skipped: {why}");
            return;
        }

        // Bounded, rather than `child.wait()` straight away, which has no timeout: a
        // defect that stopped the wake from ever arriving would leave the child blocked
        // on its `recv` forever and hang this test instead of failing it, and a hang
        // reports the runner rather than the defect.
        let dropped = wait_for(&dir.join("dropped"));
        if !dropped {
            let _ = child.kill();
        }
        let status = child.wait().expect("wait for the signal child");

        // Nothing to undo here, and that is worth one line rather than a
        // defensive `disable_raw_mode()`: the child *builds* its guard instead of
        // taking one, so no process in this test ever enables raw mode, and a
        // call putting the bits back would be the global mutation layer 3
        // refuses.

        // Both facts in one message, in this order and deliberately.
        assert!(
            dropped,
            "the child was signalled and left no marker, so the guard never dropped. \
             It exited {status}, which says whether it hung or failed on its way out"
        );
        assert!(
            status.success(),
            "the signal child exited {status}, so it did not reach the end of its restore"
        );

        // Both sides from the child, for the reason it states where it writes
        // them: the parent is a different process and `crossterm` answers this
        // question once per process.
        let owed = std::fs::read(dir.join("owed")).expect("read what the child owed");
        let written = std::fs::read(dir.join("restored")).expect("read the restore sink");

        // The child refuses to run at all on a console that emits nothing, so an
        // empty pair here is a walk that stopped walking rather than a platform
        // that never wrote.
        assert!(
            !owed.is_empty(),
            "the child recorded nothing owed, which it should have refused to do"
        );
        assert_eq!(
            written, owed,
            "the terminal was not given back the way every other exit gives it back"
        );

        // Left behind on failure on purpose, the way `soak.rs` leaves its
        // worktree: the markers and the sink are the evidence.
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_second_external_signal_kills_a_shell_that_ignored_the_first() {
        // The failing test I8's new by-choice exclusion needs. Spec §11.1 rules
        // that the second ask takes the default disposition: it kills the process and
        // restores nothing.
        let dir = std::env::temp_dir().join(format!("vigia-wedged-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create the child's directory");

        #[cfg(windows)]
        ensure_console();

        let exe = std::env::current_exe().expect("this test binary's own path");
        let mut command = std::process::Command::new(&exe);
        command
            .args([CHILD_TEST, "--exact", "--ignored", "--nocapture"])
            .args(["--test-threads", "1"])
            .env(CHILD, &dir)
            .env(WEDGE, "1");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(CREATE_NEW_PROCESS_GROUP);
        }
        let mut child = command.spawn().expect("spawn the wedged child");

        if !wait_for(&dir.join("ready")) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the child never armed, so nothing could be delivered to it");
        }

        if let Err(why) = deliver(child.id()) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_dir_all(&dir);
            println!("skipped: {why}");
            return;
        }

        // The first ask has to be *consumed* before the second is sent, or this
        // measures two racing first asks rather than an escalation.
        if !wait_for(&dir.join("woke")) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the child never took the first wake, so there was nothing to ignore");
        }

        if let Err(why) = deliver(child.id()) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_dir_all(&dir);
            println!("skipped on the second ask: {why}");
            return;
        }

        // Bounded, because a process that ignores the escalation is the defect this
        // is looking for and `wait()` has no timeout to catch it with.
        let died = wait_for_exit(&mut child);
        if !died {
            let _ = child.kill();
            let _ = child.wait();
            panic!(
                "the child survived a second delivery, so an armed `vigia` is \
                 unkillable short of SIGKILL and the escalation is not working"
            );
        }

        let status = child.wait().expect("wait for the wedged child");
        assert!(
            !status.success(),
            "the child exited cleanly ({status}), so the second ask was answered \
             gracefully rather than taken to the default disposition"
        );
        assert!(
            !dir.join("dropped").exists(),
            "the wedged child restored the terminal, which means it left its loop \
             after all and this test proved nothing about the escalation"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Whether the child is gone, within the same bound [`wait_for`] uses.
    fn wait_for_exit(child: &mut std::process::Child) -> bool {
        for _ in 0..600 {
            match child.try_wait() {
                Ok(Some(_)) => return true,
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
                Err(_) => return false,
            }
        }
        false
    }

    /// Wait for a marker the child writes.
    fn wait_for(marker: &std::path::Path) -> bool {
        for _ in 0..600 {
            if marker.exists() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        marker.exists()
    }

    /// Deliver the signal, or say why it could not be.
    #[cfg(unix)]
    fn deliver(pid: u32) -> Result<(), String> {
        // Shelling out rather than taking `libc` as a dev-dependency, the same
        // choice the fixtures make with `git`, and for the same reason: it keeps
        // the dependency list exactly what the spec names.
        let out = std::process::Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .output()
            .map_err(|e| format!("`kill` could not be run: {e}"))?;

        if out.status.success() {
            Ok(())
        } else {
            Err(format!(
                "`kill -TERM {pid}` failed ({}): {}",
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            ))
        }
    }

    /// Deliver the signal, or say why it could not be.
    #[cfg(windows)]
    #[expect(unsafe_code, reason = "a Win32 call")]
    fn deliver(pid: u32) -> Result<(), String> {
        // SAFETY: an FFI call taking two integers. `pid` is a process group id
        // here because the child was created as a group of its own.
        let sent = unsafe {
            windows_sys::Win32::System::Console::GenerateConsoleCtrlEvent(
                windows_sys::Win32::System::Console::CTRL_BREAK_EVENT,
                pid,
            )
        };

        if sent != 0 {
            Ok(())
        } else {
            Err(format!(
                "GenerateConsoleCtrlEvent could not reach process group {pid}: {}",
                std::io::Error::last_os_error()
            ))
        }
    }

    /// Make sure this process has a console.
    #[cfg(windows)]
    #[expect(unsafe_code, reason = "a Win32 call")]
    fn ensure_console() {
        // SAFETY: an FFI call taking nothing. Failure is the ordinary case and
        // means a console was already attached.
        unsafe {
            windows_sys::Win32::System::Console::AllocConsole();
        }
    }
}
