//! `SPEC.md` §11.2 B21's send rung: where a running agent session records the
//! socket the pane posts a note into.

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use support::{Scratch, TempDir, files_in, note, registration};
use vigia_core::{
    Directories, Holder, Lineage, Registry, SentFrom, Servers, Store, Subagents, Whereabouts,
};

/// A registry on a fresh state root for a fresh repository.
fn registry(name: &str) -> (Scratch, TempDir, Registry) {
    let scratch = Scratch::new(name);
    let root = TempDir::new("state");
    let registry = Registry::open(root.path(), scratch.root()).expect("open");
    (scratch, root, registry)
}

#[test]
fn a_registration_round_trips_through_the_registry() {
    let (_scratch, _root, registry) = registry("session-round-trip");

    // The shapes both platforms actually hand a hook: a named pipe on Windows,
    // whose backslashes must survive, and a socket path on unix.
    let pipe = r"\\.\pipe\LOCAL\cc-msg-e616753ecb04ded84d11504b757e8728";
    let written = registration("e4bf7fd6-1414-48d5-a559-a78958b6cbb3", pipe);
    registry.put(&written).expect("put");

    let listed = registry.list().expect("list");
    assert_eq!(listed, vec![written.clone()]);
    assert_eq!(listed[0].socket, pipe, "the pipe path survives whole");
    assert_eq!(listed[0].token, written.token);
}

#[test]
fn two_worktrees_never_share_one_registry() {
    // The reader runs a pane per project, so a note pinned in one tree must
    // never reach the agent working another.
    let here = Scratch::new("session-here");
    let there = Scratch::new("session-there");
    let root = TempDir::new("state");

    let ours = Registry::open(root.path(), here.root()).expect("open here");
    let theirs = Registry::open(root.path(), there.root()).expect("open there");
    assert_ne!(ours.dir(), theirs.dir());

    ours.put(&registration("aaaa-1111", "here.sock"))
        .expect("put");
    assert_eq!(ours.list().expect("ours").len(), 1);
    assert!(theirs.list().expect("theirs").is_empty());
}

#[test]
fn session_end_removes_only_that_session() {
    let (_scratch, _root, registry) = registry("session-end");
    registry
        .put(&registration("aaaa-1111", "one.sock"))
        .expect("one");
    registry
        .put(&registration("bbbb-2222", "two.sock"))
        .expect("two");
    assert_eq!(registry.list().expect("both").len(), 2);

    registry.remove("aaaa-1111").expect("remove");
    let left = registry.list().expect("left");
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].session, "bbbb-2222");

    // Two panes may both clear a session that has already gone.
    registry
        .remove("aaaa-1111")
        .expect("removing it twice is not an error");
}

#[test]
fn a_torn_registration_is_skipped_and_the_rest_still_list() {
    // A session killed mid-write must not cost the reader the sessions that
    // did register: one unusable file is one skipped file.
    let (_scratch, _root, registry) = registry("session-torn");
    registry
        .put(&registration("bbbb-2222", "good.sock"))
        .expect("good");

    fs::create_dir_all(registry.dir()).expect("dir");
    fs::write(
        registry.dir().join("aaaa-1111.session"),
        "not a registration\n",
    )
    .expect("torn");
    fs::write(
        registry.dir().join("cccc-3333.session"),
        "vigia session 1\n",
    )
    .expect("cut short");

    let listed = registry.list().expect("list");
    assert_eq!(listed.len(), 1, "only the whole one lists: {listed:?}");
    assert_eq!(listed[0].session, "bbbb-2222");
}

#[test]
fn a_file_the_registry_would_never_write_is_never_read() {
    // On Windows a device name opens the device, so the registry reads only
    // names it would itself have written.
    let (_scratch, _root, registry) = registry("session-names");
    fs::create_dir_all(registry.dir()).expect("dir");
    fs::write(registry.dir().join("con.session"), "vigia session 1\n").expect("device");
    fs::write(registry.dir().join("notes.txt"), "not ours\n").expect("stranger");

    assert!(registry.list().expect("list").is_empty());
    assert!(
        registry.put(&registration("../escape", "x.sock")).is_err(),
        "a session id that is not one cannot name a file"
    );
}

#[test]
fn the_registry_sits_outside_the_directory_the_store_watches() {
    // The pane watches its store directory, and `Store::watch` raises on that
    // directory's own path. A registration written inside it would wake every
    // pane on the worktree at every session start with nothing to redraw.
    let scratch = Scratch::new("session-outside");
    let root = TempDir::new("state");
    let store = Store::open(root.path(), scratch.root()).expect("store");
    let registry = Registry::open(root.path(), scratch.root()).expect("registry");

    assert!(
        !registry.dir().starts_with(store.dir()),
        "the registry {:?} is under the store {:?}",
        registry.dir(),
        store.dir()
    );
    assert!(!store.dir().starts_with(registry.dir()));

    registry
        .put(&registration("aaaa-1111", "one.sock"))
        .expect("put");
    assert!(
        files_in(store.dir()).is_empty(),
        "registering wrote into the store the pane watches"
    );
}

#[test]
fn an_empty_registry_lists_nothing_rather_than_failing() {
    // The common case by far: a reader who never installed the hook. Nothing
    // is on disk and Enter must not treat that as an error.
    let (_scratch, _root, registry) = registry("session-empty");
    assert!(!registry.dir().exists(), "opening creates nothing");
    assert!(registry.list().expect("list").is_empty());
}

#[test]
fn the_newest_registration_lists_last() {
    // A note goes to every registered session, and the order is the order they
    // arrived, so a listing reads as a history rather than a filesystem order.
    let (_scratch, _root, registry) = registry("session-order");
    let mut older = registration("bbbb-2222", "older.sock");
    older.written = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
    let mut newer = registration("aaaa-1111", "newer.sock");
    newer.written = SystemTime::UNIX_EPOCH + Duration::from_secs(2_000);

    registry.put(&newer).expect("newer");
    registry.put(&older).expect("older");

    let listed = registry.list().expect("list");
    assert_eq!(
        listed
            .iter()
            .map(|r| r.session.as_str())
            .collect::<Vec<_>>(),
        vec!["bbbb-2222", "aaaa-1111"]
    );
}

#[test]
fn registering_a_session_again_replaces_what_it_had() {
    // A resume, a clear and a fork all fire `SessionStart` again for the same
    // session, and a session's socket is not the same one twice. Two rows for
    // one session would post the note down a socket that has gone.
    let (_scratch, _root, registry) = registry("session-again");
    registry
        .put(&registration("aaaa-1111", "first.sock"))
        .expect("first");

    let mut again = registration("aaaa-1111", "second.sock");
    again.token = "a-newer-token".to_owned();
    registry.put(&again).expect("again");

    let listed = registry.list().expect("list");
    assert_eq!(listed, vec![again], "one session, its newest registration");
    assert_eq!(files_in(registry.dir()).len(), 1, "a second file was left");
}

#[test]
fn a_time_no_clock_can_hold_is_skipped_rather_than_a_panic() {
    // The number comes off the disk, and adding to a `SystemTime` panics on
    // overflow. A corrupt registration costs that session and never the pane,
    // which reads this on every Enter.
    let (_scratch, _root, registry) = registry("session-overflow");
    registry
        .put(&registration("bbbb-2222", "good.sock"))
        .expect("good");

    fs::create_dir_all(registry.dir()).expect("dir");
    let far = format!(
        "vigia session 1\nsession: aaaa-1111\nwritten: {}\nsocket 4\nsock\ntoken 3\nabc\n",
        u64::MAX
    );
    fs::write(registry.dir().join("aaaa-1111.session"), far).expect("write");

    let listed = registry.list().expect("list");
    assert_eq!(listed.len(), 1, "the far future was read: {listed:?}");
    assert_eq!(listed[0].session, "bbbb-2222");
}

#[test]
fn a_listing_never_sees_half_a_registration_being_written() {
    // The hook writes while the pane lists, in two processes with no lock
    // between them. Every listing is whole files or none of them.
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let (_scratch, _root, registry) = registry("session-racing");
    // The writer runs until the reader has caught it at work, bounded so it
    // ends either way, which is what the store's own race gate does: a writer
    // that finishes first would leave the reader with nothing to interleave.
    let enough = Arc::new(AtomicBool::new(false));
    let writing = registry.clone();
    let told = Arc::clone(&enough);
    let writer = std::thread::spawn(move || {
        for n in 0..4_000 {
            if told.load(Ordering::Relaxed) {
                break;
            }
            writing
                .put(&registration("aaaa-1111", &format!("socket-{n}")))
                .expect("put");
        }
    });

    let mut seen = 0;
    while !writer.is_finished() {
        for one in registry
            .list()
            .expect("a listing while another hand writes")
        {
            assert_eq!(one.session, "aaaa-1111");
            assert!(
                one.socket.starts_with("socket-"),
                "a torn socket: {:?}",
                one.socket
            );
            assert_eq!(one.token, "token-of-aaaa-1111", "a torn token");
            seen += 1;
        }
        if seen > 0 {
            enough.store(true, Ordering::Relaxed);
        }
    }
    writer.join().expect("the writer");
    assert!(seen > 0, "the listing never caught the writer at work");
}

/// A place whose key is not one `key` writes names no worktree: it is joined
/// into a path the registry removes from.
#[test]
fn place_key_checked() {
    let root = TempDir::new("place-key");
    let dir = root.path().join("sessions").join("where");
    std::fs::create_dir_all(&dir).expect("dir");
    let whereabouts = vigia_core::Whereabouts::open(root.path());
    for key in ["../../x", "", "ABCDEFabcdef0123456789abcdef01234567890"] {
        let text = format!("vigia where 1\nkey: {key}\nworkdir 1\n/\ncwd 1\n/\n");
        std::fs::write(dir.join("s1"), text).expect("write");
        assert_eq!(whereabouts.get("s1"), None, "key {key:?} was read");
    }
    let good = format!(
        "vigia where 1\nkey: {}\nworkdir 1\n/\ncwd 1\n/\n",
        "a".repeat(40)
    );
    std::fs::write(dir.join("s1"), good).expect("write");
    assert!(
        whereabouts.get("s1").is_some(),
        "a well-formed place was not read"
    );
}

/// A session's name is kept apart from its registration, and a registration
/// file stays in the format a pane started before names existed reads.
#[test]
fn title_beside_registration() {
    let (_scratch, _root, registry) = registry("session-title");
    let session = "e4bf7fd6-1414-48d5-a559-a78958b6cbb3";
    let written = registration(session, "/tmp/cc-msg.sock");
    registry.put(&written).expect("put");
    assert_eq!(registry.title(session), None, "a title from nowhere");

    registry
        .put_title(session, Some("checkout flow"))
        .expect("title");
    assert_eq!(registry.title(session).as_deref(), Some("checkout flow"));
    assert_eq!(
        registry.list().expect("list"),
        vec![written.clone()],
        "a title file changed what the registry lists"
    );
    let file = registry.dir().join(format!("{session}.session"));
    let text = fs::read_to_string(file).expect("registration");
    assert!(
        text.starts_with("vigia session 1\n"),
        "the registration left the format older panes read: {text:?}"
    );

    registry
        .put_title(session, Some("payments"))
        .expect("rename");
    assert_eq!(registry.title(session).as_deref(), Some("payments"));
    registry.put_title(session, None).expect("unname");
    assert_eq!(
        registry.title(session),
        None,
        "an unnamed session kept a name"
    );

    registry
        .put_title(session, Some("payments"))
        .expect("title");
    registry.remove(session).expect("remove");
    assert_eq!(
        registry.title(session),
        None,
        "a removed session kept its name"
    );
    let left = files_in(registry.dir());
    assert!(left.is_empty(), "removing left files behind: {left:?}");
}

/// Pruning forgets the registration whose socket was gone and its title. It
/// keeps the session's place, which its notes server follows, and keeps a
/// registration the session wrote again since.
#[test]
fn prune_forgets_session() {
    let (scratch, root, registry) = registry("session-prune");
    let whereabouts = vigia_core::Whereabouts::open(root.path());
    let session = "e4bf7fd6-1414-48d5-a559-a78958b6cbb3";
    let gone = registration(session, "/tmp/cc-msg.sock");
    registry.put(&gone).expect("put");
    registry
        .put_title(session, Some("payments"))
        .expect("title");
    whereabouts
        .set(session, scratch.root(), ".")
        .expect("place");

    let again = registration(session, "/tmp/cc-msg-resumed.sock");
    registry.put(&again).expect("resume");
    registry.prune(&gone).expect("prune");
    assert_eq!(
        registry.list().expect("list"),
        vec![again.clone()],
        "a prune removed the registration written after it"
    );
    assert!(
        registry.title(session).is_some(),
        "the resumed session lost its title"
    );

    registry.prune(&again).expect("prune");
    assert!(registry.list().expect("list").is_empty(), "still listed");
    assert_eq!(registry.title(session), None, "the title outlived it");
    assert!(whereabouts.get(session).is_some(), "the place was cleared");
}

/// A repository with two linked worktrees beside it, and a state root.
struct Trees {
    main: Scratch,
    a: PathBuf,
    b: PathBuf,
    root: TempDir,
    _beside: TempDir,
}

impl Trees {
    fn new(name: &str) -> Self {
        let main = Scratch::new(&format!("{name}-main"));
        main.write("src/lib.rs", "one\n");
        main.commit_all("initial");
        let beside = TempDir::new(&format!("{name}-beside"));
        let [a, b] = ["a", "b"].map(|branch| {
            let tree = beside.path().join(branch);
            let path = tree.to_str().expect("UTF-8");
            main.git(&["worktree", "add", "-q", "-b", branch, path, "HEAD"]);
            tree
        });
        Self {
            main,
            a,
            b,
            root: TempDir::new(&format!("{name}-state")),
            _beside: beside,
        }
    }

    /// Place `s1` in `workdir`, reported from `cwd`, its process in `process`.
    fn place(&self, workdir: &Path, cwd: &Path, process: Option<&Path>) {
        let registry = Registry::open(self.root.path(), workdir).expect("registry");
        registry.put(&registration("s1", "s1.sock")).expect("put");
        registry.put_title("s1", Some("checkout")).expect("title");
        let places = Whereabouts::open(self.root.path());
        places.set_process("s1", process).expect("process");
        places
            .set("s1", workdir, cwd.to_str().expect("UTF-8"))
            .expect("place");
    }

    /// Which of main, `a` and `b` list `s1` while its process is in `process`.
    fn listed(&self, process: Option<&Path>) -> Vec<&'static str> {
        let process = process.map(Path::to_path_buf);
        let read = Directories::new(move |_| process.clone());
        [("main", self.main.root()), ("a", &self.a), ("b", &self.b)]
            .into_iter()
            .filter(|(_, tree)| {
                let sessions = Registry::open(self.root.path(), tree)
                    .expect("registry")
                    .reading(read.clone())
                    .list()
                    .expect("list");
                !sessions.is_empty()
            })
            .map(|(name, _)| name)
            .collect()
    }
}

/// A process that changed directory to another worktree moves its session
/// there, and to one worktree only.
#[test]
fn process_moves_session() {
    let trees = Trees::new("now-moves");
    let main = trees.main.root();
    trees.place(main, main, Some(main));
    assert_eq!(
        trees.listed(Some(main)),
        ["main"],
        "a session at rest moved"
    );
    assert_eq!(trees.listed(Some(&trees.a)), ["a"], "the move was not read");
    assert_eq!(
        trees.listed(Some(&main.join("src"))),
        ["main"],
        "a subfolder moved it"
    );
    assert_eq!(trees.listed(None), ["main"], "no answer lost the place");
}

/// A session that entered a worktree works there before its place says so, and
/// so does an agent it starts beside itself.
#[test]
fn agent_beside_moved_session() {
    let trees = Trees::new("now-agent");
    let main = trees.main.root();
    trees.place(main, main, Some(main));
    let process = trees.a.clone();
    let agents = vigia_core::Subagents::open(trees.root.path())
        .reading(Directories::new(move |_| Some(process.clone())));
    let start = |id: &str, tree: &Path| {
        let cwd = tree.to_str().expect("UTF-8");
        agents.start(id, "s1", "Explore", tree, cwd).expect("start")
    };
    assert!(!start("a1", &trees.a), "listed beside its session");
    assert!(start("a2", main), "not listed where the session was");
    assert_eq!(agents.shown_in(main).len(), 1);
    assert_eq!(agents.shown_in(&trees.a).len(), 0);
}

/// A place written before processes were read is judged from the directory its
/// hook reported.
#[test]
fn older_place_moves() {
    let trees = Trees::new("now-older");
    let main = trees.main.root();
    trees.place(main, main, None);
    assert_eq!(trees.listed(Some(main)), ["main"]);
    assert_eq!(trees.listed(Some(&trees.a)), ["a"]);
}

/// A place that differs from the process's directory holds until the process
/// goes to another worktree.
#[test]
fn named_place_holds() {
    let trees = Trees::new("now-named");
    let main = trees.main.root();
    trees.place(&trees.a, main, Some(main));
    assert_eq!(trees.listed(Some(main)), ["a"], "the named place was lost");
    assert_eq!(trees.listed(None), ["a"]);
    assert_eq!(
        trees.listed(Some(&trees.b)),
        ["b"],
        "a real move did not win over the named place"
    );
}

/// Another repository, or a folder in none, is not a move.
#[test]
fn process_elsewhere_stays() {
    let trees = Trees::new("now-elsewhere");
    let main = trees.main.root();
    let other = Scratch::new("now-elsewhere-other");
    other.write("a.txt", "a\n");
    other.commit_all("initial");
    let outside = TempDir::new("now-elsewhere-outside");
    trees.place(&trees.a, main, Some(main));
    assert_eq!(trees.listed(Some(other.root())), ["a"]);
    assert_eq!(trees.listed(Some(outside.path())), ["a"]);
}

/// A removed worktree gives way to the process's directory, then to the one
/// the hook reported.
#[test]
fn removed_place_falls_back() {
    let trees = Trees::new("now-removed");
    let main = trees.main.root();
    trees.place(&trees.a, main, Some(main));
    std::fs::remove_dir_all(&trees.a).expect("remove");
    let of = |process: Option<&Path>| {
        let process = process.map(Path::to_path_buf);
        Registry::place_now(
            trees.root.path(),
            "s1",
            &Directories::new(move |_| process.clone()),
        )
        .expect("a place")
        .workdir
    };
    let main = std::fs::canonicalize(main).expect("canonical");
    assert_eq!(of(Some(&main)), main, "the process's directory");
    assert_eq!(of(None), main, "the reported directory");
}

/// A session is found by its socket.
#[test]
fn session_found_by_socket() {
    let trees = Trees::new("now-whole");
    let main = trees.main.root();
    trees.place(main, main, Some(main));
    let on = |socket| Registry::session_on(trees.root.path(), socket);
    assert_eq!(on("s1.sock").as_deref(), Some("s1"));
    assert_eq!(on("other.sock"), None);
}

/// Forgetting a place forgets the process's directory with it.
#[test]
fn cleared_place_leaves_nothing() {
    let trees = Trees::new("now-cleared");
    let main = trees.main.root();
    trees.place(main, main, Some(main));
    let places = Whereabouts::open(trees.root.path());
    places.clear("s1").expect("clear");
    assert!(files_in(places.dir()).is_empty(), "a file was left behind");
}

#[test]
fn sent_from() {
    let root = TempDir::new("sent-from");
    let worktrees = |sent: &SentFrom| -> Vec<std::path::PathBuf> {
        let stores = sent.stores().expect("read");
        stores.into_iter().map(|(workdir, _)| workdir).collect()
    };
    let (one, two) = (root.path().join("one"), root.path().join("two"));
    for dir in [&one, &two] {
        std::fs::create_dir(dir).expect("a worktree");
    }
    let real = |dir: &std::path::Path| std::fs::canonicalize(dir).expect("canonical");
    let (first, second) = (real(&one), real(&two));
    let sent = SentFrom::open(root.path(), "s1").expect("an id");
    assert!(worktrees(&sent).is_empty());
    assert!(!sent.dir().exists(), "opening wrote something");

    sent.add(&two).expect("add");
    sent.add(&one).expect("add");
    sent.add(&one).expect("twice is once");
    assert_eq!(worktrees(&sent), [first.clone(), second]);
    let other = SentFrom::open(root.path(), "s2").expect("an id");
    assert!(worktrees(&other).is_empty(), "another session's");

    // A worktree that has gone is still named, so its notes can say so.
    std::fs::remove_dir(&two).expect("remove");
    assert_eq!(worktrees(&sent).len(), 2);

    // What this version did not write is skipped.
    let file = |name: &str, text: &str| std::fs::write(sent.dir().join(name), text).expect("write");
    file("notes.txt", "vigia sent 1\n");
    file(&"a".repeat(40), "vigia sent 2\nworkdir 1\n/\n");
    file(&"b".repeat(40), "vigia sent 1\nworkdir 4\nhere\n");
    assert_eq!(worktrees(&sent).len(), 2);
    assert!(Whereabouts::open(root.path()).get("s1").is_none());
}

#[test]
fn sent_from_bad_id() {
    let root = TempDir::new("sent-from-id");
    for id in ["", "..", "a/b", "a.b"] {
        assert!(SentFrom::open(root.path(), id).is_err(), "{id:?}");
    }
}

#[test]
fn sent_from_pruned() {
    let (_scratch, root, registry) = registry("sent-from-pruned");
    let waits = |name: &str, holder: &str| {
        let dir = root.path().join(name);
        std::fs::create_dir(&dir).expect("a worktree");
        let store = Store::open(root.path(), &dir).expect("a store");
        store.hold(&support::note("n1", 1, "a", "b")).expect("hold");
        let holder = Holder {
            session: holder.to_owned(),
            name: "agent".to_owned(),
        };
        store.send("n1", Some(&holder)).expect("send");
        dir
    };
    let (mine, other) = (waits("mine", "s1"), waits("other", "s2"));
    let sent = SentFrom::open(root.path(), "s1").expect("an id");
    for dir in [&mine, &other] {
        sent.add(dir).expect("add");
    }
    let gone = registration("s1", "/tmp/s1.sock");
    registry.put(&gone).expect("put");
    let gone = registry.get("s1").expect("registered");
    let kept = [std::fs::canonicalize(&mine).expect("canonical")];
    // Its note is still there for when the session is resumed, and so is the
    // record of a worktree that has been removed.
    std::fs::remove_dir(&mine).expect("remove");
    registry.prune(&gone).expect("prune");
    let left = sent.stores().expect("read");
    let paths: Vec<_> = left.iter().map(|(workdir, _)| workdir.clone()).collect();
    assert_eq!(paths, kept);
    let listing = left[0].1.list().expect("its notes").sent_to("s1");
    assert_eq!(listing.notes.len(), 1, "a removed worktree's notes");

    let store = std::fs::read_dir(root.path()).expect("root");
    for entry in store
        .filter_map(|it| it.ok())
        .filter(|it| it.file_name().len() == 40)
    {
        std::fs::remove_dir_all(entry.path()).expect("the notes");
    }
    registry.put(&gone).expect("put");
    let gone = registry.get("s1").expect("registered");
    registry.prune(&gone).expect("prune");
    assert!(!sent.dir().exists(), "an empty folder was left");
}

/// Every change the reader makes tells the agent the note is or was with, which
/// may work where it does not watch this store.
#[test]
fn sent_from_rings() {
    let scratch = Scratch::new("rings");
    scratch.write("a.txt", "a\n");
    scratch.commit_all("initial");
    let root = TempDir::new("rings-state");
    let places = Whereabouts::open(root.path());
    let bell = |id: &str| SentFrom::open(root.path(), id).expect("an id").bell();
    let rang = |id: &str| std::fs::remove_file(bell(id)).is_ok();
    let agent = |id: &str| Holder {
        session: id.to_owned(),
        name: id.to_owned(),
    };
    let store = Store::open(root.path(), scratch.root()).expect("store");
    let written = note("n1", 1, "a", "look");
    store.hold(&written).expect("hold");
    store.send("n1", Some(&agent("s1"))).expect("send");
    assert!(!rang("s1"), "a session with no place, so one that ended");

    for id in ["s1", "s2"] {
        places.set(id, scratch.root(), "here").expect("place");
    }
    assert!(
        store.rewrite(&written).expect("edit") && rang("s1"),
        "an edit"
    );
    store.send("n1", Some(&agent("s2"))).expect("move");
    assert!(rang("s1") && rang("s2"), "a move tells both");
    store.hold(&written).expect("take back");
    assert!(rang("s2") && !rang("s1"), "taken back");
    store.send("n1", Some(&agent("s1"))).expect("send");
    assert!(rang("s1"));
    assert!(places.get("s1.sent").is_none(), "read as a place");
    store.remove("n1").expect("withdraw");
    assert!(rang("s1"), "withdrawn");

    Lineage::open(root.path()).put("s1", "s2").expect("put");
    store.hold(&written).expect("hold");
    store.send("n1", Some(&agent("s1"))).expect("send");
    assert!(rang("s2") && !rang("s1"), "what it goes on as is told");
    Lineage::open(root.path()).forget("s1").expect("forget");

    SentFrom::open(root.path(), "s1")
        .expect("an id")
        .ring()
        .expect("ring");
    places.clear("s1").expect("clear");
    assert!(!bell("s1").exists(), "left behind");
}

/// A record still being written is no server yet, and pruning its session leaves
/// it to its writer.
#[test]
fn unfinished_record() {
    let (_scratch, root, registry) = registry("servers-unfinished");
    let servers = Servers::open(root.path());
    servers.add("/tmp/one.sock", 1).expect("add");
    let dir = root.path().join("sessions/servers");
    let entry = fs::read_dir(&dir).expect("read").next();
    let record = entry.expect("a record").expect("an entry").path();
    let name = record.file_name().expect("a name").to_string_lossy();
    let writing = dir.join(format!("{name}.1-0.tmp"));
    fs::rename(&record, &writing).expect("rename");
    assert!(!servers.answers("/tmp/one.sock"), "still being written");

    let gone = registration("s1", "/tmp/one.sock");
    registry.put(&gone).expect("put");
    registry.prune(&gone).expect("prune");
    assert!(writing.is_file(), "taken from its writer");

    servers.sweep(Duration::ZERO, |_| false);
    assert!(!writing.exists(), "a killed server's was kept");
}

/// Two servers of one session each keep their own record, and a killed one's
/// goes once its socket has.
#[test]
fn servers_by_socket() {
    let root = TempDir::new("servers");
    let servers = Servers::open(root.path());
    assert!(!servers.answers("/tmp/one.sock"));
    servers.add("/tmp/one.sock", 1).expect("add");
    servers.add("/tmp/one.sock", 2).expect("add");
    assert!(!servers.answers("/tmp/two.sock"), "another session's");
    servers.remove("/tmp/one.sock", 1).expect("remove");
    assert!(servers.answers("/tmp/one.sock"), "the other one still runs");
    servers.remove("/tmp/one.sock", 1).expect("twice is once");

    servers.add("/tmp/two.sock", 3).expect("add");
    servers.sweep(Duration::from_secs(60), |_| false);
    assert!(servers.answers("/tmp/one.sock"), "too new to judge");
    servers.sweep(Duration::ZERO, |socket| socket == "/tmp/two.sock");
    assert!(!servers.answers("/tmp/one.sock"), "its socket has gone");
    assert!(servers.answers("/tmp/two.sock"));
}

#[test]
fn lineage_followed() {
    let root = TempDir::new("lineage");
    let lineage = Lineage::open(root.path());
    assert_eq!(lineage.now("s1"), "s1");
    lineage.put("s1", "s2").expect("put");
    lineage.put("s2", "s3").expect("put");
    assert_eq!(lineage.now("s1"), "s3");
    let mut before = lineage.before("s3");
    before.sort();
    assert_eq!(before, ["s1", "s2"]);
    assert!(lineage.before("s2").is_empty(), "it goes on as another");

    // The one that runs goes on as nothing, so no circle can form.
    lineage.put("s3", "s1").expect("put");
    assert_eq!(lineage.now("s2"), "s1");
    assert_eq!(lineage.now("s1"), "s1");
    lineage.forget("s3").expect("forget");
    assert_eq!(lineage.now("s2"), "s3");
    assert!(lineage.put("../s1", "s2").is_err());
    assert!(lineage.put("s1", "a/b").is_err());
}

#[test]
fn lineage_swept() {
    let scratch = Scratch::new("lineage-swept");
    let root = TempDir::new("lineage-swept-state");
    let lineage = Lineage::open(root.path());
    let sent = |id: &str| SentFrom::open(root.path(), id).expect("an id");
    // Nothing was sent to it or to one before it, and none of them runs.
    lineage.put("a1", "a2").expect("put");
    // A note was sent to the first of three.
    sent("b1").add(scratch.root()).expect("add");
    lineage.put("b1", "b2").expect("put");
    lineage.put("b2", "b3").expect("put");
    // One was sent to what it goes on as.
    sent("e2").add(scratch.root()).expect("add");
    lineage.put("e1", "e2").expect("put");
    // What it goes on as runs.
    lineage.put("c1", "c2").expect("put");
    let registry = Registry::open(root.path(), scratch.root()).expect("registry");
    registry.put(&registration("c2", "c.sock")).expect("put");
    let places = Whereabouts::open(root.path());
    places.set("c2", scratch.root(), "").expect("place");
    lineage.put_cleared("d.sock", "d1").expect("put");

    lineage.sweep(Duration::from_secs(60));
    assert_eq!(lineage.now("a1"), "a1");
    assert_eq!(lineage.now("b1"), "b3");
    assert_eq!(lineage.now("c1"), "c2");
    assert_eq!(lineage.now("e1"), "e2");
    assert_eq!(lineage.cleared("d.sock").as_deref(), Some("d1"), "too new");
    lineage.sweep(Duration::ZERO);
    assert_eq!(lineage.cleared("d.sock"), None);
}

#[test]
fn record_outlives_clear() {
    // The end's cleanup can run once the next session is known.
    let scratch = Scratch::new("record-clear");
    let root = TempDir::new("record-clear-state");
    let store = Store::open(root.path(), scratch.root()).expect("store");
    store.hold(&note("n1", 1, "a", "look")).expect("hold");
    let agent = Holder {
        session: "s1".to_owned(),
        name: "s1".to_owned(),
    };
    store.send("n1", Some(&agent)).expect("send");
    let sent = |id: &str| SentFrom::open(root.path(), id).expect("an id");
    Lineage::open(root.path()).put("s1", "s2").expect("put");
    sent("s1").prune().expect("prune");
    assert_eq!(sent("s2").stores().expect("stores").len(), 1);
    store.remove("n1").expect("remove");
    sent("s2").prune().expect("prune");
    assert!(!sent("s1").dir().exists(), "left behind");
}

/// A repository with the worktrees `one` and `two`, and the session `s1`
/// registered in the main one.
struct Started {
    scratch: Scratch,
    root: TempDir,
    agents: Subagents,
}

impl Started {
    fn new(name: &str) -> Self {
        let scratch = Scratch::new(name);
        scratch.write("a.txt", "a\n");
        scratch.commit_all("first");
        for tree in ["one", "two"] {
            scratch.git(&["worktree", "add", "-q", "-b", tree, tree]);
        }
        let root = TempDir::new("state");
        let agents = Subagents::open(root.path());
        let rig = Self {
            scratch,
            root,
            agents,
        };
        rig.session("s1", rig.scratch.root());
        rig
    }

    fn session(&self, id: &str, tree: &Path) {
        let registry = Registry::open(self.root.path(), tree).expect("registry");
        registry
            .put(&registration(id, &format!("{id}.sock")))
            .expect("register");
        Whereabouts::open(self.root.path())
            .set(id, tree, tree.to_str().expect("UTF-8"))
            .expect("place");
    }

    fn tree(&self, name: &str) -> PathBuf {
        self.scratch.path_of(name)
    }

    fn start(&self, id: &str, tree: &Path) -> bool {
        let cwd = tree.to_str().expect("UTF-8");
        self.agents
            .start(id, "s1", "general-purpose", tree, cwd)
            .expect("start")
    }

    /// The agents shown in `tree`, as id and whether each runs.
    fn shown(&self, tree: &Path) -> Vec<(String, bool)> {
        let tree = fs::canonicalize(tree).expect("canonical");
        let found = self.agents.shown().into_iter();
        found
            .filter(|it| it.place.workdir == tree)
            .map(|it| (it.id.clone(), it.runs()))
            .collect()
    }

    /// A note in `tree` sent to the agent `to`, unread.
    fn sent(&self, tree: &Path, id: &str, to: &str) -> Store {
        let store = Store::open(self.root.path(), tree).expect("store");
        store.hold(&note(id, 1, "a", "look")).expect("hold");
        let holder = Holder {
            session: to.to_owned(),
            name: "an agent".to_owned(),
        };
        store.send(id, Some(&holder)).expect("send");
        store
    }

    fn has(&self, store: &Store, id: &str) -> String {
        store.holder(id).expect("read").expect("a holder").session
    }

    fn present(&self) -> std::collections::HashSet<String> {
        Registry::present(self.root.path()).expect("present")
    }
}

#[test]
fn agent_recorded() {
    let rig = Started::new("agent-recorded");
    let (one, two) = (rig.tree("one"), rig.tree("two"));
    assert!(rig.start("a1", &one) && rig.start("a2", &two));
    assert_eq!(rig.shown(&one), [("a1".to_owned(), true)]);
    assert_eq!(rig.shown(&two), [("a2".to_owned(), true)]);
    let found = rig.agents.get("a1").expect("recorded");
    assert_eq!(
        (found.session.as_str(), found.kind.as_str()),
        ("s1", "general-purpose")
    );

    // One that goes to another worktree is listed there alone, and keeps its start.
    assert!(rig.start("a1", &two));
    assert!(rig.shown(&one).is_empty());
    assert_eq!(rig.agents.get("a1").expect("there").started, found.started);

    let none = rig.agents.start("a3", "nobody", "Explore", &one, "");
    assert!(!none.expect("no error"), "its session is not registered");
    for bad in ["name@team", "../up", "", "nul"] {
        assert!(
            rig.agents.start(bad, "s1", "Explore", &one, "").is_err(),
            "{bad:?} named a file"
        );
    }
}

#[test]
fn agent_task_recorded() {
    let rig = Started::new("agent-task");
    let one = rig.tree("one");
    let task = |id: &str| rig.agents.get(id).expect("recorded").task;
    rig.start("a1", &one);
    let record = std::fs::read(rig.agents.dir().join("a1")).expect("the record");
    assert_eq!(
        rig.agents.get("a1").expect("there").called(),
        "general-purpose"
    );
    rig.agents.put_task("a1", "Take issue 19").expect("name");
    assert_eq!(task("a1").as_deref(), Some("Take issue 19"));
    assert_eq!(
        rig.agents.get("a1").expect("there").called(),
        "Take issue 19"
    );
    assert_eq!(
        std::fs::read(rig.agents.dir().join("a1")).expect("the record"),
        record,
        "an older vigia refuses a record it does not know"
    );

    // It outlives a move, a finish and a resume.
    rig.start("a1", &rig.tree("two"));
    rig.agents.finish("a1").expect("finish");
    assert_eq!(task("a1").as_deref(), Some("Take issue 19"));
    rig.start("a1", &one);
    assert_eq!(task("a1").as_deref(), Some("Take issue 19"));

    rig.agents.put_task("a9", "Nobody").expect("no error");
    assert!(!rig.agents.dir().join("a9.task").exists(), "named nobody");
    rig.agents.end("s1").expect("end");
    let left = std::fs::read_dir(rig.agents.dir()).expect("list");
    assert_eq!(left.count(), 0, "a file outlived its agent");
}

#[test]
fn agent_task_cleaned() {
    let rig = Started::new("agent-task-clean");
    rig.start("a1", &rig.tree("one"));
    let named = |said: &str| {
        rig.agents.put_task("a1", said).expect("name");
        rig.agents.get("a1").expect("there").task
    };
    assert_eq!(named(" \n\u{200b}\u{202e} "), None);
    let odd = "Fix\r\n the\t\u{1b}[31mred\u{202e}\u{61c} \u{feff}修正 👩\u{200d}🚀 ";
    assert_eq!(
        named(odd).as_deref(),
        Some("Fix the [31mred 修正 👩\u{200d}🚀")
    );
    let long = named(&"修".repeat(500)).expect("a name");
    assert_eq!(long.chars().count(), 120);

    let file = rig.agents.dir().join("a1.task");
    for bad in [
        "",
        "vigia task 2\ntask 1\na\n",
        "vigia task 1\ntask 9\na\n",
        "vigia task 1\ntask 1\na\nmore",
    ] {
        std::fs::write(&file, bad).expect("write");
        let agent = rig.agents.get("a1").expect("a bad name lost the agent");
        assert_eq!(agent.task, None, "{bad:?}");
    }
}

#[test]
fn agent_keeps_session_place() {
    let rig = Started::new("agent-session-place");
    let places = Whereabouts::open(rig.root.path());
    let before = places.get("s1");
    rig.start("a1", &rig.tree("one"));
    rig.agents.finish("a1").expect("finish");
    assert_eq!(places.get("s1"), before, "the agent moved its session");
    let main = Registry::open(rig.root.path(), rig.scratch.root()).expect("registry");
    let there = Registry::open(rig.root.path(), &rig.tree("one")).expect("registry");
    assert_eq!(main.list().expect("list").len(), 1);
    assert!(there.list().expect("list").is_empty());
}

#[test]
fn agent_beside_session_unlisted() {
    let rig = Started::new("agent-beside");
    let one = rig.tree("one");
    assert!(!rig.start("a1", rig.scratch.root()));
    assert!(rig.agents.get("a1").is_none());

    // The session comes to the agent's worktree, and goes again.
    rig.start("a1", &one);
    rig.session("s1", &one);
    assert!(rig.shown(&one).is_empty(), "listed beside its session");
    rig.session("s1", rig.scratch.root());
    assert_eq!(rig.shown(&one).len(), 1);

    // The agent comes to its session, which takes its notes.
    let store = rig.sent(&one, "n1", "a1");
    assert!(!rig.start("a1", rig.scratch.root()));
    assert_eq!(rig.has(&store, "n1"), "s1");
}

#[test]
fn finished_agent_passes_notes() {
    let rig = Started::new("agent-finished");
    let one = rig.tree("one");
    rig.start("a1", &one);
    let store = rig.sent(&one, "n1", "a1");
    assert_eq!(rig.has(&store, "n1"), "a1");

    rig.agents.finish("a1").expect("finish");
    assert_eq!(rig.has(&store, "n1"), "s1");
    let sent = SentFrom::open(rig.root.path(), "s1").expect("sent");
    assert_eq!(
        sent.stores().expect("stores").len(),
        1,
        "its session cannot find the note"
    );
    assert_eq!(rig.shown(&one), [("a1".to_owned(), false)]);

    // Finishing it again keeps when it finished.
    let at = rig.agents.get("a1").expect("there").finished;
    rig.agents.finish("a1").expect("again");
    assert_eq!(rig.agents.get("a1").expect("there").finished, at);

    // The one that finished there last is the one kept.
    rig.start("a2", &one);
    rig.agents.finish("a2").expect("finish");
    assert_eq!(rig.shown(&one), [("a2".to_owned(), false)]);
    assert_eq!(rig.has(&store, "n1"), "s1");
    rig.agents.finish("nobody").expect("an unknown one");
}

#[test]
fn resumed_agent_takes_back() {
    let rig = Started::new("agent-resumed");
    let one = rig.tree("one");
    rig.start("a1", &one);
    let store = rig.sent(&one, "n1", "a1");
    rig.agents.finish("a1").expect("finish");
    rig.start("a1", &one);
    assert_eq!(rig.has(&store, "n1"), "a1");
    assert_eq!(rig.shown(&one), [("a1".to_owned(), true)]);
}

#[test]
fn session_end_drops_agents() {
    let rig = Started::new("agent-session-end");
    let (one, two) = (rig.tree("one"), rig.tree("two"));
    rig.session("s2", rig.scratch.root());
    rig.start("a1", &one);
    let kept = two.to_str().expect("UTF-8");
    rig.agents
        .start("b1", "s2", "Explore", &two, kept)
        .expect("start");
    let store = rig.sent(&one, "n1", "a1");

    // Its session goes on as another, after a `/clear`.
    let lineage = Lineage::open(rig.root.path());
    lineage.put("s1", "s3").expect("clear");
    Registry::remove_everywhere(rig.root.path(), "s1").expect("end");
    assert!(rig.agents.get("a1").is_none() && rig.agents.get("b1").is_some());
    assert_eq!(rig.has(&store, "n1"), "s3");
    assert_eq!(lineage.now("s1"), "s3", "the end undid the `/clear`");

    // One a sweep finds gone.
    let main = Registry::open(rig.root.path(), rig.scratch.root()).expect("registry");
    main.prune(&registration("s2", "s2.sock")).expect("prune");
    assert!(rig.agents.get("b1").is_none());
}

#[test]
fn running_agent_is_present() {
    let rig = Started::new("agent-present");
    let one = rig.tree("one");
    rig.start("a1", &one);
    assert!(rig.present().contains("a1"));
    let store = rig.sent(&one, "n1", "a1");
    let left = |store: &Store| {
        let listing = store.list().expect("list");
        store.left_by_ended(&listing, &rig.present())
    };
    assert!(left(&store).is_empty(), "a running agent's note was free");

    rig.session("s9", &one);
    let here = Registry::open(rig.root.path(), &one).expect("registry");
    assert!(!here.is_alone("s9"), "the agent there was not counted");
    rig.agents.finish("a1").expect("finish");
    assert!(here.is_alone("s9"));
    assert!(!rig.present().contains("a1"));

    // Left behind by a session that is not there, it holds nothing.
    rig.start("a2", &one);
    let main = Registry::open(rig.root.path(), rig.scratch.root()).expect("registry");
    main.remove("s1").expect("remove");
    assert!(!rig.present().contains("a2") && rig.shown(&one).is_empty());
}

#[test]
fn torn_agent_skipped() {
    let rig = Started::new("agent-torn");
    let one = rig.tree("one");
    rig.start("a1", &one);
    fs::write(rig.agents.dir().join("a2"), "vigia agent 1\nkey: x\n").expect("write");
    fs::write(rig.agents.dir().join("a3"), "vigia agent 2\n").expect("write");
    assert_eq!(rig.shown(&one), [("a1".to_owned(), true)]);
    assert!(
        rig.present().contains("a3"),
        "one that cannot be read was taken for finished"
    );
}

#[test]
fn removed_worktree_agent_goes() {
    let rig = Started::new("agent-worktree-gone");
    let (one, two) = (rig.tree("one"), rig.tree("two"));
    rig.start("a1", &one);
    rig.agents.finish("a1").expect("finish");
    rig.scratch.git(&["worktree", "remove", "--force", "one"]);
    rig.start("a2", &two);
    assert!(rig.agents.get("a1").is_none());
}
