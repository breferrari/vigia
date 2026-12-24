//! `SPEC.md` §11.2 B21, the agent's side: `vigia mcp` serves the store over
//! stdio, one JSON-RPC message per line.

#[path = "../../vigia-core/tests/support/mod.rs"]
mod support;

use std::assert_matches;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use vigia::mcp::{
    Hooked, PROJECT_VAR, PROTOCOL_VERSIONS, Pending, RESOURCE_URI, SESSION_VAR, SOCKET_VAR, Server,
    TOKEN_VAR, agent_registers, hook_payload, hooked, pending_line, pending_of, pending_with,
    register_with, shown, sweep,
};
use vigia::{VERSION, state_root};
use vigia_core::{
    Lineage, Listing, Note, Registry, SentFrom, Servers, Side, Status, Store, Subagents,
    Whereabouts,
};

use support::{
    Scratch, TempDir, budget, files_in, fresh_registration, large_text, noise, note,
    numbered_lines, registration,
};

const PATH: &str = "src/watch.rs";
const OTHER: &str = "src/other.rs";

/// The mockup's own line, edited into the fixture as its fifth.
const EDITED: &str = "    margin.checked_mul(2).unwrap_or(margin)";

/// Two committed files; the first has its fifth line changed and the second
/// is untouched, so a note on it is adrift.
fn fixture(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    scratch.write(PATH, numbered_lines(12));
    scratch.write(OTHER, numbered_lines(9));
    scratch.commit_all("baseline");
    scratch.edit_line(PATH, 4, EDITED);
    scratch
}

/// A note pinned anywhere, on either side.
fn pinned(id: &str, path: &str, side: Side, line: u32, text: &str) -> Note {
    Note {
        id: id.to_owned(),
        path: path.to_owned(),
        side,
        line,
        text: text.to_owned(),
        first: None,
        body: format!("about {id}"),
        status: Status::Open,
        reply: None,
        written: UNIX_EPOCH + Duration::from_secs(1_800_000_000),
    }
}

/// The environment the server reads: every home variable at `root`, nothing
/// else, so the store lands under the fixture on every platform.
fn env_at(root: &Path) -> impl Fn(&str) -> Option<String> + '_ {
    move |name| match name {
        "XDG_STATE_HOME" | "LOCALAPPDATA" | "HOME" | "USERPROFILE" => {
            Some(root.to_string_lossy().into_owned())
        }
        _ => None,
    }
}

fn state_of(root: &Path) -> PathBuf {
    state_root(cfg!(windows), env_at(root)).expect("a state root under the fixture")
}

/// A worktree, a state root, and the pane's own handle on the store there.
struct Rig {
    scratch: Scratch,
    root: TempDir,
    store: Store,
}

impl Rig {
    fn new(name: &str) -> Self {
        let scratch = fixture(name);
        let root = TempDir::new("mcp-state");
        let store = Store::open(&state_of(root.path()), scratch.root()).expect("open the store");
        Self {
            scratch,
            root,
            store,
        }
    }

    /// The server as the agent's client would start it, at the project root.
    fn server(&self) -> Server {
        Server::open(Some(self.scratch.root()), env_at(self.root.path()))
    }
}

fn request(server: &mut Server, id: u64, method: &str, params: Value) -> Value {
    let line =
        json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string();
    let reply = server
        .handle(&line)
        .unwrap_or_else(|| panic!("{method} got no answer"));
    let value: Value = serde_json::from_str(&reply).expect("the answer is JSON");
    assert_eq!(value["jsonrpc"], "2.0");
    assert_eq!(value["id"], id, "the answer carries the request's id");
    value
}

fn result(server: &mut Server, method: &str, params: Value) -> Value {
    let reply = request(server, 1, method, params);
    assert!(
        reply.get("error").is_none(),
        "{method} was refused: {reply}"
    );
    reply["result"].clone()
}

fn call(server: &mut Server, tool: &str, args: Value) -> Value {
    result(
        server,
        "tools/call",
        json!({ "name": tool, "arguments": args }),
    )
}

fn text_of(answer: &Value) -> String {
    assert_eq!(answer["content"][0]["type"], "text", "{answer}");
    answer["content"][0]["text"]
        .as_str()
        .expect("text content")
        .to_owned()
}

/// The `notes` document, asserting the text content is the same document.
fn document(server: &mut Server, all: bool) -> Value {
    let answer = call(server, "notes", json!({ "all": all }));
    assert_eq!(answer["isError"], false, "{answer}");
    let text: Value = serde_json::from_str(&text_of(&answer)).expect("the text is the document");
    assert_eq!(text, answer["structuredContent"]);
    text
}

fn note_named<'a>(document: &'a Value, id: &str) -> &'a Value {
    document["notes"]
        .as_array()
        .expect("a notes array")
        .iter()
        .find(|note| note["id"] == id)
        .unwrap_or_else(|| panic!("no note {id} in {document}"))
}

fn context_of(note: &Value) -> Vec<(u64, String)> {
    note["context"]
        .as_array()
        .expect("a context array")
        .iter()
        .map(|line| {
            (
                line["line"].as_u64().expect("a line number"),
                line["text"].as_str().expect("a line").to_owned(),
            )
        })
        .collect()
}

fn initialize(server: &mut Server, version: &str) -> Value {
    result(
        server,
        "initialize",
        json!({
            "protocolVersion": version,
            "capabilities": {},
            "clientInfo": { "name": "scripted", "version": "0" },
        }),
    )
}

fn instructions_of(server: &mut Server) -> String {
    initialize(server, "2025-06-18")["instructions"]
        .as_str()
        .expect("instructions")
        .to_owned()
}

#[test]
fn the_client_version_is_echoed_when_the_server_speaks_it_and_the_latest_answers_otherwise() {
    let rig = Rig::new("mcp-version");
    let mut server = rig.server();
    assert!(!server.initialised());
    for version in PROTOCOL_VERSIONS {
        assert_eq!(initialize(&mut server, version)["protocolVersion"], version);
    }
    let latest = PROTOCOL_VERSIONS[PROTOCOL_VERSIONS.len() - 1];
    assert_eq!(
        initialize(&mut server, "2026-07-28")["protocolVersion"],
        latest,
        "a revision the server does not speak is answered with the latest it does"
    );
    let answer = result(&mut server, "initialize", json!({}));
    assert_eq!(answer["protocolVersion"], latest);
    assert_eq!(answer["capabilities"]["resources"]["listChanged"], true);
    assert!(answer["capabilities"]["tools"].is_object());
    assert_eq!(answer["serverInfo"]["name"], "vigia");
    assert_eq!(answer["serverInfo"]["version"], VERSION);
    let instructions = answer["instructions"].as_str().expect("instructions");
    assert!(
        instructions.contains("notes") && instructions.contains("resolve"),
        "the instructions teach the loop: {instructions}"
    );
    assert!(
        instructions.contains("Ask only if a note is unclear")
            && instructions.contains("or why you declined")
            && instructions.contains("the reader cannot answer in the pane"),
        "a question is not kept to an unclear note: {instructions}"
    );
    assert!(server.initialised());
}

#[test]
fn handshake_names_worktree() {
    // A client that sets no project variable starts the server wherever it
    // was itself started, so the agent has to be able to see which store it
    // reads before its first call.
    let rig = Rig::new("mcp-names-worktree");
    let mut server = rig.server();
    let instructions = instructions_of(&mut server);
    let served = document(&mut server, false)["worktree"]
        .as_str()
        .expect("the listing names its worktree")
        .to_owned();
    assert!(
        instructions.contains(&served),
        "{served} is not in the handshake: {instructions}"
    );
}

#[test]
fn handshake_carries_refusal() {
    let root = TempDir::new("mcp-state");
    let holder = TempDir::new("mcp-no-repo-handshake");
    let mut server = Server::open(Some(holder.path()), env_at(root.path()));
    let instructions = instructions_of(&mut server);
    assert!(
        instructions.contains("not inside a git worktree"),
        "the refusal is not in the handshake: {instructions}"
    );
}

#[test]
fn server_discover_is_method_not_found_so_a_dual_era_client_falls_back() {
    let rig = Rig::new("mcp-discover");
    let mut server = rig.server();
    let probe = request(
        &mut server,
        7,
        "server/discover",
        json!({ "_meta": { "io.modelcontextprotocol/protocolVersion": "2026-07-28" } }),
    );
    assert_eq!(probe["error"]["code"], -32601, "{probe}");
    assert!(probe.get("result").is_none());
    let unknown = request(&mut server, 8, "prompts/list", json!({}));
    assert_eq!(unknown["error"]["code"], -32601);

    // Notifications are taken silently, and the server goes on.
    assert_eq!(
        server.handle(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#),
        None
    );
    assert_eq!(
        server.handle(
            r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":7}}"#
        ),
        None
    );
    assert_eq!(result(&mut server, "ping", json!({})), json!({}));
}

#[test]
fn a_parse_error_and_an_invalid_request_are_answered_and_the_server_goes_on() {
    let rig = Rig::new("mcp-parse");
    let mut server = rig.server();
    let parse: Value = serde_json::from_str(&server.handle("{not json").expect("an answer"))
        .expect("the answer is JSON");
    assert_eq!(parse["error"]["code"], -32700, "{parse}");
    assert!(
        parse["id"].is_null(),
        "a line with no id is answered with a null id"
    );

    let invalid: Value = serde_json::from_str(
        &server
            .handle(r#"{"jsonrpc":"2.0","id":3}"#)
            .expect("an answer"),
    )
    .expect("JSON");
    assert_eq!(invalid["error"]["code"], -32600, "{invalid}");
    assert_eq!(invalid["id"], 3);

    assert_eq!(server.handle(""), None);
    assert_eq!(server.handle("   "), None);
    // A response answers a request, and this server sends none.
    assert_eq!(
        server.handle(r#"{"jsonrpc":"2.0","id":9,"result":{}}"#),
        None
    );
    assert_eq!(result(&mut server, "ping", json!({})), json!({}));
}

#[test]
fn notes_on_an_empty_store_answers_an_empty_list_and_no_error() {
    let rig = Rig::new("mcp-empty");
    let mut server = rig.server();
    let document = document(&mut server, false);
    assert_eq!(document["notes"], json!([]));
    assert_eq!(document["skipped"], json!([]));
    assert_eq!(document["warnings"], json!([]));
    assert_eq!(
        document["worktree"].as_str().map(Path::new),
        Some(rig.scratch.worktree().workdir())
    );
    assert!(
        !rig.store.dir().exists(),
        "a listing creates nothing: the store appears on the first write"
    );
}

#[test]
fn notes_carries_a_ranges_first_line_and_every_line_in_it() {
    let rig = Rig::new("mcp-range");
    // From the removed fifth line, across its replacement, to the sixth.
    let ranged = Note {
        first: Some(vigia_core::LineRef {
            side: Side::Old,
            line: 5,
            text: "line 5".to_owned(),
        }),
        ..pinned("range-1", PATH, Side::New, 6, "line 6")
    };
    rig.store.put(&ranged).expect("the pane writes");
    let mut server = rig.server();
    let first = document(&mut server, false);
    let listed = note_named(&first, "range-1");
    assert_eq!(listed["first_line"], 5);
    assert_eq!(listed["first_text"], "line 5");
    assert_eq!(listed["current_first_line"], 5);
    assert_eq!(listed["line_changed"], false);
    assert_eq!(
        listed["lines"],
        serde_json::json!(["line 5", EDITED, "line 6"]),
        "the agent is not sent every line of the range, in order"
    );

    // A note on one line is sent no range.
    let one = pinned("one-1", PATH, Side::New, 6, "line 6");
    rig.store.put(&one).expect("the pane writes");
    let again = document(&mut server, false);
    let listed = note_named(&again, "one-1");
    assert!(listed["first_line"].is_null(), "{listed}");
    assert_eq!(listed["lines"], serde_json::json!([]));
}

#[test]
fn notes_carries_the_placement_resolves_line_changed_and_adrift() {
    let rig = Rig::new("mcp-placement");
    // Every note below was written against the edited file, then a line was
    // inserted at the top, which moves every number by one.
    let edited = fs::read_to_string(rig.scratch.path_of(PATH)).expect("read the fixture");
    rig.scratch.write(PATH, format!("inserted\n{edited}"));
    for note in [
        pinned("at-1", PATH, Side::New, 6, EDITED),
        pinned("moved-1", PATH, Side::New, 5, EDITED),
        pinned("changed-1", PATH, Side::New, 4, "what was here"),
        pinned("gone-1", PATH, Side::New, 11, "line 11"),
        pinned("adrift-1", OTHER, Side::New, 3, "line 3"),
        pinned("old-1", PATH, Side::Old, 5, "line 5"),
    ] {
        rig.store.put(&note).expect("the pane writes");
    }
    let mut server = rig.server();
    let document = document(&mut server, false);
    assert_eq!(document["notes"].as_array().map(Vec::len), Some(6));

    let at = note_named(&document, "at-1");
    assert_eq!(at["placement"], "at");
    assert_eq!(at["resolves"], true);
    assert_eq!(at["line_changed"], false);
    assert_eq!(at["adrift"], false);
    assert_eq!(at["current_line"], 6);
    assert_eq!(at["current_text"], EDITED);
    assert_eq!(at["current_path"], PATH);
    assert_eq!(at["side"], "new");
    assert_eq!(at["line"], 6);
    assert_eq!(at["text"], EDITED);
    assert_eq!(at["body"], "about at-1");
    assert_eq!(at["status"], "seen");
    assert_eq!(at["written"], 1_800_000_000_u64);
    assert!(at["reply"].is_null());
    assert_eq!(
        context_of(at),
        [
            (3, "line 2".to_owned()),
            (4, "line 3".to_owned()),
            (5, "line 4".to_owned()),
            (6, EDITED.to_owned()),
            (7, "line 6".to_owned()),
            (8, "line 7".to_owned()),
            (9, "line 8".to_owned()),
        ],
        "three lines each side, read from the working tree"
    );

    let moved = note_named(&document, "moved-1");
    assert_eq!(moved["placement"], "moved");
    assert_eq!(moved["resolves"], true);
    assert_eq!(moved["line_changed"], false);
    assert_eq!(
        moved["line"], 5,
        "the stored number stays beside the current one"
    );
    assert_eq!(moved["current_line"], 6);
    assert_eq!(moved["current_text"], EDITED);

    let changed = note_named(&document, "changed-1");
    assert_eq!(changed["placement"], "changed");
    assert_eq!(changed["resolves"], true);
    assert_eq!(changed["line_changed"], true);
    assert_eq!(changed["current_line"], 4);
    assert_eq!(
        changed["current_text"], "line 3",
        "the line's new text is the cue to resolve"
    );

    let gone = note_named(&document, "gone-1");
    assert_eq!(gone["placement"], "gone");
    assert_eq!(gone["resolves"], false);
    assert_eq!(gone["line_changed"], false);
    assert_eq!(gone["adrift"], false);
    assert!(gone["current_line"].is_null());
    assert!(gone["current_text"].is_null());
    assert_eq!(
        gone["text"], "line 11",
        "the stored text is what the agent has"
    );
    assert_eq!(
        context_of(gone).first(),
        Some(&(8, "line 7".to_owned())),
        "the file is still there around the stored number"
    );

    let adrift = note_named(&document, "adrift-1");
    assert_eq!(adrift["placement"], "adrift");
    assert_eq!(adrift["adrift"], true);
    assert_eq!(adrift["resolves"], false);
    assert!(adrift["current_path"].is_null());
    assert_eq!(
        context_of(adrift).len(),
        6,
        "lines 1 to 6 of a nine-line file around its third"
    );

    let old = note_named(&document, "old-1");
    assert_eq!(old["side"], "old");
    assert_eq!(old["placement"], "at");
    assert_eq!(old["current_line"], 5);
    assert_eq!(old["current_text"], "line 5");
    assert_eq!(
        context_of(old),
        (2..=8)
            .map(|n| (n, format!("line {n}")))
            .collect::<Vec<_>>(),
        "a removed line's neighbours come from the index side of the diff"
    );
}

#[test]
fn a_renamed_file_carries_its_note_to_the_new_path() {
    let scratch = Scratch::new("mcp-renamed");
    scratch.write("old/name.txt", numbered_lines(30));
    scratch.commit_all("baseline");
    scratch.git(&["mv", "old/name.txt", "new-name.txt"]);
    scratch.git(&["reset", "-q"]);
    scratch.edit_line("new-name.txt", 6, "line seven, edited");
    let root = TempDir::new("mcp-state");
    let store = Store::open(&state_of(root.path()), scratch.root()).expect("open the store");
    store
        .put(&pinned("r-1", "old/name.txt", Side::New, 4, "line 4"))
        .expect("the pane writes");

    let mut server = Server::open(Some(scratch.root()), env_at(root.path()));
    let document = document(&mut server, false);
    let note = note_named(&document, "r-1");
    assert_eq!(note["path"], "old/name.txt", "the stored path stays");
    assert_eq!(note["current_path"], "new-name.txt", "beside the new one");
    assert_eq!(note["placement"], "at");
    assert_eq!(note["adrift"], false);
    assert_eq!(note["current_line"], 4);
    assert_eq!(
        context_of(note).last(),
        Some(&(7, "line seven, edited".to_owned())),
        "the lines around it are read from the file under its new name"
    );
}

#[test]
fn listing_marks_each_open_note_seen_and_reports_the_status_the_pane_now_draws() {
    let rig = Rig::new("mcp-seen");
    rig.store
        .put(&note("open-1", 5, EDITED, "use saturating_mul"))
        .expect("the pane writes");
    let mut server = rig.server();
    let document = document(&mut server, false);
    assert_eq!(note_named(&document, "open-1")["status"], "seen");
    let listing = rig.store.list().expect("list");
    assert_eq!(
        listing.notes[0].status,
        Status::Seen,
        "the file was rewritten"
    );
    assert_eq!(
        listing.notes[0].body, "use saturating_mul",
        "and nothing else moved"
    );
    assert_eq!(
        files_in(rig.store.dir()),
        ["open-1.note"],
        "no temporary was left"
    );
}

#[test]
fn a_resolve_rewrites_the_file_with_the_status_and_the_line() {
    let rig = Rig::new("mcp-resolve");
    rig.store
        .put(&note("open-1", 5, EDITED, "use saturating_mul"))
        .expect("the pane writes");
    let mut server = rig.server();
    let answer = call(
        &mut server,
        "resolve",
        json!({ "id": "open-1", "note": "  swapped for saturating_mul  " }),
    );
    assert_eq!(answer["isError"], false, "{answer}");
    assert!(text_of(&answer).contains("resolved open-1"), "{answer}");
    assert_eq!(answer["structuredContent"]["status"], "resolved");
    let listing = rig.store.list().expect("list");
    assert_eq!(listing.notes[0].status, Status::Resolved);
    assert_eq!(
        listing.notes[0].reply.as_deref(),
        Some("swapped for saturating_mul"),
        "the line is what the departure shows, trimmed"
    );
}

#[test]
fn a_resolve_on_an_id_the_store_no_longer_holds_answers_no_such_note_without_an_error() {
    let rig = Rig::new("mcp-no-such");
    let mut server = rig.server();
    for id in ["gone-already", "../outside", "CON"] {
        let answer = call(
            &mut server,
            "resolve",
            json!({ "id": id, "note": "did the thing" }),
        );
        assert_eq!(answer["isError"], false, "{answer}");
        assert_eq!(text_of(&answer), format!("no such note: {id}"));
        assert_eq!(answer["structuredContent"]["found"], false);
    }
    assert!(
        !rig.store.dir().exists(),
        "nothing was written for a note that is not there"
    );
}

#[test]
fn resolve_without_a_note_is_refused() {
    let rig = Rig::new("mcp-refused");
    rig.store
        .put(&note("open-1", 5, EDITED, "use saturating_mul"))
        .expect("the pane writes");
    let mut server = rig.server();
    for args in [
        json!({ "id": "open-1" }),
        json!({ "id": "open-1", "note": "" }),
        json!({ "id": "open-1", "note": "   " }),
        json!({ "id": "open-1", "note": 7 }),
        json!({ "note": "did it" }),
        json!({}),
    ] {
        let answer = call(&mut server, "resolve", args.clone());
        assert_eq!(
            answer["isError"], true,
            "{args} should be refused: {answer}"
        );
        assert!(!text_of(&answer).is_empty());
    }
    let listing = rig.store.list().expect("list");
    assert_eq!(
        listing.notes[0].status,
        Status::Open,
        "a refusal writes nothing"
    );
    assert!(listing.notes[0].reply.is_none());

    let unknown = request(
        &mut server,
        4,
        "tools/call",
        json!({ "name": "withdraw", "arguments": {} }),
    );
    assert_eq!(
        unknown["error"]["code"], -32602,
        "an unknown tool is a protocol error: {unknown}"
    );
}

#[test]
fn a_resolved_file_is_absent_from_the_default_listing_and_left_for_the_pane() {
    let rig = Rig::new("mcp-pruned");
    rig.store
        .put(&note("open-1", 5, EDITED, "one"))
        .expect("put");
    rig.store
        .put(&note("open-2", 6, "line 6", "two"))
        .expect("put");
    let mut server = rig.server();
    call(
        &mut server,
        "resolve",
        json!({ "id": "open-1", "note": "done" }),
    );
    assert_eq!(files_in(rig.store.dir()), ["open-1.note", "open-2.note"]);

    let listed = document(&mut server, false);
    let ids: Vec<&str> = listed["notes"]
        .as_array()
        .expect("notes")
        .iter()
        .map(|note| note["id"].as_str().expect("id"))
        .collect();
    assert_eq!(ids, ["open-2"], "the resolved note is not listed");
    assert_eq!(
        files_in(rig.store.dir()),
        ["open-1.note", "open-2.note"],
        "a listing took the resolved file the pane has not drawn yet"
    );

    // However often it is asked, and whichever way it is asked. B21 has the
    // reader watch the agent's line arrive before the note leaves, and nothing
    // reachable from here can see whether a pane has drawn it, or whether one
    // was open at all while the agent worked.
    for _ in 0..3 {
        document(&mut server, false);
        document(&mut server, true);
        result(
            &mut server,
            "resources/read",
            json!({ "uri": RESOURCE_URI }),
        );
    }
    assert_eq!(
        files_in(rig.store.dir()),
        ["open-1.note", "open-2.note"],
        "reading the store often enough took the resolved file"
    );
}

#[test]
fn notes_all_lists_the_resolved_notes_the_default_listing_passes_over() {
    let rig = Rig::new("mcp-all");
    rig.store
        .put(&note("open-1", 5, EDITED, "one"))
        .expect("put");
    let mut server = rig.server();
    call(
        &mut server,
        "resolve",
        json!({ "id": "open-1", "note": "done" }),
    );
    let document = document(&mut server, true);
    let resolved = note_named(&document, "open-1");
    assert_eq!(resolved["status"], "resolved");
    assert_eq!(resolved["reply"], "done");
    assert_eq!(
        files_in(rig.store.dir()),
        ["open-1.note"],
        "reading everything removes nothing"
    );
}

#[test]
fn reply_writes_the_line_without_resolving() {
    let rig = Rig::new("mcp-reply");
    rig.store
        .put(&note("open-1", 5, EDITED, "one"))
        .expect("put");
    let mut server = rig.server();
    let answer = call(
        &mut server,
        "reply",
        json!({ "id": "open-1", "text": "which margin do you mean?" }),
    );
    assert_eq!(answer["isError"], false, "{answer}");
    assert!(text_of(&answer).contains("replied on open-1"));
    let listing = rig.store.list().expect("list");
    assert_eq!(listing.notes[0].status, Status::Seen, "a reply is a read");
    assert_eq!(
        listing.notes[0].reply.as_deref(),
        Some("which margin do you mean?")
    );
    let document = document(&mut server, false);
    let note = note_named(&document, "open-1");
    assert_eq!(note["reply"], "which margin do you mean?");

    let refused = call(&mut server, "reply", json!({ "id": "open-1" }));
    assert_eq!(refused["isError"], true);
    let missing = call(
        &mut server,
        "reply",
        json!({ "id": "never", "text": "hello" }),
    );
    assert_eq!(missing["isError"], false);
    assert_eq!(text_of(&missing), "no such note: never");
}

#[test]
fn a_worktree_that_cannot_be_discovered_makes_every_tool_answer_one_sentence_and_leaves_the_server_up()
 {
    let root = TempDir::new("mcp-state");
    let holder = TempDir::new("mcp-no-repo");
    let mut server = Server::open(Some(holder.path()), env_at(root.path()));
    let why = server
        .refusal()
        .expect("a directory that is not a worktree is a refusal")
        .to_owned();
    assert!(why.contains("not inside a git worktree"), "{why}");
    assert!(server.store().is_none());

    assert_eq!(
        initialize(&mut server, "2025-06-18")["protocolVersion"],
        "2025-06-18"
    );
    assert_eq!(result(&mut server, "ping", json!({})), json!({}));
    assert_eq!(
        result(&mut server, "tools/list", json!({}))["tools"]
            .as_array()
            .map(Vec::len),
        Some(4)
    );
    for (tool, args) in [
        ("notes", json!({})),
        ("resolve", json!({ "id": "a", "note": "b" })),
        ("reply", json!({ "id": "a", "text": "b" })),
    ] {
        let answer = call(&mut server, tool, args);
        assert_eq!(answer["isError"], true, "{tool}: {answer}");
        assert_eq!(text_of(&answer), why, "{tool} says why in one sentence");
    }
    let read = request(
        &mut server,
        5,
        "resources/read",
        json!({ "uri": RESOURCE_URI }),
    );
    assert_eq!(read["error"]["code"], -32603, "{read}");
    assert_eq!(read["error"]["message"], why);
    assert_eq!(
        result(&mut server, "ping", json!({})),
        json!({}),
        "still up"
    );
}

#[test]
fn a_store_with_no_home_makes_every_tool_answer_one_sentence() {
    let scratch = fixture("mcp-no-home");
    let mut server = Server::open(Some(scratch.root()), |_| None);
    let why = server.refusal().expect("no home is a refusal").to_owned();
    assert!(why.contains("no home to keep a note in"), "{why}");
    let answer = call(&mut server, "notes", json!({}));
    assert_eq!(answer["isError"], true);
    assert_eq!(text_of(&answer), why);
}

#[test]
fn a_torn_file_is_reported_as_unreadable_and_the_rest_are_listed() {
    let rig = Rig::new("mcp-torn");
    rig.store
        .put(&note("whole-1", 5, EDITED, "one"))
        .expect("put");
    fs::write(
        rig.store.dir().join("torn-1.note"),
        "vigia note 1\nid: torn-1\nside: new\n",
    )
    .expect("write a file cut short");
    let mut server = rig.server();
    let document = document(&mut server, false);
    assert_eq!(document["notes"].as_array().map(Vec::len), Some(1));
    assert_eq!(document["notes"][0]["id"], "whole-1");
    let skipped = document["skipped"].as_array().expect("skipped");
    assert_eq!(skipped.len(), 1, "{document}");
    assert!(
        skipped[0]["file"]
            .as_str()
            .is_some_and(|file| file.ends_with("torn-1.note")),
        "{document}"
    );
    assert!(
        skipped[0]["why"]
            .as_str()
            .is_some_and(|why| !why.is_empty()),
        "{document}"
    );
    assert_eq!(
        files_in(rig.store.dir()),
        ["torn-1.note", "whole-1.note"],
        "a file the server cannot read is left for the reader"
    );
}

#[test]
fn the_server_started_from_a_subdirectory_and_the_pane_started_at_the_root_read_one_store() {
    let rig = Rig::new("mcp-subdirectory");
    rig.store
        .put(&note("open-1", 5, EDITED, "one"))
        .expect("the pane writes at the root");
    let mut server = Server::open(Some(&rig.scratch.path_of("src")), env_at(rig.root.path()));
    assert_eq!(server.store().map(Store::dir), Some(rig.store.dir()));
    let document = document(&mut server, false);
    assert_eq!(document["notes"][0]["id"], "open-1");

    // And over the wire, with no project variable at all, from that directory.
    let mut client = Client::spawn(None, rig.root.path(), Some(&rig.scratch.path_of("src")));
    client.request(1, "initialize", init_params("2025-06-18"));
    let listed = client.request(2, "tools/call", json!({ "name": "notes", "arguments": {} }));
    assert_eq!(
        listed["result"]["structuredContent"]["notes"][0]["id"],
        "open-1"
    );
    let (status, stderr, _) = client.finish();
    assert!(status.success(), "{status}: {stderr}");
}

#[test]
fn reading_the_resource_is_the_default_listing_and_another_uri_is_not_found() {
    let rig = Rig::new("mcp-resource");
    rig.store
        .put(&note("open-1", 5, EDITED, "one"))
        .expect("put");
    let mut server = rig.server();
    let listed = result(&mut server, "resources/list", json!({}));
    assert_eq!(listed["resources"].as_array().map(Vec::len), Some(1));
    assert_eq!(listed["resources"][0]["uri"], RESOURCE_URI);
    assert_eq!(listed["resources"][0]["mimeType"], "application/json");

    let read = result(
        &mut server,
        "resources/read",
        json!({ "uri": RESOURCE_URI }),
    );
    assert_eq!(read["contents"][0]["uri"], RESOURCE_URI);
    assert_eq!(read["contents"][0]["mimeType"], "application/json");
    let document: Value = serde_json::from_str(read["contents"][0]["text"].as_str().expect("text"))
        .expect("the document");
    assert_eq!(
        note_named(&document, "open-1")["status"],
        "seen",
        "reading is a read"
    );
    assert_eq!(
        rig.store.list().expect("list").notes[0].status,
        Status::Seen
    );

    let missing = request(
        &mut server,
        4,
        "resources/read",
        json!({ "uri": "vigia://elsewhere" }),
    );
    assert_eq!(missing["error"]["code"], -32002, "{missing}");
    assert_eq!(missing["error"]["data"]["uri"], "vigia://elsewhere");
}

/// Make the store refuse a write to `open-1`, and hand back the undo. A
/// read-only directory refuses the temporary on Unix; a read-only note refuses
/// the rename over it on Windows.
#[cfg(unix)]
fn deny_writes(rig: &Rig) -> Box<dyn FnOnce()> {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = rig.store.dir().to_path_buf();
    let was = fs::metadata(&dir).expect("metadata").permissions();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).expect("make it read-only");
    Box::new(move || fs::set_permissions(&dir, was).expect("restore"))
}

#[cfg(windows)]
fn deny_writes(rig: &Rig) -> Box<dyn FnOnce()> {
    let file = rig.store.dir().join("open-1.note");
    let was = fs::metadata(&file).expect("metadata").permissions();
    let mut perms = was.clone();
    perms.set_readonly(true);
    fs::set_permissions(&file, perms).expect("make it read-only");
    Box::new(move || fs::set_permissions(&file, was).expect("restore"))
}

#[cfg(not(any(unix, windows)))]
fn deny_writes(_: &Rig) -> Box<dyn FnOnce()> {
    Box::new(|| {})
}

#[test]
fn an_unwritable_store_is_reported_by_resolve_and_by_the_listing() {
    let rig = Rig::new("mcp-unwritable");
    rig.store
        .put(&note("open-1", 5, EDITED, "one"))
        .expect("put");
    let restore = deny_writes(&rig);
    // Probed by behaviour: a user the platform does not refuse (root, say)
    // has nothing here to assert.
    if rig.store.put(&note("open-1", 5, EDITED, "one")).is_ok() {
        restore();
        println!("skipped: this user still writes here, so nothing can refuse");
        return;
    }

    let mut server = rig.server();
    let answer = call(
        &mut server,
        "resolve",
        json!({ "id": "open-1", "note": "done" }),
    );
    assert_eq!(answer["isError"], true, "{answer}");
    assert!(text_of(&answer).contains("refused the write"), "{answer}");

    let document = document(&mut server, false);
    assert_eq!(
        note_named(&document, "open-1")["status"],
        "open",
        "a seen mark that could not be written is not claimed"
    );
    let warnings = document["warnings"].as_array().expect("warnings");
    assert_eq!(warnings.len(), 1, "{document}");
    restore();
}

/// The built binary, driven over its pipes the way the agent's client drives
/// it. Stdout is read on a thread so a wait can be bounded.
struct Client {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    stderr: JoinHandle<String>,
    /// Every notification that arrived while a response was awaited.
    notifications: Vec<Value>,
}

fn init_params(version: &str) -> Value {
    json!({
        "protocolVersion": version,
        "capabilities": {},
        "clientInfo": { "name": "scripted", "version": "0" },
    })
}

impl Client {
    fn spawn(project: Option<&Path>, root: &Path, cwd: Option<&Path>) -> Self {
        Self::spawn_at(Path::new(env!("CARGO_BIN_EXE_vigia")), project, root, cwd)
    }

    /// The same server from a nominated copy of the binary, for a test that
    /// needs the image somewhere it is allowed to move it.
    fn spawn_at(binary: &Path, project: Option<&Path>, root: &Path, cwd: Option<&Path>) -> Self {
        Self::spawn_for(binary, project, root, cwd, None)
    }

    /// The same server, run for the session `session` when one is named.
    fn spawn_for(
        binary: &Path,
        project: Option<&Path>,
        root: &Path,
        cwd: Option<&Path>,
        session: Option<&str>,
    ) -> Self {
        Self::spawn_socket(binary, project, root, cwd, session, None)
    }

    /// The same server for `session`, started in the main checkout with the
    /// session's socket.
    fn spawn_on(moves: &Moves, session: &str, socket: &str) -> Self {
        Self::spawn_socket(
            Path::new(env!("CARGO_BIN_EXE_vigia")),
            Some(moves.main.root()),
            moves.root.path(),
            None,
            Some(session),
            Some(socket),
        )
    }

    fn spawn_socket(
        binary: &Path,
        project: Option<&Path>,
        root: &Path,
        cwd: Option<&Path>,
        session: Option<&str>,
        socket: Option<&str>,
    ) -> Self {
        let mut command = Command::new(binary);
        match session {
            Some(session) => command.env(SESSION_VAR, session),
            None => command.env_remove(SESSION_VAR),
        };
        // A suite run inside an agent session has that session's own.
        match socket {
            Some(socket) => command.env(SOCKET_VAR, socket),
            None => command.env_remove(SOCKET_VAR),
        };
        command
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("XDG_STATE_HOME", root)
            .env("LOCALAPPDATA", root)
            .env("HOME", root)
            .env("USERPROFILE", root);
        match project {
            Some(project) => command.env(PROJECT_VAR, project),
            None => command.env_remove(PROJECT_VAR),
        };
        if let Some(cwd) = cwd {
            command.current_dir(cwd);
        }
        let mut child = command.spawn().expect("spawn vigia mcp");
        let stdin = child.stdin.take().expect("a piped stdin");
        let stdout = child.stdout.take().expect("a piped stdout");
        let stderr = child.stderr.take().expect("a piped stderr");
        let (tx, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else {
                    break;
                };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let stderr = thread::spawn(move || {
            let mut text = String::new();
            let _ = BufReader::new(stderr).read_to_string(&mut text);
            text
        });
        Self {
            child,
            stdin,
            lines,
            stderr,
            notifications: Vec::new(),
        }
    }

    fn send(&mut self, line: &str) {
        writeln!(self.stdin, "{line}").expect("write to the server");
        self.stdin.flush().expect("flush");
    }

    /// The next line, which has to be a message, within a bounded wait.
    fn message(&self) -> Value {
        let line = self
            .lines
            .recv_timeout(support::ceiling(budget(Duration::from_secs(10))))
            .expect("the server answered in time");
        serde_json::from_str(&line).unwrap_or_else(|e| {
            panic!("stdout carried something that is not a message: {line:?}: {e}")
        })
    }

    fn request(&mut self, id: u64, method: &str, params: Value) -> Value {
        self.send(
            &json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string(),
        );
        loop {
            let message = self.message();
            if message.get("id").is_some() {
                assert_eq!(message["id"], id, "{message}");
                return message;
            }
            self.notifications.push(message);
        }
    }

    /// The next notification, skipping nothing: a response here is a defect.
    fn notification(&mut self) -> Value {
        let message = self.message();
        assert!(
            message.get("id").is_none(),
            "expected a notification, got {message}"
        );
        message
    }

    /// Close stdin, which is the shutdown the protocol names, and collect
    /// what the process left.
    fn finish(mut self) -> (ExitStatus, String, Vec<Value>) {
        drop(self.stdin);
        let status = self.child.wait().expect("wait for the server");
        while let Ok(line) = self.lines.recv_timeout(Duration::from_secs(2)) {
            let message: Value = serde_json::from_str(&line).unwrap_or_else(|e| {
                panic!("stdout carried something that is not a message: {line:?}: {e}")
            });
            self.notifications.push(message);
        }
        let stderr = self.stderr.join().expect("the stderr reader");
        (status, stderr, self.notifications)
    }
}

#[test]
fn a_scripted_client_over_pipes_drives_the_handshake_and_every_method() {
    let rig = Rig::new("mcp-pipes");
    rig.store
        .put(&note("open-1", 5, EDITED, "use saturating_mul"))
        .expect("the pane writes a note");
    let mut client = Client::spawn(Some(rig.scratch.root()), rig.root.path(), None);

    let init = client.request(1, "initialize", init_params("2025-06-18"));
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18", "{init}");
    assert_eq!(init["result"]["serverInfo"]["name"], "vigia");
    client.send(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
    assert_eq!(client.request(2, "ping", json!({}))["result"], json!({}));

    let tools = client.request(3, "tools/list", json!({}))["result"]["tools"].clone();
    let names: Vec<&str> = tools
        .as_array()
        .expect("tools")
        .iter()
        .map(|tool| tool["name"].as_str().expect("a name"))
        .collect();
    assert_eq!(names, ["notes", "resolve", "reply", "worktree"]);
    for tool in tools.as_array().expect("tools") {
        assert_eq!(tool["inputSchema"]["type"], "object", "{tool}");
        let description = tool["description"].as_str().expect("a description");
        assert!(description.len() > 40, "{description}");
    }
    let reply_says = tools[2]["description"].as_str().expect("a description");
    assert!(
        reply_says.contains("not for questions"),
        "reply is described as a way to ask: {reply_says}"
    );
    assert_eq!(tools[1]["inputSchema"]["required"], json!(["id", "note"]));
    assert_eq!(tools[2]["inputSchema"]["required"], json!(["id", "text"]));

    let listed = client.request(4, "tools/call", json!({ "name": "notes", "arguments": {} }));
    let answer = &listed["result"];
    assert_eq!(answer["isError"], false, "{answer}");
    let text: Value = serde_json::from_str(&text_of(answer)).expect("the text is the document");
    assert_eq!(text, answer["structuredContent"]);
    assert_eq!(answer["structuredContent"]["notes"][0]["id"], "open-1");
    assert_eq!(answer["structuredContent"]["notes"][0]["status"], "seen");
    assert_eq!(answer["structuredContent"]["notes"][0]["placement"], "at");

    let resources = client.request(5, "resources/list", json!({}))["result"]["resources"].clone();
    assert_eq!(resources[0]["uri"], RESOURCE_URI);
    let read =
        client.request(6, "resources/read", json!({ "uri": RESOURCE_URI }))["result"].clone();
    assert_eq!(read["contents"][0]["uri"], RESOURCE_URI);
    let body: Value = serde_json::from_str(read["contents"][0]["text"].as_str().expect("text"))
        .expect("the document");
    assert_eq!(body["notes"][0]["id"], "open-1");

    let replied = client.request(
        7,
        "tools/call",
        json!({ "name": "reply", "arguments": { "id": "open-1", "text": "which margin?" } }),
    )["result"]
        .clone();
    assert_eq!(replied["isError"], false, "{replied}");
    let resolved = client.request(
        8,
        "tools/call",
        json!({ "name": "resolve", "arguments": { "id": "open-1", "note": "swapped for saturating_mul" } }),
    )["result"]
        .clone();
    assert_eq!(resolved["isError"], false, "{resolved}");
    assert!(text_of(&resolved).contains("resolved open-1"));
    let listing = rig.store.list().expect("list");
    assert_eq!(listing.notes[0].status, Status::Resolved);
    assert_eq!(
        listing.notes[0].reply.as_deref(),
        Some("swapped for saturating_mul")
    );

    let (status, stderr, notifications) = client.finish();
    assert!(
        status.success(),
        "closing stdin ends the server cleanly: {status}"
    );
    assert!(stderr.is_empty(), "nothing was logged: {stderr:?}");
    for notification in &notifications {
        assert_eq!(
            notification["method"], "notifications/resources/list_changed",
            "the only thing the server says unasked is that the store changed: {notification}"
        );
    }
}

#[test]
fn a_change_to_the_store_reaches_the_client_as_list_changed() {
    let rig = Rig::new("mcp-changed");
    let mut client = Client::spawn(Some(rig.scratch.root()), rig.root.path(), None);
    client.request(1, "initialize", init_params("2025-06-18"));
    // The watch arms after the handshake is answered and before the next line
    // is read, so a ping answered means it is armed. The store's directory
    // does not exist yet: the watch is on the state root above it.
    assert_eq!(client.request(2, "ping", json!({}))["result"], json!({}));
    assert!(!rig.store.dir().exists());

    rig.store
        .put(&note("open-1", 5, EDITED, "from the pane"))
        .expect("the pane writes");
    let notification = client.notification();
    assert_eq!(
        notification["method"], "notifications/resources/list_changed",
        "{notification}"
    );

    let (status, stderr, _) = client.finish();
    assert!(status.success(), "{status}: {stderr}");
}

#[test]
fn remade_store_announced() {
    // The store's folder goes, and the client reads again when it is told.
    let rig = Rig::new("mcp-remade");
    rig.store.put(&note("n1", 5, EDITED, "one")).expect("put");
    let mut client = Client::spawn(Some(rig.scratch.root()), rig.root.path(), None);
    client.request(1, "initialize", init_params("2025-06-18"));
    assert_eq!(client.request(2, "ping", json!({}))["result"], json!({}));
    fs::remove_dir_all(rig.store.dir()).expect("remove");
    assert_eq!(
        client.notification()["method"],
        "notifications/resources/list_changed"
    );
    support::wait_for("the folder was never made again", || {
        fs::create_dir(rig.store.dir()).is_ok()
    });
    // What the platform still owes for the removal.
    while client.lines.recv_timeout(Duration::from_secs(1)).is_ok() {}
    let read = client.request(3, "resources/read", json!({ "uri": RESOURCE_URI }));
    assert!(read["result"].is_object(), "{read}");
    assert_eq!(client.request(4, "ping", json!({}))["result"], json!({}));
    while client.lines.recv_timeout(Duration::from_secs(1)).is_ok() {}
    rig.store.put(&note("n2", 5, EDITED, "two")).expect("put");
    assert_eq!(
        client.notification()["method"],
        "notifications/resources/list_changed",
        "a note in the remade store was not announced"
    );
    let (status, stderr, _) = client.finish();
    assert!(status.success(), "{status}: {stderr}");
}

#[test]
fn a_config_file_that_does_not_parse_leaves_the_server_on_the_unstaged_diff() {
    let rig = Rig::new("mcp-config");
    let config = rig.root.path().join(".config").join("vigia");
    fs::create_dir_all(&config).expect("make the config directory");
    fs::write(config.join("config"), "staged\n").expect("write a line with no separator");
    rig.store
        .put(&note("open-1", 5, EDITED, "one"))
        .expect("put");
    let mut server = rig.server();
    let notice = server
        .notice()
        .expect("a config file that does not parse is noticed");
    assert!(notice.contains("unstaged"), "{notice}");
    assert!(server.refusal().is_none(), "the server is up");
    let document = document(&mut server, false);
    assert_eq!(note_named(&document, "open-1")["placement"], "at");
}

#[test]
fn a_note_on_a_line_only_the_staged_diff_holds_is_placed_against_it() {
    // Line 3 changed and staged, line 10 changed in the working tree alone, so
    // the path is in both runs: the unstaged diff holds lines 7 to 12 and the
    // staged one lines 1 to 6.
    let rig = Rig::new("mcp-staged");
    rig.scratch.edit_line(PATH, 2, "staged three");
    rig.scratch.git(&["add", PATH]);
    rig.scratch.edit_line(PATH, 9, "unstaged ten");
    rig.store
        .put(&pinned("staged-1", PATH, Side::New, 3, "staged three"))
        .expect("put");

    let mut server = rig.server();
    let listed = document(&mut server, false);
    let without = note_named(&listed, "staged-1");
    assert_eq!(
        without["placement"], "gone",
        "the staged run is not walked by default"
    );

    let config = rig.root.path().join(".config").join("vigia");
    fs::create_dir_all(&config).expect("make the config directory");
    fs::write(config.join("config"), "staged = on\n").expect("write the view default");
    let mut server = rig.server();
    let again = document(&mut server, false);
    let with = note_named(&again, "staged-1");
    assert_eq!(with["placement"], "at", "{with}");
    assert_eq!(with["current_line"], 3);
    assert_eq!(with["current_text"], "staged three");
}

/// A `hide` pattern is the pane's, and the server has no pane.
///
/// Armed here it would report a note on a hidden path as adrift, which is what a
/// note on a clean file looks like, and the agent would answer about a file it
/// was told nothing had happened to.
///
/// The note is on a line only the *staged* diff holds, so one assertion tells
/// three outcomes apart: `gone` means the config file was never read, `adrift`
/// means the pattern reached the server, and `at` means it read the file and
/// took the toggle without the pattern.
#[test]
fn a_pattern_that_hides_a_path_from_the_pane_does_not_hide_it_from_the_agent() {
    let rig = Rig::new("mcp-hide");
    rig.scratch.edit_line(PATH, 2, "staged three");
    rig.scratch.git(&["add", PATH]);
    rig.scratch.edit_line(PATH, 9, "unstaged ten");
    rig.store
        .put(&pinned("hide-1", PATH, Side::New, 3, "staged three"))
        .expect("put");

    let config = rig.root.path().join(".config").join("vigia");
    fs::create_dir_all(&config).expect("make the config directory");
    // A pattern covering the very file the note is on, beside a toggle that does
    // travel.
    fs::write(
        config.join("config"),
        format!("staged = on\nhide = ^{PATH}$\n"),
    )
    .expect("write the view defaults");

    let mut server = rig.server();
    let listed = document(&mut server, false);
    let note = note_named(&listed, "hide-1");
    assert_eq!(
        note["placement"], "at",
        "`gone` is a config file the server never read and `adrift` is the pane's \
         pattern reaching it, which would read as a note on a file nothing \
         changed: {note}"
    );
    assert_eq!(note["current_line"], 3);
}

#[test]
fn a_note_on_a_binary_file_and_an_old_side_note_outside_every_hunk_carry_no_context() {
    let scratch = Scratch::new("mcp-binary");
    let bytes: Vec<u8> = (0..=255u8).cycle().take(4096).collect();
    scratch.write("blob.bin", &bytes);
    scratch.write("src/long.rs", numbered_lines(40));
    scratch.commit_all("baseline");
    let changed: Vec<u8> = (0..=255u8).rev().cycle().take(4096).collect();
    scratch.write("blob.bin", &changed);
    scratch.edit_line("src/long.rs", 29, "thirty, edited");
    let root = TempDir::new("mcp-state");
    let store = Store::open(&state_of(root.path()), scratch.root()).expect("open the store");
    store
        .put(&pinned("bin-1", "blob.bin", Side::New, 1, "x"))
        .expect("put");
    store
        .put(&pinned("old-far", "src/long.rs", Side::Old, 5, "line 5"))
        .expect("put");

    let mut server = Server::open(Some(scratch.root()), env_at(root.path()));
    let document = document(&mut server, false);
    let binary = note_named(&document, "bin-1");
    assert_eq!(binary["placement"], "gone", "a binary file has no rows");
    assert_eq!(binary["adrift"], false, "but it is in the diff");
    assert_eq!(binary["context"], json!([]), "and no text to read around");
    let far = note_named(&document, "old-far");
    assert_eq!(far["placement"], "gone");
    assert_eq!(
        far["context"],
        json!([]),
        "the index side holds nothing within three lines of a line no hunk reaches"
    );
}

#[test]
fn an_invalid_utf8_line_and_a_batch_are_answered_and_the_server_goes_on() {
    let rig = Rig::new("mcp-bytes");
    let mut client = Client::spawn(Some(rig.scratch.root()), rig.root.path(), None);
    client.request(1, "initialize", init_params("2025-06-18"));
    client
        .stdin
        .write_all(&[b'{', 0xFF, 0xFE, b'}', b'\n'])
        .expect("write bytes");
    client.stdin.flush().expect("flush");
    let refused = client.message();
    assert_eq!(refused["error"]["code"], -32700, "{refused}");
    assert!(refused["id"].is_null());
    client.send(r#"[{"jsonrpc":"2.0","id":2,"method":"ping"}]"#);
    let batch = client.message();
    assert_eq!(batch["error"]["code"], -32600, "{batch}");
    assert_eq!(client.request(3, "ping", json!({}))["result"], json!({}));
    let (status, stderr, _) = client.finish();
    assert!(status.success(), "{status}: {stderr}");
    assert!(stderr.is_empty(), "{stderr}");
}

#[test]
fn a_note_that_resolves_better_in_one_run_is_placed_there() {
    // Line 3 changed and staged; then a line inserted at the top of the
    // working tree, so the unstaged run finds the stored text one row down
    // (moved) while the staged run finds it where it was (at). The better
    // placement wins whichever run is listed first.
    let rig = Rig::new("mcp-rank");
    rig.scratch.edit_line(PATH, 2, "staged three");
    rig.scratch.git(&["add", PATH]);
    let staged = fs::read_to_string(rig.scratch.path_of(PATH)).expect("read the fixture");
    rig.scratch.write(PATH, format!("inserted\n{staged}"));
    rig.store
        .put(&pinned("rank-1", PATH, Side::New, 3, "staged three"))
        .expect("put");
    let config = rig.root.path().join(".config").join("vigia");
    fs::create_dir_all(&config).expect("make the config directory");
    fs::write(config.join("config"), "staged = on\n").expect("write the view default");

    let mut server = rig.server();
    let listed = document(&mut server, false);
    let note = note_named(&listed, "rank-1");
    assert_eq!(note["placement"], "at", "{note}");
    assert_eq!(note["current_line"], 3);
    assert_eq!(
        listed["notes"].as_array().map(Vec::len),
        Some(1),
        "one placement per note, whatever the number of runs"
    );
}

#[test]
fn a_tie_between_the_two_runs_is_one_placement() {
    // Line 6 changed and staged, line 10 changed in the working tree: line 8
    // is context in both hunks, so the note is at its line in both runs.
    let rig = Rig::new("mcp-tie");
    rig.scratch.edit_line(PATH, 5, "staged six");
    rig.scratch.git(&["add", PATH]);
    rig.scratch.edit_line(PATH, 9, "unstaged ten");
    rig.store
        .put(&pinned("tie-1", PATH, Side::New, 8, "line 8"))
        .expect("put");
    let config = rig.root.path().join(".config").join("vigia");
    fs::create_dir_all(&config).expect("make the config directory");
    fs::write(config.join("config"), "staged = on\n").expect("write the view default");

    let mut server = rig.server();
    let listed = document(&mut server, false);
    assert_eq!(listed["notes"].as_array().map(Vec::len), Some(1));
    let note = note_named(&listed, "tie-1");
    assert_eq!(note["placement"], "at", "{note}");
    assert_eq!(note["current_line"], 8);
    assert_eq!(note["current_path"], PATH);
}

/// `SPEC.md` §11.2 B21's send rung: what a `SessionStart` or `SessionEnd` hook's
/// payload asks the registry for, decided before any file is touched.
#[test]
fn a_session_start_payload_registers_and_a_session_end_clears() {
    let env = |key: &str| match key {
        SOCKET_VAR => Some(r"\\.\pipe\LOCAL\cc-msg-abc".to_owned()),
        TOKEN_VAR => Some("the-token".to_owned()),
        _ => None,
    };
    let start = json!({"session_id": "aaaa-1111", "hook_event_name": "SessionStart", "cwd": "."});
    match hooked(&start, env) {
        Some(Hooked::Put(registration)) => {
            assert_eq!(registration.session, "aaaa-1111");
            assert_eq!(registration.socket, r"\\.\pipe\LOCAL\cc-msg-abc");
            assert_eq!(registration.token, "the-token");
        }
        other => panic!("a SessionStart did not register: {other:?}"),
    }

    let end =
        json!({"session_id": "aaaa-1111", "hook_event_name": "SessionEnd", "reason": "other"});
    assert_eq!(
        hooked(&end, env),
        Some(Hooked::Clear("aaaa-1111".to_owned())),
        "only SessionEnd clears, and it clears by session"
    );

    // Resume, clear and fork all leave one current registration behind them, so
    // every event that is not the end records.
    for event in ["SessionStart", "SessionResume", "anything else"] {
        let payload = json!({"session_id": "bbbb-2222", "hook_event_name": event});
        assert_matches!(
            hooked(&payload, env),
            Some(Hooked::Put(_)),
            "{event} did not record"
        );
    }
}

#[test]
fn a_hook_with_nothing_to_do_is_silent_rather_than_failing() {
    // A reader installs the hook once and it runs in every project, on every
    // client. None of these is an error and none of them writes.
    let full = |key: &str| match key {
        SOCKET_VAR => Some("inbox.sock".to_owned()),
        TOKEN_VAR => Some("the-token".to_owned()),
        _ => None,
    };
    let named = json!({"session_id": "aaaa-1111", "hook_event_name": "SessionStart"});

    for (why, payload, env) in [
        (
            "no payload at all",
            hook_payload(""),
            &full as &dyn Fn(&str) -> Option<String>,
        ),
        (
            "a payload that is not JSON",
            hook_payload("not json"),
            &full,
        ),
        (
            "a payload naming no session",
            json!({"hook_event_name": "SessionStart"}),
            &full,
        ),
        (
            "messaging off, so no socket",
            named.clone(),
            &(|_: &str| None),
        ),
        (
            "a socket with no token",
            named.clone(),
            &(|key: &str| (key == SOCKET_VAR).then(|| "inbox.sock".to_owned())),
        ),
        (
            "an empty socket, which is the variable present and unset",
            named.clone(),
            &(|key: &str| {
                Some(if key == SOCKET_VAR {
                    String::new()
                } else {
                    "t".to_owned()
                })
            }),
        ),
    ] {
        assert_eq!(hooked(&payload, env), None, "{why} should ask for nothing");
    }
}

/// A listing of notes in the states given, which is all `pending_of` reads.
fn listing_of(states: &[(Status, Option<&str>)]) -> Listing {
    let notes = states
        .iter()
        .enumerate()
        .map(|(n, (status, reply))| {
            let mut note = note(&format!("n{n}"), 5, "a line", "a body");
            note.status = *status;
            note.reply = reply.map(str::to_owned);
            note
        })
        .collect();
    Listing {
        notes,
        ..Listing::default()
    }
}

#[test]
fn the_pending_count_splits_by_what_each_note_waits_on() {
    // The half of this that lived inside `pending`, where no test could reach
    // it, which is why the count and the word for it drifted apart.
    let listing = listing_of(&[
        (Status::Open, None),
        (Status::Seen, None),
        (Status::Seen, Some("which of the two callers did you mean?")),
        (Status::Resolved, Some("done")),
    ]);
    assert_eq!(
        pending_of(&listing),
        Pending {
            open: 1,
            read: 1,
            replied: 1
        },
        "a resolved note is not pending, and the other three are waiting on \
         different people"
    );
    assert_eq!(pending_of(&listing_of(&[])), Pending::default());
}

#[test]
fn the_pending_line_counts_notes_and_says_nothing_about_none() {
    // The line a `UserPromptSubmit` hook puts in front of the agent. An empty
    // store costs the reader's next prompt nothing at all.
    assert_eq!(pending_line(Pending::default()), None);
    let one = pending_line(Pending {
        open: 1,
        ..Pending::default()
    })
    .expect("one note is a line");
    assert!(one.starts_with("1 open note in vigia"), "{one}");
    let many = pending_line(Pending {
        open: 4,
        ..Pending::default()
    })
    .expect("four notes are a line");
    assert!(many.starts_with("4 open notes in vigia"), "{many}");
    for line in [&one, &many] {
        assert!(
            line.contains("notes"),
            "the line does not name the tool that reads them: {line}"
        );
    }
}

#[test]
fn a_note_the_agent_has_already_read_is_not_called_open() {
    // The defect reported from use: every prompt until a resolve asked the
    // agent to read what it had read, and called a `Seen` note `open`.
    let line = pending_line(Pending {
        read: 1,
        ..Pending::default()
    })
    .expect("a read note is a line");
    assert!(
        !line.contains("open"),
        "a note the agent has listed is still called open: {line}"
    );
    assert!(
        !line.contains("tool to read"),
        "the line asks for a read the agent has already done: {line}"
    );
    assert!(
        line.contains("Resolve it with the resolve tool"),
        "the line describes the state and never asks for the resolve: {line}"
    );
}

#[test]
fn a_note_the_agent_answered_says_it_waits_on_the_reader() {
    // A reply leaves the note unresolved, so this is the one state where the
    // agent owes nothing further. It is also the state the report says the old
    // line nagged hardest.
    let line = pending_line(Pending {
        replied: 1,
        ..Pending::default()
    })
    .expect("a replied note is a line");
    assert!(
        line.contains("waiting on the reader"),
        "the line does not say who the note waits on: {line}"
    );
    for owed in ["open", "tool to read", "Resolve"] {
        assert!(
            !line.contains(owed),
            "an answered note is told it owes {owed:?}: {line}"
        );
    }
}

#[test]
fn a_store_in_every_state_names_each_of_them_once() {
    // The mixed store, which a fix branching on one state would pass, and the
    // only place the plural of each arm is drawn. Whole string rather than
    // substrings: the order the three are joined in is part of what ships, and
    // a swap of two arms reads the same to any `contains`.
    let line = pending_line(Pending {
        open: 2,
        read: 2,
        replied: 3,
    })
    .expect("seven notes are a line");
    assert_eq!(
        line,
        "2 open notes in vigia. Call the vigia MCP server's notes tool to read them. \
         2 notes in vigia are read and not resolved. Resolve each with the resolve tool \
         when its work is done. \
         3 notes in vigia are waiting on the reader after your replies.",
        "the mixed line is not what ships"
    );
}

/// Run `vigia mcp <word>` the way a hook runs it: the payload on stdin, the
/// state root and the project in the environment.
fn hook_run(
    word: &str,
    project: &Path,
    root: &Path,
    payload: &str,
    extra: &[(&str, &str)],
) -> (Option<i32>, String, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vigia"));
    command
        .arg("mcp")
        .arg(word)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .current_dir(project)
        .env("XDG_STATE_HOME", root)
        .env("LOCALAPPDATA", root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env(PROJECT_VAR, project)
        .env_remove(SOCKET_VAR)
        .env_remove(TOKEN_VAR);
    for (key, value) in extra {
        command.env(key, value);
    }
    let mut child = command.spawn().expect("spawn vigia mcp");
    child
        .stdin
        .take()
        .expect("a piped stdin")
        .write_all(payload.as_bytes())
        .expect("write the payload");
    let out = child.wait_with_output().expect("wait");
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// The whole hook rung end to end, through the real binary: the registration a
/// `SessionStart` writes, the count a `UserPromptSubmit` reads, and the
/// registration a `SessionEnd` clears.
#[test]
fn the_hook_words_register_count_and_clear() {
    let scratch = Scratch::new("mcp-register");
    let root = TempDir::new("mcp-register-state");
    let state = state_of(root.path());
    let registry = Registry::open(&state, scratch.root()).expect("registry");
    let socket = r"\\.\pipe\LOCAL\cc-msg-abc";
    let started = json!({"session_id": "aaaa-1111", "hook_event_name": "SessionStart", "cwd": "."})
        .to_string();

    let (code, out, err) = hook_run(
        "register",
        scratch.root(),
        root.path(),
        &started,
        &[(SOCKET_VAR, socket), (TOKEN_VAR, "the-token")],
    );
    assert_eq!(code, Some(0), "{err}");
    assert!(
        out.is_empty(),
        "a SessionStart hook said something: {out:?}"
    );

    let listed = registry.list().expect("list");
    assert_eq!(listed.len(), 1, "the hook registered nothing");
    assert_eq!(listed[0].session, "aaaa-1111");
    assert_eq!(listed[0].socket, socket, "the pipe path did not survive");
    assert_eq!(listed[0].token, "the-token");

    // Nothing open, so the reader's next prompt costs nothing at all.
    let (code, out, _) = hook_run("pending", scratch.root(), root.path(), "", &[]);
    assert_eq!(code, Some(0));
    assert!(out.is_empty(), "an empty store put a line up: {out:?}");

    let store = Store::open(&state, scratch.root()).expect("store");
    let mut pinned = note("n1", 1, "one", "look here");
    store.put(&pinned).expect("put");
    let (code, out, _) = hook_run("pending", scratch.root(), root.path(), "", &[]);
    assert_eq!(code, Some(0));
    assert!(out.starts_with("1 open note in vigia"), "{out:?}");

    // Through the real binary, because the reported defect was in the wiring
    // between the counter and the words and each half was right on its own.
    pinned.status = Status::Seen;
    store.put(&pinned).expect("put it back as seen");
    let (code, out, _) = hook_run("pending", scratch.root(), root.path(), "", &[]);
    assert_eq!(code, Some(0));
    assert!(
        !out.contains("open") && !out.contains("tool to read"),
        "a note the agent has listed is still asked for a read: {out:?}"
    );
    assert!(out.contains("Resolve it with the resolve tool"), "{out:?}");

    pinned.reply = Some("which of the two callers did you mean?".to_owned());
    store.put(&pinned).expect("put it back as answered");
    let (code, out, _) = hook_run("pending", scratch.root(), root.path(), "", &[]);
    assert_eq!(code, Some(0));
    assert!(
        out.contains("waiting on the reader"),
        "an answered note does not say who it waits on: {out:?}"
    );

    pinned.status = Status::Resolved;
    store.put(&pinned).expect("put it back as resolved");
    let (code, out, _) = hook_run("pending", scratch.root(), root.path(), "", &[]);
    assert_eq!(code, Some(0));
    assert!(
        out.is_empty(),
        "a resolved note still costs a prompt: {out:?}"
    );

    pinned.status = Status::Open;
    pinned.reply = None;
    store
        .put(&pinned)
        .expect("restore the note the rest of this test expects");

    let ended =
        json!({"session_id": "aaaa-1111", "hook_event_name": "SessionEnd", "reason": "other"})
            .to_string();
    let (code, _, err) = hook_run(
        "register",
        scratch.root(),
        root.path(),
        &ended,
        &[(SOCKET_VAR, socket), (TOKEN_VAR, "the-token")],
    );
    assert_eq!(code, Some(0), "{err}");
    assert!(
        registry.list().expect("list").is_empty(),
        "SessionEnd left the registration behind"
    );
}

/// A reader installs the hook once and it runs in every project they open, on
/// every client. Neither of these is an error and neither writes.
#[test]
fn a_hook_with_no_socket_or_no_repository_writes_nothing_and_says_nothing() {
    let scratch = Scratch::new("mcp-register-quiet");
    let root = TempDir::new("mcp-register-quiet-state");
    let registry = Registry::open(&state_of(root.path()), scratch.root()).expect("registry");
    let payload = json!({"session_id": "aaaa-1111", "hook_event_name": "SessionStart"}).to_string();

    let (code, out, err) = hook_run("register", scratch.root(), root.path(), &payload, &[]);
    assert_eq!(code, Some(0), "messaging off made the hook fail: {err}");
    assert!(
        out.is_empty() && err.is_empty(),
        "it said something: {out:?} {err:?}"
    );
    assert!(registry.list().expect("list").is_empty());

    let elsewhere = TempDir::new("mcp-register-not-a-repo");
    let (code, _, err) = hook_run(
        "register",
        elsewhere.path(),
        root.path(),
        &payload,
        &[(SOCKET_VAR, "inbox.sock"), (TOKEN_VAR, "t")],
    );
    assert_eq!(code, Some(0), "outside a repository the hook failed: {err}");
    assert!(registry.list().expect("list").is_empty());
}

/// `all` is the one argument on this surface whose default is destructive:
/// `false` deletes every resolved file. Nothing checks the type, so a client
/// that sends the schema's boolean as a string takes the deleting branch while
/// asking for the reading one, and the notes it meant to read are gone. What
/// the server does with a bad type is its own to decide; taking it as a request
/// to delete is the one answer it may not give.
#[test]
fn an_all_that_is_not_a_boolean_prunes_nothing() {
    let rig = Rig::new("mcp-all-coerced");
    rig.store
        .put(&note("open-1", 5, EDITED, "one"))
        .expect("put");
    let mut server = rig.server();
    call(
        &mut server,
        "resolve",
        json!({ "id": "open-1", "note": "done" }),
    );

    let answer = call(&mut server, "notes", json!({ "all": "true" }));
    assert_eq!(
        files_in(rig.store.dir()),
        ["open-1.note"],
        "a string `all` was read as false, so the resolved note was deleted \
         rather than listed: {answer}"
    );
}

/// A session id the registry cannot name a file after leaves the hook nothing
/// to record, which is [`register`]'s silent-and-successful case rather than
/// its reported one: the reported one is a write it attempted and could not
/// finish. A hook a reader installs once runs at the start of every session in
/// every project they open, so a line on stderr here is a line on all of them.
#[test]
fn a_session_id_the_registry_cannot_name_is_silent_rather_than_reported() {
    let scratch = Scratch::new("mcp-register-unnameable");
    let root = TempDir::new("mcp-register-unnameable-state");
    let payload = json!({
        "session_id": "AAAA-1111",
        "hook_event_name": "SessionStart",
        "cwd": ".",
    })
    .to_string();

    let (code, out, err) = hook_run(
        "register",
        scratch.root(),
        root.path(),
        &payload,
        &[(SOCKET_VAR, r"\\.\pipe\LOCAL\cc-msg-abc"), (TOKEN_VAR, "t")],
    );
    assert_eq!(code, Some(0), "the hook failed the session start: {err}");
    assert!(
        out.is_empty() && err.is_empty(),
        "it said something on a session start it could do nothing about: \
         {out:?} {err:?}"
    );
}

/// A registered server holds `vigia.exe`, and renaming the image frees it.
///
/// Windows refuses to replace a running executable, so an upgrade fails for as
/// long as any agent session holds a `vigia mcp` open. It permits renaming one,
/// and a running process follows its image, so moving the binary aside frees
/// the install path without stopping anything. `README.md` teaches that upgrade
/// and this is what holds it true, because the two platforms CI also runs
/// replace a running binary happily and can say nothing about any of it.
///
/// The server answering after the rename is the point of the whole test.
/// Stopping it frees the same path and satisfies every other assertion here,
/// and it is the worse outcome: it splits each open session, leaving the notes
/// rung delivering to an agent that has lost the tools to answer them.
#[cfg(windows)]
#[test]
fn a_running_server_blocks_an_install_until_its_image_is_renamed() {
    let bin = TempDir::new("mcp-upgrade");
    let installed = bin.path().join("vigia.exe");
    let staged = bin.path().join("staged.exe");
    // The installed one is spawned, so it is the real binary and it is a copy:
    // the test renames it out from under a running process, which the shared
    // build artefact cannot be. The staged one is only ever a rename's source,
    // and Windows refuses the move for the destination being held, so its bytes
    // are never read and a stand-in proves the same thing 13MB cheaper.
    fs::copy(env!("CARGO_BIN_EXE_vigia"), &installed).expect("install the binary");
    fs::write(&staged, b"the next version").expect("stage its replacement");

    let root = TempDir::new("mcp-upgrade-state");
    let mut client = Client::spawn_at(&installed, None, root.path(), Some(bin.path()));

    // The move `cargo install` ends with, and the whole of the defect.
    let blocked = fs::rename(&staged, &installed).map_err(|e| e.kind());
    assert_eq!(
        blocked,
        Err(std::io::ErrorKind::PermissionDenied),
        "the install replaced a running binary, so the upgrade README teaches is \
         answering a defect this platform no longer has"
    );

    let aside = bin.path().join("vigia.exe.old-1");
    fs::rename(&installed, &aside).expect("a running image renames aside");

    let answer = client.request(1, "initialize", init_params(PROTOCOL_VERSIONS[0]));
    assert_eq!(
        answer["result"]["serverInfo"]["name"], "vigia",
        "the server stopped serving when its image moved, so the upgrade costs \
         the reader every open session after all: {answer}"
    );

    fs::rename(&staged, &installed).expect("the install lands once the path is free");

    let (status, stderr, _) = client.finish();
    assert!(status.success(), "the renamed server left badly: {stderr}");
}

/// The binary an upgrade displaced is removed by the next `vigia` to start.
///
/// The upgrade renames `vigia.exe` aside and Windows holds the renamed file for
/// as long as a process that started before the upgrade is running, so nothing
/// but a later `vigia` is in a position to see it become deletable. Held is the
/// ordinary case rather than an error, which is the half worth gating: a sweep
/// that reported, retried or waited would turn a tidy-up into a startup cost.
#[cfg(windows)]
#[test]
fn the_binary_an_upgrade_displaced_is_swept_by_the_next_start_unless_it_is_held() {
    use std::fs::OpenOptions;
    use std::os::windows::fs::OpenOptionsExt as _;

    let bin = TempDir::new("mcp-sweep");
    let installed = bin.path().join("vigia.exe");
    let displaced = bin.path().join("vigia.exe.old");
    fs::copy(env!("CARGO_BIN_EXE_vigia"), &installed).expect("install the binary");

    let root = TempDir::new("mcp-sweep-state");
    let serve = |held: bool| {
        fs::write(&displaced, b"what the upgrade moved aside").expect("displace one");
        // Windows only refuses the unlink while something holds the file with
        // sharing denied, which is what a running image does and what an
        // ordinary `File::open` does not: it shares delete by default.
        let hold = held.then(|| {
            OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&displaced)
                .expect("hold the displaced file")
        });
        let client = Client::spawn_at(&installed, None, root.path(), Some(bin.path()));
        let (status, stderr, _) = client.finish();
        assert!(status.success(), "the server left badly: {stderr}");
        drop(hold);
    };

    serve(false);
    assert!(
        !displaced.exists(),
        "a displaced binary nothing holds survived a start, so it is kept until \
         the reader deletes it by hand"
    );
    assert!(
        installed.exists(),
        "the sweep took the running binary, which is the one file it must never reach"
    );

    serve(true);
    assert!(
        displaced.exists(),
        "the sweep removed a file another process still held, which the platform \
         should have refused"
    );
}

#[test]
fn listing_pairs_large_move() {
    // A text file past the frame's 256 KiB side limit, moved with one line
    // edited: no frame reads it, so the listing scores it itself.
    let rig = Rig::new("mcp-large-move");
    let (text, edited) = large_text();
    rig.scratch.write("a.txt", &text);
    rig.scratch.commit_all("large");
    fs::remove_file(rig.scratch.path_of("a.txt")).expect("remove");
    rig.scratch.write("moved/a.txt", edited);
    let old = "line 00042 of a file too large for a frame";
    rig.store
        .put(&pinned("moved-1", "a.txt", Side::Old, 43, old))
        .expect("the pane writes");
    let mut server = rig.server();
    let document = document(&mut server, false);
    let note = note_named(&document, "moved-1");
    assert_eq!(note["placement"], "at", "{note}");
    assert_eq!(
        note["current_path"], "moved/a.txt",
        "the listing saw the move as a removal and an addition"
    );
}

#[test]
fn listing_pairs_large_lfs_move() {
    // An LFS file past the walk's compare budget, moved unchanged: the pane's
    // worker compares it, and the listing, which has none, compares it itself.
    let rig = Rig::new("mcp-large-lfs");
    rig.scratch.git(&["lfs", "install", "--local"]);
    rig.scratch.write(
        ".gitattributes",
        "*.png filter=lfs diff=lfs merge=lfs -text\n",
    );
    let picture = noise(132, 17 * 1024 * 1024);
    rig.scratch.write("a.png", &picture);
    rig.scratch.commit_all("picture");
    fs::remove_file(rig.scratch.path_of("a.png")).expect("remove");
    rig.scratch.write("b.png", &picture);
    rig.store
        .put(&pinned("lfs-1", "a.png", Side::Old, 1, "line 1"))
        .expect("the pane writes");
    let mut server = rig.server();
    let document = document(&mut server, false);
    let note = note_named(&document, "lfs-1");
    assert_eq!(
        note["current_path"], "b.png",
        "the listing saw the move as a removal and an addition: {note}"
    );
}

#[test]
fn listing_past_budget() {
    // A move whose two sides together are past what the listing's walk may
    // read: the call still answers, with the move as a removal and an addition.
    let rig = Rig::new("mcp-past-budget");
    let line = "a line of a file larger than the listing reads\n";
    let text = line.repeat(40 * 1024 * 1024 / line.len());
    rig.scratch.write("a.txt", &text);
    rig.scratch.commit_all("large");
    fs::remove_file(rig.scratch.path_of("a.txt")).expect("remove");
    rig.scratch
        .write("moved/a.txt", format!("{text}one more line\n"));
    rig.store
        .put(&pinned("past-1", "a.txt", Side::Old, 1, line.trim_end()))
        .expect("the pane writes");
    let mut server = rig.server();
    let document = document(&mut server, false);
    let note = note_named(&document, "past-1");
    assert_eq!(
        note["current_path"], "a.txt",
        "the listing read past its budget: {note}"
    );
}

/// A repository with one linked worktree beside it, another repository, and a
/// state root: the ground a session moves over.
struct Moves {
    main: Scratch,
    linked: PathBuf,
    other: Scratch,
    root: TempDir,
    _beside: TempDir,
}

impl Moves {
    fn new(name: &str) -> Self {
        let main = Scratch::new(&format!("{name}-main"));
        main.write("src/lib.rs", "one\n");
        main.commit_all("initial");
        let beside = TempDir::new(&format!("{name}-beside"));
        let linked = beside.path().join("linked");
        main.git(&[
            "worktree",
            "add",
            "-q",
            "-b",
            "linked",
            linked.to_str().expect("UTF-8"),
            "HEAD",
        ]);
        let other = Scratch::new(&format!("{name}-other"));
        other.write("a.txt", "a\n");
        other.commit_all("initial");
        Self {
            main,
            linked,
            other,
            root: TempDir::new(&format!("{name}-state")),
            _beside: beside,
        }
    }

    /// The hook's environment: a session started in the main checkout.
    fn env(&self) -> impl Fn(&str) -> Option<String> + '_ {
        self.env_from(self.main.root())
    }

    /// The hook's environment for a session started in `project`.
    fn env_from<'a>(&'a self, project: &'a Path) -> impl Fn(&str) -> Option<String> + 'a {
        move |key: &str| match key {
            PROJECT_VAR => Some(project.to_string_lossy().into_owned()),
            SOCKET_VAR => Some("inbox.sock".to_owned()),
            TOKEN_VAR => Some("the-token".to_owned()),
            _ => env_at(self.root.path())(key),
        }
    }

    /// Run the register hook for `event`, reported from `cwd`.
    fn register(&self, event: &str, session: &str, cwd: &Path) {
        let _ = register_with(&Self::payload(event, session, cwd, None), self.env());
    }

    /// Run the prompt hook from `cwd`, and return the line it puts up.
    fn prompt(&self, session: &str, cwd: &Path) -> Option<String> {
        self.prompt_titled(session, cwd, None)
    }

    /// [`Moves::prompt`] for a session named `title`.
    fn prompt_titled(&self, session: &str, cwd: &Path, title: Option<&str>) -> Option<String> {
        let payload = Self::payload("UserPromptSubmit", session, cwd, title);
        // Claude Code documents the socket variables only for the hooks that
        // run before SessionStart, so a prompt hook here has neither.
        let project = self.main.root();
        pending_with(&payload, move |key: &str| match key {
            SOCKET_VAR | TOKEN_VAR => None,
            _ => self.env_from(project)(key),
        })
    }

    /// The sessions a pane in `workdir` would post to.
    fn reached(&self, workdir: &Path) -> Vec<String> {
        let registry = Registry::open(&state_of(self.root.path()), workdir).expect("registry");
        let mut sent = Vec::new();
        vigia::post::post_each(&registry, None, String::new, |registration, _| {
            sent.push(registration.session.clone());
            Ok(())
        });
        sent
    }
}

/// A session started in the main checkout that works in a linked worktree is
/// reached from that worktree's pane, and no longer from the main checkout's.
#[test]
fn session_follows_worktree() {
    let moves = Moves::new("moves-follow");
    moves.register("SessionStart", "s1", moves.main.root());
    assert_eq!(
        moves.reached(moves.main.root()),
        ["s1"],
        "the start did not register"
    );

    let _ = moves.prompt("s1", &moves.linked);
    assert_eq!(
        moves.reached(&moves.linked),
        ["s1"],
        "the linked worktree's pane cannot reach it"
    );
    assert!(
        moves.reached(moves.main.root()).is_empty(),
        "the main checkout still reaches it"
    );

    let _ = moves.prompt("s1", moves.main.root());
    assert_eq!(
        moves.reached(moves.main.root()),
        ["s1"],
        "moving back did not move it back"
    );
    assert!(
        moves.reached(&moves.linked).is_empty(),
        "the linked worktree kept it"
    );
}

/// A directory in another repository, or a subfolder, is not a move.
#[test]
fn session_stays_put() {
    let moves = Moves::new("moves-stay");
    moves.register("SessionStart", "s1", moves.main.root());

    let _ = moves.prompt("s1", moves.other.root());
    assert_eq!(
        moves.reached(moves.main.root()),
        ["s1"],
        "another repository took the session"
    );
    assert!(
        moves.reached(moves.other.root()).is_empty(),
        "another repository's pane reaches it"
    );

    let _ = moves.prompt("s1", &moves.main.root().join("src"));
    assert_eq!(
        moves.reached(moves.main.root()),
        ["s1"],
        "a subfolder moved it"
    );
}

/// Two sessions of one repository, one moved: each pane reaches its own.
#[test]
fn sessions_reach_own() {
    let moves = Moves::new("moves-two");
    moves.register("SessionStart", "s1", moves.main.root());
    moves.register("SessionStart", "s2", moves.main.root());
    moves.register("CwdChanged", "s1", &moves.linked);
    assert_eq!(
        moves.reached(moves.main.root()),
        ["s2"],
        "the main checkout's pane"
    );
    assert_eq!(
        moves.reached(&moves.linked),
        ["s1"],
        "the linked worktree's pane"
    );
}

/// A registration an older hook wrote has no place, and is still reached; a
/// session that ends after a move is cleared from both worktrees.
#[test]
fn older_and_ended() {
    let moves = Moves::new("moves-older");
    let state = state_of(moves.root.path());
    let older = Registry::open(&state, moves.main.root()).expect("registry");
    older
        .put(&fresh_registration("s0", "old.sock"))
        .expect("put");
    assert_eq!(
        moves.reached(moves.main.root()),
        ["s0"],
        "an unplaced registration went quiet"
    );

    moves.register("SessionStart", "s1", moves.main.root());
    let _ = moves.prompt("s1", &moves.linked);
    // A move cut short after the switch leaves the old file behind.
    older
        .put(&support::registration("s1", "inbox.sock"))
        .expect("put");
    assert_eq!(
        moves.reached(moves.main.root()),
        ["s0"],
        "a file left by a move posts"
    );
    // The end is reported from wherever the session last was.
    moves.register("SessionEnd", "s1", moves.main.root());
    assert_eq!(moves.reached(moves.main.root()), ["s0"]);
    assert!(
        moves.reached(&moves.linked).is_empty(),
        "the ended session is still reached"
    );
    assert!(
        vigia_core::Whereabouts::open(&state).get("s1").is_none(),
        "the ended session kept its place"
    );
}

/// A session started with `--worktree` has the linked worktree as its project,
/// and registers there once.
#[test]
fn worktree_flag_session() {
    let moves = Moves::new("moves-flag");
    let payload =
        json!({"session_id": "s1", "hook_event_name": "SessionStart", "cwd": moves.linked})
            .to_string();
    let _ = register_with(&payload, moves.env_from(&moves.linked));
    let prompt =
        json!({"session_id": "s1", "hook_event_name": "UserPromptSubmit", "cwd": moves.linked})
            .to_string();
    drop(pending_with(&prompt, moves.env_from(&moves.linked)));
    assert_eq!(
        moves.reached(&moves.linked),
        ["s1"],
        "the linked worktree's pane"
    );
    assert!(
        moves.reached(moves.main.root()).is_empty(),
        "the main checkout reaches it"
    );
    let registries = fs::read_dir(state_of(moves.root.path()).join("sessions"))
        .expect("sessions")
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().len() == 40)
        .count();
    assert_eq!(registries, 1, "registered in more than one worktree");
}

/// After a move the prompt line is about the notes of the worktree the session
/// moved to.
#[test]
fn prompt_reads_moved() {
    let moves = Moves::new("moves-prompt");
    moves.pin(&moves.linked, "n1");
    moves.register("SessionStart", "s1", moves.main.root());
    assert_eq!(
        moves.prompt("s1", moves.main.root()),
        None,
        "the main checkout has no notes"
    );
    assert!(
        moves.prompt("s1", &moves.linked).is_some(),
        "the moved session's prompt missed the linked worktree's note"
    );
    assert!(
        moves.prompt("s1", &moves.linked).is_some(),
        "a prompt from where it already is missed the note"
    );
}

/// A subfolder of a linked worktree moves the session to that worktree's root,
/// and a folder outside any repository does not move it.
#[test]
fn subfolder_and_outside() {
    let moves = Moves::new("moves-sub");
    let src = moves.linked.join("src");
    moves.register("SessionStart", "s1", moves.main.root());
    let outside = TempDir::new("moves-sub-outside");
    let _ = moves.prompt("s1", outside.path());
    assert_eq!(
        moves.reached(moves.main.root()),
        ["s1"],
        "a folder outside moved it"
    );
    let _ = moves.prompt("s1", &src);
    assert_eq!(
        moves.reached(&moves.linked),
        ["s1"],
        "the linked subfolder did not move it"
    );
    assert!(moves.reached(moves.main.root()).is_empty());
}

/// A 1.3.0 registration under the project is cleared by an end reported from a
/// linked worktree.
#[test]
fn end_clears_older() {
    let moves = Moves::new("moves-end");
    let state = state_of(moves.root.path());
    Registry::open(&state, moves.main.root())
        .expect("registry")
        .put(&support::registration("s1", "inbox.sock"))
        .expect("put");
    moves.register("SessionEnd", "s1", &moves.linked);
    assert!(
        moves.reached(moves.main.root()).is_empty(),
        "the older registration survived the end"
    );
}

/// A session in a linked worktree that reads another repository, or a folder
/// outside any, stays in the linked worktree.
#[test]
fn moved_session_stays() {
    let moves = Moves::new("moves-away");
    let outside = TempDir::new("moves-away-outside");
    moves.register("SessionStart", "s1", moves.main.root());
    let _ = moves.prompt("s1", &moves.linked);
    let _ = moves.prompt("s1", outside.path());
    assert_eq!(
        moves.reached(&moves.linked),
        ["s1"],
        "a folder outside moved it back"
    );
    moves.register("CwdChanged", "s1", moves.other.root());
    assert_eq!(
        moves.reached(&moves.linked),
        ["s1"],
        "another repository moved it back"
    );
    assert!(moves.reached(moves.main.root()).is_empty());
}

impl Moves {
    /// The notes server a session `session` started in the main checkout runs,
    /// with the session variable only when `session` names one.
    fn server(&self, session: Option<&str>) -> Server {
        let session = session.map(str::to_owned);
        Server::open(Some(self.main.root()), move |key: &str| match key {
            SESSION_VAR => session.clone(),
            SOCKET_VAR if session.is_none() => None,
            _ => self.env()(key),
        })
    }

    /// Run the hook of `event` in the main checkout for the agent on `socket`,
    /// with the fields of `more`: the prompt hook, or else the register one.
    fn hook(&self, event: &str, session: &str, socket: &str, more: Value) {
        let mut payload: Value =
            serde_json::from_str(&Self::payload(event, session, self.main.root(), None))
                .expect("a payload");
        for (name, value) in more.as_object().expect("fields") {
            payload[name] = value.clone();
        }
        let env = |key: &str| match key {
            SOCKET_VAR => Some(socket.to_owned()),
            _ => self.env()(key),
        };
        if event == "UserPromptSubmit" {
            drop(pending_with(&payload.to_string(), env));
        } else {
            let _ = register_with(&payload.to_string(), env);
        }
    }

    /// `/clear`, as Claude Code 2.1.347 reports it.
    fn clear(&self, from: &str, to: &str) {
        self.hook("SessionEnd", from, "inbox.sock", json!({"reason": "clear"}));
        self.hook("SessionStart", to, "inbox.sock", json!({"source": "clear"}));
    }

    fn pin(&self, workdir: &Path, id: &str) {
        Store::open(&state_of(self.root.path()), workdir)
            .expect("store")
            .put(&note(id, 1, "one", "look here"))
            .expect("put");
    }
}

fn ids(server: &mut Server) -> Vec<String> {
    document(server, false)["notes"]
        .as_array()
        .expect("a notes array")
        .iter()
        .map(|it| it["id"].as_str().expect("an id").to_owned())
        .collect()
}

/// The server follows its session into a linked worktree and back.
#[test]
fn server_follows_session() {
    let moves = Moves::new("server-follow");
    moves.pin(moves.main.root(), "m1");
    moves.pin(&moves.linked, "l1");
    moves.register("SessionStart", "s1", moves.main.root());
    let mut server = moves.server(Some("s1"));
    assert_eq!(ids(&mut server), ["m1"]);
    assert!(
        !server.take_moved(),
        "a server that never moved said it did"
    );
    let _ = moves.prompt("s1", &moves.linked);
    let read = result(
        &mut server,
        "resources/read",
        json!({ "uri": RESOURCE_URI }),
    );
    let text = read["contents"][0]["text"]
        .as_str()
        .expect("the resource text");
    assert!(
        text.contains("l1"),
        "the resource did not follow the move: {text}"
    );
    assert!(
        server.take_moved(),
        "the loop was not told to watch the new store"
    );
    assert!(!server.take_moved(), "one move was told twice");
    assert_eq!(
        ids(&mut server),
        ["l1"],
        "the server did not follow the move"
    );
    let worktree = document(&mut server, false)["worktree"]
        .as_str()
        .expect("the listing names its worktree")
        .to_owned();
    assert_eq!(
        fs::canonicalize(&worktree).expect("canonical"),
        fs::canonicalize(&moves.linked).expect("canonical"),
        "notes names the start worktree after a move"
    );
    let _ = moves.prompt("s1", moves.main.root());
    assert_eq!(
        ids(&mut server),
        ["m1"],
        "the server did not follow it back"
    );
}

/// Without the session variable the server serves the project, as before.
#[test]
fn server_without_session() {
    let moves = Moves::new("server-plain");
    moves.pin(moves.main.root(), "m1");
    moves.pin(&moves.linked, "l1");
    moves.register("SessionStart", "s1", moves.main.root());
    let mut server = moves.server(None);
    let _ = moves.prompt("s1", &moves.linked);
    assert_eq!(ids(&mut server), ["m1"], "a server with no session moved");
}

/// After a move, a note of the worktree the session left is still resolved,
/// and one of a worktree never served is not found, which is not an error.
#[test]
fn resolve_after_move() {
    let moves = Moves::new("server-stale");
    let second = moves.second();
    moves.pin(moves.main.root(), "m1");
    moves.pin(&second, "n1");
    moves.register("SessionStart", "s1", moves.main.root());
    let mut server = moves.server(Some("s1"));
    assert_eq!(ids(&mut server), ["m1"]);
    let _ = moves.prompt("s1", &moves.linked);
    let answer = call(&mut server, "resolve", json!({"id": "m1", "note": "done"}));
    assert_eq!(answer["structuredContent"]["found"], true, "{answer}");
    let answer = call(&mut server, "resolve", json!({"id": "n1", "note": "done"}));
    assert_eq!(answer["isError"], false, "{answer}");
    assert_eq!(answer["structuredContent"]["found"], false, "{answer}");
    assert_eq!(text_of(&answer), "no such note: n1");
}

/// A place whose worktree is gone leaves the server where it was.
#[test]
fn server_place_gone() {
    let moves = Moves::new("server-gone");
    moves.pin(moves.main.root(), "m1");
    moves.register("SessionStart", "s1", moves.main.root());
    let mut server = moves.server(Some("s1"));
    let _ = moves.prompt("s1", &moves.linked);
    fs::remove_dir_all(&moves.linked).expect("remove the linked worktree");
    assert_eq!(
        ids(&mut server),
        ["m1"],
        "the server left for a worktree that is gone"
    );
    assert_eq!(ids(&mut server), ["m1"]);
    assert!(!server.take_moved(), "a failed move was announced");
}

/// A place that failed to open is tried again once the session has been
/// somewhere else.
#[test]
fn server_retries_place() {
    let moves = Moves::new("server-retry");
    moves.pin(&moves.linked, "l1");
    moves.register("SessionStart", "s1", moves.main.root());
    let mut server = moves.server(Some("s1"));
    let _ = moves.prompt("s1", &moves.linked);
    let aside = moves.linked.with_extension("aside");
    fs::rename(&moves.linked, &aside).expect("move the worktree aside");
    assert!(
        ids(&mut server).is_empty(),
        "the server left for a worktree that is gone"
    );
    let _ = moves.prompt("s1", moves.main.root());
    assert!(ids(&mut server).is_empty());
    fs::rename(&aside, &moves.linked).expect("put it back");
    let _ = moves.prompt("s1", &moves.linked);
    assert_eq!(
        ids(&mut server),
        ["l1"],
        "the server never tried the worktree again"
    );
}

/// A session with no place, as after its end, is served the worktree the
/// server started on.
#[test]
fn server_returns_home() {
    let moves = Moves::new("server-home");
    moves.pin(moves.main.root(), "m1");
    moves.pin(&moves.linked, "l1");
    moves.register("SessionStart", "s1", moves.main.root());
    let mut server = moves.server(Some("s1"));
    let _ = moves.prompt("s1", &moves.linked);
    assert_eq!(ids(&mut server), ["l1"]);
    moves.register("SessionEnd", "s1", &moves.linked);
    assert_eq!(
        ids(&mut server),
        ["m1"],
        "the server stayed where the ended session was"
    );
}

/// A move is announced before the agent calls, and the store it moved to is
/// watched once the client reads it.
#[test]
fn server_announces_move() {
    let moves = Moves::new("server-announce");
    moves.register("SessionStart", "s1", moves.main.root());
    let mut client = Client::spawn_for(
        Path::new(env!("CARGO_BIN_EXE_vigia")),
        Some(moves.main.root()),
        moves.root.path(),
        None,
        Some("s1"),
    );
    client.request(1, "initialize", init_params("2025-06-18"));
    assert_eq!(client.request(2, "ping", json!({}))["result"], json!({}));
    let _ = moves.prompt("s1", &moves.linked);
    assert_eq!(
        client.notification()["method"],
        "notifications/resources/list_changed",
        "the move was not announced"
    );
    let read = client.request(3, "resources/read", json!({ "uri": RESOURCE_URI }));
    assert!(read["result"].is_object(), "{read}");
    // The move's own announcement, once the loop re-arms on the new store.
    assert_eq!(
        client.notification()["method"],
        "notifications/resources/list_changed"
    );
    assert_eq!(client.request(4, "ping", json!({}))["result"], json!({}));
    moves.pin(&moves.linked, "l1");
    assert_eq!(
        client.notification()["method"],
        "notifications/resources/list_changed",
        "a note in the new store was not announced"
    );
    let (status, stderr, _) = client.finish();
    assert!(status.success(), "{status}: {stderr}");
}

impl Moves {
    /// A hook payload for `session` from `cwd`, with its title when it has one.
    fn payload(event: &str, session: &str, cwd: &Path, title: Option<&str>) -> String {
        let mut payload = json!({"session_id": session, "hook_event_name": event, "cwd": cwd});
        if let Some(title) = title {
            payload["session_title"] = json!(title);
        }
        payload.to_string()
    }

    /// The title a pane in `workdir` would read for `session`.
    fn title_in(&self, workdir: &Path, session: &str) -> Option<String> {
        Registry::open(&state_of(self.root.path()), workdir)
            .expect("registry")
            .title(session)
    }
}

/// The title the hooks carry is the one the registry keeps: written at the
/// start, changed at the next prompt after a rename, gone when the payload has
/// none, carried along by a move, and cleared with the session.
#[test]
fn title_follows_hooks() {
    let moves = Moves::new("titles");
    let main = moves.main.root();
    let start = Moves::payload("SessionStart", "s1", main, Some("checkout flow"));
    let _ = register_with(&start, moves.env());
    assert_eq!(moves.title_in(main, "s1").as_deref(), Some("checkout flow"));

    let prompt = |cwd: &Path, title| moves.prompt_titled("s1", cwd, title);
    prompt(main, Some("payments"));
    assert_eq!(
        moves.title_in(main, "s1").as_deref(),
        Some("payments"),
        "a rename did not reach the registry at the next prompt"
    );
    prompt(main, None);
    assert_eq!(moves.title_in(main, "s1"), None, "a cleared title stayed");

    prompt(main, Some("payments"));
    prompt(&moves.linked, Some("payments"));
    assert_eq!(
        moves.title_in(&moves.linked, "s1").as_deref(),
        Some("payments"),
        "the title did not move with the session"
    );
    assert_eq!(moves.title_in(main, "s1"), None, "the old worktree kept it");

    let end = Moves::payload("SessionEnd", "s1", &moves.linked, None);
    let _ = register_with(&end, moves.env());
    assert_eq!(
        moves.title_in(&moves.linked, "s1"),
        None,
        "ended, still named"
    );
}

/// Claude Code sends no title to `CwdChanged`, so a directory change keeps the
/// one the session has.
#[test]
fn cwd_change_keeps_title() {
    let moves = Moves::new("titles-cwd");
    let main = moves.main.root();
    let start = Moves::payload("SessionStart", "s1", main, Some("payments"));
    let _ = register_with(&start, moves.env());
    let changed = Moves::payload("CwdChanged", "s1", &moves.linked, None);
    let _ = register_with(&changed, moves.env());
    assert_eq!(
        moves.title_in(&moves.linked, "s1").as_deref(),
        Some("payments"),
        "a directory change dropped the title"
    );
}

/// A prompt from a session that never registered writes no title: a reader
/// without the register hook gets no files.
#[test]
fn title_needs_registration() {
    let moves = Moves::new("titles-unregistered");
    let main = moves.main.root();
    moves.prompt_titled("s1", main, Some("payments"));
    assert_eq!(
        moves.title_in(main, "s1"),
        None,
        "an unregistered session got a title"
    );
}

/// What one sweep did: the sessions left listed, how often each socket was
/// probed, and how often it waited.
fn swept(
    answers: &[(&str, &[std::io::ErrorKind])],
    young: &[&str],
) -> (Vec<String>, Vec<(String, usize)>, usize) {
    let scratch = Scratch::new("sweep");
    let root = TempDir::new("sweep-state");
    let registry = Registry::open(root.path(), scratch.root()).expect("registry");
    for (session, _) in answers {
        let socket = format!("{session}.sock");
        let written = if young.contains(session) {
            fresh_registration(session, &socket)
        } else {
            registration(session, &socket)
        };
        registry.put(&written).expect("put");
    }
    let probes = std::cell::RefCell::new(std::collections::HashMap::<String, usize>::new());
    let mut waits = 0;
    sweep(
        &registry,
        "own",
        |socket| {
            let session = socket.trim_end_matches(".sock");
            let mut probes = probes.borrow_mut();
            let n = probes.entry(session.to_owned()).or_default();
            *n += 1;
            let kinds = answers
                .iter()
                .find(|(s, _)| *s == session)
                .expect("known")
                .1;
            match kinds.get(*n - 1) {
                Some(kind) => Err(std::io::Error::from(*kind)),
                None => Ok(()),
            }
        },
        || waits += 1,
    );
    let mut left: Vec<String> = registry
        .list()
        .expect("list")
        .into_iter()
        .map(|r| r.session)
        .collect();
    left.sort();
    let mut probed: Vec<(String, usize)> = probes.into_inner().into_iter().collect();
    probed.sort();
    (left, probed, waits)
}

/// The sweep removes a registration past the floor whose socket is gone, or
/// refuses twice across the wait. Busy, timed out, young and its own stay.
#[test]
fn sweep_rules() {
    use std::io::ErrorKind::{ConnectionRefused, NotFound, ResourceBusy, TimedOut};
    let (left, _, waits) = swept(
        &[
            ("own", &[NotFound, NotFound]),
            ("gone", &[NotFound]),
            ("young", &[NotFound, NotFound]),
            ("dead", &[ConnectionRefused, ConnectionRefused]),
            ("slow", &[ConnectionRefused]),
            ("busy", &[ResourceBusy, ResourceBusy]),
            ("late", &[TimedOut, TimedOut]),
        ],
        &["young"],
    );
    assert_eq!(left, ["busy", "late", "own", "slow", "young"]);
    assert_eq!(waits, 1, "the refused ones share one wait");
}

/// A sweep with nothing past the floor probes nothing and waits for nothing,
/// and one with only gone sockets does not wait.
#[test]
fn sweep_cost() {
    use std::io::ErrorKind::NotFound;
    let (left, probed, waits) = swept(&[("young", &[NotFound])], &["young"]);
    assert_eq!((left.len(), probed.len(), waits), (1, 0, 0), "{probed:?}");
    let (left, probed, waits) = swept(&[("gone", &[NotFound])], &[]);
    assert!(left.is_empty(), "the gone socket stayed");
    assert_eq!((probed, waits), (vec![("gone".to_owned(), 1)], 0));
}

/// A killed session leaves its socket file behind, and a connect to it is
/// refused. The next session start in that worktree removes it.
#[cfg(unix)]
#[test]
fn sweep_dead_socket() {
    let moves = Moves::new("sweep-dead");
    let main = moves.main.root();
    let socket = moves.root.path().join("dead.sock");
    drop(std::os::unix::net::UnixListener::bind(&socket).expect("bind"));
    let registry = Registry::open(&state_of(moves.root.path()), main).expect("registry");
    registry
        .put(&registration("dead-0001", socket.to_str().expect("UTF-8")))
        .expect("put");
    moves.register("SessionStart", "s1", main);
    assert_eq!(moves.reached(main), ["s1"], "the dead session stayed");
}

/// A live session whose registration was removed gets it back at its next
/// prompt, from the socket variables the prompt hook sees.
#[test]
fn prompt_reregisters() {
    let moves = Moves::new("reregister");
    let main = moves.main.root();
    moves.register("SessionStart", "s1", main);
    let registry = Registry::open(&state_of(moves.root.path()), main).expect("registry");
    registry.put_title("s1", Some("payments")).expect("title");
    registry.remove("s1").expect("remove");
    let payload = Moves::payload("UserPromptSubmit", "s1", main, Some("payments"));
    pending_with(&payload, moves.env());
    assert_eq!(
        moves.reached(main),
        ["s1"],
        "the prompt did not register it again"
    );
    assert_eq!(registry.title("s1").as_deref(), Some("payments"));
}

/// A session that was open before the hooks were added is registered at its
/// next prompt, in the worktree that prompt comes from.
#[test]
fn prompt_registers() {
    let moves = Moves::new("prompt-registers");
    let main = moves.main.root();
    let payload = Moves::payload("UserPromptSubmit", "s1", &moves.linked, Some("payments"));
    pending_with(&payload, moves.env());
    assert_eq!(moves.reached(&moves.linked), ["s1"], "it did not register");
    assert!(
        moves.reached(main).is_empty(),
        "it is listed in two worktrees"
    );
    let registry = Registry::open(&state_of(moves.root.path()), &moves.linked).expect("registry");
    assert_eq!(registry.title("s1").as_deref(), Some("payments"));

    // Placed like any other from there on.
    pending_with(
        &Moves::payload("UserPromptSubmit", "s1", main, Some("payments")),
        moves.env(),
    );
    assert_eq!(moves.reached(main), ["s1"], "it did not move");
    moves.register("SessionEnd", "s1", main);
    assert!(moves.reached(main).is_empty(), "its end did not clear it");
}

/// The line is about the notes of the worktree the session was registered in.
#[test]
fn prompt_registers_line() {
    let moves = Moves::new("prompt-registers-line");
    moves.pin(&moves.linked, "n1");
    let payload = Moves::payload("UserPromptSubmit", "s1", &moves.linked, None);
    let line = pending_with(&payload, moves.env());
    assert!(line.is_some(), "the linked worktree's note went unsaid");
}

/// A prompt with nothing to register writes nothing and says nothing.
#[test]
fn prompt_registers_nothing() {
    let moves = Moves::new("prompt-nothing");
    let main = moves.main.root();
    let outside = TempDir::new("prompt-nothing-outside");
    let state = state_of(moves.root.path());
    let prompt = |cwd| Moves::payload("UserPromptSubmit", "s1", cwd, None);

    // The binary, because the hook's own directory is looked at too.
    let away = outside.path();
    let socket = [(SOCKET_VAR, "inbox.sock"), (TOKEN_VAR, "the-token")];
    let said = hook_run("pending", away, moves.root.path(), &prompt(away), &socket);
    assert_eq!(said, (Some(0), String::new(), String::new()));

    let mut subagent: Value = serde_json::from_str(&prompt(main)).expect("JSON");
    subagent["agent_id"] = json!("a1");
    assert_eq!(pending_with(&subagent.to_string(), moves.env()), None);
    for missing in [SOCKET_VAR, TOKEN_VAR] {
        let env = |key: &str| (key != missing).then(|| moves.env()(key)).flatten();
        assert_eq!(pending_with(&prompt(main), env), None);
    }
    assert!(!state.exists(), "a prompt with nothing to register wrote");
}

impl Moves {
    /// Have the session `session`'s server name `path` as its worktree.
    fn declare(&self, session: &str, path: &Path) -> Value {
        call(
            &mut self.server(Some(session)),
            "worktree",
            json!({ "path": path }),
        )
    }

    /// Add a second linked worktree beside the first.
    fn second(&self) -> PathBuf {
        let second = self.linked.with_file_name("second");
        let path = second.to_str().expect("UTF-8");
        self.main
            .git(&["worktree", "add", "-q", "-b", "second", path, "HEAD"]);
        second
    }
}

/// A session that names a linked worktree takes that worktree's notes and not
/// those of the one it was launched in.
#[test]
fn declared_session_reached() {
    let moves = Moves::new("declare");
    moves.pin(moves.main.root(), "m1");
    moves.pin(&moves.linked, "l1");
    moves.register("SessionStart", "s1", moves.main.root());
    let mut server = moves.server(Some("s1"));
    assert_eq!(ids(&mut server), ["m1"]);

    let said = call(&mut server, "worktree", json!({ "path": moves.linked }));
    assert_eq!(said["isError"], false, "{said}");
    assert_eq!(said["structuredContent"]["posted"], true, "{said}");
    assert_eq!(
        moves.reached(&moves.linked),
        ["s1"],
        "a note pinned there has no session to reach"
    );
    assert!(
        moves.reached(moves.main.root()).is_empty(),
        "the launch worktree's notes still reach it"
    );
    assert!(
        server.take_moved(),
        "the loop was not told of the new store"
    );
    assert_eq!(ids(&mut server), ["l1"], "notes reads another worktree's");
}

/// A named worktree holds through prompts, a compaction, a folder outside the
/// repository and a `cd` inside the worktree the session was in.
#[test]
fn declaration_kept() {
    let moves = Moves::new("declare-kept");
    let main = moves.main.root();
    moves.register("SessionStart", "s1", main);
    let _ = moves.declare("s1", &moves.linked.join("src"));
    let holds = |after: &str| {
        assert_eq!(moves.reached(&moves.linked), ["s1"], "lost after {after}");
        assert!(moves.reached(main).is_empty(), "listed twice after {after}");
    };
    holds("naming it by a subfolder");
    let _ = moves.prompt("s1", main);
    holds("a prompt");
    moves.register("SessionStart", "s1", main);
    holds("a compaction");
    moves.register("CwdChanged", "s1", &main.join("src"));
    holds("a cd to a subfolder");
    let _ = moves.prompt("s1", moves.other.root());
    holds("a prompt from another repository");
    let _ = moves.prompt("s1", main);
    holds("the way back");
}

/// A real move to another worktree ends a named one.
#[test]
fn declaration_ends() {
    let moves = Moves::new("declare-ends");
    let second = moves.second();
    moves.register("SessionStart", "s1", moves.main.root());
    let _ = moves.declare("s1", &moves.linked);
    moves.register("PostToolUse", "s1", &second);
    assert_eq!(moves.reached(&second), ["s1"], "the newer move lost");
    assert!(moves.reached(&moves.linked).is_empty());
    let _ = moves.prompt("s1", moves.main.root());
    assert_eq!(moves.reached(moves.main.root()), ["s1"]);
}

/// A named worktree that is removed gives way to the session's directory.
#[test]
fn declared_worktree_removed() {
    let moves = Moves::new("declare-removed");
    moves.pin(moves.main.root(), "m1");
    moves.register("SessionStart", "s1", moves.main.root());
    let mut server = moves.server(Some("s1"));
    let _ = call(&mut server, "worktree", json!({ "path": moves.linked }));
    fs::remove_dir_all(&moves.linked).expect("remove the worktree");
    assert_eq!(
        ids(&mut server),
        ["m1"],
        "notes stayed with the removed one"
    );
    let _ = moves.prompt("s1", moves.main.root());
    assert_eq!(moves.reached(moves.main.root()), ["s1"]);
}

/// A path the tool cannot use is refused with its reason, and moves nothing.
#[test]
fn declaration_refused() {
    let moves = Moves::new("declare-refused");
    let outside = TempDir::new("declare-refused-outside");
    moves.register("SessionStart", "s1", moves.main.root());
    let mut server = moves.server(Some("s1"));
    for (args, why) in [
        (json!({}), "needs path"),
        (json!({ "path": "src" }), "not an absolute path"),
        (
            json!({ "path": outside.path() }),
            "not inside a git worktree",
        ),
        (json!({ "path": moves.other.root() }), "another repository"),
    ] {
        let said = call(&mut server, "worktree", args);
        assert_eq!(said["isError"], true, "{said}");
        assert!(text_of(&said).contains(why), "{said}");
    }
    assert_eq!(moves.reached(moves.main.root()), ["s1"]);
}

/// With no session named, or none registered, the server serves the named
/// worktree and says nothing can be posted.
#[test]
fn declared_unregistered() {
    for session in [None, Some("s1")] {
        let moves = Moves::new("declare-plain");
        moves.pin(&moves.linked, "l1");
        let mut server = moves.server(session);
        let said = call(&mut server, "worktree", json!({ "path": moves.linked }));
        assert_eq!(said["structuredContent"]["posted"], false, "{said}");
        assert!(text_of(&said).contains("cannot post"), "{said}");
        assert_eq!(ids(&mut server), ["l1"], "session {session:?}");
    }
}

/// A registration from a hook older than places moves with the session.
#[test]
fn declared_older_registration() {
    let moves = Moves::new("declare-older");
    let state = state_of(moves.root.path());
    let main = Registry::open(&state, moves.main.root()).expect("registry");
    main.put(&fresh_registration("s1", "old.sock"))
        .expect("put");
    let _ = moves.declare("s1", &moves.linked);
    assert_eq!(moves.reached(&moves.linked), ["s1"]);
    assert!(main.get("s1").is_none(), "the old file was left behind");
}

/// A subagent's event names its parent's session and its own directory.
#[test]
fn subagent_ignored() {
    let moves = Moves::new("declare-subagent");
    moves.register("SessionStart", "s1", moves.main.root());
    let payload = json!({
        "session_id": "s1",
        "hook_event_name": "PostToolUse",
        "cwd": moves.linked,
        "agent_id": "a1",
    });
    let _ = register_with(&payload.to_string(), moves.env());
    assert_eq!(
        moves.reached(moves.main.root()),
        ["s1"],
        "a subagent moved its parent"
    );
}

/// A `cd` that is undone reports the launch folder, and the folder it left
/// only as `new_cwd`.
#[test]
fn reset_cd_stays() {
    let moves = Moves::new("declare-reset");
    let main = moves.main.root();
    moves.register("SessionStart", "s1", main);
    let payload = json!({
        "session_id": "s1",
        "hook_event_name": "CwdChanged",
        "cwd": main,
        "old_cwd": main,
        "new_cwd": moves.linked,
    });
    let _ = register_with(&payload.to_string(), moves.env());
    assert_eq!(moves.reached(main), ["s1"]);
    assert!(moves.reached(&moves.linked).is_empty());
}

/// After a `/clear` the hooks report a new id and the running server holds the
/// old one: the socket they share says which session it is.
#[test]
fn cleared_session_found() {
    let moves = Moves::new("declare-clear");
    moves.pin(&moves.linked, "l1");
    moves.register("SessionStart", "s1", moves.main.root());
    let mut server = moves.server(Some("s1"));
    moves.register("SessionEnd", "s1", moves.main.root());
    moves.register("SessionStart", "s2", moves.main.root());
    let said = call(&mut server, "worktree", json!({ "path": moves.linked }));
    assert_eq!(said["structuredContent"]["posted"], true, "{said}");
    assert_eq!(moves.reached(&moves.linked), ["s2"]);
    assert!(moves.reached(moves.main.root()).is_empty());
    assert_eq!(ids(&mut server), ["l1"]);
}

/// A server started outside any repository serves the worktree it is told.
#[test]
fn declared_from_outside() {
    let moves = Moves::new("declare-outside");
    moves.pin(&moves.linked, "l1");
    let outside = TempDir::new("declare-outside-start");
    let mut server = Server::open(Some(outside.path()), env_at(moves.root.path()));
    assert!(server.refusal().is_some());
    let said = call(&mut server, "worktree", json!({ "path": moves.linked }));
    assert_eq!(said["isError"], false, "{said}");
    assert_eq!(ids(&mut server), ["l1"]);
}

/// A session launched in no repository follows its directory from one
/// repository to another.
#[test]
fn outside_launch_follows() {
    let moves = Moves::new("outside-launch");
    let launch = TempDir::new("outside-launch-folder");
    let env = moves.env_from(launch.path());
    for (event, cwd) in [
        ("SessionStart", launch.path()),
        ("CwdChanged", moves.main.root()),
        ("CwdChanged", moves.other.root()),
    ] {
        let _ = register_with(&Moves::payload(event, "s1", cwd, None), &env);
    }
    assert_eq!(
        moves.reached(moves.other.root()),
        ["s1"],
        "it stayed behind"
    );
    assert!(moves.reached(moves.main.root()).is_empty());
}

/// A note listed before a move is still resolved in the worktree it was pinned
/// in, whether the session moved or its agent named another.
#[test]
fn moved_note_resolved() {
    let moves = Moves::new("moved-note");
    moves.pin(moves.main.root(), "m1");
    moves.pin(moves.main.root(), "m2");
    moves.register("SessionStart", "s1", moves.main.root());
    let mut server = moves.server(Some("s1"));
    assert_eq!(ids(&mut server), ["m1", "m2"]);
    let _ = call(&mut server, "worktree", json!({ "path": moves.linked }));
    let said = call(
        &mut server,
        "resolve",
        json!({ "id": "m1", "note": "done" }),
    );
    assert_eq!(said["structuredContent"]["found"], true, "{said}");
    let said = call(&mut server, "reply", json!({ "id": "m2", "text": "soon" }));
    assert_eq!(said["structuredContent"]["found"], true, "{said}");
    let kept = Store::open(&state_of(moves.root.path()), moves.main.root())
        .expect("store")
        .get("m1")
        .expect("read")
        .expect("the note");
    assert_eq!(kept.reply.as_deref(), Some("done"));
    assert!(
        ids(&mut server).is_empty(),
        "it was copied to the new worktree"
    );
}

/// A session that never registered leaves the worktree its agent named when it
/// goes to another.
#[test]
fn unregistered_declaration_ends() {
    let moves = Moves::new("unregistered-ends");
    let second = moves.second();
    moves.pin(&second, "n1");
    let mut server = moves.server(Some("s1"));
    let _ = call(&mut server, "worktree", json!({ "path": moves.linked }));
    assert!(ids(&mut server).is_empty());
    assert!(
        moves.prompt("s1", &second).is_some(),
        "the prompt still reads the named worktree"
    );
    assert_eq!(ids(&mut server), ["n1"]);
}

/// After a `/clear`, an old id resumed in another terminal is not this
/// server's session.
#[test]
fn resumed_elsewhere_untouched() {
    let moves = Moves::new("resumed-elsewhere");
    let second = moves.second();
    let mut server = moves.server(Some("s1"));
    moves.register("SessionStart", "s2", moves.main.root());
    let theirs = |key: &str| match key {
        SOCKET_VAR => Some("theirs.sock".to_owned()),
        _ => moves.env()(key),
    };
    let _ = register_with(&Moves::payload("SessionStart", "s1", &second, None), theirs);
    let _ = call(&mut server, "worktree", json!({ "path": moves.linked }));
    assert_eq!(moves.reached(&moves.linked), ["s2"]);
    assert_eq!(
        moves.reached(&second),
        ["s1"],
        "it moved another terminal's"
    );
}

/// A session launched in no repository takes no note store with it into
/// another repository.
#[test]
fn other_repository_note_kept() {
    let moves = Moves::new("other-repository-note");
    let launch = TempDir::new("other-repository-launch");
    let env = moves.env_from(launch.path());
    let hook = |event: &str, cwd: &Path| {
        let _ = register_with(&Moves::payload(event, "s1", cwd, None), &env);
    };
    moves.pin(moves.main.root(), "m1");
    hook("SessionStart", moves.main.root());
    let mut server = Server::open(Some(launch.path()), |key: &str| match key {
        SESSION_VAR => Some("s1".to_owned()),
        _ => env(key),
    });
    assert_eq!(ids(&mut server), ["m1"]);
    hook("CwdChanged", moves.other.root());
    let said = call(
        &mut server,
        "resolve",
        json!({ "id": "m1", "note": "done" }),
    );
    assert_eq!(said["structuredContent"]["found"], false, "{said}");
}

/// A session whose launch worktree was removed stays in its repository.
#[test]
fn removed_launch_stays() {
    let moves = Moves::new("removed-launch");
    let second = moves.second();
    let env = moves.env_from(&second);
    let hook = |event: &str, cwd: &Path| {
        let _ = register_with(&Moves::payload(event, "s1", cwd, None), &env);
    };
    hook("SessionStart", &second);
    hook("CwdChanged", moves.main.root());
    fs::remove_dir_all(&second).expect("remove it");
    hook("CwdChanged", moves.other.root());
    assert_eq!(moves.reached(moves.main.root()), ["s1"]);
    assert!(moves.reached(moves.other.root()).is_empty());
}

/// A session resumed in another terminal is not moved by the server it left,
/// which serves what its own agent names.
#[test]
fn taken_session_untouched() {
    let moves = Moves::new("taken-session");
    let second = moves.second();
    moves.pin(&moves.linked, "l1");
    moves.register("SessionStart", "s1", moves.main.root());
    let mut server = moves.server(Some("s1"));
    let theirs = |key: &str| match key {
        SOCKET_VAR => Some("theirs.sock".to_owned()),
        _ => moves.env()(key),
    };
    let _ = register_with(&Moves::payload("SessionStart", "s1", &second, None), theirs);
    let said = call(&mut server, "worktree", json!({ "path": moves.linked }));
    assert_eq!(said["structuredContent"]["posted"], false, "{said}");
    assert_eq!(
        moves.reached(&second),
        ["s1"],
        "it moved another terminal's"
    );
    assert_eq!(ids(&mut server), ["l1"]);
}

/// An old id swept from the registry does not take the server back from the
/// session a `/clear` started.
#[test]
fn swept_session_passed_over() {
    let moves = Moves::new("swept-session");
    moves.register("SessionStart", "s1", &moves.linked);
    Registry::open(&state_of(moves.root.path()), &moves.linked)
        .expect("registry")
        .remove("s1")
        .expect("sweep");
    let mut server = moves.server(Some("s1"));
    moves.register("SessionStart", "s2", moves.main.root());
    moves.pin(moves.main.root(), "m1");
    assert_eq!(ids(&mut server), ["m1"]);
}

/// A server for `s1` in the main checkout, and that checkout's store.
fn held_rig(name: &str) -> (Moves, Store, Server) {
    let moves = Moves::new(name);
    moves.register("SessionStart", "s1", moves.main.root());
    moves.hook("SessionStart", "s2", "other.sock", json!({}));
    let store = Store::open(&state_of(moves.root.path()), moves.main.root()).expect("store");
    let server = moves.server(Some("s1"));
    (moves, store, server)
}

fn give(store: &Store, id: &str, session: &str) {
    store.hold(&note(id, 1, "one", "look here")).expect("hold");
    let agent = vigia_core::Holder {
        session: session.to_owned(),
        name: format!("agent {session}"),
    };
    store.send(id, Some(&agent)).expect("send");
}

#[test]
fn notes_lists_own() {
    let (moves, store, mut server) = held_rig("server-own");
    store
        .hold(&note("held", 1, "one", "not yet"))
        .expect("hold");
    moves.pin(moves.main.root(), "anyone");
    give(&store, "mine", "s1");
    give(&store, "theirs", "s2");

    assert_eq!(ids(&mut server), ["anyone", "mine"]);
    let theirs = store.get("theirs").expect("get").expect("a note");
    assert_eq!(
        theirs.status,
        Status::Open,
        "one agent's listing marked another's note seen"
    );
    let all = document(&mut server, true).to_string();
    assert!(!all.contains("theirs") && !all.contains("held"), "{all}");
    let read = result(
        &mut server,
        "resources/read",
        json!({ "uri": RESOURCE_URI }),
    )
    .to_string();
    assert!(!read.contains("theirs") && !read.contains("held"), "{read}");

    let mut unnamed = moves.server(None);
    assert_eq!(ids(&mut unnamed), ["anyone"], "a client with no session");
}

#[test]
fn moved_note_refused() {
    let (_moves, store, mut server) = held_rig("server-moved");
    give(&store, "n1", "s1");
    assert_eq!(ids(&mut server), ["n1"]);
    give(&store, "n1", "s2");
    for (tool, args) in [
        ("reply", json!({ "id": "n1", "text": "done" })),
        ("resolve", json!({ "id": "n1", "note": "done" })),
    ] {
        let said = call(&mut server, tool, args);
        assert!(
            text_of(&said).contains("is with agent s2 now"),
            "{tool}: {said}"
        );
        assert_eq!(said["isError"], false, "{tool}: {said}");
    }
    let kept = store.get("n1").expect("get").expect("a note");
    assert_eq!((kept.status, kept.reply), (Status::Open, None));

    give(&store, "n1", "s1");
    let said = call(
        &mut server,
        "resolve",
        json!({ "id": "n1", "note": "done" }),
    );
    assert!(text_of(&said).contains("resolved n1"), "{said}");
}

#[test]
fn taken_back_not_found() {
    let (_moves, store, mut server) = held_rig("server-back");
    give(&store, "n1", "s1");
    store.hold(&note("n1", 1, "one", "wait")).expect("hold");
    let said = call(
        &mut server,
        "resolve",
        json!({ "id": "n1", "note": "done" }),
    );
    assert!(text_of(&said).contains("no such note"), "{said}");
    assert!(store.held("n1").expect("held").is_some());
}

#[test]
fn prompt_counts_own() {
    let (moves, store, _server) = held_rig("pending-own");
    store
        .hold(&note("held", 1, "one", "not yet"))
        .expect("hold");
    give(&store, "theirs", "s2");
    assert_eq!(
        moves.prompt("s1", moves.main.root()),
        None,
        "a prompt tells an agent of a note that is not its own"
    );
    let said = moves.prompt("s2", moves.main.root());
    assert!(said.is_some_and(|said| said.starts_with("1 open note")));
}

#[test]
fn prompt_time_follows() {
    let moves = Moves::new("prompt-time");
    let prompted = |workdir: &Path| {
        Registry::open(&state_of(moves.root.path()), workdir)
            .expect("registry")
            .prompted("s1")
    };
    moves.register("SessionStart", "s1", moves.main.root());
    assert_eq!(prompted(moves.main.root()), None, "a start is no prompt");
    let before = std::time::SystemTime::now() - std::time::Duration::from_millis(5);
    let _ = moves.prompt("s1", moves.main.root());
    let at = prompted(moves.main.root()).expect("the prompt was not recorded");
    assert!(at >= before, "an old time: {at:?}");

    let at = at - std::time::Duration::from_secs(60);
    let after = |prompt: &str| {
        Registry::open(&state_of(moves.root.path()), moves.main.root())
            .expect("registry")
            .put_prompt("s1", at)
            .expect("an older prompt");
        let payload = json!({
            "session_id": "s1",
            "hook_event_name": "UserPromptSubmit",
            "cwd": moves.main.root(),
            "prompt": prompt,
        });
        drop(pending_with(&payload.to_string(), moves.env()));
        prompted(moves.main.root()).expect("a time")
    };
    for typed in [
        "fix the test",
        "/loop 1m check the build",
        "I saw <task-notification> in a log",
        "why does it say vigia note on a.txt?",
        "what is a <cross-session-message from=\"a\">?",
    ] {
        assert!(after(typed) > at, "typed, and not counted: {typed}");
    }
    // As Claude Code 2.1.347 gives them to the hook.
    for sent in [
        &*vigia::post::content(&note("n1", 1, "one", "look here"), &[]),
        "<cross-session-message from=\"uds:/tmp/a.sock\" from-name=\"b\">\nhi\n</cross-session-message>",
        "<task-notification>\n<task-id>b3f</task-id>\n</task-notification>",
        "[Cross-session idle notice] \"b\", which you asked to be notified about, is idle now",
    ] {
        assert_eq!(after(sent), at, "nobody typed this: {sent}");
    }

    // A move with no prompt: the time goes along.
    moves.register("CwdChanged", "s1", &moves.linked);
    assert_eq!(prompted(&moves.linked), Some(at), "a move lost the time");
    assert_eq!(prompted(moves.main.root()), None, "it stayed behind");

    moves.register("SessionEnd", "s1", &moves.linked);
    assert_eq!(prompted(&moves.linked), None, "it outlived the session");
    let _ = moves.prompt("s9", &moves.linked);
    let registry = Registry::open(&state_of(moves.root.path()), &moves.linked).expect("registry");
    assert_eq!(
        registry.prompted("s9").is_some(),
        registry.get("s9").is_some(),
        "a time was left for a session that is not registered"
    );
}

/// `s1` working in the main checkout, and a note for it in another repository,
/// sent as the pane there sends one.
fn away_rig(name: &str) -> (Moves, Store, Server) {
    let (moves, _, server) = held_rig(name);
    moves.other.write("a.txt", "a\nb\n");
    let there = Store::open(&state_of(moves.root.path()), moves.other.root()).expect("store");
    send_away(&there, "far", "s1");
    (moves, there, server)
}

fn send_away(there: &Store, id: &str, session: &str) {
    let mut far = note(id, 2, "b", "look there");
    far.path = "a.txt".to_owned();
    there.hold(&far).expect("hold");
    let agent = vigia_core::Holder {
        session: session.to_owned(),
        name: format!("agent {session}"),
    };
    there.send(id, Some(&agent)).expect("send");
}

/// The session goes on from a worktree the agent never called the server in.
#[test]
fn unserved_note_resolved() {
    let moves = Moves::new("unserved-note");
    let second = moves.second();
    moves.register("SessionStart", "s1", moves.main.root());
    let mut server = moves.server(Some("s1"));
    moves.register("CwdChanged", "s1", &moves.linked);
    let there = Store::open(&state_of(moves.root.path()), &moves.linked).expect("store");
    for id in ["n1", "n2"] {
        send_away(&there, id, "s1");
    }
    moves.register("CwdChanged", "s1", &second);
    for (tool, args) in [
        ("resolve", json!({ "id": "n1", "note": "done" })),
        ("reply", json!({ "id": "n2", "text": "soon" })),
    ] {
        let said = call(&mut server, tool, args);
        assert_eq!(said["structuredContent"]["found"], true, "{tool}: {said}");
    }
}

#[test]
fn away_note_answered() {
    let (moves, there, mut server) = away_rig("away-answered");
    for (id, holder) in [("theirs", "s2"), ("far2", "s1")] {
        send_away(&there, id, holder);
    }
    // In a worktree that is not the agent's, a note for anybody is not its own.
    moves.pin(moves.other.root(), "anyone");

    let document = document(&mut server, false);
    assert_eq!(document["notes"], json!([]), "{document}");
    let found = &document["elsewhere"]["worktrees"];
    assert_eq!(found.as_array().map(Vec::len), Some(1), "{document}");
    let real = fs::canonicalize(moves.other.root()).expect("canonical");
    assert!(Path::new(found[0]["worktree"].as_str().expect("a path")).is_absolute());
    assert_eq!(
        fs::canonicalize(found[0]["worktree"].as_str().expect("a path")).expect("there"),
        real
    );
    let far = note_named(&found[0], "far");
    assert_eq!(
        (&far["placement"], &far["status"]),
        (&json!("at"), &json!("seen"))
    );
    let said = document.to_string();
    assert!(
        !said.contains("theirs") && !said.contains("anyone"),
        "{said}"
    );
    assert_eq!(
        there.get("theirs").expect("get").expect("a note").status,
        Status::Open
    );

    let said = call(
        &mut server,
        "reply",
        json!({ "id": "far", "text": "cannot edit there" }),
    );
    assert_eq!(said["structuredContent"]["found"], true, "{said}");
    let kept = there.get("far").expect("get").expect("a note");
    assert_eq!(kept.reply.as_deref(), Some("cannot edit there"));
    assert_eq!(kept.status, Status::Seen, "a reply closed the note");
    let said = call(
        &mut server,
        "resolve",
        json!({ "id": "far2", "note": "done" }),
    );
    assert_eq!(said["structuredContent"]["status"], "resolved", "{said}");
    for id in ["theirs", "anyone"] {
        let said = call(&mut server, "resolve", json!({ "id": id, "note": "done" }));
        assert_eq!(said["structuredContent"]["found"], false, "{id}: {said}");
        let kept = there.get(id).expect("get").expect("a note");
        assert_eq!(kept.status, Status::Open, "{id}");
    }
}

#[test]
fn away_note_moved_on() {
    let (_moves, there, mut server) = away_rig("away-moved-on");
    send_away(&there, "far", "s2");
    assert!(document(&mut server, false)["elsewhere"].is_null());
    let said = call(
        &mut server,
        "resolve",
        json!({ "id": "far", "note": "done" }),
    );
    assert!(text_of(&said).contains("is with agent s2 now"), "{said}");
}

#[test]
fn away_worktree_gone() {
    let (moves, there, mut server) = away_rig("away-gone");
    fs::remove_dir_all(moves.other.root()).expect("remove the worktree");
    let document = document(&mut server, false);
    let found = &document["elsewhere"]["worktrees"][0];
    let far = note_named(found, "far");
    assert_eq!(
        (&far["text"], &far["body"]),
        (&json!("b"), &json!("look there"))
    );
    assert!(found["warnings"][0].is_string(), "{found}");
    let said = call(
        &mut server,
        "reply",
        json!({ "id": "far", "text": "it is gone" }),
    );
    assert_eq!(said["structuredContent"]["found"], true, "{said}");
    assert!(
        there
            .get("far")
            .expect("get")
            .expect("a note")
            .reply
            .is_some()
    );
}

#[test]
fn away_note_at_prompt() {
    let (moves, there, _server) = away_rig("away-prompt");
    let line = moves.prompt("s1", moves.main.root()).expect("a line");
    let path = fs::canonicalize(moves.other.root()).expect("canonical");
    assert!(line.contains("1 open note in vigia"), "{line}");
    assert!(line.contains(&shown(&path)), "{line}");
    assert_eq!(
        moves.prompt("s2", moves.main.root()),
        None,
        "another agent's"
    );
    there.remove("far").expect("remove");
    assert_eq!(moves.prompt("s1", moves.main.root()), None);
}

#[test]
fn away_note_announced() {
    let moves = Moves::new("away-announced");
    moves.register("SessionStart", "s1", moves.main.root());
    let mut client = Client::spawn_for(
        Path::new(env!("CARGO_BIN_EXE_vigia")),
        Some(moves.main.root()),
        moves.root.path(),
        None,
        Some("s1"),
    );
    client.request(1, "initialize", init_params("2025-06-18"));
    assert_eq!(client.request(2, "ping", json!({}))["result"], json!({}));
    let there = Store::open(&state_of(moves.root.path()), moves.other.root()).expect("store");
    send_away(&there, "far", "s1");
    assert_eq!(
        client.notification()["method"],
        "notifications/resources/list_changed"
    );
    let read = client.request(3, "resources/read", json!({ "uri": RESOURCE_URI }));
    assert!(read.to_string().contains("look there"), "{read}");
    let (status, stderr, _) = client.finish();
    assert!(status.success(), "{status}: {stderr}");
}

#[test]
fn server_offers_itself() {
    let moves = Moves::new("server-offers");
    let servers = Servers::open(&state_of(moves.root.path()));
    let env = moves.env();
    let named = |session: Option<&'static str>| {
        Server::open(Some(moves.main.root()), |key: &str| match key {
            SESSION_VAR => session.map(str::to_owned),
            SOCKET_VAR if session.is_none() => None,
            _ => env(key),
        })
    };
    assert!(named(None).offer().is_none(), "a client with no session");
    let offered = named(Some("s1")).offer();
    assert!(servers.answers("inbox.sock"));
    drop(offered);
    assert!(!servers.answers("inbox.sock"), "a server that has ended");
}

/// A note sent to an agent that then moves to another worktree is still its
/// own, whether its server kept running or was started again.
#[test]
fn own_note_follows_move() {
    for restarted in [false, true] {
        let (moves, store, mut server) = held_rig("own-follows");
        for id in ["read", "done", "taken", "given"] {
            give(&store, id, "s1");
        }
        let line = moves.prompt("s1", moves.main.root()).expect("a line");
        assert_eq!(
            line.matches("4 open notes").count(),
            1,
            "told twice: {line}"
        );
        let line = moves.prompt("s1", &moves.linked).expect("a line");
        let main = fs::canonicalize(moves.main.root()).expect("canonical");
        assert!(line.contains("4 open notes in vigia"), "{line}");
        assert!(line.contains(&shown(&main)), "{line}");
        if restarted {
            server = moves.server(Some("s1"));
        }
        let away = |server: &mut Server| -> Vec<String> {
            let found = document(server, false)["elsewhere"]["worktrees"].clone();
            let notes = found[0]["notes"].as_array().cloned().unwrap_or_default();
            let id = |note: &Value| note["id"].as_str().expect("an id").to_owned();
            notes.iter().map(id).collect()
        };
        assert_eq!(away(&mut server), ["done", "given", "read", "taken"]);
        let said = call(
            &mut server,
            "reply",
            json!({ "id": "read", "text": "looking" }),
        );
        assert_eq!(said["structuredContent"]["found"], true, "{said}");
        let said = call(
            &mut server,
            "resolve",
            json!({ "id": "done", "note": "did it" }),
        );
        assert_eq!(said["structuredContent"]["status"], "resolved", "{said}");
        store.remove("taken").expect("withdraw");
        give(&store, "given", "s2");
        assert_eq!(away(&mut server), ["read"], "restarted: {restarted}");
        let kept = store.get("read").expect("get").expect("a note");
        assert_eq!(kept.reply.as_deref(), Some("looking"));
    }
}

/// A session that ends leaves no record behind, but for a note that still waits
/// for it: it can be resumed under the same id.
#[test]
fn ended_session_forgotten() {
    let (moves, there, _server) = away_rig("ended-forgotten");
    let sent = SentFrom::open(&state_of(moves.root.path()), "s1").expect("an id");
    moves.register("SessionEnd", "s1", moves.main.root());
    assert_eq!(sent.stores().expect("read").len(), 1, "a note still waits");
    there.remove("far").expect("remove");
    moves.register("SessionStart", "s1", moves.main.root());
    moves.register("SessionEnd", "s1", moves.main.root());
    assert!(!sent.dir().exists(), "a record outlived its session");
}

/// With no worktree of its own to serve, an agent still has the notes sent to it
/// from others.
#[test]
fn away_with_no_site() {
    let (moves, there, _server) = away_rig("away-no-site");
    let nowhere = TempDir::new("away-no-site-cwd");
    Whereabouts::open(&state_of(moves.root.path()))
        .clear("s1")
        .expect("clear");
    let env = moves.env();
    let mut server = Server::open(Some(nowhere.path()), |key: &str| match key {
        SESSION_VAR => Some("s1".to_owned()),
        SOCKET_VAR => None,
        _ => env(key),
    });
    assert!(server.refusal().is_some());
    let document = document(&mut server, false);
    let found = &document["elsewhere"]["worktrees"][0];
    assert_eq!(note_named(found, "far")["body"], "look there");
    assert!(document["warnings"][0].is_string(), "{document}");
    let said = call(
        &mut server,
        "resolve",
        json!({ "id": "far", "note": "done" }),
    );
    assert_eq!(said["structuredContent"]["status"], "resolved", "{said}");
    there.remove("far").expect("remove");
    assert_eq!(call(&mut server, "notes", json!({}))["isError"], true);
}

/// The first server on a machine starts before any session is placed, and still
/// hears of a note from elsewhere.
#[test]
fn bell_armed_late() {
    let moves = Moves::new("bell-late");
    let mut client = Client::spawn_for(
        Path::new(env!("CARGO_BIN_EXE_vigia")),
        Some(moves.main.root()),
        moves.root.path(),
        None,
        Some("s1"),
    );
    client.request(1, "initialize", init_params("2025-06-18"));
    assert_eq!(client.request(2, "ping", json!({}))["result"], json!({}));
    moves.register("SessionStart", "s1", moves.main.root());
    assert_eq!(client.request(3, "ping", json!({}))["result"], json!({}));
    assert_eq!(client.request(4, "ping", json!({}))["result"], json!({}));
    // What the registering itself announced.
    thread::sleep(Duration::from_millis(500));
    while client.lines.try_recv().is_ok() {}
    client.notifications.clear();

    let there = Store::open(&state_of(moves.root.path()), moves.other.root()).expect("store");
    send_away(&there, "far", "s1");
    assert_eq!(
        client.notification()["method"],
        "notifications/resources/list_changed"
    );
    let (status, stderr, _) = client.finish();
    assert!(status.success(), "{status}: {stderr}");
}

/// With its own diff unreadable, an agent still has the notes sent to it from
/// elsewhere, which the call marks seen.
#[test]
fn away_with_broken_site() {
    let (moves, there, mut server) = away_rig("away-broken");
    fs::write(moves.main.root().join(".git/index"), "not an index").expect("break it");
    let document = document(&mut server, false);
    let found = &document["elsewhere"]["worktrees"][0];
    assert_eq!(note_named(found, "far")["body"], "look there");
    assert!(document["warnings"][0].is_string(), "{document}");
    assert_eq!(
        there.get("far").expect("get").expect("a note").status,
        Status::Seen
    );
}

/// A server whose record was swept while it ran records itself again.
#[test]
fn swept_server_returns() {
    let moves = Moves::new("server-returns");
    moves.register("SessionStart", "s1", moves.main.root());
    let root = state_of(moves.root.path());
    let servers = Servers::open(&root);
    let mut client = Client::spawn_on(&moves, "s1", "inbox.sock");
    client.request(1, "initialize", init_params("2025-06-18"));
    assert!(servers.answers("inbox.sock"));
    let registry = Registry::open(&root, moves.main.root()).expect("registry");
    let gone = registry.get("s1").expect("registered");
    registry.prune(&gone).expect("prune");
    assert!(!servers.answers("inbox.sock"), "a swept session's");
    client.request(2, "ping", json!({}));
    assert!(servers.answers("inbox.sock"));

    // The next prompt brings it back too, with nothing asked of the server.
    registry.put(&gone).expect("put");
    registry.prune(&gone).expect("prune");
    assert!(!servers.answers("inbox.sock"), "swept again");
    // With the socket variables, which the prompt hook has as observed.
    let prompt = Moves::payload("UserPromptSubmit", "s1", moves.main.root(), None);
    let _ = pending_with(&prompt, moves.env());
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !servers.answers("inbox.sock") && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(servers.answers("inbox.sock"), "a prompt left it unrecorded");
    assert!(registry.get("s1").is_some(), "not registered again");
    let (status, stderr, _) = client.finish();
    assert!(status.success(), "{status}: {stderr}");
    assert!(!servers.answers("inbox.sock"), "it ended");
}

fn with(store: &Store, id: &str) -> String {
    let holder = store.holder(id).expect("holder").expect("an agent");
    holder.session
}

#[test]
fn clear_keeps_notes() {
    let (moves, store, mut server) = held_rig("clear-keeps");
    let there = Store::open(&state_of(moves.root.path()), &moves.linked).expect("store");
    give(&store, "n1", "s1");
    give(&store, "theirs", "s2");
    give(&there, "far", "s1");
    let args = json!({ "id": "n1", "text": "looking" });
    let _ = call(&mut server, "reply", args);

    moves.clear("s1", "s3");
    assert_eq!(with(&store, "n1"), "s3");
    assert_eq!(with(&there, "far"), "s3", "one in another worktree");
    assert_eq!(with(&store, "theirs"), "s2", "another agent's note");
    let kept = store.get("n1").expect("get").expect("a note");
    assert_eq!(kept.reply.as_deref(), Some("looking"), "the answer went");
    assert_eq!(kept.status, Status::Seen);
    assert_eq!(ids(&mut server), ["n1"], "the running server lost it");
    let mut fresh = moves.server(Some("s3"));
    let far = document(&mut fresh, false)["elsewhere"]["worktrees"][0]["notes"][0].clone();
    assert_eq!(far["id"], "far", "a new server does not find it");
    let said = call(&mut server, "resolve", json!({ "id": "n1", "note": "ok" }));
    assert_eq!(said["structuredContent"]["status"], "resolved", "{said}");

    moves.clear("s3", "s4");
    assert_eq!(with(&there, "far"), "s4", "a second clear");
}

#[test]
fn resume_takes_nothing() {
    // `/resume` inside a session keeps the socket and changes the conversation.
    let (moves, store, _) = held_rig("resume-takes");
    give(&store, "n1", "s1");
    moves.hook(
        "SessionEnd",
        "s1",
        "inbox.sock",
        json!({"reason": "resume"}),
    );
    moves.hook(
        "SessionStart",
        "s3",
        "inbox.sock",
        json!({"source": "resume"}),
    );
    moves.hook("UserPromptSubmit", "s3", "inbox.sock", json!({}));
    assert_eq!(with(&store, "n1"), "s1");

    // The same with the end never reported.
    give(&store, "n2", "s3");
    let resumed = json!({"source": "resume"});
    moves.hook("SessionStart", "s5", "inbox.sock", resumed);
    assert_eq!(with(&store, "n2"), "s3");

    // A fork is another agent on a socket of its own.
    moves.hook("SessionStart", "s4", "fork.sock", json!({"source": "fork"}));
    assert_eq!(with(&store, "n1"), "s1");

    // Back in the conversation it was sent to.
    moves.hook(
        "SessionEnd",
        "s3",
        "inbox.sock",
        json!({"reason": "resume"}),
    );
    moves.hook(
        "SessionStart",
        "s1",
        "inbox.sock",
        json!({"source": "resume"}),
    );
    assert_eq!(ids(&mut moves.server(Some("s1"))), ["n1"]);
}

#[test]
fn clear_missing_hooks() {
    // The end was never reported: the old session is still registered.
    let (moves, store, mut server) = held_rig("clear-no-end");
    give(&store, "n1", "s1");
    moves.hook(
        "SessionStart",
        "s3",
        "inbox.sock",
        json!({"source": "clear"}),
    );
    assert_eq!(with(&store, "n1"), "s3");
    assert_eq!(ids(&mut server), ["n1"], "the server is the old session");
    assert!(
        !moves.reached(moves.main.root()).contains(&"s1".to_owned()),
        "the old session can still be sent notes"
    );

    // The start was never reported: the next prompt does it.
    moves.hook("SessionEnd", "s3", "inbox.sock", json!({"reason": "clear"}));
    assert_eq!(with(&store, "n1"), "s3");
    moves.hook("UserPromptSubmit", "s4", "inbox.sock", json!({}));
    assert_eq!(with(&store, "n1"), "s4");
}

#[test]
fn clear_twice_unseen() {
    // Two clears, and the start between them never reported.
    let (moves, store, _) = held_rig("clear-twice");
    give(&store, "n1", "s1");
    moves.hook("SessionEnd", "s1", "inbox.sock", json!({"reason": "clear"}));
    moves.clear("s3", "s4");
    assert_eq!(with(&store, "n1"), "s4");
}

#[test]
fn swept_session_served() {
    // A sweep took the live session's registration after a `/clear`.
    let (moves, store, mut server) = held_rig("swept-served");
    moves.clear("s1", "s3");
    give(&store, "n1", "s3");
    let registry = Registry::open(&state_of(moves.root.path()), moves.main.root());
    registry.expect("registry").remove("s3").expect("remove");
    assert_eq!(ids(&mut server), ["n1"], "the server is the old session");
}

#[test]
fn socket_names_session() {
    // The client gives its server the socket and no session.
    let (moves, store, _) = held_rig("socket-only");
    give(&store, "n1", "s1");
    let mut server = Server::open(Some(moves.main.root()), moves.env());
    assert_eq!(ids(&mut server), ["n1"]);
}

#[test]
fn lost_note_not_moved() {
    // No claim that the reader moved a note nobody moved.
    let (moves, store, mut server) = held_rig("lost-note");
    give(&store, "n1", "s9");
    let args = json!({ "id": "n1", "note": "ok" });
    let said = text_of(&call(&mut server, "resolve", args.clone()));
    assert!(said.contains("a session vigia no longer finds"), "{said}");
    assert!(!said.contains("stop"), "{said}");
    give(&store, "n1", "s2");
    let said = text_of(&call(&mut server, "resolve", args));
    assert!(said.contains("is with agent s2 now"), "{said}");
    drop(moves);
}

#[test]
fn clear_hooks_reversed() {
    // The new session's start runs before the old one's end.
    let (moves, store, mut server) = held_rig("clear-reversed");
    give(&store, "n1", "s1");
    let cleared = json!({"reason": "clear"});
    let started = json!({"source": "clear"});
    moves.hook("SessionStart", "s3", "inbox.sock", started.clone());
    moves.hook("SessionEnd", "s1", "inbox.sock", cleared.clone());
    assert_eq!(with(&store, "n1"), "s3");
    assert_eq!(ids(&mut server), ["n1"]);
    assert!(moves.reached(moves.main.root()).contains(&"s3".to_owned()));

    moves.hook("SessionStart", "s4", "inbox.sock", started);
    moves.hook("SessionEnd", "s3", "inbox.sock", cleared);
    assert_eq!(with(&store, "n1"), "s4", "a second clear");
    let compacted = json!({"source": "compact"});
    moves.hook("SessionStart", "s4", "inbox.sock", compacted);
    assert_eq!(with(&store, "n1"), "s4", "a compaction");
}

#[test]
fn clear_hooks_at_once() {
    clears_at_once("clear-at-once", false);
}

#[test]
fn old_mark_does_not_hide_clear() {
    // An end that finished last left the mark of a clear that is already known.
    clears_at_once("clear-old-mark", true);
}

/// Both hooks in two processes' place, many times over.
fn clears_at_once(name: &str, old_mark: bool) {
    let (moves, store, _) = held_rig(name);
    give(&store, "n1", "s1");
    let mut from = "s1".to_owned();
    for round in 0..40 {
        let to = format!("c{round}");
        if old_mark {
            let lineage = Lineage::open(&state_of(moves.root.path()));
            lineage.put_cleared("inbox.sock", "s0").expect("mark");
        }
        thread::scope(|scope| {
            scope.spawn(|| {
                moves.hook(
                    "SessionEnd",
                    &from,
                    "inbox.sock",
                    json!({"reason": "clear"}),
                );
            });
            scope.spawn(|| {
                moves.hook(
                    "SessionStart",
                    &to,
                    "inbox.sock",
                    json!({"source": "clear"}),
                );
            });
        });
        assert_eq!(with(&store, "n1"), to, "round {round}");
        from = to;
    }
}

#[test]
fn hooks_take_turns() {
    // One hook is at work, so the other leaves every file alone until it is done.
    let (moves, store, _) = held_rig("clear-turns");
    give(&store, "n1", "s1");
    let root = state_of(moves.root.path());
    let lineage = Lineage::open(&root);
    let turn = lineage.turn(true, Duration::from_secs(5)).expect("a turn");
    thread::scope(|scope| {
        let hooks = scope.spawn(|| moves.clear("s1", "s3"));
        thread::sleep(Duration::from_millis(300));
        assert!(!hooks.is_finished(), "it did not wait");
        assert_eq!(lineage.cleared("inbox.sock"), None);
        assert!(Registry::of_session(&root, "s1").is_some(), "unregistered");
        drop(turn);
    });
    assert_eq!(with(&store, "n1"), "s3");
}

#[test]
fn old_prompt_leaves_clear() {
    // Hooks that waited while two clears ended their session and the next.
    let (moves, store, _) = held_rig("clear-overtakes");
    give(&store, "n1", "s1");
    let root = state_of(moves.root.path());
    let lineage = Lineage::open(&root);
    let turn = lineage.turn(true, Duration::from_secs(5)).expect("a turn");
    thread::scope(|scope| {
        let cwd = moves.main.root().to_str().expect("a path");
        for event in ["UserPromptSubmit", "CwdChanged", "SessionStart"] {
            let cwd = json!({ "cwd": cwd });
            scope.spawn(|| moves.hook(event, "s1", "inbox.sock", cwd));
        }
        thread::sleep(Duration::from_millis(100));
        let mut next = Registry::of_session(&root, "s1").and_then(|it| it.get("s1"));
        let next = next.as_mut().expect("registered");
        next.session = "s3".to_owned();
        let registry = Registry::open(&root, moves.main.root()).expect("registry");
        registry.put(next).expect("register");
        let cwd = moves.main.root().to_string_lossy();
        let places = Whereabouts::open(&root);
        places.set("s3", moves.main.root(), &cwd).expect("place");
        lineage.put("s1", "s2").expect("link");
        lineage.put("s2", "s3").expect("link");
        let registry = Registry::of_session(&root, "s1").expect("placed");
        registry.remove("s1").expect("remove");
        Whereabouts::open(&root).clear("s1").expect("clear");
        drop(turn);
    });
    assert_eq!(with(&store, "n1"), "s3");
    assert!(
        Registry::of_session(&root, "s1").is_none(),
        "registered again"
    );
}

#[test]
fn resume_during_clear_registers() {
    // A second terminal resumes the conversation while the first one clears it.
    let (moves, store, _) = held_rig("clear-resumed");
    give(&store, "n1", "s1");
    let root = state_of(moves.root.path());
    let lineage = Lineage::open(&root);
    let turn = lineage.turn(true, Duration::from_secs(5)).expect("a turn");
    thread::scope(|scope| {
        let resumed = json!({"source": "resume"});
        scope.spawn(|| moves.hook("SessionStart", "s1", "second.sock", resumed));
        thread::sleep(Duration::from_millis(100));
        lineage.put("s1", "s3").expect("link");
        drop(turn);
    });
    let there = Registry::of_session(&root, "s1").and_then(|it| it.get("s1"));
    assert_eq!(there.expect("registered").socket, "second.sock");
    assert_eq!(with(&store, "n1"), "s1");
}

#[cfg(unix)]
#[test]
fn asking_holds_no_turn() {
    // The session is registered in a terminal that was killed, so its socket
    // refuses and is asked twice.
    let (moves, _, _) = held_rig("clear-asking");
    let dead = moves.root.path().join("dead.sock");
    drop(std::os::unix::net::UnixListener::bind(&dead).expect("bind"));
    let dead = dead.to_str().expect("a path").to_owned();
    moves.hook("SessionStart", "s7", &dead, json!({}));
    let dir = state_of(moves.root.path()).join("sessions/lineage");
    thread::scope(|scope| {
        let clear = json!({"reason": "clear"});
        let end = scope.spawn(|| moves.hook("SessionEnd", "s7", "inbox.sock", clear));
        thread::sleep(Duration::from_millis(100));
        let lock = fs::File::open(dir.join("turn.lock")).expect("the lock");
        assert!(lock.try_lock().is_ok(), "every other hook waits");
        assert!(!end.is_finished(), "it asked once");
    });
}

#[cfg(unix)]
#[test]
fn unreadable_for_a_moment() {
    // As Windows refuses a file while another process replaces it.
    use std::os::unix::fs::PermissionsExt as _;

    let (moves, store, _) = held_rig("clear-unreadable");
    give(&store, "n1", "s1");
    let root = state_of(moves.root.path());
    let lineage = Lineage::open(&root);
    lineage.put_cleared("inbox.sock", "s1").expect("mark");
    let mark = fs::read_dir(root.join("sessions/lineage")).expect("lineage");
    let mut files = mark.map(|entry| entry.expect("entry").path());
    let mark = files
        .find(|file| file.extension().is_some_and(|ext| ext == "cleared"))
        .expect("the mark");
    let mode = |mode| fs::set_permissions(&mark, fs::Permissions::from_mode(mode));
    mode(0o000).expect("refuse");
    thread::scope(|scope| {
        scope.spawn(|| {
            thread::sleep(Duration::from_millis(3));
            mode(0o600).expect("allow");
        });
        assert_eq!(lineage.cleared("inbox.sock").as_deref(), Some("s1"));
    });
}

#[test]
fn late_note_follows_clear() {
    // The pane had not heard of the clear when it sent the note.
    let (moves, store, mut server) = held_rig("late-note");
    let there = Store::open(&state_of(moves.root.path()), &moves.linked).expect("store");
    moves.clear("s1", "s3");
    give(&store, "n1", "s1");
    give(&there, "far", "s1");
    assert_eq!(ids(&mut server), ["n1"]);
    let found = document(&mut server, false)["elsewhere"]["worktrees"][0]["notes"][0].clone();
    assert_eq!(found["id"], "far");
}

#[test]
fn resume_takes_notes_back() {
    // `/clear`, then `/resume` of the conversation it ended, in one terminal.
    let (moves, store, mut server) = held_rig("clear-resume");
    give(&store, "n1", "s1");
    moves.clear("s1", "s3");
    give(&store, "n2", "s3");
    let resume = json!({"reason": "resume"});
    moves.hook("SessionEnd", "s3", "inbox.sock", resume);
    let resumed = json!({"source": "resume"});
    moves.hook("SessionStart", "s1", "inbox.sock", resumed);
    assert_eq!(with(&store, "n1"), "s1");
    assert_eq!(with(&store, "n2"), "s3", "another conversation's");
    assert_eq!(ids(&mut server), ["n1"]);

    // With its start never reported, its prompt says it runs.
    moves.clear("s1", "s4");
    moves.hook(
        "SessionEnd",
        "s4",
        "inbox.sock",
        json!({"reason": "resume"}),
    );
    assert_eq!(with(&store, "n1"), "s4");
    moves.hook("UserPromptSubmit", "s1", "inbox.sock", json!({}));
    assert_eq!(with(&store, "n1"), "s1");
}

#[cfg(unix)]
#[test]
fn clear_beside_twin() {
    // One conversation in two terminals, and a `/clear` in the first.
    let (moves, store, _) = held_rig("clear-twin");
    // Short, because a socket's address holds about a hundred bytes.
    let twin = PathBuf::from("/tmp").join(format!("vigia-{}-twin.sock", std::process::id()));
    let _ = fs::remove_file(&twin);
    let listening = std::os::unix::net::UnixListener::bind(&twin).expect("bind");
    let twin = twin.to_str().expect("a path");
    give(&store, "n1", "s1");
    let resumed = json!({"source": "resume"});
    moves.hook("SessionStart", "s1", twin, resumed);
    moves.clear("s1", "s3");
    assert_eq!(with(&store, "n1"), "s1", "taken from the one still running");
    let reached = moves.reached(moves.main.root());
    assert!(reached.contains(&"s1".to_owned()), "{reached:?}");
    moves.hook("UserPromptSubmit", "s3", "inbox.sock", json!({}));
    assert_eq!(with(&store, "n1"), "s1");

    // Resumed in the second terminal between the two hooks of a clear.
    give(&store, "n2", "s3");
    let cleared = json!({"reason": "clear"});
    moves.hook("SessionEnd", "s3", "inbox.sock", cleared);
    let resumed = json!({"source": "resume"});
    moves.hook("SessionStart", "s3", twin, resumed);
    let started = json!({"source": "clear"});
    moves.hook("SessionStart", "s4", "inbox.sock", started);
    assert_eq!(with(&store, "n2"), "s3");

    // The second terminal is killed after it took over the registration.
    let (moves, store, _) = held_rig("clear-twin-killed");
    give(&store, "n1", "s1");
    let resumed = json!({"source": "resume"});
    moves.hook("SessionStart", "s1", twin, resumed);
    drop(listening);
    // A server another test is starting holds a copy until it runs.
    let until = std::time::Instant::now() + support::ceiling(Duration::from_secs(10));
    while vigia::post::probe(twin).is_ok() {
        assert!(std::time::Instant::now() < until, "the socket never closed");
        thread::sleep(Duration::from_millis(5));
    }
    moves.clear("s1", "s3");
    assert_eq!(with(&store, "n1"), "s3", "kept for a killed terminal");
    let _ = fs::remove_file(twin);
}

#[test]
fn clear_again_after_late_end() {
    // The first end ran last, and no prompt came before the second clear.
    for end_lost in [false, true] {
        let (moves, store, _) = held_rig("clear-late-end");
        let cleared = json!({"reason": "clear"});
        let started = json!({"source": "clear"});
        give(&store, "n1", "s1");
        moves.hook("SessionStart", "s3", "inbox.sock", started.clone());
        moves.hook("SessionEnd", "s1", "inbox.sock", cleared.clone());
        let lineage = vigia_core::Lineage::open(&state_of(moves.root.path()));
        assert_eq!(lineage.cleared("inbox.sock"), None, "a mark nobody claims");
        // As one that looked just before the start wrote the lineage leaves it.
        lineage.put_cleared("inbox.sock", "s1").expect("mark");
        give(&store, "n2", "s3");
        moves.hook("SessionStart", "s4", "inbox.sock", started);
        if !end_lost {
            moves.hook("SessionEnd", "s3", "inbox.sock", cleared);
        }
        assert_eq!(with(&store, "n1"), "s4");
        assert_eq!(with(&store, "n2"), "s4");
    }
}

#[test]
fn clear_without_server_socket() {
    // The client gives its server the session and no socket.
    let (moves, store, _) = held_rig("clear-no-socket");
    give(&store, "n1", "s1");
    let env = moves.env();
    let mut server = Server::open(Some(moves.main.root()), |key: &str| match key {
        SESSION_VAR => Some("s1".to_owned()),
        SOCKET_VAR => None,
        _ => env(key),
    });
    moves.clear("s1", "s3");
    assert_eq!(ids(&mut server), ["n1"]);
}

#[test]
fn clear_then_other_start() {
    // The start after a `/clear` went unreported, and another conversation opens.
    for source in ["resume", "startup"] {
        let (moves, store, _) = held_rig("clear-other");
        give(&store, "n1", "s1");
        let cleared = json!({"reason": "clear"});
        moves.hook("SessionEnd", "s1", "inbox.sock", cleared);
        let started = json!({"source": source});
        moves.hook("SessionStart", "s7", "inbox.sock", started);
        moves.hook("UserPromptSubmit", "s7", "inbox.sock", json!({}));
        assert_eq!(with(&store, "n1"), "s1", "{source}");
    }
}

#[test]
fn clear_then_exit() {
    // The session that went on ends, and its notes wait with it.
    let (moves, store, _) = held_rig("clear-exit");
    give(&store, "n1", "s1");
    moves.clear("s1", "s3");
    let exit = json!({"reason": "prompt_input_exit"});
    moves.hook("SessionEnd", "s3", "inbox.sock", exit);
    moves.hook(
        "SessionStart",
        "s5",
        "inbox.sock",
        json!({"source": "startup"}),
    );
    assert_eq!(with(&store, "n1"), "s3");
    moves.hook(
        "SessionStart",
        "s3",
        "new.sock",
        json!({"source": "resume"}),
    );
    assert_eq!(
        ids(&mut moves.server(Some("s3"))),
        [""; 0],
        "on another socket"
    );
    assert_eq!(with(&store, "n1"), "s3");
}

/// An agent in the main checkout, beside one that has ended since and left it the
/// note `n1`, and the store.
fn left_rig(name: &str) -> (Moves, Store, Server) {
    let moves = Moves::new(name);
    let store = Store::open(&state_of(moves.root.path()), moves.main.root()).expect("store");
    moves.hook("SessionStart", "s1", "old.sock", json!({}));
    moves.register("SessionStart", "s2", moves.main.root());
    give(&store, "n1", "s1");
    moves.quit("s1", "old.sock");
    let server = moves.server(Some("s2"));
    (moves, store, server)
}

impl Moves {
    fn quit(&self, session: &str, socket: &str) {
        let exit = json!({"reason": "prompt_input_exit"});
        self.hook("SessionEnd", session, socket, exit);
    }

    /// Prompts `s2` in the main checkout.
    fn asks(&self) -> Option<String> {
        self.prompt("s2", self.main.root())
    }

    fn mark(&self) -> PathBuf {
        let files = fs::read_dir(state_of(self.root.path()).join("sessions/lineage"));
        let mut files = files
            .expect("lineage")
            .map(|entry| entry.expect("entry").path());
        files
            .find(|file| file.extension().is_some_and(|ext| ext == "cleared"))
            .expect("a mark")
    }
}

#[test]
fn prompt_takes_left_note() {
    let (moves, store, mut server) = left_rig("left-prompt");
    // Reading and answering take nothing.
    assert_eq!(ids(&mut server), [""; 0]);
    let args = json!({ "id": "n1", "note": "ok" });
    let said = call(&mut server, "resolve", args.clone());
    assert_eq!(said["structuredContent"]["found"], false, "{said}");
    assert_eq!(with(&store, "n1"), "s1");

    let line = moves.asks().expect("a line");
    assert!(line.contains("1 open note"), "{line}");
    assert_eq!(with(&store, "n1"), "s2");
    assert_eq!(ids(&mut server), ["n1"]);

    // Found from wherever it works next.
    let _ = moves.prompt("s2", &moves.linked);
    let found = document(&mut server, false)["elsewhere"]["worktrees"][0]["notes"][0].clone();
    assert_eq!(found["id"], "n1");
    let _ = moves.asks();

    // Resumed, the first one finds it taken.
    let resumed = json!({"source": "resume"});
    moves.hook("SessionStart", "s1", "old.sock", resumed);
    assert_eq!(with(&store, "n1"), "s2");
    let said = call(&mut server, "resolve", args);
    assert_eq!(said["structuredContent"]["found"], true, "{said}");
}

#[test]
fn start_takes_left_note() {
    let (moves, store, _server) = left_rig("left-start");
    moves.quit("s2", "inbox.sock");
    moves.hook("SessionStart", "s3", "third.sock", json!({}));
    assert_eq!(with(&store, "n1"), "s3");
}

#[test]
fn swept_agent_keeps_note() {
    // Killed, or too busy to answer. The start that sweeps it takes nothing, and
    // its own next prompt makes it an agent again.
    let (moves, store, _server) = left_rig("left-swept");
    // Windows calls only a pipe's name missing. Any other is refused as no pipe.
    let busy = if cfg!(windows) {
        r"\\.\pipe\LOCAL\vigia-left-swept"
    } else {
        "busy.sock"
    };
    moves.hook("SessionStart", "s5", busy, json!({}));
    give(&store, "n5", "s5");
    let root = state_of(moves.root.path());
    let registry = Registry::open(&root, moves.main.root()).expect("registry");
    let mut aged = registry.get("s5").expect("registered");
    aged.written = SystemTime::now() - 2 * vigia::mcp::SWEEP_AFTER;
    registry.put(&aged).expect("age");
    moves.quit("s2", "inbox.sock");
    moves.hook("SessionStart", "s3", "third.sock", json!({}));
    assert!(registry.get("s5").is_none(), "not swept");
    assert_eq!(with(&store, "n5"), "s5");

    let cwd = moves.main.root().to_str().expect("a path");
    moves.hook("UserPromptSubmit", "s5", busy, json!({ "cwd": cwd }));
    moves.hook(
        "UserPromptSubmit",
        "s3",
        "third.sock",
        json!({ "cwd": cwd }),
    );
    assert_eq!(with(&store, "n5"), "s5", "it runs");

    registry.remove("s5").expect("sweep");
    moves.hook(
        "UserPromptSubmit",
        "s3",
        "third.sock",
        json!({ "cwd": cwd }),
    );
    assert_eq!(with(&store, "n5"), "s3", "it does not");
}

#[test]
fn edited_left_note_taken() {
    // The ended agent read it, and the reader wrote more since.
    let (moves, store, _server) = left_rig("left-edited");
    let status = |status| {
        let _ = store
            .change_as("n1", "s1", |note| note.status = status)
            .expect("change");
    };
    status(Status::Seen);
    assert!(moves.asks().is_none());
    assert_eq!(with(&store, "n1"), "s1");
    status(Status::Open);
    let _ = moves.asks();
    assert_eq!(with(&store, "n1"), "s2");
}

#[test]
fn left_note_waits_for_reader() {
    // Several agents here: the reader chooses.
    let (moves, store, _server) = left_rig("left-two");
    moves.hook("SessionStart", "s3", "third.sock", json!({}));
    assert!(moves.asks().is_none());
    assert_eq!(with(&store, "n1"), "s1");
}

#[test]
fn live_note_not_taken() {
    // Its agent works in another worktree, and its registration can be torn or
    // have no place.
    let (moves, store, _server) = left_rig("left-live");
    moves.hook("SessionStart", "s4", "fourth.sock", json!({}));
    let _ = moves.prompt("s4", &moves.linked);
    let root = state_of(moves.root.path());
    let registry = Registry::open(&root, &moves.linked).expect("registry");
    let file = registry.dir().join("s4.session");
    let whole = fs::read(&file).expect("read");
    for (id, torn, unplaced) in [("a", false, false), ("b", true, false), ("c", false, true)] {
        give(&store, id, "s4");
        fs::write(&file, if torn { b"torn" } else { &whole[..] }).expect("write");
        if unplaced {
            fs::remove_file(root.join("sessions/where/s4")).expect("unplace");
        }
        let _ = moves.asks();
        assert_eq!(with(&store, id), "s4", "{id}");
    }
    assert_eq!(with(&store, "n1"), "s2", "the one that did end");
}

#[test]
fn unreadable_neighbour_counts() {
    // Another agent here whose registration is torn: not alone, placed or not.
    let (moves, store, _server) = left_rig("left-torn");
    moves.hook("SessionStart", "s3", "third.sock", json!({}));
    let root = state_of(moves.root.path());
    let registry = Registry::open(&root, moves.main.root()).expect("registry");
    fs::write(registry.dir().join("s3.session"), "torn").expect("tear");
    let _ = moves.asks();
    assert_eq!(with(&store, "n1"), "s1");
    fs::remove_file(root.join("sessions/where/s3")).expect("unplace");
    let _ = moves.asks();
    assert_eq!(with(&store, "n1"), "s1");
}

#[test]
fn resumed_agent_keeps_note() {
    let (moves, store, _server) = left_rig("left-resumed");
    let resumed = json!({"source": "resume"});
    moves.hook("SessionStart", "s1", "old.sock", resumed);
    let _ = moves.prompt("s2", &moves.linked);
    let _ = moves.asks();
    assert_eq!(with(&store, "n1"), "s1");
}

#[test]
fn cleared_agent_not_ended() {
    // Between the two hooks of a `/clear`, the agent is registered nowhere, and
    // the next one may come up here, so nobody is alone.
    let (moves, store, _server) = left_rig("left-clearing");
    let clear = |event, session, fields| moves.hook(event, session, "clear.sock", fields);
    clear("SessionStart", "s5", json!({}));
    let _ = moves.prompt("s5", &moves.linked);
    give(&store, "n5", "s5");
    clear("SessionEnd", "s5", json!({"reason": "clear"}));
    let present = Registry::present(&state_of(moves.root.path())).expect("read");
    assert!(present.contains("s5"), "the pane would say it ended");
    let _ = moves.asks();
    assert_eq!(with(&store, "n5"), "s5");
    assert_eq!(with(&store, "n1"), "s1");

    // Nor while the mark of it cannot be read.
    let mark = moves.mark();
    let whole = fs::read(&mark).expect("read");
    fs::write(&mark, "torn").expect("tear");
    let _ = moves.asks();
    assert_eq!(with(&store, "n5"), "s5");
    fs::write(&mark, whole).expect("mend");

    let linked = moves.linked.to_str().expect("a path");
    let source = json!({"source": "clear", "cwd": linked});
    clear("SessionStart", "s6", source);
    let _ = moves.prompt("s6", &moves.linked);
    let _ = moves.asks();
    assert_eq!(with(&store, "n5"), "s6");
    assert_eq!(with(&store, "n1"), "s2");
}

#[test]
fn torn_lineage_keeps_note() {
    // What its agent goes on as cannot be read.
    let (moves, store, _server) = left_rig("left-link");
    let link = state_of(moves.root.path()).join("sessions/lineage/s1");
    fs::write(link, "torn").expect("tear");
    let _ = moves.asks();
    assert_eq!(with(&store, "n1"), "s1");
}

#[test]
fn quick_exit_after_clear() {
    let (moves, store, _server) = left_rig("left-quick");
    let clear = |event, session, fields| moves.hook(event, session, "quick.sock", fields);
    clear("SessionStart", "s5", json!({}));
    clear("SessionEnd", "s5", json!({"reason": "clear"}));
    clear("SessionStart", "s6", json!({"source": "clear"}));
    give(&store, "n6", "s6");
    moves.quit("s6", "quick.sock");
    let _ = moves.asks();
    assert_eq!(with(&store, "n6"), "s2");
}

#[test]
fn cut_short_move_forgotten() {
    // A move was killed before it removed the registration it left.
    let (moves, store, _server) = left_rig("left-moved");
    moves.hook("SessionStart", "s4", "fourth.sock", json!({}));
    let root = state_of(moves.root.path());
    let registry = Registry::open(&root, moves.main.root()).expect("registry");
    let whole = fs::read(registry.dir().join("s4.session")).expect("read");
    let _ = moves.prompt("s4", &moves.linked);
    fs::write(registry.dir().join("s4.session"), whole).expect("leave");
    give(&store, "n4", "s4");
    moves.quit("s4", "fourth.sock");
    assert!(!Registry::present(&root).expect("read").contains("s4"));
    let _ = moves.asks();
    assert_eq!(with(&store, "n4"), "s2");
}

#[test]
fn busy_turns_take_nothing() {
    // Another hook is at work, or the pane is sending the note elsewhere.
    let (moves, store, _server) = left_rig("left-busy");
    let lineage = Lineage::open(&state_of(moves.root.path()));
    let turn = lineage.turn(true, Duration::from_secs(5)).expect("a turn");
    let _ = moves.asks();
    assert_eq!(with(&store, "n1"), "s1");
    drop(turn);

    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(store.dir().with_extension("lock"))
        .expect("lock file");
    lock.lock().expect("lock");
    let _ = moves.asks();
    lock.unlock().expect("unlock");
    assert_eq!(with(&store, "n1"), "s1");
    let _ = moves.asks();
    assert_eq!(with(&store, "n1"), "s2");
}

/// The hooks of the agents that sessions started, on [`Moves`]'s worktrees.
impl Moves {
    /// The payload of an agent's event, as Claude Code 2.1.355 sends it.
    fn agent_payload(event: &str, agent: &str, session: &str, cwd: &Path) -> Value {
        json!({
            "hook_event_name": event,
            "session_id": session,
            "agent_id": agent,
            "agent_type": "general-purpose",
            "cwd": cwd,
            "tool_name": "Bash",
            "tool_input": { "command": "true" },
        })
    }

    /// Run the hook of an agent's `event`, and return what the agent is given. At
    /// its stop it ended with text.
    fn agent(&self, event: &str, agent: &str, cwd: &Path) -> Option<String> {
        if event == "SubagentStop" {
            return self.stops(agent, cwd, &transcript(&[ended("all done")]), "all done");
        }
        self.agent_hook(&Self::agent_payload(event, agent, "s1", cwd))
    }

    /// The payload of an agent's stop, with `transcript` as its own and `said` as
    /// its last message.
    fn stop_payload(&self, agent: &str, cwd: &Path, transcript: &str, said: &str) -> Value {
        let path = self.root.path().join(format!("agent-{agent}.jsonl"));
        fs::write(&path, transcript).expect("write");
        let mut payload = Self::agent_payload("SubagentStop", agent, "s1", cwd);
        payload["agent_transcript_path"] = json!(path);
        payload["last_assistant_message"] = json!(said);
        payload
    }

    /// Run the hook of that stop.
    fn stops(&self, agent: &str, cwd: &Path, transcript: &str, said: &str) -> Option<String> {
        self.agent_hook(&self.stop_payload(agent, cwd, transcript, said))
    }

    fn agent_hook(&self, payload: &Value) -> Option<String> {
        let event = payload["hook_event_name"].as_str().expect("an event");
        let said = if event == "PostToolUse" {
            pending_with(&payload.to_string(), self.env())
        } else {
            agent_registers(payload, &self.env())
        };
        let said: Value = serde_json::from_str(&said?).expect("the hook answers in JSON");
        let said = &said["hookSpecificOutput"];
        assert_eq!(said["hookEventName"], event, "{said}");
        let said = said["additionalContext"].as_str().expect("context");
        assert!(said.encode_utf16().count() <= 10_000, "it would be cut off");
        Some(said.to_owned())
    }

    fn agents(&self) -> Subagents {
        Subagents::open(&state_of(self.root.path()))
    }

    fn store(&self, workdir: &Path) -> Store {
        Store::open(&state_of(self.root.path()), workdir).expect("store")
    }

    /// Send the note `id` in `workdir` to `to`, saying `body`.
    fn send(&self, workdir: &Path, id: &str, to: &str, body: &str) {
        let store = self.store(workdir);
        store.hold(&note(id, 1, "one", body)).expect("hold");
        let holder = vigia_core::Holder {
            session: to.to_owned(),
            name: "an agent".to_owned(),
        };
        store.send(id, Some(&holder)).expect("send");
    }

    fn status(&self, workdir: &Path, id: &str) -> Status {
        let note = self.store(workdir).get(id).expect("read");
        note.expect("there").status
    }

    fn holder(&self, workdir: &Path, id: &str) -> String {
        with(&self.store(workdir), id)
    }
}

/// The record of an agent's last message, `text`.
fn ended(text: &str) -> Value {
    json!({ "type": "assistant", "message": {
        "stop_reason": "end_turn",
        "content": [{ "type": "text", "text": text }],
    }})
}

/// The record of the call that gives an agent's report.
fn reported(report: &str) -> Value {
    let input = json!({ "message": report });
    json!({ "type": "assistant", "message": {
        "stop_reason": "tool_use",
        "content": [{ "type": "tool_use", "name": "SubagentHandback", "input": input }],
    }})
}

/// The record of a message to an agent.
fn asked(text: &str) -> Value {
    json!({ "type": "user", "message": { "content": text } })
}

/// The record of what Claude Code 2.1.358 tells an agent in auto mode that ended
/// with text, written before its stop's hooks run.
fn unreported() -> Value {
    asked(
        "[handback-send-enforce] Your report has not been delivered. Call \
         SubagentHandback({message: <your full report>}) now; the call ends your run.",
    )
}

/// The record of another hook's word that an agent may not stop yet.
fn refused() -> Value {
    asked("Stop hook feedback:\nmore please")
}

/// An agent's transcript that ends with `last`.
fn transcript(last: &[Value]) -> String {
    let task = asked("the task");
    let lines = std::iter::once(&task).chain(last);
    lines.map(|line| format!("{line}\n")).collect()
}

/// A session with the agents `a1` and `a2`, each in its own worktree.
fn two_agents(name: &str) -> (Moves, PathBuf) {
    let moves = Moves::new(name);
    let second = moves.second();
    moves.register("SessionStart", "s1", moves.main.root());
    for (agent, tree) in [("a1", &moves.linked), ("a2", &second)] {
        assert_eq!(moves.agent("SubagentStart", agent, tree), None);
    }
    (moves, second)
}

/// Each agent is in its own worktree and has its own notes, and the session stays.
#[test]
fn two_agents_two_worktrees() {
    let (moves, second) = two_agents("agents-two");
    let shown = |tree: &Path| -> Vec<String> {
        let tree = fs::canonicalize(tree).expect("canonical");
        let found = moves.agents().shown().into_iter();
        let found = found.filter(|it| it.place.workdir == tree);
        found.map(|it| it.id).collect()
    };
    assert_eq!(shown(&moves.linked), ["a1"]);
    assert_eq!(shown(&second), ["a2"]);

    moves.send(&moves.linked, "n1", "a1", "for the first");
    assert_eq!(moves.agent("PostToolUse", "a2", &second), None);
    let main = moves.main.root();
    assert_eq!(moves.prompt("s1", main), None, "its session was told");
    assert_eq!(moves.status(&moves.linked, "n1"), Status::Open);

    let said = moves.agent("PostToolUse", "a1", &moves.linked);
    let said = said.expect("the agent was not given its note");
    for part in ["for the first", "resolve(id: \"n1\"", "Do not call vigia's"] {
        assert!(said.contains(part), "{part:?} is not in {said}");
    }
    assert!(!said.contains("ask here"), "told to ask nobody: {said}");
    assert_eq!(moves.status(&moves.linked, "n1"), Status::Seen);
    assert_eq!(moves.agent("PostToolUse", "a1", &moves.linked), None);

    assert_eq!(moves.reached(main), ["s1"], "the session moved");
    assert!(moves.reached(&moves.linked).is_empty() && moves.reached(&second).is_empty());
}

/// A note pinned with nobody there goes to the agent that comes to work there.
#[test]
fn waiting_note_reaches_agent() {
    let (moves, second) = two_agents("agents-waiting");
    moves.pin(&second, "n1");
    assert_eq!(moves.agent("PostToolUse", "a1", &moves.linked), None);
    assert!(moves.agent("PostToolUse", "a2", &second).is_some());
}

/// Tools called at once run their hooks at once, and one of them has the note.
#[test]
fn agent_note_once() {
    let (moves, _) = two_agents("agents-once");
    for round in 0..5 {
        moves.send(&moves.linked, &format!("n{round}"), "a1", "once");
        let given = thread::scope(|scope| {
            let call = || moves.agent("PostToolUse", "a1", &moves.linked);
            let calls: Vec<_> = (0..6).map(|_| scope.spawn(call)).collect();
            let done = calls.into_iter().map(|call| call.join().expect("a hook"));
            done.flatten().count()
        });
        assert_eq!(given, 1, "in round {round}");
    }
}

#[test]
fn agent_notes_batched() {
    let (moves, _) = two_agents("agents-batched");
    let body = "word ".repeat(500);
    let ids: Vec<String> = (1..=7).map(|at| format!("n{at}")).collect();
    for id in &ids {
        moves.send(&moves.linked, id, "a1", &format!("{id}: {body}"));
    }
    let mut given = Vec::new();
    let mut calls = 0;
    while let Some(said) = moves.agent("PostToolUse", "a1", &moves.linked) {
        calls += 1;
        let here = ids.iter().filter(|id| said.contains(&format!("{id}: ")));
        given.extend(here.cloned());
    }
    assert_eq!(given, ids, "a note was lost, repeated or out of order");
    assert!((2..7).contains(&calls), "{calls} calls");
}

#[test]
fn long_agent_note_cut() {
    let (moves, _) = two_agents("agents-long");
    let body = format!("start {}", "\u{1f980} ".repeat(8_000));
    moves.send(&moves.linked, "n1", "a1", &body);
    let said = moves.agent("PostToolUse", "a1", &moves.linked);
    let said = said.expect("a long note was not given");
    let file = moves.store(&moves.linked).dir().join("n1.note");
    assert!(said.contains("start ") && said.contains(&shown(&file)));
    assert!(said.contains("resolve(id: \"n1\"") && file.is_file());
}

/// The lines around a note can be longer than the note.
#[test]
fn long_line_note_whole() {
    let (moves, _) = two_agents("agents-long-line");
    let long = format!("one{}\n", "x".repeat(200_000));
    fs::write(moves.linked.join("src/lib.rs"), long).expect("write");
    let store = moves.store(&moves.linked);
    let mut long = note("n1", 1, "one", "all of these words");
    long.path = "src/lib.rs".to_owned();
    store.put(&long).expect("put");
    let said = moves.agent("PostToolUse", "a1", &moves.linked);
    let said = said.expect("it was not given");
    assert!(said.contains("all of these words") && !said.contains("cut here"));
}

#[test]
fn stop_hands_notes() {
    let (moves, _) = two_agents("agents-stop");
    moves.send(&moves.linked, "n1", "a1", "before you go");
    let said = moves.agent("SubagentStop", "a1", &moves.linked);
    assert!(said.is_some_and(|said| said.contains("before you go")));
    assert!(moves.agents().get("a1").expect("there").runs());

    assert_eq!(moves.agent("SubagentStop", "a1", &moves.linked), None);
    assert!(!moves.agents().get("a1").expect("there").runs());
    assert_eq!(moves.holder(&moves.linked, "n1"), "s1");
    let line = moves.prompt("s1", moves.main.root());
    assert!(line.is_some_and(|line| line.contains("read and not resolved")));

    // Resumed, it has the note back.
    moves.agent("SubagentStart", "a1", &moves.linked);
    assert_eq!(moves.holder(&moves.linked, "n1"), "a1");
}

impl Moves {
    /// The hook after `agent` gave its report.
    fn reports(&self, agent: &str, cwd: &Path) -> Option<String> {
        let input = json!({ "message": "done" });
        self.step_from(cwd, agent, "SubagentHandback", input)
    }
}

/// Claude Code can run the hook of an agent's last call before, after or beside
/// the one of its stop.
#[test]
fn reported_agent_stays_finished() {
    let (moves, second) = two_agents("agents-reported");
    let finished = |agent: &str| moves.agents().get(agent).expect("there").finished;

    assert_eq!(moves.agent("SubagentStop", "a1", &moves.linked), None);
    let at = finished("a1");
    assert_eq!(moves.reports("a1", &moves.linked), None);
    assert!(at.is_some());
    assert_eq!(finished("a1"), at, "its last call started it again");

    assert_eq!(moves.reports("a2", &second), None);
    assert_eq!(finished("a2"), None, "it has not stopped");
    assert_eq!(moves.agent("SubagentStop", "a2", &second), None);
    assert!(finished("a2").is_some());

    for round in 0..20 {
        moves.agent("SubagentStart", "a1", &moves.linked);
        assert_eq!(finished("a1"), None, "a resumed one works, round {round}");
        thread::scope(|scope| {
            scope.spawn(|| moves.reports("a1", &moves.linked));
            scope.spawn(|| moves.agent("SubagentStop", "a1", &moves.linked));
        });
        assert!(finished("a1").is_some(), "in round {round}");
    }
}

/// The note goes to the session, and to the agent again once it is resumed.
#[test]
fn reported_agent_resumes() {
    let (moves, _) = two_agents("agents-report-resumed");
    moves.agent("SubagentStop", "a1", &moves.linked);
    moves.reports("a1", &moves.linked);
    moves.send(&moves.linked, "n1", "a1", "for the next run");
    assert_eq!(moves.holder(&moves.linked, "n1"), "s1");
    assert_eq!(moves.status(&moves.linked, "n1"), Status::Open);

    moves.agent("SubagentStart", "a1", &moves.linked);
    assert!(moves.agents().get("a1").expect("there").runs());
    let said = moves.agent("PostToolUse", "a1", &moves.linked);
    assert!(said.is_some_and(|said| said.contains("for the next run")));
}

/// It reads nothing after its report, so the note is its session's, unread.
#[test]
fn report_leaves_note() {
    let (moves, _) = two_agents("agents-report-note");
    moves.send(&moves.linked, "n1", "a1", "one more thing");
    let closing = json!({ "type": "assistant", "message": {
        "stop_reason": "tool_use",
        "content": [{ "type": "text", "text": "closing words" }],
    }});
    let ends = transcript(&[closing, reported("my report")]);
    assert_eq!(moves.stops("a1", &moves.linked, &ends, "my report"), None);
    assert_eq!(moves.reports("a1", &moves.linked), None);
    assert!(!moves.agents().get("a1").expect("there").runs());
    assert_eq!(moves.status(&moves.linked, "n1"), Status::Open);
    assert_eq!(moves.holder(&moves.linked, "n1"), "s1");
    let line = moves.prompt("s1", moves.main.root());
    assert!(
        line.as_ref()
            .is_some_and(|line| line.contains("1 open note")),
        "{line:?}"
    );

    // Resumed before anybody read it, it is given the note.
    moves.agent("SubagentStart", "a1", &moves.linked);
    let said = moves.agent("PostToolUse", "a1", &moves.linked);
    assert!(said.is_some_and(|said| said.contains("one more thing")));
}

/// A stop that does not show the agent ending with text leaves the note unread.
#[test]
fn unsure_stop_leaves_note() {
    let (moves, _) = two_agents("agents-unsure");
    let mut cut = ended("my report");
    cut["message"]["stop_reason"] = json!("max_tokens");
    let mut unfinished = ended("my report");
    unfinished["message"]["stop_reason"] = Value::Null;
    let whole = transcript(&[ended("my report")]);
    let request = json!({ "type": "api-request", "id": "r1" });
    let beside = |kind: &str| {
        let beside = json!({ "type": "attachment", "attachment": { "type": kind } });
        transcript(&[ended("my report"), beside])
    };
    let resumed = transcript(&[ended("my report"), asked("go on")]);
    let mut blocks = asked("go on");
    blocks["message"]["content"] = json!([{ "type": "text", "text": "go on" }]);
    let report = reported("my report").to_string();
    let cases = [
        (
            "an earlier turn",
            transcript(&[ended("an answer")]),
            "my report",
        ),
        ("nothing said", transcript(&[ended("")]), ""),
        ("no answer yet", transcript(&[]), "my report"),
        ("not JSON", "my report\n".to_owned(), "my report"),
        (
            "half a record",
            whole[..whole.len() - 5].to_owned(),
            "my report",
        ),
        ("out of tokens", transcript(&[cut]), "my report"),
        ("not ended", transcript(&[unfinished]), "my report"),
        ("resumed, no report yet", resumed.clone(), "my report"),
        (
            "resumed, half a report",
            resumed + &report[..report.len() - 5],
            "my report",
        ),
        (
            "told to report, no report yet",
            transcript(&[ended("my report"), unreported(), request]),
            "my report",
        ),
        (
            "resumed in blocks",
            transcript(&[ended("my report"), blocks]),
            "my report",
        ),
        ("sent a message", beside("queued_command"), "my report"),
        ("cancelled", beside("hook_cancelled"), "my report"),
        (
            "sent the words of a hook",
            transcript(&[ended("my report"), asked("Stop hook feedback: go on")]),
            "my report",
        ),
        (
            "ended by another hook",
            beside("hook_stopped_continuation"),
            "my report",
        ),
    ];
    let unread = |case: &str, given: Option<String>| {
        assert_eq!(given, None, "{case}");
        assert_eq!(moves.status(&moves.linked, "n1"), Status::Open, "{case}");
        assert!(!moves.agents().get("a1").expect("there").runs(), "{case}");
        assert_eq!(moves.holder(&moves.linked, "n1"), "s1", "{case}");
        moves.agent("SubagentStart", "a1", &moves.linked);
    };
    moves.send(&moves.linked, "n1", "a1", "one more thing");
    for (case, transcript, said) in &cases {
        unread(case, moves.stops("a1", &moves.linked, transcript, said));
    }
    let mut payload = Moves::agent_payload("SubagentStop", "a1", "s1", &moves.linked);
    payload["last_assistant_message"] = json!("my report");
    unread("no path", moves.agent_hook(&payload));
    payload["agent_transcript_path"] = json!(moves.root.path().join("gone.jsonl"));
    unread("no file", moves.agent_hook(&payload));

    // Kept from stopping before, it can have reported since: the transcript is late.
    let left = |kind: &str| json!({ "type": "attachment", "attachment": { "type": kind } });
    for (case, refusal) in [
        ("told to report before", unreported()),
        ("refused before", refused()),
        ("refused before, by JSON", left("hook_blocking_error")),
        ("given a note before", left("hook_additional_context")),
    ] {
        let ends = transcript(&[ended("my report"), refusal]);
        let mut payload = moves.stop_payload("a1", &moves.linked, &ends, "my report");
        payload["stop_hook_active"] = json!(true);
        unread(case, moves.agent_hook(&payload));
    }
}

/// Records of other kinds follow the last answer, as does Claude Code's word that
/// its text is no report. The answer can have more than one block, what follows it
/// can be long, and lines can end in CRLF.
#[test]
fn text_stop_hands_note() {
    let (moves, _) = two_agents("agents-text-stop");
    let after = |kind: &str, content: &str| json!({ "type": "attachment", "attachment": { "type": kind, "content": content } });
    let mut late = after("hook_cancelled", "");
    late["attachment"]["timedOut"] = json!(true);
    let ends = transcript(&[
        reported("earlier"),
        ended("all done\n"),
        after("hook_success", ""),
        after("hook_additional_context", ""),
        after("hook_system_message", ""),
        after("hook_non_blocking_error", ""),
        after("hook_blocking_error", ""),
        late,
        after("prompt_snapshot", ""),
        unreported(),
        refused(),
    ]);
    let mut blocks = ended("all done");
    blocks["message"]["content"] = json!([
        { "type": "text", "text": "first" },
        { "type": "text", "text": "all done" },
    ]);
    let again = transcript(&[ended("all done"), after("hook_success", "")]);
    let long = transcript(&[
        ended("all done"),
        after("hook_success", &"x".repeat(300_000)),
    ]);
    for (id, ends) in [
        ("n1", ends.clone()),
        ("n2", ends.replace('\n', "\r\n")),
        ("n3", transcript(&[blocks])),
        ("n4", long),
        ("n5", again),
    ] {
        moves.send(&moves.linked, id, "a1", "before you go");
        let mut payload = moves.stop_payload("a1", &moves.linked, &ends, "all done");
        payload["stop_hook_active"] = json!(id == "n5");
        let said = moves.agent_hook(&payload);
        assert!(
            said.is_some_and(|said| said.contains("before you go")),
            "{id}"
        );
        assert_eq!(moves.status(&moves.linked, id), Status::Seen);
        assert!(moves.agents().get("a1").expect("there").runs());
    }
}

/// With no note to give, a stop does not open the transcript, which can be large.
/// Opening a pipe that nobody writes to waits for ever.
#[cfg(unix)]
#[test]
fn idle_stop_reads_nothing() {
    let (moves, _) = two_agents("agents-idle-stop");
    let mut payload = moves.stop_payload("a1", &moves.linked, "", "all done");
    if !support::made_fifo(&moves.main, "pipe") {
        return;
    }
    let pipe = moves.main.path_of("pipe");
    payload["agent_transcript_path"] = json!(pipe);
    let (done, stopped) = mpsc::channel();
    thread::scope(|scope| {
        scope.spawn(|| done.send(moves.agent_hook(&payload)));
        let given = stopped.recv_timeout(support::ceiling(budget(Duration::from_secs(10))));
        // Lets a hook that did open it end, so the test can say so.
        let _ = fs::OpenOptions::new().read(true).write(true).open(&pipe);
        assert_eq!(given, Ok(None));
    });
    assert!(!moves.agents().get("a1").expect("there").runs());
}

/// Another hook can refuse a stop, and the agent goes on with no start reported.
#[test]
fn refused_stop_returns() {
    let (moves, _) = two_agents("agents-stop-refused");
    moves.agent("SubagentStop", "a1", &moves.linked);
    moves.agent("PostToolUse", "a1", &moves.linked);
    assert!(moves.agents().get("a1").expect("there").runs());
}

/// An agent whose start was missed is recorded by its work, not by its report.
#[test]
fn report_records_nobody() {
    let moves = Moves::new("agents-report-missed");
    moves.register("SessionStart", "s1", moves.main.root());
    assert_eq!(moves.reports("a1", &moves.linked), None);
    assert!(moves.agents().list().is_empty());
    moves.agent("PostToolUse", "a1", &moves.linked);
    assert!(moves.agents().get("a1").expect("there").runs());
}

/// Claude Code can report a stop under an id it never started, with no type.
#[test]
fn unknown_stop_ignored() {
    let (moves, _) = two_agents("agents-unknown");
    moves.pin(&moves.linked, "n1");
    let mut payload = Moves::agent_payload("SubagentStop", "zz", "s1", &moves.linked);
    payload["agent_type"] = json!("");
    assert_eq!(moves.agent_hook(&payload), None);
    assert_eq!(moves.status(&moves.linked, "n1"), Status::Open);
    assert_eq!(moves.agents().list().len(), 2);

    // Nor is one recorded that has no type, or an id that cannot name a file.
    payload["hook_event_name"] = json!("PostToolUse");
    assert_eq!(moves.agent_hook(&payload), None);
    for id in ["name@team", "../../up", ""] {
        let named = Moves::agent_payload("SubagentStart", id, "s1", &moves.linked);
        assert_eq!(moves.agent_hook(&named), None);
    }
    assert_eq!(moves.agents().list().len(), 2);
}

#[test]
fn task_stop_finishes() {
    let (moves, _) = two_agents("agents-task-stop");
    moves.hook("SessionStart", "s2", "other.sock", json!({}));
    moves.send(&moves.linked, "n1", "a1", "unread");
    let stop = |session: &str, id: &str| {
        let payload = json!({
            "hook_event_name": "PostToolUse",
            "session_id": session,
            "cwd": moves.main.root(),
            "tool_name": "TaskStop",
            "tool_input": { "task_id": id },
        });
        assert_eq!(pending_with(&payload.to_string(), moves.env()), None);
    };
    stop("s1", "a-shell");
    stop("s2", "a1");
    assert!(
        moves.agents().get("a1").expect("there").runs(),
        "another session's call finished it"
    );
    stop("s1", "a1");
    assert!(!moves.agents().get("a1").expect("there").runs());
    assert_eq!(moves.holder(&moves.linked, "n1"), "s1");
}

/// The answer to `TaskStop` has the id of an agent the call names otherwise, and
/// an agent can stop another.
#[test]
fn agent_stops_agent() {
    let (moves, second) = two_agents("agents-stop-agent");
    let mut stop = Moves::agent_payload("PostToolUse", "a1", "s1", &moves.linked);
    stop["tool_name"] = json!("TaskStop");
    stop["tool_input"] = json!({ "task_id": "fixer" });
    stop["tool_response"] = json!({ "task_id": "a2" });
    moves.send(&moves.linked, "n1", "a1", "for the one that stops");
    let said = moves.agent_hook(&stop);
    assert!(said.is_some_and(|said| said.contains("for the one that stops")));
    assert!(!moves.agents().get("a2").expect("there").runs());
    assert!(moves.agents().get("a1").expect("there").runs());
    moves.send(&second, "n2", "a2", "late");
    assert_eq!(moves.holder(&second, "n2"), "s1");
}

/// Of two hooks that both read a note as unread, one is given it, and a long note
/// of another's takes no room from the agent's own.
#[test]
fn agent_claims_once() {
    let (moves, _) = two_agents("agents-claims");
    let store = moves.store(&moves.linked);
    let holder = |session: &str| vigia_core::Holder {
        session: session.to_owned(),
        name: "an agent".to_owned(),
    };
    moves.send(&moves.linked, "n1", "a1", "one");
    assert_eq!(store.claim("n1", &holder("a2")).expect("claim"), None);
    let given = store.claim("n1", &holder("a1")).expect("claim");
    assert!(given.is_some_and(|note| note.status == Status::Seen));
    assert_eq!(store.claim("n1", &holder("a1")).expect("claim"), None);

    moves.send(&moves.linked, "n2", "a1", "first of two");
    moves.send(&moves.linked, "n3", "a2", &"long ".repeat(1_700));
    moves.send(&moves.linked, "n4", "a1", "second of two");
    let said = moves.agent("PostToolUse", "a1", &moves.linked);
    let said = said.expect("its notes");
    assert!(said.contains("first of two") && said.contains("second of two"));
}

/// A note pinned before anybody worked there is the agent's once it is given it,
/// so its session has it when the agent finishes without an answer.
#[test]
fn claimed_note_passes_on() {
    let (moves, _) = two_agents("agents-claimed");
    moves.pin(&moves.linked, "n1");
    assert!(moves.agent("PostToolUse", "a1", &moves.linked).is_some());
    assert_eq!(moves.holder(&moves.linked, "n1"), "a1");
    assert_eq!(moves.agent("SubagentStop", "a1", &moves.linked), None);
    assert_eq!(moves.holder(&moves.linked, "n1"), "s1");
    let listed = document(&mut moves.server(Some("s1")), false).to_string();
    assert!(listed.contains("n1"), "its session was not told: {listed}");
}

/// The hook missed its start, as when the hooks were added while it ran, and it
/// goes to another worktree later.
#[test]
fn missed_start_recorded() {
    let moves = Moves::new("agents-missed");
    let second = moves.second();
    moves.register("SessionStart", "s1", moves.main.root());
    moves.pin(&moves.linked, "n1");
    assert!(moves.agent("PostToolUse", "a1", &moves.linked).is_some());
    moves.send(&moves.linked, "n2", "a1", "sent before it moved");
    let said = moves.agent("PostToolUse", "a1", &second);
    let said = said.expect("the note it left behind");
    assert!(said.contains("sent before it moved") && said.contains("absolute paths"));
    let second = fs::canonicalize(&second).expect("canonical");
    let place = moves.agents().get("a1").expect("there").place;
    assert_eq!(place.workdir, second);
}

/// A `/clear` finishes the agents, and one that runs on is there again.
#[test]
fn cleared_session_agent_returns() {
    let (moves, _) = two_agents("agents-cleared");
    moves.send(&moves.linked, "n1", "a1", "across the clear");
    moves.clear("s1", "s2");
    assert!(moves.agents().list().is_empty());
    assert_eq!(moves.holder(&moves.linked, "n1"), "s2");
    let said = moves.agent("PostToolUse", "a1", &moves.linked);
    assert!(said.is_some_and(|said| said.contains("across the clear")));
    assert_eq!(moves.agents().get("a1").expect("there").session, "s2");
}

/// A tool call of the session itself, or of an agent beside it, writes nothing
/// and says nothing, whatever waits.
#[test]
fn session_tool_call_silent() {
    let moves = Moves::new("agents-silent");
    let main = moves.main.root();
    moves.register("SessionStart", "s1", main);
    moves.pin(main, "n1");
    let state = state_of(moves.root.path());
    let before = files_in(&state);
    let mut payload = Moves::agent_payload("PostToolUse", "a1", "s1", main);
    assert_eq!(moves.agent_hook(&payload), None);
    payload.as_object_mut().expect("fields").remove("agent_id");
    payload["tool_response"] = json!("x".repeat(1_000_000));
    assert_eq!(moves.agent_hook(&payload), None);
    assert_eq!(files_in(&state), before);
    assert_eq!(moves.status(main, "n1"), Status::Open);
    let registry = Registry::open(&state, main).expect("registry");
    assert_eq!(registry.prompted("s1"), None, "it counted as a prompt");
}

/// The agents share their session's server, which answers for whoever has the
/// note.
#[test]
fn agent_note_resolved() {
    let (moves, second) = two_agents("agents-resolved");
    let mut server = moves.server(Some("s1"));
    moves.send(&moves.linked, "n1", "a1", "one");
    moves.send(&second, "n2", "a2", "two");
    moves.pin(&second, "n3");
    moves.send(&second, "n4", "s9", "another session's");
    moves.agent("PostToolUse", "a1", &moves.linked);
    moves.agent("PostToolUse", "a2", &second);

    let listed = document(&mut server, false).to_string();
    assert!(
        !listed.contains("n1") && !listed.contains("n2"),
        "the session was shown its agents' notes: {listed}"
    );
    let mut resolve = |id: &str| {
        let said = call(&mut server, "resolve", json!({ "id": id, "note": "done" }));
        said["structuredContent"]["found"] == true
    };
    assert!(resolve("n1") && resolve("n2") && resolve("n3"));
    assert!(!resolve("n4"));
    for (tree, id) in [(&moves.linked, "n1"), (&second, "n2"), (&second, "n3")] {
        assert_eq!(moves.status(tree, id), Status::Resolved);
    }

    // Another session is told who has it.
    moves.send(moves.main.root(), "n5", "a1", "in the shared worktree");
    moves.hook("SessionStart", "s2", "other.sock", json!({}));
    let mut other = Server::open(Some(moves.main.root()), |key: &str| match key {
        SESSION_VAR => Some("s2".to_owned()),
        SOCKET_VAR => Some("other.sock".to_owned()),
        _ => moves.env()(key),
    });
    let said = call(&mut other, "resolve", json!({ "id": "n5", "note": "x" }));
    assert!(text_of(&said).contains("another session"), "{said}");
}

#[test]
fn new_session_leaves_agent_notes() {
    let (moves, _) = two_agents("agents-new-session");
    moves.send(&moves.linked, "n1", "a1", "mine");
    let cwd = json!({ "cwd": moves.linked });
    moves.hook("SessionStart", "s5", "other.sock", cwd);
    assert_eq!(moves.holder(&moves.linked, "n1"), "a1");
}

/// The binary answers on stdout, and ends well with no state folder to use.
#[test]
fn agent_hook_binary() {
    let (moves, _) = two_agents("agents-binary");
    let root = moves.root.path();
    let ends = transcript(&[ended("all done")]);
    for (word, event) in [("pending", "PostToolUse"), ("register", "SubagentStop")] {
        moves.send(&moves.linked, word, "a1", "over\r\nstdout");
        let mut payload = moves.stop_payload("a1", &moves.linked, &ends, "all done");
        payload["hook_event_name"] = json!(event);
        let payload = payload.to_string();
        let (code, said, wrong) = hook_run(word, &moves.linked, root, &payload, &[]);
        assert_eq!((code, wrong.as_str()), (Some(0), ""));
        let said: Value = serde_json::from_str(&said).expect("JSON");
        assert_eq!(said["hookSpecificOutput"]["hookEventName"], event);
    }
    let payload = Moves::agent_payload("PostToolUse", "a1", "s1", &moves.linked);
    assert_eq!(pending_with(&payload.to_string(), |_| None), None);
}

/// Where an agent's task comes from.
impl Moves {
    fn task_of(&self, agent: &str) -> Option<String> {
        self.agents().get(agent).expect("on record").task
    }

    fn transcript(&self) -> PathBuf {
        self.root.path().join("projects/repo/s1.jsonl")
    }

    /// Write `said` as Claude Code's own file on `agent`.
    fn about(&self, agent: &str, said: &str) {
        let dir = self.transcript().with_extension("").join("subagents");
        fs::create_dir_all(&dir).expect("folder");
        fs::write(dir.join(format!("agent-{agent}.meta.json")), said).expect("write");
    }

    /// The hook after a tool call by `agent`, with its session's transcript.
    fn works(&self, agent: &str, cwd: &Path) {
        let mut payload = Self::agent_payload("PostToolUse", agent, "s1", cwd);
        payload["transcript_path"] = json!(self.transcript());
        self.agent_hook(&payload);
    }

    /// The hook after the call that started `agent`, by the session or by `by`.
    fn starts(&self, agent: &str, by: Option<(&str, &Path)>, task: &str) {
        let main = self.main.root();
        let mut payload = match by {
            Some((by, cwd)) => Self::agent_payload("PostToolUse", by, "s1", cwd),
            None => json!({
                "hook_event_name": "PostToolUse", "session_id": "s1", "cwd": main,
            }),
        };
        payload["tool_name"] = json!("Agent");
        payload["tool_input"] = json!({ "description": task, "prompt": "" });
        payload["tool_response"] = json!({
            "status": "async_launched", "agentId": agent, "description": task,
        });
        assert_eq!(pending_with(&payload.to_string(), self.env()), None);
    }
}

#[test]
fn task_from_start_call() {
    let (moves, _) = two_agents("task-call");
    assert_eq!(moves.task_of("a1"), None);
    moves.starts("a1", None, "Take issue 19");
    moves.starts("a2", Some(("a1", &moves.linked)), "Review the diff");
    assert_eq!(moves.task_of("a1").as_deref(), Some("Take issue 19"));
    assert_eq!(moves.task_of("a2").as_deref(), Some("Review the diff"));
    moves.starts("../a3", None, "Escape");
    moves.starts("a3", None, "Beside its session");
    assert_eq!(moves.agents().list().len(), 2);
}

#[test]
fn task_from_file() {
    let (moves, second) = two_agents("task-file");
    moves.works("a1", &moves.linked);
    assert_eq!(moves.task_of("a1"), None, "named with no file");
    for bad in [
        "",
        "{",
        "[]",
        r#"{"description":7}"#,
        r#"{"agentType":"x"}"#,
    ] {
        moves.about("a1", bad);
        moves.works("a1", &moves.linked);
        assert_eq!(moves.task_of("a1"), None, "named by {bad:?}");
    }
    moves.about(
        "a1",
        r#"{"agentType":"general-purpose","description":"Fix\nit"}"#,
    );
    moves.works("a2", &second);
    assert_eq!(moves.task_of("a2"), None, "named by another's file");
    moves.works("a1", &moves.linked);
    assert_eq!(moves.task_of("a1").as_deref(), Some("Fix it"));

    // Read once: what it says later changes nothing.
    moves.about("a1", r#"{"description":"Another"}"#);
    moves.works("a1", &moves.linked);
    assert_eq!(moves.task_of("a1").as_deref(), Some("Fix it"));
}

/// An agent that shares its session's folder is named as its work first places it.
#[test]
fn task_when_placed() {
    let (moves, second) = by_path("task-placed");
    moves.about("a1", r#"{"description":"Take issue 19"}"#);
    let file = second.join("new.rs");
    fs::write(&file, "").expect("write");
    let mut payload = Moves::agent_payload("PostToolUse", "a1", "s1", moves.main.root());
    payload["tool_name"] = json!("Edit");
    payload["tool_input"] = json!({ "file_path": file });
    payload["transcript_path"] = json!(moves.transcript());
    moves.agent_hook(&payload);
    assert_eq!(moves.place_of("a1"), canonical(&second));
    assert_eq!(moves.task_of("a1").as_deref(), Some("Take issue 19"));
}

/// The note says who has it by the same name.
#[test]
fn claimed_note_named_by_task() {
    let (moves, _) = two_agents("task-claim");
    moves.starts("a1", None, "Take issue 19");
    moves.pin(&moves.linked, "n1");
    let said = moves.agent("PostToolUse", "a1", &moves.linked);
    assert!(said.is_some());
    let holder = moves.store(&moves.linked).holder("n1").expect("read");
    assert_eq!(holder.expect("a holder").name, "Take issue 19");

    // One beside it that reads alike.
    assert_eq!(moves.agent("SubagentStart", "a3333", &moves.linked), None);
    moves.starts("a3333", None, "Take issue 1102");
    moves.pin(&moves.linked, "n2");
    let said = moves.agent("PostToolUse", "a3333", &moves.linked);
    assert!(said.is_some());
    let holder = moves.store(&moves.linked).holder("n2").expect("read");
    assert_eq!(holder.expect("a holder").name, "a333 Take issue 1102");

    // One that reads like a session.
    moves.prompt_titled("s1", moves.main.root(), Some("Review the diff"));
    assert_eq!(moves.agent("SubagentStart", "a4444", &moves.linked), None);
    moves.starts("a4444", None, "Review the diff");
    moves.pin(&moves.linked, "n3");
    let said = moves.agent("PostToolUse", "a4444", &moves.linked);
    assert!(said.is_some());
    let holder = moves.store(&moves.linked).holder("n3").expect("read");
    assert_eq!(holder.expect("a holder").name, "a444 Review the diff");
}

/// Claude Code puts an agent's worktree inside the session's own.
#[test]
fn nested_worktree_agent() {
    let moves = Moves::new("agents-nested");
    // Resolved, as a hook's folder is, but without the prefix git refuses on Windows.
    let main = fs::canonicalize(moves.main.root()).expect("canonical");
    let main = shown(&main);
    let main = Path::new(&main);
    let nested = main.join(".claude/worktrees/agent-a1");
    let path = nested.to_str().expect("UTF-8");
    moves
        .main
        .git(&["worktree", "add", "-q", "-b", "nested", path, "HEAD"]);
    moves.register("SessionStart", "s1", main);
    let folder = main.join("folder");
    fs::create_dir_all(&folder).expect("a folder");
    assert_eq!(moves.agent("PostToolUse", "a2", &folder), None);
    assert!(moves.agents().list().is_empty(), "one beside its session");

    assert_eq!(moves.agent("SubagentStart", "a1", &nested), None);
    moves.send(&nested, "n1", "a1", "look here");
    let said = moves.agent("PostToolUse", "a1", &nested);
    assert!(said.is_some_and(|said| said.contains("look here")));
    assert_eq!(moves.reached(main), ["s1"], "the session moved");
}

/// Agents that work in a worktree their folder does not name.
impl Moves {
    /// The hook after a call of `tool` with `input` by an agent whose folder is its
    /// session's.
    fn step(&self, agent: &str, tool: &str, input: Value) -> Option<String> {
        self.step_from(self.main.root(), agent, tool, input)
    }

    fn step_from(&self, cwd: &Path, agent: &str, tool: &str, input: Value) -> Option<String> {
        let mut payload = Self::agent_payload("PostToolUse", agent, "s1", cwd);
        payload["tool_name"] = json!(tool);
        payload["tool_input"] = input;
        self.agent_hook(&payload)
    }

    fn runs(&self, agent: &str, command: &str) -> Option<String> {
        self.step(agent, "Bash", json!({ "command": command }))
    }

    fn edits(&self, agent: &str, file: &Path) -> Option<String> {
        fs::create_dir_all(file.parent().expect("a folder")).expect("folder");
        fs::write(file, "").expect("write");
        self.step(agent, "Edit", json!({ "file_path": file }))
    }

    /// The worktree the menu shows `agent` in.
    fn place_of(&self, agent: &str) -> Option<PathBuf> {
        let shown = self.agents().shown();
        let found = shown.into_iter().find(|it| it.id == agent)?;
        Some(found.place.workdir)
    }
}

/// `path` as a shell command spells it, Git Bash's too.
fn typed_path(path: &Path) -> String {
    shown(path).replace('\\', "/")
}

fn canonical(path: &Path) -> Option<PathBuf> {
    Some(fs::canonicalize(path).expect("canonical"))
}

/// A session in the main worktree, whose agents start in its folder.
fn by_path(name: &str) -> (Moves, PathBuf) {
    let moves = Moves::new(name);
    let second = moves.second();
    moves.register("SessionStart", "s1", moves.main.root());
    for agent in ["a1", "a2"] {
        assert_eq!(moves.agent("SubagentStart", agent, moves.main.root()), None);
    }
    assert!(moves.agents().list().is_empty());
    (moves, second)
}

#[test]
fn agent_placed_by_edit() {
    let (moves, second) = by_path("path-edit");
    moves.pin(&second, "n1");
    let file = second.join("src/new/file.rs");
    fs::create_dir_all(second.join("src/new")).expect("folder");
    fs::write(&file, "").expect("write");
    let input = json!({ "file_path": file, "content": "" });
    let said = moves.step("a1", "Write", input);
    let said = said.expect("the note pinned where it works");
    let second = canonical(&second).expect("canonical");
    let folder = format!("This is in {}, where you work", shown(&second));
    assert!(said.contains(&folder), "{folder:?} is not in {said}");
    assert_eq!(moves.place_of("a1"), Some(second.clone()));
    assert_eq!(moves.edits("a1", &second.join("a.txt")), None, "told twice");
    assert_eq!(moves.reached(moves.main.root()), ["s1"]);
    assert!(moves.reached(&second).is_empty(), "the session moved");

    let mut server = moves.server(Some("s1"));
    let done = json!({ "id": "n1", "note": "done" });
    let said = call(&mut server, "resolve", done);
    assert_eq!(said["structuredContent"]["found"], true, "{said}");
    assert_eq!(moves.status(&second, "n1"), Status::Resolved);
}

#[test]
fn agent_placed_by_shell() {
    let (moves, second) = by_path("path-shell");
    let (first, second) = (typed_path(&moves.linked), typed_path(&second));
    moves.runs("a1", &format!("cd {first} && cargo build 2>&1 | tail -5"));
    moves.runs("a2", &format!("git -C \"{second}\" commit -qm 'a change'"));
    assert_eq!(moves.place_of("a1"), canonical(&moves.linked));
    assert_eq!(moves.place_of("a2"), canonical(Path::new(&second)));
    // Its folder is the session's all along, and so is that of what it does next.
    moves.runs("a1", "ls");
    assert_eq!(moves.place_of("a1"), canonical(&moves.linked));
}

#[test]
fn reading_places_nobody() {
    let (moves, _) = by_path("path-reads");
    moves.pin(&moves.linked, "n1");
    let first = typed_path(&moves.linked);
    for command in [
        "cd DIR && grep -rn one . | head",
        "cd DIR; git status; git diff > /dev/null; git log --oneline 2>&1",
        "git -C DIR show HEAD; cat DIR/src/lib.rs; sed -n 1,5p DIR/src/lib.rs",
        "git worktree remove DIR; git worktree add DIR",
        "for dir in DIR; do cd $dir && cargo build; done",
    ] {
        assert_eq!(moves.runs("a1", &command.replace("DIR", &first)), None);
        assert_eq!(moves.place_of("a1"), None, "{command}");
    }
    let file = json!({ "file_path": moves.linked.join("src/lib.rs") });
    assert_eq!(moves.step("a1", "Read", file), None);
    let named = json!({ "path": moves.linked });
    assert_eq!(moves.step("a1", "Grep", named.clone()), None);
    // The session's own way to say it, which is not an agent's.
    assert_eq!(moves.step("a1", "mcp__vigia__worktree", named), None);
    assert_eq!(moves.place_of("a1"), None);
    assert_eq!(moves.status(&moves.linked, "n1"), Status::Open);
}

#[test]
fn reads_one_works_another() {
    let (moves, second) = by_path("path-both");
    let (first, other) = (typed_path(&moves.linked), typed_path(&second));
    let mixed = format!("cd {first} && git diff; cat {other}/a.txt; cd {other} && git add -A");
    for _ in 0..3 {
        moves.runs("a1", &format!("cd {first} && git log"));
        moves.runs("a1", &mixed);
        moves.runs("a1", &format!("cat {first}/src/lib.rs"));
        assert_eq!(moves.place_of("a1"), canonical(&second));
    }
}

/// Both report the main worktree, and each has its own place and its own notes.
#[test]
fn two_agents_one_folder() {
    let (moves, second) = by_path("path-two");
    moves.edits("a1", &moves.linked.join("a.txt"));
    moves.edits("a2", &second.join("a.txt"));
    assert_eq!(moves.place_of("a1"), canonical(&moves.linked));
    assert_eq!(moves.place_of("a2"), canonical(&second));
    moves.pin(&second, "n1");
    moves.send(&moves.linked, "n2", "a1", "for the first");
    let first = moves.runs("a1", "true").expect("its note");
    assert!(first.contains("for the first") && !first.contains("n1"));
    assert!(moves.runs("a2", "true").is_some_and(|it| it.contains("n1")));
    assert_eq!(moves.prompt("s1", moves.main.root()), None);
}

#[test]
fn two_worktrees_one_command() {
    let (moves, second) = by_path("path-one-command");
    let both = format!(
        "cd {} && git add -A; cd {} && git add -A",
        typed_path(&moves.linked),
        typed_path(&second)
    );
    moves.runs("a1", &both);
    assert_eq!(moves.place_of("a1"), None);
    moves.edits("a1", &second.join("a.txt"));
    moves.runs("a1", &both);
    moves.runs("a1", &both);
    assert_eq!(moves.place_of("a1"), canonical(&second));
}

/// An agent builds a copy of its worktree to compare with, and stays where it is.
#[test]
fn single_call_elsewhere() {
    let (moves, second) = by_path("path-single");
    let (first, other) = (moves.linked.join("a.txt"), second.join("a.txt"));
    moves.edits("a1", &first);
    for _ in 0..3 {
        moves.edits("a1", &other);
        assert_eq!(moves.place_of("a1"), canonical(&moves.linked));
        moves.runs("a1", "ls");
        moves.edits("a1", &first);
    }
    let files = files_in(moves.agents().dir());
    assert_eq!(files.len(), 1, "left behind: {files:?}");

    // Nor does one that comes with a change of its folder.
    let folder = moves.main.root().join("folder");
    fs::create_dir_all(&folder).expect("a folder");
    let input = json!({ "file_path": other });
    moves.step_from(&folder, "a1", "Edit", input.clone());
    assert_eq!(moves.place_of("a1"), canonical(&moves.linked));
    moves.step_from(&folder, "a1", "Edit", input);
    assert_eq!(moves.place_of("a1"), canonical(&second));
}

/// The second call there moves it, and its notes go along.
#[test]
fn agent_moves_on() {
    let (moves, second) = by_path("path-moves");
    moves.edits("a1", &moves.linked.join("a.txt"));
    moves.send(&moves.linked, "n1", "a1", "sent before it moved");
    moves.pin(&second, "n2");
    let said = moves.edits("a1", &second.join("a.txt"));
    let said = said.expect("the note where it was");
    assert!(said.contains("sent before it moved") && !said.contains("n2"));
    moves.runs("a1", "ls");
    let said = moves.edits("a1", &second.join("b.txt"));
    assert!(said.is_some_and(|it| it.contains("n2")), "the note there");
    assert_eq!(moves.place_of("a1"), canonical(&second));
    assert_eq!(moves.holder(&moves.linked, "n1"), "a1");
    assert_eq!(moves.agent("SubagentStop", "a1", moves.main.root()), None);
    assert_eq!(moves.holder(&moves.linked, "n1"), "s1");
    assert_eq!(moves.holder(&second, "n2"), "s1");
}

/// Back beside its session it is on no record, and the session has its notes.
#[test]
fn agent_returns_beside() {
    let (moves, _) = by_path("path-returns");
    moves.edits("a1", &moves.linked.join("a.txt"));
    moves.send(&moves.linked, "n1", "a1", "one");
    let main = moves.main.root().join("a.txt");
    moves.edits("a1", &main);
    assert_eq!(moves.place_of("a1"), canonical(&moves.linked));
    moves.edits("a1", &main);
    assert_eq!(moves.place_of("a1"), None);
    assert!(files_in(moves.agents().dir()).is_empty());
    assert_eq!(moves.holder(&moves.linked, "n1"), "s1");
}

#[test]
fn nested_worktree_by_path() {
    let (moves, _) = by_path("path-nested");
    let nested = moves.main.root().join(".claude/worktrees/one");
    let path = nested.to_str().expect("UTF-8");
    moves
        .main
        .git(&["worktree", "add", "-q", "-b", "nested", path, "HEAD"]);
    moves.runs("a1", "cd .claude/worktrees/one && git add -A");
    assert_eq!(moves.place_of("a1"), canonical(&nested));
    // One made to compare with and removed again was in the session's.
    moves.edits("a2", &moves.linked.join("a.txt"));
    let gone = "cd .claude/worktrees/gone && cargo build; git worktree remove .";
    for _ in 0..3 {
        moves.runs("a2", gone);
    }
    // Nor is it clear which of the two this builds.
    for _ in 0..3 {
        moves.runs("a2", "gradle -p .claude/worktrees/one test");
    }
    assert_eq!(moves.place_of("a2"), canonical(&moves.linked));
    moves.agent("SubagentStop", "a2", moves.main.root());
    // What is around it is the session's.
    moves.edits("a3", &moves.main.root().join(".claude/settings.json"));
    assert_eq!(moves.place_of("a3"), None);
}

#[test]
fn removed_worktree_agent() {
    let (moves, second) = by_path("path-removed");
    moves.edits("a1", &second.join("a.txt"));
    moves.send(&second, "n1", "a1", "too late");
    moves.agent("PostToolUse", "a1", moves.main.root());
    moves.send(&second, "n2", "a1", "later still");
    fs::remove_dir_all(&second).expect("remove");
    let gone = typed_path(&second);
    moves.runs(
        "a1",
        &format!("cd {gone} && git commit -m x; git worktree prune"),
    );
    assert_eq!(moves.place_of("a1"), None);
    assert!(moves.agents().list().is_empty());
    let next = Lineage::open(&state_of(moves.root.path())).now("a1");
    assert_eq!(next, "s1", "its notes are nobody's");
}

/// One with a worktree of its own is where its folder is, wherever it writes.
#[test]
fn isolated_agent_stays() {
    let (moves, second) = two_agents("path-isolated");
    let main = moves.main.root();
    let session = json!({ "path": main, "agent": true });
    moves.step_from(&moves.linked, "a1", "mcp__vigia__worktree", session);
    assert_eq!(moves.place_of("a1"), canonical(&moves.linked));
    for file in [second.join("a.txt"), main.join("a.txt")] {
        for _ in 0..3 {
            fs::write(&file, "").expect("write");
            let input = json!({ "file_path": file });
            moves.step_from(&moves.linked, "a1", "Edit", input);
            assert_eq!(moves.place_of("a1"), canonical(&moves.linked));
        }
    }
}

#[test]
fn missed_start_by_path() {
    let (moves, second) = by_path("path-missed");
    moves.pin(&second, "n1");
    assert!(moves.edits("a9", &second.join("a.txt")).is_some());
    assert_eq!(moves.place_of("a9"), canonical(&second));
    // Nor is one recorded whose session is not.
    let mut payload = Moves::agent_payload("PostToolUse", "a8", "s8", moves.main.root());
    payload["tool_name"] = json!("Edit");
    payload["tool_input"] = json!({ "file_path": second.join("a.txt") });
    assert!(second.join("a.txt").is_file());
    assert_eq!(moves.agent_hook(&payload), None);
    assert_eq!(moves.place_of("a8"), None);
}

#[test]
fn resumed_agent_place() {
    let (moves, second) = by_path("path-resumed");
    let main = moves.main.root();
    moves.edits("a1", &second.join("a.txt"));
    assert_eq!(moves.agent("SubagentStop", "a1", main), None);
    moves.send(&second, "n1", "a1", "go on with this");
    assert_eq!(moves.agent("SubagentStart", "a1", main), None);
    assert!(moves.agents().get("a1").expect("there").runs());
    let said = moves.runs("a1", "ls").expect("its note");
    assert!(said.contains("go on with this"));
}

/// The session went into a worktree, and an agent works on from where it was.
#[test]
fn session_left_agent() {
    let (moves, second) = by_path("path-left");
    let _ = moves.prompt("s1", &moves.linked);
    moves.edits("a1", &second.join("a.txt"));
    assert_eq!(moves.place_of("a1"), canonical(&second));
    moves.edits("a2", &moves.linked.join("a.txt"));
    assert_eq!(moves.place_of("a2"), None, "it is beside its session");
}

#[test]
fn agent_says_worktree() {
    let (moves, second) = by_path("path-says");
    moves.edits("a1", &moves.linked.join("a.txt"));
    moves.pin(&second, "n1");
    let mut server = moves.server(Some("s1"));
    let named = json!({ "path": second, "agent": true });
    let said = call(&mut server, "worktree", named.clone());
    assert_eq!(said["isError"], false, "{said}");
    assert_eq!(said["structuredContent"]["agent"], true);
    assert_eq!(moves.reached(moves.main.root()), ["s1"]);
    let served = document(&mut server, false);
    let served = served["worktree"].as_str().expect("a worktree");
    assert_eq!(canonical(Path::new(served)), canonical(moves.main.root()));

    // At once, and also from a folder of its own.
    assert!(
        moves
            .step("a1", "mcp__notes__worktree", named.clone())
            .is_some()
    );
    assert_eq!(moves.place_of("a1"), canonical(&second));
    // What it did there before it said where it is now does not count.
    let back = json!({ "path": moves.linked, "agent": true });
    moves.step("a1", "mcp__vigia__worktree", back.clone());
    moves.edits("a1", &second.join("a.txt"));
    moves.edits("a1", &second.join("a.txt"));
    assert_eq!(moves.place_of("a1"), canonical(&second));
    moves.step("a1", "mcp__vigia__worktree", back);
    moves.edits("a1", &second.join("a.txt"));
    assert_eq!(moves.place_of("a1"), canonical(&moves.linked));
    moves.agent("SubagentStart", "a2", &moves.linked);
    moves.step_from(&moves.linked, "a2", "mcp__vigia__worktree", named);
    assert_eq!(moves.place_of("a2"), canonical(&second));
    moves.step_from(&moves.linked, "a2", "Bash", json!({ "command": "ls" }));
    assert_eq!(moves.place_of("a2"), canonical(&second));

    for wrong in [
        json!({ "path": second, "agent": "yes" }),
        json!({ "path": "relative", "agent": true }),
        json!({ "path": moves.root.path(), "agent": true }),
    ] {
        let said = call(&mut server, "worktree", wrong.clone());
        assert_eq!(said["isError"], true, "{said}");
        moves.step("a3", "mcp__vigia__worktree", wrong);
        assert_eq!(moves.place_of("a3"), None);
    }
}

#[test]
fn other_repository_ignored() {
    let (moves, second) = by_path("path-other");
    let other = Scratch::new("path-other-repository");
    let file = other.root().join("a.txt");
    moves.edits("a1", &file);
    assert_eq!(moves.place_of("a1"), None);
    // Nor does it make work in one worktree unclear.
    let command = format!(
        "cd {} && git commit -m x; cd {} && cargo test",
        typed_path(other.root()),
        typed_path(&second)
    );
    moves.runs("a1", &command);
    assert_eq!(moves.place_of("a1"), canonical(&second));
}
