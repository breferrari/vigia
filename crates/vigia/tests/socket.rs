//! `SPEC.md` §11.2 B21's send rung: Enter posts the note into the running
//! agent session's socket.
//!
//! The wire is two lines and the channel acknowledges neither, so nothing a
//! drawn cell can show is in here. What the socket receives is the whole
//! subject, and the transport is driven through [`post_each`] so every platform
//! runs the same gates: Windows has no way to stand up a named-pipe server from
//! `std`, and a gate that only ever ran on unix is a gate over one third of the
//! matrix.

#[path = "../../vigia-core/tests/support/mod.rs"]
mod support;

use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::io;
use std::path::Path;
use std::sync::{Mutex, PoisonError, mpsc};
use std::time::Duration;
use vigia::post::{
    Advice, IN_FLIGHT_MAX, Posted, after_leaving, content, content_away, context_for, is_bound,
    names_a_pipe, permit, post, post_each, shown, spawn, words,
};
use vigia_core::{Note, Registration, Registry, Side, Store};

use support::{Scratch, TempDir, linked_file, note, registration};

const PATH: &str = "src/watch.rs";

/// A registry on a fresh state root for a fresh repository, with `sessions`
/// registered against it.
fn registry(name: &str, sessions: &[&str]) -> (Scratch, TempDir, Registry) {
    let scratch = Scratch::new(name);
    let root = TempDir::new("state");
    let registry = Registry::open(root.path(), scratch.root()).expect("open");
    for (n, session) in sessions.iter().enumerate() {
        registry
            .put(&registration(session, &format!("socket-{n}")))
            .expect("put");
    }
    (scratch, root, registry)
}

/// Every line one run of [`post_each`] handed the transport, by session.
#[derive(Default)]
struct Wire {
    sent: RefCell<Vec<(String, String)>>,
}

impl Wire {
    /// A transport that takes everything, recording what it took.
    fn taking(&self) -> impl FnMut(&Registration, &str) -> io::Result<()> + '_ {
        move |registration, content| {
            let mut sink = Vec::new();
            vigia::post::write_to(&mut sink, registration, content)?;
            self.sent.borrow_mut().push((
                registration.session.clone(),
                String::from_utf8(sink).expect("the wire is UTF-8"),
            ));
            Ok(())
        }
    }

    /// A transport that refuses, the way a socket whose session has ended does.
    fn dead(&self) -> impl FnMut(&Registration, &str) -> io::Result<()> + '_ {
        move |registration, _| {
            self.sent
                .borrow_mut()
                .push((registration.session.clone(), String::new()));
            Err(io::Error::from(io::ErrorKind::NotFound))
        }
    }

    fn sessions(&self) -> Vec<String> {
        self.sent
            .borrow()
            .iter()
            .map(|(session, _)| session.clone())
            .collect()
    }

    /// The one connection's lines, which is what the auth-then-frame gate reads.
    fn only(&self) -> Vec<String> {
        let sent = self.sent.borrow();
        assert_eq!(sent.len(), 1, "expected one connection, got {}", sent.len());
        sent[0].1.lines().map(str::to_owned).collect()
    }
}

fn anchored(id: &str, body: &str) -> Note {
    Note {
        path: PATH.to_owned(),
        ..note(id, 5, "    margin.checked_mul(2).unwrap_or(margin)", body)
    }
}

/// The answer when the sessions `ids` took it.
fn sent(ids: &[&str]) -> Posted {
    Posted::Sent(ids.iter().map(|id| (*id).to_owned()).collect())
}

#[test]
fn enter_writes_the_auth_line_then_exactly_one_user_frame() {
    // The issue's own gate. Two lines, in this order, and nothing else: the
    // auth line native Windows requires, then the one frame the session takes.
    let (_scratch, _root, registry) = registry("socket-one", &["aaaa-1111"]);
    let wire = Wire::default();

    let posted = post_each(&registry, None, || "the note".to_owned(), wire.taking());
    assert_eq!(posted, sent(&["aaaa-1111"]));

    let lines = wire.only();
    assert_eq!(lines.len(), 2, "two lines and no more: {lines:?}");

    let auth: Value = serde_json::from_str(&lines[0]).expect("the auth line is JSON");
    assert_eq!(auth["type"], "auth");
    assert_eq!(auth["token"], "token-of-aaaa-1111");

    let frame: Value = serde_json::from_str(&lines[1]).expect("the frame is JSON");
    assert_eq!(frame["type"], "user");
    assert_eq!(frame["message"]["content"], "the note");
}

#[test]
fn the_frame_names_the_registered_session() {
    // Claude Code drops a frame whose session_id is not the receiving session's,
    // so naming it is what stops a registration left behind by a session that
    // has ended from delivering into whichever session next answers its socket.
    let (_scratch, _root, registry) = registry("socket-session", &["aaaa-1111"]);
    let wire = Wire::default();
    post_each(&registry, None, || "the note".to_owned(), wire.taking());

    let frame: Value = serde_json::from_str(&wire.only()[1]).expect("JSON");
    assert_eq!(frame["session_id"], "aaaa-1111");
}

#[test]
fn the_frame_offers_no_reply_address() {
    // vigia binds no inbox, so there is nothing for `from` to name. The agent's
    // way back is the MCP `resolve` and `reply` the pane already draws.
    let (_scratch, _root, registry) = registry("socket-from", &["aaaa-1111"]);
    let wire = Wire::default();
    post_each(&registry, None, || "the note".to_owned(), wire.taking());

    let frame: Value = serde_json::from_str(&wire.only()[1]).expect("JSON");
    assert!(frame.get("from").is_none(), "frame carries a from: {frame}");
}

#[test]
fn a_note_body_that_would_break_the_wire_is_carried_whole() {
    // One frame is one line, so a newline or a quote in what the reader typed
    // has to survive as data rather than end the frame early.
    let (_scratch, _root, registry) = registry("socket-escape", &["aaaa-1111"]);
    let wire = Wire::default();
    let typed = "line one\nline \"two\"\\ and a tab\there";
    post_each(&registry, None, || typed.to_owned(), wire.taking());

    let lines = wire.only();
    assert_eq!(lines.len(), 2, "the body did not end the frame: {lines:?}");
    let frame: Value = serde_json::from_str(&lines[1]).expect("JSON");
    assert_eq!(frame["message"]["content"], typed);
}

#[test]
fn the_content_carries_the_note_its_anchor_and_its_context() {
    let note = anchored("n1", "use saturating_mul and drop the unwrap_or.");
    let context = vec![
        (3, "fn settle(margin: Duration) -> Duration {".to_owned()),
        (4, "    // doubled".to_owned()),
        (5, "    margin.checked_mul(2).unwrap_or(margin)".to_owned()),
        (6, "}".to_owned()),
    ];
    let text = content(&note, &context);

    assert!(text.contains("src/watch.rs:5"), "the anchor: {text}");
    assert!(
        text.contains("use saturating_mul"),
        "the reader's words: {text}"
    );
    assert!(
        text.contains("fn settle(margin"),
        "the lines around it: {text}"
    );
    assert!(
        text.contains("> 5 |"),
        "the anchored line is marked among the rest: {text}"
    );
    assert!(text.contains("n1"), "the id it is resolved by: {text}");
    assert!(
        text.contains("Ask only if the note is unclear") && text.contains("with options"),
        "a question is not kept to an unclear note: {text}"
    );
    assert!(
        text.contains("or why you declined"),
        "a decline is not sent through resolve: {text}"
    );
    assert!(
        text.contains("the pane cannot answer"),
        "the agent is not told why it asks here: {text}"
    );
}

#[test]
fn the_content_of_a_note_with_no_context_is_still_whole() {
    // A removed line is not in the working tree, so there is nothing to read
    // around it. The anchor and the words still go.
    let mut note = anchored("n2", "why did this go?");
    note.side = Side::Old;
    let text = content(&note, &[]);

    assert!(text.contains("src/watch.rs:5"));
    assert!(text.contains("why did this go?"));
    assert!(text.contains("n2"));
}

#[test]
fn no_registration_attempts_no_connection() {
    // The common case: no hook installed, or an agent with none.
    let (_scratch, _root, registry) = registry("socket-none", &[]);
    let wire = Wire::default();

    let posted = post_each(&registry, None, || "the note".to_owned(), wire.taking());
    assert_eq!(posted, Posted::Unregistered);
    assert!(wire.sessions().is_empty(), "something was opened");
}

#[test]
fn a_dead_socket_costs_one_failed_connect_and_the_note_stays_in_the_store() {
    let scratch = Scratch::new("socket-dead");
    let root = TempDir::new("state");
    let registry = Registry::open(root.path(), scratch.root()).expect("registry");
    let store = Store::open(root.path(), scratch.root()).expect("store");
    registry
        .put(&registration("aaaa-1111", "gone.sock"))
        .expect("put");

    let note = anchored("n1", "still worth saying");
    store.put(&note).expect("the store took it");

    let wire = Wire::default();
    let posted = post_each(&registry, None, || "the note".to_owned(), wire.dead());

    assert_eq!(posted, Posted::Failed);
    assert_eq!(wire.sessions(), vec!["aaaa-1111"], "exactly one attempt");
    assert_eq!(
        store.list().expect("list").notes,
        vec![note],
        "the note is the reader's and survives the socket"
    );
    // The registration is not pruned: SessionEnd clears it, and dropping a live
    // session over one refusal would cost the reader the rung entirely.
    assert_eq!(registry.list().expect("still registered").len(), 1);
}

#[test]
fn every_registration_on_the_worktree_takes_exactly_one_message() {
    // Two agents on one tree both hear a note about a line of the diff they are
    // both working. One message each, never two, and never a rule about which
    // of them wins.
    let (_scratch, _root, registry) = registry("socket-many", &["aaaa-1111", "bbbb-2222"]);
    let wire = Wire::default();

    let posted = post_each(&registry, None, || "the note".to_owned(), wire.taking());
    assert_eq!(posted, sent(&["aaaa-1111", "bbbb-2222"]));

    let mut sessions = wire.sessions();
    sessions.sort();
    assert_eq!(sessions, vec!["aaaa-1111", "bbbb-2222"]);
}

#[test]
fn one_session_taking_it_is_sent_even_when_another_refuses() {
    let (_scratch, _root, registry) = registry("socket-mixed", &["aaaa-1111", "bbbb-2222"]);
    let taken = RefCell::new(Vec::new());

    let posted = post_each(
        &registry,
        None,
        || "the note".to_owned(),
        |registration, _| {
            if registration.session == "aaaa-1111" {
                return Err(io::Error::from(io::ErrorKind::NotFound));
            }
            taken.borrow_mut().push(registration.session.clone());
            Ok(())
        },
    );

    assert_eq!(posted, sent(&["bbbb-2222"]), "one took it, so it was sent");
    assert_eq!(taken.into_inner(), vec!["bbbb-2222"]);
}

#[test]
fn footer_words() {
    // `sent` cannot mean delivered: the channel writes nothing back, so the
    // strongest true claim is that the line left this process.
    let name = |id: &str| (id == "aaaa").then(|| "fix auth".to_owned());
    let start = "saved · start an agent to pick it up";
    let prompt = "saved · prompt your agent to pick it up";
    let connect = "saved · press m to connect Claude Code";
    let saved = "saved, but no agent got it";
    for (posted, advice, wide, narrow) in [
        (sent(&["aaaa"]), Advice::None, "sent to fix auth", "sent"),
        (sent(&["bbbb"]), Advice::None, "sent", "sent"),
        (sent(&["aaaa", "bbbb"]), Advice::None, "sent", "sent"),
        (sent(&["aaaa"]), Advice::Connect, "sent to fix auth", "sent"),
        (
            Posted::Unregistered,
            Advice::Start,
            start,
            "saved · start an agent",
        ),
        (
            Posted::Failed,
            Advice::Start,
            start,
            "saved · start an agent",
        ),
        (
            Posted::Unregistered,
            Advice::Connect,
            connect,
            "saved · press m",
        ),
        (Posted::Unregistered, Advice::None, saved, "saved, not sent"),
        // Aimed at one that has gone, with another there.
        (
            Posted::Failed,
            Advice::Prompt,
            prompt,
            "saved · prompt your agent",
        ),
        // Its session is told at its next prompt, so no other is needed.
        (
            Posted::Busy,
            Advice::Prompt,
            prompt,
            "saved · prompt your agent",
        ),
        (Posted::Busy, Advice::Connect, connect, "saved · press m"),
        (Posted::Busy, Advice::None, saved, "saved, not sent"),
    ] {
        let said = words(&posted, name, advice);
        assert_eq!(said, wide, "{posted:?} {advice:?}");
        assert_eq!(shown(&said), Some((narrow, wide == connect)), "{said}");
        let left = after_leaving(said);
        assert_eq!(left, if wide.contains('·') { saved } else { wide });
    }
    assert_eq!(shown("sent 3 lines to the clipboard"), None);
}

#[test]
fn busy_or_gone() {
    // A session that has gone and one that is there are told apart.
    let (_scratch, _root, two) = registry("socket-busy", &["aaaa-1111", "bbbb-2222"]);
    let came_to = |first, second| {
        post_each(&two, None, String::new, |to, _| {
            let kind = if to.session.starts_with('a') {
                first
            } else {
                second
            };
            Err(io::Error::from(kind))
        })
    };
    let (none, refused, slow) = (
        io::ErrorKind::NotFound,
        io::ErrorKind::ConnectionRefused,
        io::ErrorKind::WouldBlock,
    );
    assert_eq!(came_to(none, refused), Posted::Failed);
    let unnamed = io::ErrorKind::InvalidInput;
    assert_eq!(came_to(unnamed, none), Posted::Failed, "not a named pipe");
    assert_eq!(came_to(slow, refused), Posted::Busy);
    assert_eq!(came_to(refused, slow), Posted::Busy);
}

#[test]
fn a_socket_that_is_not_there_is_refused_rather_than_waited_on() {
    // The real transport, on a path nothing is listening at. What matters is
    // that it comes back at all: the pane must never learn about a dead session
    // by waiting for one.
    let root = TempDir::new("dead-socket");
    let missing = root.path().join("nothing-here.sock");
    let registration = registration("aaaa-1111", &missing.to_string_lossy());

    let refused = post(&registration, "the note");
    assert!(refused.is_err(), "a socket nothing serves was opened");
}

#[test]
fn the_written_time_orders_nothing_the_wire_sees() {
    // A registration's timestamp orders the listing and nothing else: it must
    // never reach the frame, where it would be a fact about the reader's
    // machine going to the agent.
    let (_scratch, _root, registry) = registry("socket-time", &["aaaa-1111"]);
    let wire = Wire::default();
    post_each(&registry, None, || "the note".to_owned(), wire.taking());

    let frame: Value = serde_json::from_str(&wire.only()[1]).expect("JSON");
    let rendered = frame.to_string();
    assert!(
        !rendered.contains("1700000000"),
        "the frame carries a timestamp: {rendered}"
    );
}

#[test]
fn only_a_named_pipe_is_ever_opened_on_windows() {
    // `OpenOptions` opens an ordinary file as willingly as a pipe, so without
    // this check a stale or hand-edited registration naming a real file would
    // have the frame written over its first bytes and the footer would say it
    // was sent.
    for pipe in [
        r"\\.\pipe\LOCAL\cc-msg-e616753ecb04ded84d11504b757e8728",
        r"\\.\PIPE\cc-msg-abc",
        r"\\server\pipe\something",
        "//./pipe/cc-msg-abc",
    ] {
        assert!(names_a_pipe(pipe), "{pipe:?} is a named pipe");
    }
    for not in [
        r"C:\Users\me\notes.txt",
        r"C:\pipe\notes.txt",
        "inbox.sock",
        "",
        r"\\.\NUL",
        r"\\.\pipeline\x",
        r"\.\pipe\one-backslash",
        // A file share with a folder called `pipe` somewhere inside it. The
        // pipe namespace is the second component and nowhere else.
        r"\\fileserver\backups\old\pipe\notes.txt",
        r"\\.\pipe",
        r"\\.\pipe\",
        r"\\\pipe\x",
        "/tmp/cc-socks/1.sock",
    ] {
        assert!(!names_a_pipe(not), "{not:?} is not a named pipe");
    }
}

#[cfg(windows)]
#[test]
fn a_socket_naming_a_real_file_is_refused_and_the_file_is_untouched() {
    let root = TempDir::new("not-a-pipe");
    let path = root.path().join("notes.txt");
    let was = "the reader's own file\n";
    std::fs::write(&path, was).expect("write");

    let registration = registration("aaaa-1111", &path.to_string_lossy());
    assert!(
        post(&registration, "the note").is_err(),
        "an ordinary file was opened as though it were a pipe"
    );
    assert_eq!(
        std::fs::read_to_string(&path).expect("read back"),
        was,
        "the file was written into"
    );
}

/// A named pipe with room for one client, held by PowerShell until that client
/// has gone. Gives back the process, its socket and what it prints.
#[cfg(windows)]
fn one_place(
    name: &str,
) -> (
    std::process::Child,
    String,
    std::io::BufReader<std::process::ChildStdout>,
) {
    use std::io::BufRead;

    let name = format!("{name}-{}", std::process::id());
    let socket = format!(r"\\.\pipe\{name}");
    assert!(!is_bound(&socket), "no server yet");
    // Reads to the end: one that left after the first line would end the pipe
    // under a post still writing its second.
    let script = format!(
        "$p = New-Object IO.Pipes.NamedPipeServerStream('{name}', 'InOut', 1); \
         [Console]::Out.WriteLine('up'); $p.WaitForConnection(); \
         $r = New-Object IO.StreamReader($p); [Console]::Out.Write($r.ReadToEnd())"
    );
    let mut server = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("powershell");
    let mut said = std::io::BufReader::new(server.stdout.take().expect("stdout"));
    let mut up = String::new();
    said.read_line(&mut up).expect("a line");
    assert_eq!(up.trim_end(), "up");
    (server, socket, said)
}

/// Looking whether a session runs takes no place on its pipe: with room for one
/// client, a message still gets through afterwards.
#[cfg(windows)]
#[test]
fn bound_pipe_untouched() {
    use std::io::Read;

    let (mut server, socket, mut said) = one_place("vigia-live");
    for _ in 0..20 {
        assert!(is_bound(&socket));
    }
    assert!(is_bound(&socket.to_uppercase()), "another spelling");
    let to = registration("aaaa-1111", &socket);
    post(&to, "the note").expect("the only place was taken");
    let mut read = String::new();
    said.read_to_string(&mut read)
        .expect("what the server read");
    assert_eq!(
        read.lines().next(),
        Some(&*vigia::post::auth_line(&to.token))
    );
    assert!(read.contains("the note"), "{read}");
    server.wait().expect("the server ends");
    assert!(!is_bound(&socket), "the server has ended");

    // The same pipe opened once has no place left, so the post above proves the
    // looks opened nothing.
    let (mut server, socket, _said) = one_place("vigia-taken");
    vigia::post::probe(&socket).expect("open it");
    let to = registration("aaaa-1111", &socket);
    assert!(post(&to, "the note").is_err(), "a place was left");
    server.wait().expect("the server ends");
}

/// A killed session reads as gone, since its pipe goes with its process.
#[cfg(windows)]
#[test]
fn killed_pipe_gone() {
    let (mut server, socket, _said) = one_place("vigia-killed");
    assert!(vigia::post::is_live(&socket));
    server.kill().expect("kill");
    server.wait().expect("the server ends");
    assert!(!vigia::post::is_live(&socket), "it still reads as running");
}

/// An agent named works in another worktree: the message reaches it there, and
/// one for everybody here does not.
#[test]
fn away_session_posted() {
    let scratch = Scratch::new("post-away");
    scratch.write("a.txt", "a\n");
    scratch.commit_all("initial");
    let far = Scratch::new("post-away-far");
    far.write("a.txt", "a\n");
    far.commit_all("initial");
    let root = TempDir::new("post-away-state");
    let here = Registry::open(root.path(), scratch.root()).expect("registry");
    let there = Registry::open(root.path(), far.root()).expect("registry");
    there
        .put(&registration("aaaa-1111", "/tmp/far.sock"))
        .expect("register");
    vigia_core::Whereabouts::open(root.path())
        .set("aaaa-1111", far.root(), far.root().to_str().expect("UTF-8"))
        .expect("place");
    assert!(here.away("aaaa-1111").is_some() && there.away("aaaa-1111").is_none());

    let wire = Wire::default();
    let text = || "the note".to_owned();
    assert_eq!(
        post_each(&here, Some("aaaa-1111"), text, wire.taking()),
        sent(&["aaaa-1111"])
    );
    for to in [None, Some("bbbb-2222")] {
        assert_eq!(
            post_each(&here, to, text, wire.taking()),
            Posted::Unregistered
        );
    }
    assert_eq!(wire.sessions(), ["aaaa-1111"]);

    for (given, whole) in [
        (scratch.root(), scratch.root()),
        (Path::new("."), Path::new(env!("CARGO_MANIFEST_DIR"))),
    ] {
        let said = content_away(given);
        let whole = std::fs::canonicalize(whole).expect("a folder");
        assert!(
            said.contains(&format!("in {}, ", vigia::mcp::shown(&whole)))
                && said.contains("reply("),
            "{said}"
        );
    }
}

#[cfg(unix)]
#[test]
fn bound_socket() {
    let root = TempDir::new("bound-socket");
    let path = root.path().join("s.sock");
    let socket = path.to_string_lossy().into_owned();
    assert!(!is_bound(&socket));
    let listener = std::os::unix::net::UnixListener::bind(&path).expect("bind");
    assert!(vigia::post::is_live(&socket));
    drop(listener);
    assert!(is_bound(&socket), "a killed session leaves its socket");
    // A process another test is starting holds a copy of the listener until it
    // runs.
    let until = std::time::Instant::now() + support::ceiling(ANSWERED);
    while vigia::post::is_live(&socket) {
        assert!(std::time::Instant::now() < until, "nothing listens on it");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn only_so_many_posts_may_be_in_flight_at_once() {
    let _slots = SLOTS.lock().unwrap_or_else(PoisonError::into_inner);
    // A peer that accepts and never reads holds its thread until the platform
    // gives up, and Windows gives `std` no way to bound that wait, so the bound
    // is on how many such threads can exist.
    let held: Vec<_> = (0..IN_FLIGHT_MAX)
        .map(|_| permit().expect("a slot"))
        .collect();
    assert!(permit().is_none(), "the bound did not hold");

    drop(held);
    assert!(permit().is_some(), "a slot was not given back");
}

#[test]
fn a_registry_that_cannot_be_read_is_noted_rather_than_silent() {
    // Distinct from an empty one: nothing was sent, and the reader should know
    // the note only got as far as the store.
    let scratch = Scratch::new("socket-unreadable");
    let root = TempDir::new("state");
    let registry = Registry::open(root.path(), scratch.root()).expect("registry");

    // A file where the directory should be, which is what a listing cannot read.
    std::fs::create_dir_all(registry.dir().parent().expect("a parent")).expect("parent");
    std::fs::write(registry.dir(), "not a directory").expect("in the way");

    let wire = Wire::default();
    let posted = post_each(&registry, None, || "the note".to_owned(), wire.taking());
    assert_eq!(posted, Posted::Failed);
    assert_eq!(
        words(&posted, |_| None, Advice::None),
        "saved, but no agent got it"
    );
    assert!(wire.sessions().is_empty(), "something was opened");
}

#[test]
fn a_note_on_the_old_side_carries_its_anchor_alone() {
    // The line is not in the working tree by definition, so there is nothing to
    // read around it. This is the decision the pane makes on every Enter, and it
    // lives here rather than in the shell so that it has a gate at all.
    let scratch = Scratch::new("socket-context");
    scratch.write(PATH, "one\ntwo\nthree\nfour\nfive\nsix\nseven\n");

    let mut new = anchored("n1", "look here");
    new.line = 4;
    new.text = "four".to_owned();
    let around = context_for(scratch.root(), &new);
    assert!(!around.is_empty(), "the working-tree side has neighbours");
    assert!(
        around
            .iter()
            .any(|(number, text)| *number == 4 && text == "four"),
        "the anchored line is among them: {around:?}"
    );

    let mut old = new.clone();
    old.side = Side::Old;
    assert!(
        context_for(scratch.root(), &old).is_empty(),
        "a removed line has no working-tree neighbours to show"
    );
}

#[test]
fn a_range_carries_every_line_it_covers_to_the_session() {
    let scratch = Scratch::new("socket-range");
    let text: String = (1..=40).map(|i| format!("line {i}\n")).collect();
    scratch.write(PATH, text);

    let mut note = anchored("n1", "all of these");
    note.line = 30;
    note.text = "line 30".to_owned();
    note.first = Some(vigia_core::LineRef {
        side: Side::New,
        line: 5,
        text: "line 5".to_owned(),
    });
    let around = context_for(scratch.root(), &note);
    for line in [5, 17, 30] {
        assert!(
            around.iter().any(|(number, _)| *number == line),
            "line {line} of the range never reaches the session: {around:?}"
        );
    }
    let said = content(&note, &around);
    assert!(said.contains(":5-30"), "{said}");
    assert!(said.contains(">  5 | line 5"), "{said}");
}

/// A message builder that says how many times it was asked for one.
fn counting(calls: &Cell<u32>) -> impl FnOnce() -> String + '_ {
    move || {
        calls.update(|v| v + 1);
        "the note".to_owned()
    }
}

#[test]
fn the_message_is_built_only_when_a_registration_is_in_hand() {
    // Building it reads the whole file the note's neighbours come from, and
    // most readers never install the hook, so the common Enter must not pay for
    // a message nobody is listening for. `FnOnce` forbids a second call and
    // says nothing about a first, so the count is the only thing that holds it.
    let calls = Cell::new(0);

    let (_scratch, _root, none) = registry("socket-lazy-none", &[]);
    assert_eq!(
        post_each(&none, None, counting(&calls), |_, _| Ok(())),
        Posted::Unregistered
    );
    assert_eq!(calls.get(), 0, "a message was built for nobody");

    let (_scratch, _root, two) = registry("socket-lazy-two", &["aaaa-1111", "bbbb-2222"]);
    assert_eq!(
        post_each(&two, None, counting(&calls), |_, _| Ok(())),
        sent(&["aaaa-1111", "bbbb-2222"])
    );
    assert_eq!(calls.get(), 1, "two registrations built the message twice");

    // The unreadable registry takes the same path out, before the closure.
    let scratch = Scratch::new("socket-lazy-broken");
    let root = TempDir::new("state");
    let broken = Registry::open(root.path(), scratch.root()).expect("registry");
    std::fs::create_dir_all(broken.dir().parent().expect("a parent")).expect("parent");
    std::fs::write(broken.dir(), "not a directory").expect("in the way");
    assert_eq!(
        post_each(&broken, None, counting(&calls), |_, _| Ok(())),
        Posted::Failed
    );
    assert_eq!(
        calls.get(),
        1,
        "a message was built for a registry it could not read"
    );
}

/// A symlink is not what the registry wrote, and following one would read
/// whatever it points at into memory.
#[test]
fn a_symlinked_registration_is_skipped_rather_than_followed() {
    let (_scratch, _root, registry) = registry("socket-symlink", &["bbbb-2222"]);

    // The target is a whole registration under the name the link takes, moved
    // aside and pointed at. Anything less would be skipped for its content
    // whether or not the link was followed, and the guard would go untested.
    registry
        .put(&registration("aaaa-1111", "linked.sock"))
        .expect("put");
    let named = registry.dir().join("aaaa-1111.session");
    let elsewhere = registry.dir().join("elsewhere");
    std::fs::rename(&named, &elsewhere).expect("move it aside");
    if !linked_file(&elsewhere, &named) {
        return;
    }

    let listed = registry.list().expect("list");
    assert_eq!(
        listed
            .iter()
            .map(|it| it.session.as_str())
            .collect::<Vec<_>>(),
        vec!["bbbb-2222"],
        "the link was followed and what it points at was read"
    );
}

/// The true transport, which only unix can stand a server up for from `std`:
/// Windows named pipes have no server side outside the platform API, so the
/// gates above carry that leg and this one proves the bytes reach a real peer.
/// It drives `post_all`, which is the composition the pane itself calls.
#[cfg(unix)]
#[test]
fn a_real_socket_receives_the_two_lines() {
    use std::io::{BufRead, BufReader};
    use std::os::unix::net::UnixListener;

    use vigia::post::post_all;

    let scratch = Scratch::new("socket-real");
    let root = TempDir::new("state");
    let registry = Registry::open(root.path(), scratch.root()).expect("registry");

    // The only path in the suite that becomes a socket address, and an address
    // is not a path: `sun_path` is 104 bytes on macOS, where the default
    // temporary directory is long enough on its own that a fixture under it can
    // overflow. So this one is built short and outside the fixture.
    let path = std::path::PathBuf::from("/tmp").join(format!("vigia-{}.sock", std::process::id()));
    assert!(
        path.as_os_str().len() < 100,
        "the socket address has grown towards what macOS will take: {path:?}"
    );
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).expect("bind");
    registry
        .put(&registration("aaaa-1111", &path.to_string_lossy()))
        .expect("put");

    let taker = std::thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        BufReader::new(stream)
            .lines()
            .map(|line| line.expect("line"))
            .collect::<Vec<_>>()
    });

    assert_eq!(
        post_all(&registry, None, || "the note".to_owned()),
        sent(&["aaaa-1111"]),
        "the real transport refused a socket that is listening"
    );

    let lines = taker.join().expect("the taker");
    assert_eq!(lines.len(), 2, "{lines:?}");
    let auth: Value = serde_json::from_str(&lines[0]).expect("auth");
    assert_eq!(auth["token"], "token-of-aaaa-1111");
    let frame: Value = serde_json::from_str(&lines[1]).expect("frame");
    assert_eq!(frame["message"]["content"], "the note");

    // Bound rather than the fixture's, so it is this test's to clear.
    let _ = std::fs::remove_file(&path);
}

/// The slot counter is one per process and these tests move it, so they take
/// this before they do. Cargo runs a file's tests as threads of one binary.
static SLOTS: Mutex<()> = Mutex::new(());

/// Long enough that a machine under load still answers, short enough that a
/// post that never answers fails rather than hangs the suite.
const ANSWERED: Duration = Duration::from_secs(10);

/// Whether every slot is free, waited for: a thread gives its slot back as it
/// ends, which is just after it has answered.
fn all_slots_back() -> bool {
    for _ in 0..1_000 {
        let held: Vec<_> = (0..IN_FLIGHT_MAX).filter_map(|_| permit()).collect();
        let got = held.len();
        drop(held);
        if got == IN_FLIGHT_MAX {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

#[test]
fn post_slots() {
    // The pane is one process a reader presses Enter in all afternoon, so the
    // slots have to come back.
    let _slots = SLOTS.lock().unwrap_or_else(PoisonError::into_inner);
    // Two registries on purpose. The refusal is checked against one that would
    // answer `Unregistered` if it were ever reached, so `Failed` there can only
    // mean the slot was refused; the rounds after it use a socket that is not
    // there, so each holds its slot across a real failed connect rather than
    // across a directory read that finds nothing.
    let (_empty_scratch, _empty_root, empty) = registry("socket-spawn-none", &[]);
    let (_scratch, _root, registry) = registry("socket-spawn", &["aaaa-1111"]);
    let (tx, rx) = mpsc::channel();

    assert!(all_slots_back(), "another test left a slot out");
    let held: Vec<_> = (0..IN_FLIGHT_MAX)
        .map(|_| permit().expect("a slot"))
        .collect();
    let sender = tx.clone();
    spawn(
        empty,
        None,
        || "the note".to_owned(),
        move |posted| {
            let _ = sender.send(posted);
        },
    );
    assert_eq!(
        rx.recv_timeout(support::ceiling(ANSWERED))
            .expect("an answer with every slot out"),
        Posted::Busy,
        "a post with no slot to take reached the registry instead of being refused"
    );
    drop(held);

    // Twice the bound, one after another, which is the shape the pane has.
    for round in 0..IN_FLIGHT_MAX * 2 {
        assert!(
            all_slots_back(),
            "the slot before post {round} never came back"
        );
        let sender = tx.clone();
        spawn(
            registry.clone(),
            None,
            || "the note".to_owned(),
            move |posted| {
                let _ = sender.send(posted);
            },
        );
        assert_eq!(
            rx.recv_timeout(support::ceiling(ANSWERED))
                .unwrap_or_else(|_| panic!("post {round} never answered")),
            Posted::Failed
        );
    }
    assert!(all_slots_back(), "the last post kept its slot");
}

#[test]
fn a_week_of_dead_registrations_still_reaches_the_one_live_session() {
    // `SessionEnd` does not fire when a terminal is killed, so a registry
    // accumulates sessions that have gone. Each costs one failed connect, and
    // the note still reaches whoever is actually there.
    let dead: Vec<String> = (0..12).map(|n| format!("dead-{n:04}")).collect();
    let mut sessions: Vec<&str> = dead.iter().map(String::as_str).collect();
    sessions.push("live-0001");
    let (_scratch, _root, registry) = registry("socket-accumulated", &sessions);

    let taken = RefCell::new(Vec::new());
    let posted = post_each(
        &registry,
        None,
        || "the note".to_owned(),
        |registration, _| {
            if registration.session.starts_with("dead-") {
                return Err(io::Error::from(io::ErrorKind::NotFound));
            }
            taken.borrow_mut().push(registration.session.clone());
            Ok(())
        },
    );

    assert_eq!(
        posted,
        sent(&["live-0001"]),
        "the live session was not reached"
    );
    assert_eq!(
        taken.into_inner(),
        vec!["live-0001"],
        "the note went somewhere it should not have"
    );
    assert_eq!(
        registry.list().expect("list").len(),
        sessions.len(),
        "a refusal forgot a registration, which is SessionEnd's to do"
    );
}

#[test]
fn post_to_one() {
    // A note aimed at one session goes to it alone; one aimed at a session no
    // longer registered goes nowhere.
    let (_scratch, _root, two) = registry("socket-post-one", &["aaaa-1111", "bbbb-2222"]);
    let mut took = Vec::new();
    let posted = post_each(
        &two,
        Some("bbbb-2222"),
        || "the note".to_owned(),
        |to, _| {
            took.push(to.session.clone());
            Ok(())
        },
    );
    assert_eq!(posted, sent(&["bbbb-2222"]));
    assert_eq!(took, ["bbbb-2222"], "the note reached another session");

    took.clear();
    let posted = post_each(
        &two,
        None,
        || "the note".to_owned(),
        |to, _| {
            took.push(to.session.clone());
            Ok(())
        },
    );
    assert_eq!(posted, sent(&["aaaa-1111", "bbbb-2222"]));
    took.sort();
    assert_eq!(took, ["aaaa-1111", "bbbb-2222"], "all did not reach both");

    took.clear();
    let posted = post_each(
        &two,
        Some("cccc-3333"),
        || "the note".to_owned(),
        |to, _| {
            took.push(to.session.clone());
            Ok(())
        },
    );
    assert_eq!(posted, Posted::Unregistered);
    assert!(
        took.is_empty(),
        "a note for an ended session reached {took:?}"
    );
}

/// `count` notes over two files, each with a line around it.
fn many(count: u32, body: &str) -> Vec<vigia::post::Placed> {
    (0..count)
        .map(|at| {
            let mut one = support::note(&format!("id-{at}"), at + 1, "text", body);
            one.path = if at < count / 2 { "a.rs" } else { "b.rs" }.to_owned();
            (one, vec![(at + 1, "text".to_owned())])
        })
        .collect()
}

#[test]
fn one_message_each_send() {
    use vigia::post::{Messages, contents};
    let notes = many(23, "look");
    let Messages(said) = contents(&notes);
    assert_eq!(said.len(), 1, "a send of 23 is not one message");
    assert!(said[0].starts_with(vigia::post::OPENING), "{}", said[0]);
    let mut from = 0;
    for (at, (note, _)) in notes.iter().enumerate() {
        let place = format!(
            "\n{}. {}:{}\n\nlook\n\n> {} | text\n",
            at + 1,
            note.path,
            note.line,
            note.line
        );
        let found = said[0][from..]
            .find(&place)
            .expect("a note is missing or late");
        let id = format!("{place}\nIts id: {:?}\n", note.id);
        assert!(
            said[0][from + found..].starts_with(&id),
            "no id after {place}"
        );
        from += found;
    }
    assert_eq!(said[0].matches("Act on").count(), 1);

    // One alone reads as it always did.
    let (note, around) = &notes[0];
    assert_eq!(contents(&notes[..1]).0, [content(note, around)]);
    assert_eq!(
        content(note, around),
        "vigia note on a.rs:1\n\nlook\n\n> 1 | text\n\nAct on it, then resolve it with the vigia \
         MCP server: resolve(id: \"id-0\", note: \"<one line: what you did, or why you \
         declined>\"). Ask only if the note is unclear, and ask here, with options: the pane \
         cannot answer.\n"
    );
    assert!(contents(&[]).0.is_empty());
}

#[test]
fn large_send_splits() {
    use vigia::post::{LINE_MAX, contents, user_frame};
    // Newlines and quotes take two bytes on the line, so a count of characters
    // would let one through that is twice the size.
    let notes = many(30, &"\"\n".repeat(40_000));
    let said = contents(&notes).0;
    assert!((5..=6).contains(&said.len()), "{} messages", said.len());
    let mut ids = Vec::new();
    for message in &said {
        assert!(user_frame("session", message).len() <= LINE_MAX);
        assert!(message.starts_with(vigia::post::OPENING));
        ids.extend(
            message
                .lines()
                .filter_map(|line| line.strip_prefix("Its id: ")),
        );
    }
    let want: Vec<String> = (0..30).map(|at| format!("\"id-{at}\"")).collect();
    assert_eq!(ids, want, "a note was lost, doubled or moved");

    // Each names the folder, since the agent can read them apart, and still fits.
    let folder = content_away(Path::new(env!("CARGO_MANIFEST_DIR")));
    for message in contents(&notes).ending(&folder).0 {
        assert_eq!(message.matches(&folder).count(), 1);
        assert!(user_frame("session", &message).len() <= LINE_MAX);
    }

    // One note no line can hold is refused, and nothing of it is written.
    let (_scratch, _root, registry) = registry("socket-large", &["aaaa-1111"]);
    let mut wrote = Vec::new();
    let one = many(1, &"x".repeat(LINE_MAX));
    let posted = post_each(
        &registry,
        None,
        || contents(&one),
        |to, message| vigia::post::write_to(&mut wrote, to, message),
    );
    assert_eq!(posted, Posted::Busy);
    assert!(wrote.is_empty());

    // Those around it still go, and the send does not read as sent.
    let mut three = many(3, "look");
    three[1].0.body = "x".repeat(LINE_MAX);
    let mut said = Vec::new();
    let posted = post_each(
        &registry,
        None,
        || contents(&three),
        |to, message| {
            vigia::post::write_to(&mut std::io::sink(), to, message)?;
            said.push(message.to_owned());
            Ok(())
        },
    );
    assert_eq!(posted, Posted::Busy);
    assert_eq!(said.len(), 2);
    assert!(said[0].contains("id-0") && said[1].contains("id-2"));
}

#[test]
fn part_taken_is_not_sent() {
    use vigia::post::Messages;
    let (_scratch, _root, registry) = registry("socket-part", &["aaaa-1111"]);
    let mut said = Vec::new();
    let three = || Messages(["one", "two", "three"].map(str::to_owned).into());
    let posted = post_each(&registry, None, three, |_, message| {
        said.push(message.to_owned());
        if message == "two" {
            return Err(std::io::ErrorKind::BrokenPipe.into());
        }
        Ok(())
    });
    assert_eq!(posted, Posted::Busy, "a send cut off halfway reads as sent");
    assert_eq!(said, ["one", "two"]);
}

#[cfg(unix)]
#[test]
fn posts_wait_for_a_slot() {
    // More at once than there are slots, to a session slow to take each: every
    // one goes, and none is refused.
    use std::io::Read;
    let _slots = SLOTS.lock().unwrap_or_else(PoisonError::into_inner);
    assert!(all_slots_back());
    let scratch = Scratch::new("socket-wait");
    let root = TempDir::new("state");
    let registry = Registry::open(root.path(), scratch.root()).expect("registry");
    let path = std::path::PathBuf::from("/tmp").join(format!("vigia-w{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let listener = std::os::unix::net::UnixListener::bind(&path).expect("bind");
    registry
        .put(&registration("aaaa-1111", &path.to_string_lossy()))
        .expect("put");
    const POSTS: usize = IN_FLIGHT_MAX * 3;
    let (tx, rx) = mpsc::channel();
    let held: Vec<_> = (0..IN_FLIGHT_MAX).filter_map(|_| permit()).collect();
    for _ in 0..POSTS {
        let tx = tx.clone();
        spawn(
            registry.clone(),
            None,
            || "the note".to_owned(),
            move |posted| drop(tx.send(posted)),
        );
    }
    std::thread::sleep(Duration::from_millis(200));
    assert!(rx.try_recv().is_err(), "one did not wait");
    drop(held);
    for _ in 0..POSTS {
        let mut text = String::new();
        let (mut stream, _) = listener.accept().expect("accept");
        stream.read_to_string(&mut text).expect("read");
        assert!(text.contains("the note"));
    }
    for _ in 0..POSTS {
        let posted = rx.recv_timeout(support::ceiling(ANSWERED)).expect("answer");
        assert_eq!(posted, sent(&["aaaa-1111"]));
    }
    let _ = std::fs::remove_file(&path);
}
