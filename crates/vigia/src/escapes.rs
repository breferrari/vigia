//! Keeps the bytes of a click, an arrow or a paste that arrived with an Esc from
//! acting as keys.
//!
//! crossterm reads `ESC ESC` as one Esc and drops both bytes, so the sequence the
//! second one began comes out as the characters after it.

use std::time::Duration;

use ratatui::crossterm::event::{Event, KeyCode, KeyEvent};

/// How soon the `[` or `O` follows the Esc, and the next character follows that, to
/// be of one sequence. Typed keys are further apart.
const LEAD_WAIT: Duration = Duration::from_millis(100);

/// How far apart what comes after may be, over a slow line.
const TAIL_WAIT: Duration = Duration::from_millis(500);

const PASTE: &str = "[200~";

#[derive(Default)]
enum Held {
    #[default]
    Nothing,
    /// An Esc, already handed on.
    Esc,
    /// `[` or `O` right after it, which may yet be a typed key.
    Lead(KeyEvent),
    /// A sequence without its `ESC`.
    Begun(String),
    /// Pasted text. crossterm drops the sequence that ends it.
    Paste,
}

#[derive(Default)]
pub struct Escapes(Held);

impl Escapes {
    /// How long to wait for the next event before [`Escapes::quiet`], or `None` to
    /// wait for as long as it takes.
    pub fn wait(&self) -> Option<Duration> {
        match self.0 {
            Held::Nothing => None,
            Held::Esc | Held::Lead(_) => Some(LEAD_WAIT),
            Held::Begun(_) | Held::Paste => Some(TAIL_WAIT),
        }
    }

    /// Nothing came in time. A `[` or `O` alone was typed, and is handed back.
    pub fn quiet(&mut self) -> Option<Event> {
        match std::mem::take(&mut self.0) {
            Held::Lead(key) => Some(Event::Key(key)),
            _ => None,
        }
    }

    /// The events to act on now that `event` was read, in order.
    pub fn take(&mut self, event: Event) -> [Option<Event>; 2] {
        let key = match event {
            Event::Key(key) => key,
            // A signal, which can come in the middle of a sequence.
            Event::Resize(..) => return [Some(event), None],
            _ => return [self.quiet(), Some(event)],
        };
        if matches!(self.0, Held::Paste) {
            return [None, None];
        }
        if key.code == KeyCode::Esc {
            let typed = self.quiet();
            self.0 = Held::Esc;
            return [typed, Some(event)];
        }
        let byte = match key.code {
            KeyCode::Char(it) if it.is_ascii() => it,
            _ => '\0',
        };
        let (mut text, typed) = match std::mem::take(&mut self.0) {
            Held::Esc if matches!(byte, '[' | 'O') => {
                self.0 = Held::Lead(key);
                return [None, None];
            }
            Held::Lead(lead) => {
                let began = if lead.code == KeyCode::Char('O') {
                    "O"
                } else {
                    "["
                };
                (began.to_owned(), Some(Event::Key(lead)))
            }
            Held::Begun(text) => (text, None),
            Held::Nothing | Held::Esc | Held::Paste => return [Some(event), None],
        };
        text.push(byte);
        self.0 = match read(&text) {
            Read::More => Held::Begun(text),
            Read::Whole if text == PASTE => Held::Paste,
            Read::Whole => Held::Nothing,
            Read::Typed => return [typed, Some(event)],
        };
        [None, None]
    }
}

enum Read {
    /// A sequence that is not all here.
    More,
    Whole,
    /// Not a sequence.
    Typed,
}

/// What `text` is: `[` or `O` and at least one more character.
fn read(text: &str) -> Read {
    let last = text.chars().next_back().unwrap_or_default();
    if text.starts_with('O') {
        return if matches!(last, 'A'..='D' | 'F' | 'H' | 'P'..='S') {
            Read::Whole
        } else {
            Read::Typed
        };
    }
    // The old report of a click: three bytes after the `M`, of any value.
    if text.starts_with("[M") {
        return if text.len() < 5 {
            Read::More
        } else {
            Read::Whole
        };
    }
    match last {
        // A function key of the Linux console, with one letter more.
        '[' if text == "[[" => Read::More,
        '@'..='~' => Read::Whole,
        ' '..='?' => Read::More,
        _ => Read::Typed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

    fn key(code: KeyCode) -> Event {
        Event::Key(code.into())
    }

    fn keys(text: &str) -> Vec<Event> {
        text.chars()
            .map(|it| match it {
                '\x1b' => key(KeyCode::Esc),
                '\r' => key(KeyCode::Enter),
                it => key(KeyCode::Char(it)),
            })
            .collect()
    }

    /// What comes out for `events`, with a pause before each place in `pauses` and
    /// at the end.
    fn out(events: Vec<Event>, pauses: &[usize]) -> Vec<Event> {
        let mut escapes = Escapes::default();
        let mut out = Vec::new();
        for (at, event) in events.into_iter().enumerate() {
            if pauses.contains(&at) && escapes.wait().is_some() {
                out.extend(escapes.quiet());
            }
            out.extend(escapes.take(event).into_iter().flatten());
        }
        out.extend(escapes.quiet());
        assert!(escapes.wait().is_none(), "still waiting after a pause");
        out
    }

    const SEQUENCES: [&str; 13] = [
        "[<0;3;7M",
        "[<0;3;7m",
        "[<35;40;12M",
        "[32;3;7M",
        "[M !'",
        "[B",
        "[1;2B",
        "[15~",
        "[[B",
        "[I",
        "[O",
        "OB",
        "OS",
    ];

    #[test]
    fn sequences_are_dropped() {
        for text in SEQUENCES {
            let mut events = keys("\x1b");
            events.extend(keys(text));
            events.extend(keys("j"));
            assert_eq!(out(events, &[]), keys("\x1bj"), "{text}");
        }
    }

    #[test]
    fn esc_comes_first() {
        let mut escapes = Escapes::default();
        let esc = key(KeyCode::Esc);
        assert_eq!(escapes.take(esc.clone()), [None, Some(esc)]);
    }

    #[test]
    fn paste_ends_at_click() {
        // An Esc in the text does not end it.
        let mut events = keys("\x1b[200~q\rS[Bm\x1bqq\x1b[Bm");
        assert_eq!(out(events.clone(), &[]), keys("\x1b"));
        let click = Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 1,
            row: 1,
            modifiers: KeyModifiers::NONE,
        });
        events.push(click.clone());
        events.extend(keys("j"));
        let mut wanted = keys("\x1b");
        wanted.push(click);
        wanted.extend(keys("j"));
        assert_eq!(out(events, &[]), wanted, "the paste went on after a click");
    }

    #[test]
    fn typed_keys_stay() {
        // A pause before every key, and one only after the `[` or `O` was held.
        for text in ["\x1b[j", "\x1bOj", "\x1b[<", "\x1bOB", "\x1b[200~"] {
            let every: Vec<usize> = (0..text.len()).collect();
            assert_eq!(out(keys(text), &every), keys(text), "{text:?}");
            assert_eq!(out(keys(text), &[2]), keys(text), "{text:?}, held");
        }
        for text in [
            "\x1b\x1b",
            "\x1b\x1b\x1b",
            "[<0;3;7M",
            "\x1bOj",
            "\x1b[\r",
            "\x1bj[B",
            "\x1b[\x1b",
        ] {
            assert_eq!(out(keys(text), &[]), keys(text), "{text:?}");
        }
    }

    #[test]
    fn cut_sequence_ends() {
        // Its rest never came: it is dropped, and the next key is a key again.
        let events = keys("\x1b[<0;j");
        assert_eq!(out(events, &[5]), keys("\x1bj"));
    }

    #[test]
    fn resize_inside_sequence() {
        let mut events = keys("\x1b[<0");
        events.push(Event::Resize(80, 24));
        events.extend(keys(";3;7Mj"));
        let mut wanted = keys("\x1b");
        wanted.push(Event::Resize(80, 24));
        wanted.extend(keys("j"));
        assert_eq!(out(events, &[]), wanted);
    }

    #[test]
    fn waits_are_bounded() {
        let mut escapes = Escapes::default();
        assert_eq!(escapes.wait(), None);
        let steps = [
            ("\x1b", LEAD_WAIT),
            ("[", LEAD_WAIT),
            ("2", TAIL_WAIT),
            ("00~", TAIL_WAIT),
        ];
        for (text, wait) in steps {
            for event in keys(text) {
                escapes.take(event);
            }
            assert_eq!(escapes.wait(), Some(wait), "{text:?}");
        }
        assert_eq!(out(keys("\x1b[200~j"), &[]), keys("\x1b"));
        assert_eq!(escapes.quiet(), None);
        assert_eq!(escapes.wait(), None, "it never ends");
    }
}
