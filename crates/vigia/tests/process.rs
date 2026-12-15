//! `SPEC.md` §11.2 B21: a session is placed by the directory of its process,
//! read through the socket it registered.
//!
//! The process is this test binary run again, since what is read is another
//! process. Windows does not read one.
#![cfg(any(target_os = "linux", target_os = "macos"))]

#[path = "../../vigia-core/tests/support/mod.rs"]
mod support;

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use serde_json::{Value, json};
use support::{Scratch, TempDir, note};
use vigia::mcp::{
    PROJECT_VAR, SESSION_VAR, SOCKET_VAR, Server, TOKEN_VAR, pending_with, register_with,
};
use vigia::process::{directories, directory_of};
use vigia_core::{Registry, Store};

const HOLD: &str = "VIGIA_TEST_HOLD_SOCKET";

/// Not a test of its own: the process [`Holder`] runs. It listens, and goes to
/// each directory it is told.
#[test]
fn held_process() {
    let Ok(socket) = std::env::var(HOLD) else {
        return;
    };
    let _listener = std::os::unix::net::UnixListener::bind(socket).expect("bind");
    println!("\nheld");
    for line in std::io::stdin().lines() {
        std::env::set_current_dir(line.expect("a line")).expect("change directory");
        println!("\nheld");
    }
}

/// A process listening on a socket, whose directory a test moves.
struct Holder {
    child: Child,
    said: BufReader<std::process::ChildStdout>,
    dir: PathBuf,
}

impl Holder {
    fn start(name: &str, at: &Path) -> Self {
        // Not the temp directory: a socket's path is at most 104 bytes on macOS.
        let dir = PathBuf::from(format!("/tmp/vigia-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).expect("socket folder");
        let mut child = Command::new(std::env::current_exe().expect("this binary"))
            .args(["--exact", "held_process", "--nocapture"])
            .env(HOLD, dir.join("s"))
            .current_dir(at)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("the holder");
        let said = BufReader::new(child.stdout.take().expect("its output"));
        let mut holder = Self { child, said, dir };
        holder.wait();
        holder
    }

    fn socket(&self) -> String {
        self.dir.join("s").to_str().expect("UTF-8").to_owned()
    }

    fn go(&mut self, to: &Path) {
        let stdin = self.child.stdin.as_mut().expect("its input");
        writeln!(stdin, "{}", to.display()).expect("tell it");
        self.wait();
    }

    fn wait(&mut self) {
        let mut line = String::new();
        while line.trim() != "held" {
            line.clear();
            let read = self.said.read_line(&mut line).expect("its answer");
            assert!(read > 0, "the holder ended early");
        }
    }
}

impl Drop for Holder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn real(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).expect("canonical")
}

#[test]
fn process_directory_read() {
    let (first, then) = (TempDir::new("process-a"), TempDir::new("process-b"));
    let mut holder = Holder::start("read", first.path());
    assert_eq!(directory_of(&holder.socket()), Some(real(first.path())));
    holder.go(then.path());
    assert_eq!(directory_of(&holder.socket()), Some(real(then.path())));
    let socket = holder.socket();
    holder.child.kill().expect("kill");
    holder.child.wait().expect("wait");
    assert_eq!(directory_of(&socket), None, "a dead process answered");
    assert_eq!(directory_of("no-such.sock"), None);
}

/// A session whose process enters a worktree, with no hook run, is reached
/// there by the pane and served there by the notes server, and back again.
#[test]
fn process_move_reaches_both() {
    let main = Scratch::new("process-main");
    main.write("a.txt", "one\n");
    main.commit_all("initial");
    let beside = TempDir::new("process-beside");
    let linked = beside.path().join("linked");
    let path = linked.to_str().expect("UTF-8");
    main.git(&["worktree", "add", "-q", "-b", "linked", path, "HEAD"]);
    let state = TempDir::new("process-state");
    let root = state.path().join("vigia");

    let mut holder = Holder::start("move", main.root());
    let socket = holder.socket();
    let env = |key: &str| match key {
        "XDG_STATE_HOME" => Some(state.path().to_str()?.to_owned()),
        PROJECT_VAR => Some(main.root().to_str()?.to_owned()),
        SOCKET_VAR => Some(socket.clone()),
        TOKEN_VAR => Some("token".to_owned()),
        SESSION_VAR => Some("s1".to_owned()),
        _ => None,
    };
    let hook = |event: &str, cwd: &Path| {
        json!({"session_id": "s1", "hook_event_name": event, "cwd": cwd}).to_string()
    };
    for (tree, id) in [(main.root(), "m1"), (linked.as_path(), "l1")] {
        Store::open(&root, tree)
            .expect("store")
            .put(&note(id, 1, "one", "look"))
            .expect("pin");
    }
    let _ = register_with(&hook("SessionStart", main.root()), env);

    let reached = |tree: &Path| {
        let registry = Registry::open(&root, tree)
            .expect("registry")
            .reading(directories());
        let mut sent = Vec::new();
        vigia::post::post_each(&registry, None, String::new, |registration, _| {
            sent.push(registration.session.clone());
            Ok(())
        });
        sent.len()
    };
    let mut server = Server::open(Some(main.root()), env);
    let mut served = || {
        let asked = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "notes", "arguments": {}}});
        let reply = server.handle(&asked.to_string()).expect("a reply");
        let reply: Value = serde_json::from_str(&reply).expect("JSON");
        reply["result"]["structuredContent"]["notes"][0]["id"]
            .as_str()
            .expect("a note")
            .to_owned()
    };

    assert_eq!((reached(main.root()), reached(&linked)), (1, 0));
    assert_eq!(served(), "m1");
    holder.go(&linked);
    assert_eq!((reached(main.root()), reached(&linked)), (0, 1), "entered");
    assert_eq!(served(), "l1", "the server and the pane disagree");
    // The next prompt records the move, and changes nothing seen.
    drop(pending_with(&hook("UserPromptSubmit", &linked), env));
    assert_eq!((reached(main.root()), reached(&linked)), (0, 1), "recorded");
    holder.go(main.root());
    assert_eq!((reached(main.root()), reached(&linked)), (1, 0), "left");
    assert_eq!(served(), "m1");

    // Named after entering with no hook: the next prompt is not a move.
    holder.go(&linked);
    let asked = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": {"name": "worktree", "arguments": {"path": main.root()}}});
    let said = Server::open(Some(main.root()), env)
        .handle(&asked.to_string())
        .expect("a reply");
    assert!(said.contains("\"posted\":true"), "{said}");
    assert_eq!((reached(main.root()), reached(&linked)), (1, 0), "named");
    drop(pending_with(&hook("UserPromptSubmit", &linked), env));
    assert_eq!((reached(main.root()), reached(&linked)), (1, 0), "kept");
}

/// A session that stops answering stays where it was last placed.
#[test]
fn silent_session_stays() {
    let main = Scratch::new("process-silent");
    main.write("a.txt", "one\n");
    main.commit_all("initial");
    let beside = TempDir::new("process-silent-beside");
    let linked = beside.path().join("linked");
    let path = linked.to_str().expect("UTF-8");
    main.git(&["worktree", "add", "-q", "-b", "linked", path, "HEAD"]);
    let state = TempDir::new("process-silent-state");
    let root = state.path().join("vigia");
    let mut holder = Holder::start("silent", main.root());
    let socket = holder.socket();
    let env = |key: &str| match key {
        "XDG_STATE_HOME" => Some(state.path().to_str()?.to_owned()),
        PROJECT_VAR => Some(main.root().to_str()?.to_owned()),
        SOCKET_VAR => Some(socket.clone()),
        TOKEN_VAR => Some("token".to_owned()),
        _ => None,
    };
    let hook = json!({"session_id": "s1", "hook_event_name": "SessionStart", "cwd": main.root()});
    let _ = register_with(&hook.to_string(), env);
    let at = || {
        Registry::place_now(&root, "s1", &directories())
            .expect("a place")
            .workdir
    };
    holder.go(&linked);
    assert_eq!(at(), real(&linked));
    holder.child.kill().expect("kill");
    holder.child.wait().expect("wait");
    assert_eq!(at(), real(main.root()), "a dead session has no new place");
}

/// A listener that accepts nothing fills its queue: reading it then gives up
/// at once.
#[test]
fn full_queue_refused() {
    let dir = PathBuf::from(format!("/tmp/vigia-{}-full", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir(&dir).expect("socket folder");
    let path = dir.join("s");
    let _listener = std::os::unix::net::UnixListener::bind(&path).expect("bind");
    let socket = path.to_str().expect("UTF-8").to_owned();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let refused = (0..20_000).any(|_| directory_of(&socket).is_none());
        let _ = tx.send(refused);
    });
    let refused = rx.recv_timeout(std::time::Duration::from_secs(20));
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(refused, Ok(true), "a full queue was waited on");
}

/// A session an older `vigia` placed after a `cd` has no process directory
/// recorded: its next prompt records one, and one failed read does not lose it.
#[test]
fn missing_directory_recorded() {
    let main = Scratch::new("process-missing");
    main.write("a.txt", "one\n");
    main.commit_all("initial");
    let beside = TempDir::new("process-missing-beside");
    let linked = beside.path().join("linked");
    let path = linked.to_str().expect("UTF-8");
    main.git(&["worktree", "add", "-q", "-b", "linked", path, "HEAD"]);
    let state = TempDir::new("process-missing-state");
    let root = state.path().join("vigia");
    let mut holder = Holder::start("missing", main.root());
    let socket = holder.socket();
    let env = |key: &str| match key {
        "XDG_STATE_HOME" => Some(state.path().to_str()?.to_owned()),
        PROJECT_VAR => Some(main.root().to_str()?.to_owned()),
        SOCKET_VAR => Some(socket.clone()),
        TOKEN_VAR => Some("token".to_owned()),
        _ => None,
    };
    let hook = |event: &str| {
        json!({"session_id": "s1", "hook_event_name": event, "cwd": linked}).to_string()
    };
    let at = || {
        Registry::place_now(&root, "s1", &directories())
            .expect("a place")
            .workdir
    };
    let _ = register_with(&hook("CwdChanged"), env);
    let recorded = root.join("sessions/where/s1.process");
    std::fs::remove_file(&recorded).expect("a recorded directory");
    drop(pending_with(&hook("UserPromptSubmit"), env));
    assert!(recorded.exists(), "the prompt recorded nothing");
    assert_eq!(at(), real(&linked));

    holder.child.kill().expect("kill");
    holder.child.wait().expect("wait");
    let _ = register_with(&hook("CwdChanged"), env);
    assert!(recorded.exists(), "a failed read lost it");
    let away = json!({"session_id": "s1", "hook_event_name": "CwdChanged", "cwd": main.root()});
    let _ = register_with(&away.to_string(), env);
    assert!(
        !recorded.exists(),
        "it kept a directory from before the move"
    );
}
