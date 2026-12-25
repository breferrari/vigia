//! `vigia [path]` — watch a working tree's diff until you stop looking.

#![deny(unsafe_code)]
#![cfg_attr(not(test), warn(clippy::unwrap_used))]

use std::ffi::OsString;
use std::path::Path;
use std::process::ExitCode;

use vigia::{Request, VERSION};

fn main() -> ExitCode {
    // Before any thread exists, in every mode.
    vigia::install_abort_hook();
    // Before any watcher, so FSEvents has room for every watched root.
    vigia::limits::raise_open_files();
    // Everything after the program name, so the classifier can see how *many*
    // there are. Passing it one argument is what let `vigia . --colour=never`
    // run: a function handed a single argument cannot notice a second.
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();

    // The classification is `vigia::request_for` rather than a test on these strings,
    // because the surface it decides is one B6 rules on and spec §7 wants it where
    // a test can reach it.
    match vigia::request_for(&args) {
        // Before anything else happens. No terminal is taken, no repository is
        // opened, and nothing is watched, which is exactly what makes this not
        // the kind of flag B6 forbids.
        Request::Version => {
            println!("vigia {VERSION}");
            ExitCode::SUCCESS
        }
        // A server rather than a pane: no terminal is taken and there is no
        // frame it can change, which is what keeps it outside B6's count.
        Request::Mcp => {
            vigia::sweep_displaced();
            vigia::mcp::serve()
        }
        // The server's own two words, which a hook runs and a reader does not.
        Request::McpRegister => vigia::mcp::register(),
        Request::McpPending => vigia::mcp::pending(),
        Request::NoSuchOption => {
            eprintln!("vigia: no such option. {USAGE}");
            ExitCode::FAILURE
        }
        Request::NoSuchWord => {
            eprintln!("vigia: mcp has no such word. {WORDS}");
            ExitCode::FAILURE
        }
        Request::TooManyArguments => {
            eprintln!("vigia: got {} arguments. {USAGE}", args.len());
            ExitCode::FAILURE
        }
        // The default path lives here, with the other dispatch, because
        // `request_for` answers what was *asked* and an absent argument is not a
        // different question.
        Request::Watch => {
            vigia::sweep_displaced();
            let path = args.first().map_or(Path::new("."), Path::new);
            match vigia::run(path) {
                Ok(()) => ExitCode::SUCCESS,
                // The terminal is already restored: the session guard is inside
                // `run` and drops before this line.
                Err(e) => {
                    eprintln!("vigia: {e}");
                    ExitCode::FAILURE
                }
            }
        }
    }
}

/// The one-line surface description both refusals end with.
const USAGE: &str = "It takes one optional path, or the word mcp, and --version \
                     (or -V) is the only option. `vigia .` watches this tree; \
                     `vigia mcp` serves its notes to the agent.";

/// The server's own words, named where somebody has just mistyped one.
const WORDS: &str = "`vigia mcp` serves the notes over stdio; `vigia mcp register` records this \
                     session's socket from a hook and `vigia mcp pending` says how many notes are \
                     open.";
