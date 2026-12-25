//! What each fuzz target runs, shared with the replay of what they found.

use std::panic::PanicHookInfo;
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;
use std::time::UNIX_EPOCH;

use ratatui_image::picker::cap_parser::Parser;
use vigia::mcp::{Server, hook_payload, hooked};
use vigia::pictures::fuzz::draw;
use vigia_core::fuzz::{pointer, pointer_text, side};
use vigia_core::{Note, Side, Status, Store};

pub const PDF: &str = "%PDF-1.4
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 24 24] /Contents 4 0 R >> endobj
4 0 obj << /Length 10 >> stream
0 0 9 9 re f
endstream endobj
5 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 24 24] /Contents 4 0 R >> endobj
trailer << /Root 1 0 R >>
%%EOF
";

/// Whether the panic is in vigia's own code, where even a contained one is a
/// defect.
pub fn ours(info: &PanicHookInfo<'_>) -> bool {
    info.location()
        .is_some_and(|at| at.file().replace('\\', "/").contains("crates/vigia"))
}

/// Whether a picture target drew its input.
pub fn run(target: &str, bytes: &[u8]) -> bool {
    match target {
        "raster" => draw("input.tga", None, bytes),
        "svg" => draw("input.svg", None, bytes),
        // Equal sides walk every page, and a different old one picks a page.
        "pdf" => {
            draw("input.pdf", Some(bytes), bytes) | draw("input.pdf", Some(PDF.as_bytes()), bytes)
        }
        "svg_size" => side("input.svg", bytes).is_some(),
        "lfs" => {
            let read = pointer(bytes);
            if let Some((oid, size)) = &read {
                assert_eq!(pointer(pointer_text(oid, *size).as_bytes()), read);
            }
            false
        }
        "wire" => {
            wire(bytes);
            false
        }
        "terminal" => {
            let _ = vigia::background_of(bytes);
            let _ = vigia::colours_of(bytes);
            let mut parser = Parser::new();
            for next in String::from_utf8_lossy(bytes).chars() {
                let _ = parser.push(next);
            }
            false
        }
        _ => panic!("no target {target}"),
    }
}

fn wire(bytes: &[u8]) {
    static TREE: OnceLock<PathBuf> = OnceLock::new();
    let tree = TREE.get_or_init(repository);
    let state = tree.with_file_name("state");
    let _ = std::fs::remove_dir_all(&state);
    let env = |name: &str| (name == "XDG_STATE_HOME").then(|| state.display().to_string());
    let root = vigia::state_root(false, env).expect("a state root");
    let store = Store::open(&root, tree).expect("a store");
    store.put(&note()).expect("a note");
    let mut server = Server::open(Some(tree), env);
    for line in String::from_utf8_lossy(bytes).lines() {
        let _ = server.handle(line);
        let _ = hooked(&hook_payload(line), |_| Some("x".to_owned()));
    }
}

fn repository() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("vigia-fuzz-wire-{}", std::process::id()));
    let tree = dir.join("tree");
    std::fs::create_dir_all(&tree).expect("a scratch folder");
    let made = Command::new("git").args(["init", "-q"]).arg(&tree).status();
    assert!(made.is_ok_and(|status| status.success()), "git init");
    std::fs::write(tree.join("a.rs"), "one\ntwo\n").expect("a scratch file");
    tree
}

fn note() -> Note {
    Note {
        id: "n-1".to_owned(),
        path: "a.rs".to_owned(),
        side: Side::New,
        line: 1,
        text: "one".to_owned(),
        first: None,
        body: "why".to_owned(),
        status: Status::Open,
        reply: None,
        written: UNIX_EPOCH,
    }
}
