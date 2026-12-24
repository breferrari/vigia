//! A press on the scrollbar of a large source file, in the real binary.
//! `SPEC.md` §6, the lines a row waits for.
#![cfg(unix)]

#[path = "pty/mod.rs"]
mod pty;
#[path = "../../vigia-core/tests/support/mod.rs"]
mod support;

use std::io::Write;
use std::process::Command;
use std::time::Duration;

use support::{Scratch, TempDir};

/// The rows come plain, and the pane asks for their colours itself: nothing is
/// pressed and nothing on disk moves after the jump.
#[test]
fn jump_is_coloured() {
    let scratch = Scratch::new("jump-coloured");
    scratch.write("a.txt", "first\n");
    scratch.commit_all("first");
    let lines: String = (0..4_000)
        .map(|n| format!("let v = compute(\"s{n:04}\");\n"))
        .collect();
    scratch.write("large.rs", lines);
    let scratch = scratch.settled();
    let home = TempDir::new("jump-home");
    let mut command = Command::new(env!("CARGO_BIN_EXE_vigia"));
    command
        .arg(scratch.root())
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", home.path().join("config"))
        .env("XDG_STATE_HOME", home.path().join("state"))
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor")
        .env("VIGIA_UPDATE", "off")
        .env("VIGIA_PICTURES", "halfblocks")
        .env_remove("TMUX");
    let (_child, mut master) = pty::start(
        command,
        &pty::Script {
            size: Some((80, 40, 640, 640)),
            ..Default::default()
        },
    );
    let limit = Duration::from_secs(20);
    let mut seen = Vec::new();
    // The top in its colours, so the grammar is compiled and keys are read.
    pty::read_until(&mut master, &mut seen, "m\"s00", limit);
    master
        .write_all(b"\x1b[<0;80;24M\x1b[<0;80;24m")
        .expect("press the scrollbar");
    // Plain, the string follows the text before it. In colour, its own code.
    pty::read_until(&mut master, &mut seen, "compute(\"s2", limit);
    pty::read_until(&mut master, &mut seen, "m\"s2", limit);
}
