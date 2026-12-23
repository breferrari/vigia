//! A terminal that takes what the pane writes at a set rate and pays for its
//! graphics commands, and keeps the screen and the images they leave.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The character kitty reserves for an image's cells.
const PLACEHOLDER: char = '\u{10EEEE}';

/// How a terminal takes what it is sent.
#[derive(Debug, Clone, Copy)]
pub struct Pace {
    /// Bytes read in a second.
    pub rate: f64,
    /// Charged for each placement, delete and upload.
    pub command: Duration,
}

/// Nanoseconds on the clock the pane's marks are taken on.
pub fn now() -> u64 {
    clock(libc::CLOCK_MONOTONIC)
}

/// Nanoseconds on `id`'s clock.
pub fn clock(id: libc::clockid_t) -> u64 {
    let mut at = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: a valid out-pointer, and a clock both platforms have.
    unsafe { libc::clock_gettime(id, &mut at) };
    at.tv_sec as u64 * 1_000_000_000 + at.tv_nsec as u64
}

/// One frame the terminal took.
#[derive(Debug, Clone)]
pub struct Shown {
    /// When its last byte had been taken and paid for.
    pub at: u64,
    /// The pictures whose cells it wrote.
    pub placed: usize,
}

/// One graphics command that is not a chunk of an image under way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// An image's first chunk, by the image's id.
    Upload(u32),
    /// A placement asked for by command, as a multiplexer does.
    Place,
    /// An image or a placement deleted.
    Delete,
}

/// What the terminal holds and has seen.
#[derive(Debug)]
pub struct Seen {
    columns: usize,
    cells: Vec<(char, u32)>,
    at: usize,
    colour: u32,
    /// The images held whole, by the low bytes a cell's colour names.
    held: HashSet<u32>,
    /// The image being sent, its size in bytes and whether it is deflated.
    open: Option<(u32, usize, bool)>,
    payload: Vec<u8>,
    placed: HashSet<u32>,
    pub frames: Vec<Shown>,
    pub commands: Vec<(u64, Command)>,
    /// When each image's last chunk had been taken.
    pub whole: HashMap<u32, u64>,
    /// Every byte taken.
    pub bytes: usize,
    /// What a terminal should never be sent.
    pub faults: Vec<String>,
}

impl Seen {
    fn new(columns: usize, rows: usize) -> Self {
        Self {
            columns,
            cells: vec![(' ', 0); columns * rows],
            at: 0,
            colour: 0,
            held: HashSet::new(),
            open: None,
            payload: Vec::new(),
            placed: HashSet::new(),
            frames: Vec::new(),
            commands: Vec::new(),
            whole: HashMap::new(),
            bytes: 0,
            faults: Vec::new(),
        }
    }

    /// The screen's rows, each picture cell drawn as `#`.
    pub fn rows(&self) -> Vec<String> {
        self.cells
            .chunks(self.columns)
            .map(|row| {
                row.iter()
                    .map(|(ch, _)| if *ch == PLACEHOLDER { '#' } else { *ch })
                    .collect()
            })
            .collect()
    }

    /// The image part way through its chunks.
    pub fn open(&self) -> Option<u32> {
        self.open.map(|(id, ..)| id)
    }

    /// The pictures on the screen.
    pub fn pictures(&self) -> HashSet<u32> {
        self.cells
            .iter()
            .filter(|(ch, _)| *ch == PLACEHOLDER)
            .map(|(_, id)| *id)
            .collect()
    }

    fn print(&mut self, ch: char) {
        if ratatui::text::Span::raw(ch.to_string()).width() == 0 {
            return;
        }
        if let Some(cell) = self.cells.get_mut(self.at) {
            *cell = (ch, self.colour);
        }
        if ch == PLACEHOLDER {
            self.placed.insert(self.colour);
        }
        self.at += 1;
    }

    /// One control sequence, `params` before its `end`.
    fn control(&mut self, params: &str, end: u8, at: u64) {
        let numbers = || params.split(';').map(|n| n.parse::<usize>().unwrap_or(0));
        match end {
            b'H' => {
                let mut to = numbers().map(|n| n.max(1) - 1);
                let row = to.next().unwrap_or(0);
                self.at = row * self.columns + to.next().unwrap_or(0);
            }
            b'J' => self.cells.fill((' ', 0)),
            b'm' => {
                let codes: Vec<usize> = numbers().collect();
                let mut rest = &codes[..];
                while let Some((code, after)) = rest.split_first() {
                    rest = match (code, after) {
                        (38, [2, r, g, b, after @ ..]) => {
                            self.colour = (r << 16 | g << 8 | b) as u32;
                            after
                        }
                        (48, [2, _, _, _, after @ ..]) | (38 | 48, [5, _, after @ ..]) => after,
                        (0 | 39, after) => {
                            self.colour = 0;
                            after
                        }
                        _ => after,
                    };
                }
            }
            // The cursor is hidden after every draw.
            b'l' if params == "?25" => {
                let placed = std::mem::take(&mut self.placed);
                for id in self.pictures() {
                    if !self.held.contains(&id) {
                        self.faults.push(format!(
                            "frame {} shows picture {id:#x}, which the terminal does not hold",
                            self.frames.len()
                        ));
                    }
                }
                self.frames.push(Shown {
                    at,
                    placed: placed.len(),
                });
            }
            _ => {}
        }
    }

    /// One graphics command, and what it costs beyond its bytes.
    fn graphics(&mut self, body: &str, at: u64) -> Option<Command> {
        let (keys, data) = body.split_once(';').unwrap_or((body, ""));
        let keys: HashMap<&str, &str> = keys.split(',').filter_map(|k| k.split_once('=')).collect();
        let number = |key: &str| keys.get(key).and_then(|n| n.parse::<u32>().ok());
        let action = keys.get("a").copied();
        if action == Some("q") {
            return None;
        }
        let begun = matches!(action, Some("t" | "T"));
        if let Some((open, ..)) = self.open
            && action.is_some()
        {
            self.faults
                .push(format!("{body:.60} came between the chunks of {open:#x}"));
        }
        if begun {
            let size = number("s").unwrap_or(0) * number("v").unwrap_or(0) * 4;
            let id = number("i").unwrap_or(0) & 0xff_ffff;
            self.open = Some((id, size as usize, keys.get("o") == Some(&"z")));
            self.payload.clear();
        }
        if begun || action.is_none() {
            let Some((id, size, deflated)) = self.open else {
                self.faults.push(format!("a chunk of no image: {body:.60}"));
                return None;
            };
            self.payload.extend_from_slice(data.as_bytes());
            if keys.get("m") != Some(&"1") {
                self.open = None;
                // An empty last chunk ends an image that was cut off.
                if !data.is_empty() {
                    self.take(id, size, deflated);
                    self.whole.insert(id, at);
                }
            }
            return begun.then_some(Command::Upload(id));
        }
        match action {
            Some("d") => {
                if let Some(id) = number("i") {
                    self.held.remove(&(id & 0xff_ffff));
                }
                Some(Command::Delete)
            }
            Some("p") => Some(Command::Place),
            _ => None,
        }
    }

    /// Decode the image just finished, as a terminal must before it draws it.
    fn take(&mut self, id: u32, size: usize, deflated: bool) {
        let raw = base64_simd::STANDARD.decode_to_vec(&self.payload);
        let pixels = match raw {
            Ok(raw) if deflated => {
                miniz_oxide::inflate::decompress_to_vec_zlib(&raw).map_err(|e| e.to_string())
            }
            Ok(raw) => Ok(raw),
            Err(e) => Err(e.to_string()),
        };
        match pixels {
            Ok(pixels) if pixels.len() == size => {
                self.held.insert(id);
            }
            Ok(pixels) => self.faults.push(format!(
                "picture {id:#x} is {} bytes and said {size}",
                pixels.len()
            )),
            Err(e) => self.faults.push(format!("picture {id:#x}: {e}")),
        }
    }
}

/// Where the reader is in what it reads.
enum State {
    Text,
    /// After an escape.
    Escape,
    Control(String),
    /// Inside a string of the kind `.0`; `.2` once its escape has come.
    String(u8, Vec<u8>, bool),
}

/// The terminal, read on a thread of its own.
#[derive(Clone)]
pub struct Terminal {
    seen: Arc<Mutex<Seen>>,
    /// Bytes it may still take. `usize::MAX` is no limit.
    allowed: Arc<AtomicUsize>,
}

impl Terminal {
    /// Read `master` at `pace`, or as fast as it comes. It answers what the
    /// pane asks at startup as kitty does, with cells of `cell` pixels.
    pub fn start(
        master: File,
        (columns, rows): (u16, u16),
        cell: (u16, u16),
        pace: Option<Pace>,
    ) -> Self {
        let terminal = Self {
            seen: Arc::new(Mutex::new(Seen::new(columns.into(), rows.into()))),
            allowed: Arc::new(AtomicUsize::new(usize::MAX)),
        };
        let ours = terminal.clone();
        std::thread::spawn(move || ours.read(master, cell, pace));
        terminal
    }

    pub fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().expect("the terminal's reader")
    }

    /// Take `bytes` more and then stop, or with `usize::MAX` never stop.
    pub fn allow(&self, bytes: usize) {
        self.allowed.store(bytes, Ordering::Release);
    }

    /// Whether it has taken all it was allowed.
    pub fn spent(&self) -> bool {
        self.allowed.load(Ordering::Acquire) == 0
    }

    fn read(&self, mut master: File, cell: (u16, u16), pace: Option<Pace>) {
        let mut buffer = [0u8; 1024];
        let mut state = State::Text;
        let mut utf8 = Vec::new();
        // When everything taken so far has been paid for.
        let mut due = now();
        loop {
            let allowed = self.allowed.load(Ordering::Acquire);
            if allowed == 0 {
                std::thread::sleep(Duration::from_millis(1));
                due = now();
                continue;
            }
            // A terminal that waited for bytes starts afresh. One that did not
            // keeps what it owes, so a late wakeup costs it nothing.
            let mut fds = libc::pollfd {
                fd: master.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: one valid pollfd.
            let waited = unsafe { libc::poll(&mut fds, 1, 0) } == 0;
            let most = buffer.len().min(allowed);
            let Ok(read @ 1..) = master.read(&mut buffer[..most]) else {
                return;
            };
            if allowed != usize::MAX {
                self.allowed.fetch_sub(read, Ordering::AcqRel);
            }
            if waited {
                due = now();
            }
            let mut answers = Vec::new();
            for byte in &buffer[..read] {
                if let Some(pace) = pace {
                    due += (1e9 / pace.rate) as u64;
                }
                self.byte(
                    *byte,
                    &mut state,
                    &mut utf8,
                    &mut due,
                    pace,
                    cell,
                    &mut answers,
                );
            }
            if !answers.is_empty() {
                let _ = master.write_all(&answers);
            }
            if pace.is_some()
                && let Some(ahead) = due.checked_sub(now())
            {
                std::thread::sleep(Duration::from_nanos(ahead));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn byte(
        &self,
        byte: u8,
        state: &mut State,
        utf8: &mut Vec<u8>,
        due: &mut u64,
        pace: Option<Pace>,
        (width, height): (u16, u16),
        answers: &mut Vec<u8>,
    ) {
        let mut seen = self.seen();
        seen.bytes += 1;
        let paid = |due: &u64| if pace.is_some() { *due } else { now() };
        let next = match std::mem::replace(state, State::Text) {
            State::Text if byte == 0x1b => State::Escape,
            State::Text => {
                if byte >= 0x20 {
                    utf8.push(byte);
                    if let Ok(text) = std::str::from_utf8(utf8) {
                        let ch = text.chars().next();
                        utf8.clear();
                        if let Some(ch) = ch {
                            seen.print(ch);
                        }
                    }
                }
                State::Text
            }
            State::Escape => match byte {
                b'[' => State::Control(String::new()),
                b'_' | b']' | b'P' => State::String(byte, Vec::new(), false),
                _ => State::Text,
            },
            State::Control(mut params) => {
                if (0x40..=0x7e).contains(&byte) {
                    let placed = seen.placed.len() as u32;
                    if params == "?25"
                        && byte == b'l'
                        && let Some(pace) = pace
                    {
                        *due += pace.command.as_nanos() as u64 * u64::from(placed);
                    }
                    seen.control(&params, byte, paid(due));
                    match (params.as_str(), byte) {
                        ("" | "0", b'c') => answers.extend_from_slice(b"\x1b[?62;c"),
                        ("16", b't') => {
                            answers
                                .extend_from_slice(format!("\x1b[6;{height};{width}t").as_bytes());
                        }
                        // The answer would come behind all that waits.
                        ("6", b'n') => seen.faults.push("asked for the cursor".to_owned()),
                        ("5", b'n') => answers.extend_from_slice(b"\x1b[0n"),
                        ("?", b'u') => answers.extend_from_slice(b"\x1b[?0u"),
                        (">" | ">0", b'q') => {
                            answers.extend_from_slice(b"\x1bP>|kitty(0.49.2)\x1b\\")
                        }
                        _ => {}
                    }
                    State::Text
                } else {
                    params.push(char::from(byte));
                    State::Control(params)
                }
            }
            State::String(kind, mut body, escaped) => {
                let ended = (escaped && byte == b'\\') || (kind == b']' && byte == 7);
                if ended {
                    let body = String::from_utf8_lossy(&body);
                    if kind == b']' && body.starts_with("11;?") {
                        answers.extend_from_slice(b"\x1b]11;rgb:1e1e/1e1e/2e2e\x1b\\");
                    } else if kind == b'_'
                        && let Some(body) = body.strip_prefix('G')
                    {
                        for asked in ["31", "32"] {
                            if body.starts_with(&format!("i={asked},")) && body.contains("a=q") {
                                answers.extend_from_slice(
                                    format!("\x1b_Gi={asked};OK\x1b\\").as_bytes(),
                                );
                            }
                        }
                        let began = Instant::now();
                        let command = seen.graphics(body, paid(due));
                        if let Some(pace) = pace {
                            *due += began.elapsed().as_nanos() as u64;
                            if command.is_some() {
                                *due += pace.command.as_nanos() as u64;
                            }
                        }
                        if let Some(command) = command {
                            seen.commands.push((paid(due), command));
                        }
                    }
                    State::Text
                } else if escaped {
                    body.extend([0x1b, byte]);
                    State::String(kind, body, false)
                } else if byte == 0x1b {
                    State::String(kind, body, true)
                } else {
                    body.push(byte);
                    State::String(kind, body, false)
                }
            }
        };
        *state = next;
    }
}
