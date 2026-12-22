//! `SPEC.md` §11.2 B24: what Claude Code has of the notes' setup, and adding
//! the rest. Every case runs in a scratch folder, never on a real setup.

#[path = "../../vigia-core/tests/support/mod.rs"]
mod support;

use std::fs;
use std::io;
use std::path::PathBuf;

use serde_json::{Value, json};
use vigia::post::Advice;
use vigia::setup::{Files, Fixed, Hook, Setup, add_server, fix, read, registered};
use vigia_core::Registry;

use support::{TempDir, fresh_registration};

const UNIX: bool = false;
const WINDOWS: bool = true;

/// The documented setup, with the hooks every platform has.
const STANDARD: &str = r#"{
  "hooks": {
    "SessionStart": [
      { "hooks": [{ "type": "command", "command": "vigia mcp register" }] }
    ],
    "SessionEnd": [
      { "hooks": [{ "type": "command", "command": "vigia mcp register" }] }
    ],
    "UserPromptSubmit": [
      { "hooks": [{ "type": "command", "command": "vigia mcp pending" }] }
    ]
  }
}
"#;

/// [`STANDARD`] with the hooks a press adds to it, everything else as it was.
fn with_added() -> String {
    let added = [
        ("CwdChanged", "register"),
        ("SubagentStart", "register"),
        ("SubagentStop", "register"),
        ("PostToolUse", "pending"),
    ]
    .map(|(event, word)| {
        format!(
            ",\n    \"{event}\": [\n      {{ \"hooks\": [{{ \"type\": \"command\", \
             \"command\": \"vigia mcp {word}\" }}] }}\n    ]"
        )
    });
    STANDARD.replace("\n  }\n}\n", &format!("{}\n  }}\n}}\n", added.concat()))
}

/// The hooks for the agents a session starts, in the order a press adds them.
const AGENTS: [Hook; 3] = [Hook::AgentStart, Hook::AgentStop, Hook::AgentStep];

/// `hooks`, then [`AGENTS`].
fn and_agents(hooks: &[Hook]) -> Vec<Hook> {
    [hooks, &AGENTS].concat()
}

/// A home, a Claude Code folder and a project, all scratch.
struct Place {
    dir: TempDir,
    files: Files,
}

impl Place {
    fn new(name: &str) -> Self {
        let dir = TempDir::new(name);
        for folder in ["home", "claude", "project/.claude"] {
            fs::create_dir_all(dir.path().join(folder)).expect("a folder");
        }
        let at = |name: &str| dir.path().join(name).display().to_string();
        let (home, claude) = (at("home"), at("claude"));
        let files = Files::of(&dir.path().join("project"), UNIX, |name| match name {
            "HOME" => Some(home.clone()),
            "CLAUDE_CONFIG_DIR" => Some(claude.clone()),
            _ => None,
        })
        .expect("a home");
        Self { dir, files }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn put(&self, name: &str, text: &str) {
        let path = self.path(name);
        fs::create_dir_all(path.parent().expect("a parent")).expect("a folder");
        fs::write(path, text).expect("write");
    }

    fn served(&self) {
        self.put(
            "claude/.claude.json",
            r#"{"mcpServers":{"vigia":{"command":"vigia","args":["mcp"]}}}"#,
        );
    }

    fn settings(&self) -> String {
        fs::read_to_string(&self.files.settings).expect("read settings")
    }

    fn read(&self, windows: bool) -> Setup {
        read(&self.files, windows, false)
    }

    fn fix(&self, windows: bool) -> Fixed {
        fix(&self.files, windows, false, || Ok(()))
    }
}

fn lines(setup: &Setup) -> [bool; 4] {
    [setup.reads, setup.reaches, setup.mentions, setup.follows]
}

fn with_command(event: &str, handler: &Value) -> String {
    json!({ "hooks": { event: [{ "hooks": [handler] }] } }).to_string()
}

#[test]
fn files_found() {
    let at = |vars: &'static [(&str, &str)], windows| {
        Files::of(&PathBuf::from("w"), windows, move |name| {
            let found = vars.iter().find(|(key, _)| *key == name);
            found.map(|(_, value)| (*value).to_owned())
        })
        .map(|files| (files.settings, files.state))
    };
    let home = PathBuf::from("h");
    assert_eq!(
        at(&[("HOME", "h")], UNIX),
        Some((
            home.join(".claude").join("settings.json"),
            home.join(".claude.json")
        ))
    );
    assert_eq!(
        at(&[("USERPROFILE", "h"), ("HOME", "other")], WINDOWS),
        Some((
            home.join(".claude").join("settings.json"),
            home.join(".claude.json")
        ))
    );
    let moved = PathBuf::from("c");
    assert_eq!(
        at(&[("HOME", "h"), ("CLAUDE_CONFIG_DIR", "c")], UNIX),
        Some((moved.join("settings.json"), moved.join(".claude.json")))
    );
    assert_eq!(at(&[("HOME", "")], UNIX), None);
}

#[test]
fn lines_by_platform() {
    let place = Place::new("setup-lines");
    let bare = place.read(UNIX);
    assert_eq!(
        (lines(&bare), bare.value()),
        ([false; 4], "not set up".into())
    );

    place.served();
    place.put("claude/settings.json", STANDARD);
    let unix = place.read(UNIX);
    assert_eq!(
        (lines(&unix), unix.value()),
        ([true, true, true, false], "1 to fix".into()),
        "a `cd` into another worktree is followed only with CwdChanged"
    );
    assert!(unix.delivers(), "a session gets its notes without these");
    assert_eq!(place.fix(UNIX).hooks, and_agents(&[Hook::Moved]));
    assert_eq!(place.settings(), with_added(), "the press changed more");
    let unix = place.read(UNIX);
    assert_eq!((lines(&unix), unix.value()), ([true; 4], "ready".into()));
    assert!(unix.ready() && !unix.fixable());

    place.put("claude/settings.json", STANDARD);
    let windows = place.read(WINDOWS);
    assert_eq!(
        (lines(&windows), windows.value()),
        ([true, true, true, false], "1 to fix".into())
    );

    let fixed = place.fix(WINDOWS);
    assert_eq!(fixed.hooks, and_agents(&[Hook::Moved, Hook::Tool]));
    assert!(
        !fixed.needs_new_session(),
        "open sessions have this already"
    );
    assert!(place.read(WINDOWS).ready());
}

#[test]
fn server_forms() {
    let place = Place::new("setup-server");
    let project = place.path("project").display().to_string();
    let server = |command: &str, args: &[&str]| json!({ "mcpServers": { "any": { "command": command, "args": args } } });
    for (command, args, counts) in [
        ("vigia", &["mcp"][..], true),
        ("/opt/bin/vigia", &["mcp"], true),
        (r"C:\bin\vigia.exe", &["mcp"], true),
        ("cmd", &["/c", "vigia mcp"], true),
        ("vigia", &[], false),
        ("vigia", &["mcp", "pending"], false),
        ("not-vigia", &["mcp"], false),
    ] {
        let entry = server(command, args);
        place.put("claude/.claude.json", &entry.to_string());
        assert_eq!(place.read(UNIX).reads, counts, "{command} {args:?}");
    }
    let entry = server("vigia", &["mcp"]);
    let local = json!({ "projects": { project.clone(): entry } });
    place.put("claude/.claude.json", &local.to_string());
    assert!(place.read(UNIX).reads, "a local server did not count");
    let [slashed, turned] = [project.replace('\\', "/"), project.replace('/', "\\")];
    for spelling in [&slashed, &turned] {
        let one = json!({ "projects": { spelling.clone(): entry } });
        place.put("claude/.claude.json", &one.to_string());
        assert!(place.read(UNIX).reads, "{spelling} did not count");
    }
    let twice = json!({ "projects": { slashed.clone(): {}, turned.clone(): entry } });
    place.put("claude/.claude.json", &twice.to_string());
    let turned_first = place.read(UNIX).reads;
    let twice = json!({ "projects": { slashed.clone(): entry, turned.clone(): {} } });
    place.put("claude/.claude.json", &twice.to_string());
    assert!(
        turned_first && place.read(UNIX).reads,
        "one spelling hid the other's server"
    );
    let other = json!({ "projects": { "/elsewhere": entry } });
    place.put("claude/.claude.json", &other.to_string());
    assert!(!place.read(UNIX).reads, "another project's server counted");
    place.put("project/.mcp.json", &entry.to_string());
    assert!(place.read(UNIX).reads, "the project's server did not count");
}

#[test]
fn hook_forms() {
    let place = Place::new("setup-hooks");
    place.put(
        "home/.claude/hooks/pending.sh",
        "#!/bin/sh\nvigia mcp pending || exit 0\n",
    );
    place.put("claude/hooks/pending.sh", "vigia mcp pending\n");
    place.put("project/.claude/pending.sh", "exec vigia mcp pending\n");
    place.put("home/comment.sh", "# vigia mcp pending\ntrue\n");
    place.put("home/my hooks/pending.sh", "vigia mcp pending\n");
    let absolute = place.path("claude/hooks/pending.sh").display().to_string();
    for (command, counts) in [
        ("vigia mcp pending", true),
        ("/usr/local/bin/vigia mcp pending", true),
        (r#""C:\Program Files\vigia.exe" mcp pending"#, true),
        ("command -v vigia && vigia mcp pending", true),
        ("bash ~/.claude/hooks/pending.sh", true),
        ("$HOME/.claude/hooks/pending.sh", true),
        (r#"bash "${HOME}/my hooks/pending.sh""#, true),
        ("$CLAUDE_CONFIG_DIR/hooks/pending.sh", true),
        (r#""$CLAUDE_PROJECT_DIR"/.claude/pending.sh"#, true),
        (absolute.as_str(), true),
        ("~/comment.sh", false),
        ("~/gone.sh", false),
        ("vigia mcp register", false),
        ("vigia mcp", false),
    ] {
        let handler = json!({ "type": "command", "command": command });
        place.put(
            "claude/settings.json",
            &with_command("UserPromptSubmit", &handler),
        );
        assert_eq!(place.read(UNIX).mentions, counts, "{command}");
    }
    let held = json!({ "type": "command", "command": "vigia mcp pending", "if": "Bash(*)" });
    place.put(
        "claude/settings.json",
        &with_command("UserPromptSubmit", &held),
    );
    assert!(!place.read(UNIX).mentions, "a hook that never runs counted");
    let mut script = b"vigia mcp pending\n# \xff\n".to_vec();
    script.resize(70 * 1024, b'#');
    fs::write(place.path("home/long.sh"), script).expect("write");
    let long = json!({ "type": "command", "command": "~/long.sh" });
    place.put(
        "claude/settings.json",
        &with_command("UserPromptSubmit", &long),
    );
    assert!(place.read(UNIX).mentions, "a long script did not count");

    let split = json!({ "type": "command", "command": "vigia", "args": ["mcp", "pending"] });
    for file in ["settings.json", "settings.local.json"] {
        fs::remove_file(place.path("claude/settings.json")).ok();
        let name = format!("project/.claude/{file}");
        place.put(&name, &with_command("UserPromptSubmit", &split));
        assert!(
            place.read(UNIX).mentions,
            "{file} of the project did not count"
        );
        fs::remove_file(place.path(&name)).expect("remove");
    }
}

#[test]
fn partial_matchers() {
    let place = Place::new("setup-matchers");
    let group = |matcher: &str| json!({ "matcher": matcher, "hooks": [{ "type": "command", "command": "vigia mcp register" }] });
    for (start, tools, wanted) in [
        ("", &["EnterWorktree|ExitWorktree"][..], [true, true]),
        ("*", &["EnterWorktree", "ExitWorktree"], [true, true]),
        ("startup", &["EnterWorktree"], [false, false]),
        ("startup|resume|clear|compact", &["Bash"], [false, false]),
        (
            "startup, resume, clear, compact, fork",
            &["^(EnterWorktree|ExitWorktree)$"],
            [true, true],
        ),
        // With any other character it is a pattern, where `,` and a space are literal.
        (
            "^startup, resume, clear, compact, fork$",
            &["(EnterWorktree | ExitWorktree)"],
            [false, false],
        ),
        (
            "startup, resume, clear, compact, fork, x.*",
            &["EnterWorktree, ExitWorktree, mcp__.*"],
            [false, false],
        ),
        (
            "^startup$|^resume$|^clear$|^compact$|^fork$",
            &["(EnterWorktree)|(ExitWorktree)"],
            [true, true],
        ),
        ("", &["*"], [true, true]),
        ("", &[], [true, false]),
    ] {
        let mut tools: Vec<Value> = tools.iter().map(|one| group(one)).collect();
        tools.push(json!({ "hooks": [{ "type": "command", "command": "vigia mcp pending" }] }));
        let settings = json!({ "hooks": {
            "SessionStart": [group(start)],
            "SessionEnd": [group("")],
            // Claude Code ignores a matcher on these two.
            "CwdChanged": [group("x")],
            "SubagentStart": [group("*")],
            "SubagentStop": [group("")],
            "UserPromptSubmit": [{ "matcher": "x", "hooks": [
                { "type": "command", "command": "vigia mcp pending" }
            ] }],
            "PostToolUse": tools,
        }});
        place.put("claude/settings.json", &settings.to_string());
        let setup = place.read(WINDOWS);
        assert_eq!([setup.reaches, setup.follows], wanted, "{settings}");
        assert!(setup.mentions, "{settings}");
    }
}

#[test]
fn hooks_off() {
    let place = Place::new("setup-off");
    let off = STANDARD.replacen('{', "{\n  \"disableAllHooks\": true,", 1);
    place.put("claude/settings.json", &off);
    let setup = read(&place.files, UNIX, true);
    assert_eq!(
        (lines(&setup), setup.value()),
        ([false; 4], "hooks off".into())
    );
    // A press adds the server and leaves the hooks off, so no note would follow.
    assert_eq!(Advice::of(&setup, true), Advice::None);
    let fixed = place.fix(UNIX);
    assert!(fixed.server && fixed.hooks.is_empty(), "{fixed:?}");
    assert_eq!(place.settings(), off, "the settings were written");

    // The project's word wins over the user's.
    place.put(
        "project/.claude/settings.json",
        r#"{"disableAllHooks": false}"#,
    );
    assert!(place.read(UNIX).reaches);
}

#[test]
fn live_session_counts() {
    let place = Place::new("setup-live");
    let registry =
        Registry::open(&place.path("state"), &place.path("project")).expect("a registry");
    let there = |_: &str| Ok(());
    assert!(!registered(&registry, there), "an empty registry counted");
    registry
        .put(&fresh_registration("one", "socket"))
        .expect("register");
    assert!(registered(&registry, there));
    assert!(
        !registered(&registry, |_| Err(io::Error::from(
            io::ErrorKind::ConnectionRefused
        ))),
        "a session that does not answer counted"
    );

    let setup = read(&place.files, UNIX, true);
    assert_eq!(lines(&setup), [false, true, false, true]);
    let fixed = fix(&place.files, UNIX, true, || Ok(()));
    assert_eq!(
        fixed.hooks,
        [Hook::Prompt],
        "a hook a plugin supplies was added again"
    );
}

#[test]
fn live_session_by_prompt() {
    // The prompt hook registers a session too, so where a file holds that one
    // a session that answers says nothing about the end hook.
    let place = Place::new("setup-live-prompt");
    place.served();
    let hook = |word: &str| json!([{ "hooks": [{ "type": "command", "command": format!("vigia mcp {word}") }] }]);
    let (register, pending) = (hook("register"), hook("pending"));
    for (present, reaches, added) in [
        (
            json!({ "UserPromptSubmit": pending }),
            false,
            &[Hook::Start, Hook::End, Hook::Moved][..],
        ),
        (
            json!({ "UserPromptSubmit": pending, "SessionStart": register }),
            false,
            &[Hook::End, Hook::Moved],
        ),
        (
            json!({ "SessionStart": register }),
            false,
            &[Hook::End, Hook::Prompt, Hook::Moved],
        ),
        (
            json!({ "UserPromptSubmit": pending, "SessionEnd": register }),
            true,
            &[Hook::Moved],
        ),
    ] {
        let text = json!({ "hooks": present }).to_string();
        place.put("claude/settings.json", &text);
        assert_eq!(read(&place.files, UNIX, true).reaches, reaches, "{present}");
        let fixed = fix(&place.files, UNIX, true, || Ok(()));
        assert_eq!(fixed.hooks, and_agents(added), "{present}");
        assert!(read(&place.files, UNIX, true).ready(), "{present}");
    }
}

#[test]
fn fix_from_nothing() {
    let place = Place::new("setup-nothing");
    fs::remove_dir_all(place.path("claude")).expect("remove");
    let fixed = place.fix(UNIX);
    assert!(fixed.server && fixed.needs_new_session(), "{fixed:?}");
    assert_eq!(
        fixed.hooks,
        and_agents(&[Hook::Start, Hook::End, Hook::Prompt, Hook::Moved])
    );
    let wanted = with_added();
    assert_eq!(
        place.settings(),
        wanted,
        "not laid out as docs/NOTES.md has it"
    );

    place.served();
    let again = place.fix(UNIX);
    assert_eq!(again, Fixed::default(), "a second press added something");
    assert_eq!(place.settings(), wanted);
}

/// Set for the copy of this test that presses.
const CHILD: &str = "VIGIA_SETUP_CHILD";

/// The whole press, with the `claude` that `PATH` finds. In a process of its
/// own: the environment is the process's, and the other tests share it.
#[test]
fn press_runs_claude() {
    if std::env::var_os(CHILD).is_some() {
        let project = std::env::current_dir().expect("a folder");
        let files = Files::of(&project, cfg!(windows), |name| std::env::var(name).ok());
        let files = files.expect("a home");
        let fixed = fix(&files, cfg!(windows), false, add_server);
        assert!(fixed.server && fixed.refused.is_empty(), "{fixed:?}");
        let setup = read(&files, cfg!(windows), false);
        assert!(setup.ready() && !setup.fixable(), "{setup:?}");
        return;
    }
    let place = Place::new("setup-press");
    // As npm installs it on Windows, where only its full name is found.
    let name = if cfg!(windows) {
        "claude.cmd"
    } else {
        "claude"
    };
    let servers = r#"{"mcpServers":{"vigia":{"command":"vigia","args":["mcp"]}}}"#;
    let script = if cfg!(windows) {
        format!(
            "@echo off\r\n\
             echo %*>\"%CLAUDE_CONFIG_DIR%\\args\"\r\n\
             echo {servers}>\"%CLAUDE_CONFIG_DIR%\\.claude.json\"\r\n"
        )
    } else {
        format!(
            "#!/bin/sh\n\
             echo \"$*\" > \"$CLAUDE_CONFIG_DIR/args\"\n\
             echo '{servers}' > \"$CLAUDE_CONFIG_DIR/.claude.json\"\n"
        )
    };
    place.put(&format!("bin/{name}"), &script);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::Permissions::from_mode(0o755);
        fs::set_permissions(place.path("bin/claude"), mode).expect("chmod");
    }
    let ran = std::process::Command::new(std::env::current_exe().expect("this test"))
        .args(["--exact", "press_runs_claude", "--nocapture"])
        .current_dir(place.path("project"))
        .env(CHILD, "1")
        .env("PATH", place.path("bin"))
        .env("HOME", place.path("home"))
        .env("USERPROFILE", place.path("home"))
        .env("CLAUDE_CONFIG_DIR", place.path("claude"))
        .output()
        .expect("run");
    let said = String::from_utf8_lossy(&ran.stdout) + String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "{said}");
    assert!(said.contains("1 passed"), "the press never ran: {said}");
    let args = fs::read_to_string(place.path("claude/args")).expect("claude never ran");
    assert_eq!(args.trim(), "mcp add --scope user vigia -- vigia mcp");
}

#[test]
fn in_use() {
    // By its folder, or by a `claude` on `PATH`.
    let place = Place::new("setup-in-use");
    let with = |path: &str| {
        let path = path.to_owned();
        move |name: &str| (name == "PATH").then(|| path.clone())
    };
    let bin = place.path("bin").display().to_string();
    let found = |windows| place.files.in_use(windows, with(&bin));
    assert!(found(UNIX), "its folder is there");
    fs::remove_dir_all(place.path("claude")).expect("remove");
    assert!(!found(UNIX) && !found(WINDOWS), "nothing of it is there");
    place.put("bin/claude.txt", "");
    assert!(!found(UNIX), "another file on `PATH`");
    place.put("bin/claude.cmd", "");
    assert!(found(WINDOWS) && !found(UNIX));
    place.put("bin/claude", "");
    assert!(found(UNIX));
    assert!(!place.files.in_use(UNIX, |_| None), "with no `PATH`");
}

#[test]
fn half_present() {
    // Only what is missing is added, and an open session picks up every hook.
    let place = Place::new("setup-half");
    place.served();
    let hook = |word: &str| json!([{ "hooks": [{ "type": "command", "command": format!("vigia mcp {word}") }] }]);
    for (present, added) in [
        (
            json!({ "SessionStart": hook("register"), "CwdChanged": hook("register") }),
            &[Hook::End, Hook::Prompt][..],
        ),
        (
            json!({ "SessionEnd": hook("register"), "UserPromptSubmit": hook("pending") }),
            &[Hook::Start, Hook::Moved],
        ),
    ] {
        place.put(
            "claude/settings.json",
            &json!({ "hooks": present }).to_string(),
        );
        let fixed = place.fix(UNIX);
        assert!(!fixed.server);
        assert_eq!(fixed.hooks, and_agents(added), "{present}");
        assert!(!fixed.needs_new_session(), "{present}");
    }
}

#[test]
fn layout_kept() {
    let place = Place::new("setup-layout");
    place.served();
    for before in [
        "{\n\t\"zeta\": 1,\n\t\"alpha\": [ 1,2 ],\n\n\t\"text\": \"a \\\"}, {\\\" b\"\n}",
        "{\r\n    \"model\": \"x\",\r\n    \"hooks\": {}\r\n}\r\n",
        r#"{"b":1.50,"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"mine"}]}]},"a":2}"#,
        "{ \"hooks\": { \"Stop\": [ ] }, \"é\": \"ü\" }\n",
        "{\"hooks\": {\"Stop\": []}, \"hooks\": {\"SessionEnd\": []}}",
        "{}",
    ] {
        place.put("claude/settings.json", before);
        assert_eq!(place.fix(UNIX).refused, Vec::<String>::new(), "{before}");
        let after = place.settings();
        assert!(place.read(UNIX).ready(), "{after}");
        // Every byte there was is still there, in order.
        let mut rest = after.chars();
        let kept = before
            .chars()
            .filter(|letter| !letter.is_whitespace())
            .all(|letter| rest.any(|one| one == letter));
        assert!(kept, "{before}\nbecame\n{after}");
        let (was, mut now): (Value, Value) = (
            serde_json::from_str(before).expect("json"),
            serde_json::from_str(&after).expect("json"),
        );
        for (key, value) in was.as_object().expect("an object") {
            if key != "hooks" {
                assert_eq!(now[key].take(), *value, "{key} changed");
            }
        }
        assert_eq!(
            before.contains("\r\n"),
            after.contains("\r\n"),
            "the line ends changed"
        );
        assert!(
            !before.contains("\r\n") || !after.replace("\r\n", "").contains('\n'),
            "line ends are mixed"
        );
        assert!(
            !before.contains("mine") || after.contains("mine"),
            "another tool's hook went"
        );
    }
}

#[test]
fn unreadable_kept() {
    let place = Place::new("setup-refused");
    for before in [
        "{\n  // mine\n  \"model\": \"x\"\n}",
        "{\n  /* mine */\n  \"model\": \"x\"\n}",
        "{\"model\": \"x\",}",
        "\u{feff}{\"model\": \"x\"}",
        "{\"model\": ",
        "[]",
        "{\"hooks\": []}",
        "{\"hooks\": {\"SessionStart\": {}}}",
    ] {
        place.put("claude/settings.json", before);
        let fixed = place.fix(UNIX);
        assert!(fixed.hooks.is_empty(), "{before} was written");
        assert!(
            fixed.refused.len() == 1 && fixed.refused[0].starts_with("settings.json"),
            "{before}: {:?}",
            fixed.refused
        );
        assert_eq!(place.settings(), before);
    }
    place.put("claude/settings.json", "{\n  // mine\n}");
    assert_eq!(
        place.read(UNIX).trouble.as_deref(),
        Some("settings.json does not parse, line 2")
    );
    let left = fs::read_dir(place.path("claude")).expect("list").count();
    assert_eq!(left, 1, "a temp file was left behind");
}

#[test]
fn server_refusal() {
    // The hooks still land when the server cannot be added.
    let place = Place::new("setup-server-refused");
    let fixed = fix(&place.files, UNIX, false, || {
        Err("claude is not on PATH".into())
    });
    assert!(!fixed.server && !fixed.hooks.is_empty());
    assert_eq!(fixed.refused, ["claude is not on PATH"]);

    let mut asked = false;
    place.served();
    fix(&place.files, UNIX, false, || {
        asked = true;
        Ok(())
    });
    assert!(!asked, "a server that is there was added again");
}

#[cfg(unix)]
mod unix {
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    use std::process::Command;
    use std::time::{Duration, Instant};

    use vigia::setup::{Refused, answer};

    use super::*;

    #[test]
    fn mode_and_link_kept() {
        let place = Place::new("setup-link");
        place.put("dotfiles/settings.json", "{}");
        let real = place.path("dotfiles/settings.json");
        fs::set_permissions(&real, fs::Permissions::from_mode(0o600)).expect("mode");
        symlink(&real, &place.files.settings).expect("link");
        assert!(!place.fix(UNIX).hooks.is_empty());
        assert!(
            fs::symlink_metadata(&place.files.settings)
                .expect("stat")
                .is_symlink(),
            "the link was replaced"
        );
        let mode = fs::metadata(&real).expect("stat").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);

        fs::set_permissions(&real, fs::Permissions::from_mode(0o400)).expect("mode");
        let before = place.settings();
        let fixed = fix(&place.files, WINDOWS, false, || Ok(()));
        assert_eq!(fixed.refused, ["settings.json: it is read-only"]);
        assert_eq!(place.settings(), before);
    }

    #[test]
    fn no_permission() {
        let place = Place::new("setup-permission");
        place.served();
        place.put("claude/settings.json", "{}");
        let folder = place.path("claude");
        let mode = |path: &std::path::Path, bits| {
            fs::set_permissions(path, fs::Permissions::from_mode(bits)).expect("mode");
        };
        for (path, shut, open) in [
            (&place.files.settings, 0o000, 0o644),
            (&folder, 0o555, 0o755),
        ] {
            mode(path, shut);
            let fixed = place.fix(UNIX);
            mode(path, open);
            assert!(fixed.hooks.is_empty(), "{fixed:?}");
            assert_eq!(fixed.refused.len(), 1, "{fixed:?}");
            assert!(
                fixed.refused[0].starts_with("settings.json: ")
                    && fixed.refused[0]
                        .to_lowercase()
                        .contains("permission denied"),
                "{fixed:?}"
            );
            assert_eq!(place.settings(), "{}");
            assert_eq!(fs::read_dir(&folder).expect("list").count(), 2);
        }
    }

    #[test]
    fn command_answers() {
        let run = |script: &str, patience| {
            let mut command = Command::new("sh");
            command.args(["-c", script]);
            answer(command, patience)
        };
        let long = Duration::from_secs(20);
        assert_eq!(run("exit 0", long), Ok(()));
        assert_eq!(
            run("printf '\\n\\033no such scope\\nmore\\n' >&2; exit 1", long),
            Err(Refused::Said("no such scope".into()))
        );
        assert_eq!(
            answer(Command::new("no-such-command-here"), long),
            Err(Refused::Absent)
        );
        let began = Instant::now();
        assert_eq!(
            run("sleep 30", Duration::from_millis(50)),
            Err(Refused::Silent)
        );
        // What the command leaves behind holds its stderr open.
        assert_eq!(
            run("sleep 30 & exit 1", long),
            Err(Refused::Said(String::new()))
        );
        assert!(began.elapsed() < Duration::from_secs(15), "it waited on");
    }
}

#[test]
fn note_advice() {
    let place = Place::new("setup-advice");
    let nothing = read(&place.files, UNIX, false);
    assert_eq!(Advice::of(&nothing, false), Advice::Connect);
    place.fix(UNIX);
    place.served();
    let setup = read(&place.files, UNIX, false);
    assert!(setup.ready(), "{setup:?}");
    assert_eq!(Advice::of(&setup, false), Advice::Start);
    assert_eq!(Advice::of(&setup, true), Advice::Prompt);

    // Notes arrive with 1.4.0's three hooks, so the footer asks for nothing.
    place.put("claude/settings.json", STANDARD);
    let older = read(&place.files, UNIX, false);
    assert!(!older.ready() && older.fixable(), "{older:?}");
    assert_eq!(Advice::of(&older, false), Advice::Start);
    assert_eq!(Advice::of(&older, true), Advice::Prompt);
    let windows = read(&place.files, WINDOWS, false);
    assert_eq!(Advice::of(&windows, false), Advice::Connect);
}

/// A hook for agents that is kept to one type of agent, or to one tool, misses
/// the others.
#[test]
fn agent_matchers() {
    let place = Place::new("setup-agent-matchers");
    place.served();
    let all: Value = serde_json::from_str(&with_added()).expect("JSON");
    for (event, matcher, wanted) in [
        ("SubagentStart", "*", None),
        ("SubagentStart", "Explore", Some(Hook::AgentStart)),
        ("SubagentStop", "Explore", Some(Hook::AgentStop)),
        ("PostToolUse", ".*", None),
        ("PostToolUse", "Bash|Edit", Some(Hook::AgentStep)),
    ] {
        let mut settings = all.clone();
        settings["hooks"][event][0]["matcher"] = json!(matcher);
        place.put("claude/settings.json", &settings.to_string());
        let setup = place.read(UNIX);
        assert_eq!(setup.follows, wanted.is_none(), "{event} on {matcher}");
        assert!(setup.delivers(), "{event} on {matcher}");
        let added: Vec<Hook> = wanted.into_iter().collect();
        assert_eq!(place.fix(UNIX).hooks, added, "{event} on {matcher}");
    }
}
