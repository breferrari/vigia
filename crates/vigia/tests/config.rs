//! Spec §11.2 B6 as amended: the pane a reader starts with.

use ratatui::layout::Rect;
use std::assert_matches;
use vigia::{Action, App, Config, ConfigError, Pointing, body_layout, config, diff_height};

/// A home directory holding a config file, or holding none.
fn home_with(name: &str, contents: Option<&str>) -> std::path::PathBuf {
    let home = std::env::temp_dir().join(format!("vigia-config-{name}"));
    let dir = home.join(".config").join("vigia");
    std::fs::create_dir_all(&dir).expect("home");
    let file = dir.join("config");
    match contents {
        Some(text) => std::fs::write(&file, text).expect("write"),
        None => {
            let _ = std::fs::remove_file(&file);
        }
    }
    home
}

fn env_of(pairs: Vec<(String, String)>) -> impl Fn(&str) -> Option<String> {
    move |key| {
        pairs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.to_owned())
    }
}

fn home_env(home: &std::path::Path) -> impl Fn(&str) -> Option<String> {
    env_of(vec![("HOME".to_owned(), home.display().to_string())])
}

#[test]
fn no_file_is_not_an_error_and_is_todays_pane() {
    // The whole of what makes this amendment additive.
    let home = home_with("absent", None);
    let config = config::from_env(home_env(&home)).expect("no file is not an error");
    assert_eq!(config, Config::default());

    let plain = App::new();
    let configured = App::configured(&config);
    assert_eq!(
        chrome_of(&configured),
        chrome_of(&plain),
        "a shell with no config file is not the shell `App::new` builds"
    );
}

/// What a config file can reach on the chrome, read off a drawn one.
fn chrome_of(app: &App) -> (bool, bool, bool, Option<usize>) {
    let chrome = app.chrome(
        "fixture",
        None,
        vigia::Stood {
            standing: &Standing::Current,
            now: 0,
        },
        Pointing::default(),
        Default::default(),
        "",
    );
    (
        chrome.rail,
        chrome.overview,
        chrome.following,
        chrome.sheet(),
    )
}

#[test]
fn each_key_sets_the_state_the_pane_starts_in() {
    // One key at a time, so a parser that set the wrong field would be caught by
    // the one it should not have touched rather than only by the one it should.
    for (key, chrome) in [
        ("rail", (true, false, true, None)),
        ("overview", (false, true, true, None)),
        // `single` is not on the chrome, so its row asserts the ones that are stay
        // off: a mapping that sent it to `rail` shows up there.
        ("single", (false, false, true, None)),
    ] {
        let home = home_with(&format!("app-{key}"), Some(&format!("{key} = on\n")));
        let config = config::from_env(home_env(&home)).expect("a config");
        assert_eq!(
            chrome_of(&App::configured(&config)),
            chrome,
            "{key} = on reached the wrong field of the shell"
        );
    }

    for (key, want) in [
        (
            "rail",
            Config {
                follow: true,
                pictures: 0,
                glyphs: 0,
                update: true,
                rail: true,
                ..Config::default()
            },
        ),
        (
            "single",
            Config {
                follow: true,
                pictures: 0,
                glyphs: 0,
                update: true,
                single: true,
                ..Config::default()
            },
        ),
        (
            "overview",
            Config {
                follow: true,
                pictures: 0,
                glyphs: 0,
                update: true,
                overview: true,
                ..Config::default()
            },
        ),
    ] {
        let home = home_with(&format!("one-{key}"), Some(&format!("{key} = on\n")));
        let got = config::from_env(home_env(&home)).expect("a config");
        assert_eq!(got, want, "{key} = on did not set {key} and only {key}");
    }

    // And both together, which is the file a reader who wants the lot writes.
    let home = home_with("all", Some("rail = on\nsingle = on\n"));
    assert_eq!(
        config::from_env(home_env(&home)).expect("a config"),
        Config {
            follow: true,
            pictures: 0,
            glyphs: 0,
            update: true,
            rail: true,
            single: true,
            overview: false,
            staged: false,
            wrap: false,
            icons: false,
            // Untouched by the file, so the hand-written defaults hold: on.
            notes: true,
            auto_send: true,
            links: true,
            hide: None,
        }
    );

    // `off` is not merely the default spelled out: it has to parse, or a reader
    // writing the state they are already in gets an error for saying nothing.
    let home = home_with("off", Some("single = off\nrail = off\n"));
    assert_eq!(
        config::from_env(home_env(&home)).expect("a config"),
        Config::default()
    );
}

#[test]
fn the_key_still_toggles_from_the_configured_state() {
    // A setting is a starting point rather than a decision, which is the sentence the
    // README makes and the one a reader would notice broken.
    let config = Config {
        follow: true,
        pictures: 0,
        glyphs: 0,
        update: true,
        rail: true,
        single: true,
        overview: false,
        staged: false,
        wrap: false,
        notes: false,
        auto_send: false,
        icons: false,
        links: false,
        hide: None,
    };
    let mut app = App::configured(&config);

    let (rail, _, following, _) = chrome_of(&app);
    assert!(rail, "the configured shell did not start configured");
    assert!(
        following,
        "a config file with `follow` on did not start the pane following"
    );

    let scratch = support::Scratch::large_diff("config-toggles", 6, 1);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    support::materialise(&mut frame);

    app.apply(Action::ToggleRail, &mut frame, 0).expect("apply");
    let (rail, _, following, _) = chrome_of(&app);
    assert!(
        !rail,
        "the key did not toggle away from what the file asked for"
    );
    assert!(following, "toggling a view key disengaged follow");

    app.apply(Action::ToggleRail, &mut frame, 0).expect("apply");
    let (rail, _, _, _) = chrome_of(&app);
    assert!(rail, "the key did not toggle back");
}

#[path = "../../vigia-core/tests/support/mod.rs"]
mod support;

#[path = "support/mod.rs"]
mod screen;

use screen::{Place, actions_keys_reach, place_of};
use vigia_core::Standing;

/// The file as 1.3.0 saves it once Protocol and Update check have been touched.
const NEWER_FILE: &str = "follow = on
rail = on
single = off
overview = off
staged = off
wrap = off
notes = on
icons = off
links = on
pictures = auto
update = auto
sparks = dense
";

#[test]
fn unknown_key_skipped() {
    // A newer version's key: an older one has to start, not refuse.
    let read = config::parse(NEWER_FILE).expect("a newer version's key refused the file");
    assert_eq!(
        read,
        Config {
            rail: true,
            ..Config::default()
        },
        "the keys this version knows were not read"
    );
    // Twice is no repeat: only a key this version reads can be set twice.
    let read = config::parse("persist = on\nrail = on\npersist = maybe\n")
        .expect("an unknown key refused");
    assert!(read.rail, "the line after an unknown key was not read");
}

#[test]
fn unknown_value_defaults() {
    // A newer version may add a value to a key this one has.
    for source in [
        "pictures = hologram\n",
        "rail = yes\n",
        "rail = on off\n",
        "single = on true\n",
    ] {
        assert_eq!(
            config::parse(source),
            Ok(Config::default()),
            "{source:?} did not fall back to the default"
        );
    }
}

#[test]
fn update_typo_off() {
    // The one key whose default sends a request: a word it lacks turns it off.
    for word in ["of", "no", "never"] {
        let read = config::parse(&format!("update = {word}\n")).expect("it parses");
        assert!(!read.update, "update = {word} left the check on");
    }
}

#[test]
fn unknown_line_kept() {
    // A save by this version keeps a newer version's lines as they were.
    let home = support::Scratch::new("config-unknown-kept");
    let path = home.root().join("config");
    std::fs::write(&path, "sparks = dense\nrail = off\nfuture=  3 # mine\n").expect("seed");
    config::write_keys(&path, &[("rail", "on"), ("wrap", "on")], true).expect("the save");
    assert_eq!(
        std::fs::read_to_string(&path).expect("read back"),
        "sparks = dense\nrail = on\nfuture=  3 # mine\nwrap = on\n",
        "a line this version does not know was changed or dropped"
    );
}

#[test]
fn a_missing_separator_and_a_missing_value_each_name_their_line() {
    assert_eq!(
        config::parse("single on\n").expect_err("no `=`"),
        ConfigError::MissingSeparator {
            line: 1,
            text: "single on".to_owned()
        }
    );
    assert_eq!(
        config::parse("rail =\n").expect_err("nothing after `=`"),
        ConfigError::MissingValue { line: 1 }
    );
    // A comment is not a value, which is the case a token-wise strip gets
    // right and a line-wise one does not: cutting at the first `#` would leave an
    // empty value that reports the same way, but accepting the `#` as the value
    // would skip the line as an unknown value rather than report a missing one.
    assert_eq!(
        config::parse("rail = # oops\n").expect_err("only a comment after `=`"),
        ConfigError::MissingValue { line: 1 }
    );
}

#[test]
fn the_same_key_twice_is_refused_rather_than_last_wins() {
    // Stricter than the theme file's ordinary keys, and the difference is `base`.
    let err =
        config::parse("single = on\nrail = on\nsingle = off\n").expect_err("the same key twice");
    assert_eq!(
        err,
        ConfigError::RepeatedKey {
            line: 3,
            key: "single".to_owned(),
            first: 1
        }
    );
    let said = err.to_string();
    assert!(
        said.contains("line 3") && said.contains("line 1"),
        "the error names one line but not the other: {said}"
    );
}

/// A lost continuation backslash turns the next line's indentation into spaces
/// inside the message, and that string is only read when the error is printed.
/// Every variant is named, so a new one fails to compile until it is listed here.
/// Listing it does not add a sample to the list below; that has to be done by hand.
#[test]
#[allow(deprecated)]
fn config_error_spacing() {
    let path = std::path::PathBuf::from("/tmp/config");
    let errors = [
        ConfigError::Unwritable {
            path: path.clone(),
            why: "permission denied".to_owned(),
        },
        ConfigError::Unreadable {
            path,
            why: "permission denied".to_owned(),
        },
        ConfigError::UnknownKey {
            line: 12,
            key: "foo".to_owned(),
        },
        // A real engine error spans lines on purpose, so the sample is one line.
        ConfigError::BadPattern {
            line: 12,
            why: "unclosed group".to_owned(),
        },
        ConfigError::UnknownValue {
            line: 12,
            key: "rail".to_owned(),
            value: "maybe".to_owned(),
        },
        ConfigError::MissingValue { line: 12 },
        ConfigError::MissingSeparator {
            line: 12,
            text: "x".to_owned(),
        },
        ConfigError::RepeatedKey {
            line: 12,
            key: "rail".to_owned(),
            first: 3,
        },
    ];
    for err in &errors {
        let msg = match err {
            ConfigError::Unwritable { .. }
            | ConfigError::Unreadable { .. }
            | ConfigError::UnknownKey { .. }
            | ConfigError::BadPattern { .. }
            | ConfigError::UnknownValue { .. }
            | ConfigError::UnknownChoice { .. }
            | ConfigError::MissingValue { .. }
            | ConfigError::MissingSeparator { .. }
            | ConfigError::RepeatedKey { .. } => err.to_string(),
        };
        assert!(
            !msg.contains("  "),
            "{err:?} renders with a double space: {msg:?}"
        );
    }
}

#[test]
fn comments_and_blank_lines_and_a_byte_order_mark_are_all_survivable() {
    // The three the theme parser's own header calls out, gated here because the
    // grammar is shared and a copy that dropped one of them would be a file that
    // works everywhere except on the machine that writes a BOM.
    let source =
        "\u{FEFF}# the pane I want\n\n  rail = on   # the list beside the diff\n\nsingle = on\n";
    assert_eq!(
        config::parse(source).expect("a config"),
        Config {
            follow: true,
            pictures: 0,
            glyphs: 0,
            update: true,
            rail: true,
            single: true,
            overview: false,
            staged: false,
            wrap: false,
            icons: false,
            // Untouched by the file, so the hand-written defaults hold: on.
            notes: true,
            auto_send: true,
            links: true,
            hide: None,
        }
    );

    // And the BOM specifically: U+FEFF is `Cf` rather than `White_Space`, so it
    // survives every trim and lands inside the first key.
    assert_eq!(
        config::parse("\u{FEFF}rail = on\n").expect("a config"),
        Config {
            follow: true,
            pictures: 0,
            glyphs: 0,
            update: true,
            rail: true,
            ..Config::default()
        }
    );
}

#[test]
fn an_empty_home_falls_through_rather_than_being_taken_as_one() {
    // The empty-versus-unset trap, which `theme::home_file` was written wrong once
    // already.
    let home = home_with("empty-home", Some("single = on\n"));
    let lookup = env_of(vec![
        ("HOME".to_owned(), "   ".to_owned()),
        ("USERPROFILE".to_owned(), home.display().to_string()),
    ]);
    assert_eq!(
        config::from_env(lookup).expect("a config"),
        Config {
            follow: true,
            pictures: 0,
            glyphs: 0,
            update: true,
            single: true,
            ..Config::default()
        },
        "a blank HOME was taken as a home, so USERPROFILE was never tried"
    );

    // And no home at all is no file, which is not an error.
    assert_eq!(
        config::from_env(env_of(vec![])).expect("no home is not an error"),
        Config::default()
    );
}

#[test]
fn absent_is_not_an_error_and_unreadable_is() {
    // The distinction the theme file draws, for its reason: nobody has to have a
    // file, and a reader who wrote one and got the defaults silently would have no
    // way to find out why.
    let home = home_with("unreadable", None);
    assert_eq!(
        config::from_env(home_env(&home)).expect("absent is not an error"),
        Config::default()
    );

    // And `load` is where unreadable lives, which asserting through `from_env` gets
    // wrong: it filters on `is_file`, exactly as `theme::from_env` does, so a path that
    // exists and is not a file is *absent* rather than unreadable: a directory called
    // `config` is not a config file anybody wrote.
    let dir = home.join(".config").join("vigia").join("as-a-directory");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a directory to read as a file");
    let err = config::load(&dir).expect_err("a directory does not read as a file");
    assert_matches!(
        err,
        ConfigError::Unreadable { .. },
        "reading a directory reported {err:?}"
    );
    assert!(
        err.to_string().contains("as-a-directory"),
        "the error does not name the path: {err}"
    );
    let _ = std::fs::remove_dir_all(&dir);

    // The filter itself, asserted rather than assumed: a non-file where the config
    // belongs falls through to the defaults instead of failing the shell.
    let odd = home_with("not-a-file", None);
    let at = odd.join(".config").join("vigia").join("config");
    let _ = std::fs::remove_file(&at);
    std::fs::create_dir_all(&at).expect("a directory in the file's place");
    assert_eq!(
        config::from_env(home_env(&odd)).expect("a non-file is absent"),
        Config::default(),
        "a directory where the file goes failed the shell instead of being absent"
    );
    let _ = std::fs::remove_dir_all(&at);
}

#[test]
fn a_railed_default_below_the_arrival_width_keeps_the_request() {
    // §11.2 B14 unchanged, reached from the file instead of from `r`.
    let app = App::configured(&Config {
        follow: true,
        pictures: 0,
        glyphs: 0,
        update: true,
        rail: true,
        ..Config::default()
    });
    let chrome = app.chrome(
        "fixture",
        None,
        vigia::Stood {
            standing: &Standing::Current,
            now: 0,
        },
        Pointing::default(),
        Default::default(),
        "",
    );
    assert!(chrome.rail, "the file's request did not reach the chrome");

    let narrow = body_layout(Rect::new(0, 0, 100, 30), &chrome, 6, 6);
    assert!(
        !narrow.rail,
        "a hundred-column pane drew a rail, so the arrival width is not being read"
    );

    let wide = body_layout(Rect::new(0, 0, 160, 30), &chrome, 6, 6);
    assert!(
        wide.rail,
        "the request did not survive the narrow pane, so widening asks again"
    );
}

#[test]
fn the_configured_pane_is_the_pane_the_keys_would_have_made() {
    // The claim the whole amendment rests on, and the one no unit test of the parser
    // reaches: a file and two keystrokes have to arrive at the same shell.
    let scratch = support::Scratch::large_diff("config-equivalent", 6, 10);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    support::materialise(&mut frame);

    let mut pressed = App::new();
    for action in [Action::ToggleRail, Action::ToggleSingle] {
        pressed.apply(action, &mut frame, 0).expect("apply");
    }

    let mut configured = App::configured(&Config {
        follow: true,
        pictures: 0,
        glyphs: 0,
        update: true,
        rail: true,
        single: true,
        overview: false,
        staged: true,
        links: false,
        wrap: false,
        notes: false,
        auto_send: false,
        icons: false,
        hide: None,
    });

    // Non-vacuity first, which every sibling has and this gate did not: two
    // identically broken shells agree with each other perfectly.
    assert_eq!(
        chrome_of(&configured),
        (true, false, true, None),
        "the configured shell is not configured, so the comparison below is \
         between two shells that both did nothing"
    );
    assert_eq!(
        chrome_of(&configured),
        chrome_of(&pressed),
        "the configured shell and the pressed shell are not the same shell"
    );

    // And `single`, which no comparison of chromes can reach.
    let body = diff_height(
        Rect::new(0, 0, 80, 24),
        &configured.chrome(
            "fixture",
            None,
            vigia::Stood {
                standing: &Standing::Current,
                now: 0,
            },
            Pointing::default(),
            Default::default(),
            "",
        ),
        6,
        6,
    );
    for app in [&mut configured, &mut pressed] {
        app.apply(Action::Bottom, &mut frame, body).expect("apply");
    }
    assert_eq!(
        configured.position(),
        pressed.position(),
        "the pin the file asked for and the pin `s` asks for send `G` to \
         different places"
    );
    assert_ne!(
        configured.position(),
        App::new().position(),
        "`G` under the pin landed where an untouched shell already was, so this \
         assertion cannot fail"
    );
}

#[test]
fn every_key_is_a_field_and_every_field_is_a_key() {
    // The tie between `KEYS` and `Config`'s fields, which the type system does not
    // give.
    let mut source = String::new();
    for key in vigia::config::KEYS {
        source.push_str(key);
        source.push_str(" = on\n");
    }
    assert_eq!(
        config::parse(&source).expect("every key in KEYS parses"),
        Config {
            follow: true,
            pictures: 0,
            glyphs: 0,
            update: true,
            rail: true,
            single: true,
            overview: true,
            staged: true,
            links: true,
            wrap: true,
            notes: true,
            auto_send: true,
            icons: true,
            hide: None,
        },
        "setting every key in KEYS did not set every field, so the two have drifted"
    );

    // And each one alone has to *change* something, which `is_ok` does not say.
    let mut apart: Vec<(&str, Config, Config)> = Vec::new();
    for key in vigia::config::KEYS {
        let lit = config::parse(&format!("{key} = on\n"))
            .unwrap_or_else(|why| panic!("KEYS names {key:?} and parse refuses it: {why}"));
        let unlit = config::parse(&format!("{key} = off\n"))
            .unwrap_or_else(|why| panic!("KEYS names {key:?} and parse refuses it: {why}"));
        assert_ne!(
            lit, unlit,
            "{key:?} is in KEYS and setting it changed nothing, so KEYS and \
             Config::set have drifted"
        );
        apart.push((key, lit, unlit));
    }

    // And no two keys may move the same field. The assertions above cannot see
    // that: a key wired to a neighbour's field leaves its own at the default,
    // and where that default is already `on` the whole-file comparison holds
    // anyway, while `lit != unlit` holds because the neighbour moved. What
    // separates them is the pair, since a key that starts `on` and one that
    // starts `off` agree on one side of it and never on both.
    for (at, (key, lit, unlit)) in apart.iter().enumerate() {
        for (other, other_lit, other_unlit) in &apart[at + 1..] {
            assert!(
                (lit, unlit) != (other_lit, other_unlit),
                "{key:?} and {other:?} move the same field, so one of them is \
                 wired to the other's and its own is whatever the default left there"
            );
        }
    }
}

/// `staged = on` in the file reaches the frame, not just the shell.
#[test]
fn a_configured_staged_run_is_walked_on_the_first_frame() {
    let scratch = support::Scratch::new("config-staged");
    scratch.write("src/a.rs", "one\ntwo\n");
    scratch.write("src/b.rs", "alpha\n");
    scratch.git(&["add", "-A"]);
    scratch.git(&["commit", "-m", "init"]);
    scratch.write("src/a.rs", "one\nSTAGED\n");
    scratch.git(&["add", "src/a.rs"]);
    scratch.write("src/b.rs", "alpha\nUNSTAGED\n");

    let worktree = scratch.worktree();

    // What `main` does for a reader whose file says `staged = on`.
    let config = Config {
        follow: true,
        pictures: 0,
        glyphs: 0,
        update: true,
        staged: true,
        ..Config::default()
    };
    // Both halves of what `run` does for a reader whose file says `staged = on`:
    // the shell takes the config and so does the frame.
    let app = App::configured(&config);
    assert!(app.staged(), "the shell did not take the setting");
    let mut frame = worktree.frame();
    vigia::arm_frame(&mut frame, &config);
    frame.advance().expect("advance");

    assert!(
        frame
            .files()
            .iter()
            .any(|change| change.origin == vigia_core::Origin::Staged),
        "a shell configured with `staged = on` walked one comparison, so the key \
         sets a flag nothing acts on"
    );

    // And the default is untouched: a reader with no file gets one run.
    let plain = App::configured(&Config::default());
    assert!(
        !plain.staged(),
        "a shell with no file took the setting anyway"
    );
    let mut frame = worktree.frame();
    vigia::arm_frame(&mut frame, &Config::default());
    frame.advance().expect("advance");
    assert!(
        frame
            .files()
            .iter()
            .all(|change| change.origin == vigia_core::Origin::Unstaged),
        "a shell with no config file drew the staged run anyway"
    );
}

#[test]
fn every_view_toggle_has_a_key_or_a_reason() {
    let (mut keyed, mut excluded) = (0usize, 0usize);
    for action in actions_keys_reach() {
        match place_of(&action) {
            Place::Key { key, .. } => {
                assert!(
                    config::KEYS.contains(&key),
                    "{action:?} is set by {key:?} and the file accepts no such key, \
                     so a reader cannot start the pane where the gesture puts it"
                );
                keyed += 1;
            }
            Place::Excluded(why) => {
                assert!(
                    !why.trim().is_empty(),
                    "{action:?} is excluded and says no reason, which is the \
                     oversight this gate exists to tell from a ruling"
                );
                excluded += 1;
            }
            Place::Neither(why) => assert!(
                !why.trim().is_empty(),
                "{action:?} is called no toggle and says no reason, so the \
                 classification cannot be argued with"
            ),
        }
    }

    // Non-vacuity: a sweep that reached no toggle at all would pass every
    // assertion above by walking nothing.
    assert!(
        keyed > 0 && excluded > 0,
        "the sweep found {keyed} keyed toggle(s) and {excluded} excluded, so it is \
         not walking the keymap and the assertions above are over an empty set"
    );

    // `b` is the whole exclusion list since B22: `f` left it when the menu made
    // what a reader flips worth keeping, and `backlog/docs/Revocations.md` holds what its
    // exclusion said.
    assert_matches!(
        place_of(&Action::ToggleStanding),
        Place::Excluded(_),
        "`b` left the exclusion list, and spec §11.2 B6 is what has to change \
         before this does"
    );
    assert_matches!(
        place_of(&Action::ToggleFollow),
        Place::Key { key: "follow", .. },
        "`f` is not a key of the file, which B22 ruled it is"
    );
}

#[test]
fn every_key_the_file_accepts_is_a_gesture_or_is_config_only() {
    // The two spec §11.2 B6 names as reaching no key at all, which is why
    // they cannot come out of the sweep.
    const CONFIG_ONLY: [&str; 3] = ["auto-send", "icons", "links"];

    let mut reachable: Vec<&str> = actions_keys_reach()
        .iter()
        .filter_map(|action| match place_of(action) {
            Place::Key { key, .. } => Some(key),
            Place::Excluded(_) | Place::Neither(_) => None,
        })
        .collect();
    reachable.extend(CONFIG_ONLY);
    reachable.sort_unstable();

    // The valued settings are not in this comparison, because the sweep is over
    // the keymap and a valued setting is reachable by no gesture at all. That is
    // the difference the two lists exist to hold, rather than a second exclusion
    // list with a reason on it.
    let mut accepted: Vec<&str> = config::KEYS.to_vec();
    accepted.sort_unstable();

    assert_eq!(
        reachable, accepted,
        "a key here and not there is a gesture the file cannot start; a key there \
         and not here is one no gesture and no ruling accounts for"
    );

    // And the parser reads exactly the union of the two lists: a key on one of
    // them the parser does not set is a list that has drifted, and a key on neither
    // that sets anything is a setting no gate here can see. Each key is set away
    // from its default, since an unread key reads as the default.
    let shipped = Config::default();
    for key in config::KEYS.into_iter().chain(config::VALUES) {
        let word = match (key, config::word_for(key, &shipped)) {
            ("hide", _) => "^x",
            ("pictures", _) => "kitty",
            ("glyphs", _) => "braille",
            ("update", _) => "off",
            (_, Some("on")) => "off",
            _ => "on",
        };
        let parsed = config::parse(&format!("{key} = {word}\n")).expect("it parses");
        assert!(
            parsed != shipped,
            "{key:?} is on a list and the parser does not set it"
        );
    }
    assert_eq!(
        config::parse("sidebar = on\n"),
        Ok(Config::default()),
        "a key on neither list set something, so the union above is not what \
         the parser reads"
    );
}

/// The file's first valued setting is read, and reaches the walk.
#[test]
fn a_hide_pattern_is_read_from_the_file() {
    let home = home_with("hide", Some("rail = on\nhide = ^target/|\\.lock$\n"));
    let config = config::from_env(home_env(&home)).expect("a config");
    let hide = config.hide.as_ref().expect("the file set a pattern");

    assert_eq!(hide.as_str(), r"^target/|\.lock$");
    assert!(hide.is_hidden("target/debug/x.o"));
    assert!(hide.is_hidden("deps/pinned.lock"));
    assert!(!hide.is_hidden("src/lib.rs"));

    // And the toggles beside it are untouched, which is what makes the second
    // grammar additive rather than a replacement.
    assert!(config.rail, "the valued key ate the toggle above it");
}

/// Refused by line, before the terminal is taken, on the theme file's reason.
#[test]
fn a_pattern_that_does_not_compile_is_refused_by_line() {
    let err = config::parse("# mine\nrail = on\nhide = ^target/(\n")
        .expect_err("an unclosed group is not a pattern");
    assert_matches!(
        &err, ConfigError::BadPattern { line, .. } if *line == 3,
        "a bad pattern was accepted, or refused without its line: {err:?}"
    );
    let said = err.to_string();
    assert!(
        said.contains("line 3") && said.contains("hide"),
        "the error names neither the line nor the key: {said}"
    );
    // One sentence, not two. The engine's words arrive bare so this line can
    // frame them, and framing them twice buries the pattern mid-message.
    assert_eq!(
        said.matches("is not a pattern").count(),
        1,
        "the refusal says the same thing twice: {said}"
    );
}

/// A pattern keeps what it was given. Splitting a value into words and rejoining
/// them normalises runs of spaces, which no toggle can notice and a pattern can.
#[test]
fn a_hide_value_keeps_the_spaces_a_toggle_would_lose() {
    let config = config::parse("hide =  ^a  b$ \n").expect("a config");
    assert_eq!(
        config.hide.expect("a pattern").as_str(),
        "^a  b$",
        "the value was rebuilt from its words, so a reader's spacing was changed \
         under them and two different patterns became one"
    );
}

/// One grammar, so a comment ends a value whichever kind of key it is on.
#[test]
fn a_comment_still_ends_a_hide_value() {
    let config = config::parse("hide = ^target/   # everything generated\n").expect("a config");
    assert_eq!(config.hide.expect("a pattern").as_str(), "^target/");

    // A `#` that opens no comment is part of the value, which is the rule the
    // toggles already had: `rail = on# x` is a bad value rather than a good one
    // with a note on it.
    let config = config::parse("hide = ^a#b$\n").expect("a config");
    assert_eq!(config.hide.expect("a pattern").as_str(), "^a#b$");

    // Nothing but a comment is a missing value rather than an empty pattern,
    // which would have hidden every path in the tree.
    assert_matches!(
        config::parse("hide = # nothing\n"),
        Err(ConfigError::MissingValue { line: 1 })
    );
}

/// The repeated-key rule reaches the valued key, so `hide` twice names both lines
/// rather than letting the later one win in silence.
#[test]
fn a_pattern_written_twice_is_a_repeat_like_any_other_key() {
    let err = config::parse("hide = ^a\nhide = ^b\n").expect_err("a repeat");
    assert_eq!(
        err,
        ConfigError::RepeatedKey {
            line: 2,
            key: "hide".to_owned(),
            first: 1
        }
    );
}

/// The two lists are what tell a toggle from a valued setting, and a key in both
/// would be set twice with the parser's second reading winning.
#[test]
fn a_toggle_is_never_also_a_valued_setting() {
    assert!(
        !config::KEYS.is_empty() && !config::VALUES.is_empty(),
        "one of the two lists is empty, so the assertion below is vacuous"
    );
    let both: Vec<&str> = config::KEYS
        .into_iter()
        .filter(|key| config::VALUES.contains(key))
        .collect();
    assert!(both.is_empty(), "{both:?} is on both lists");
}

/// `hide` in the file reaches the frame, not just the parser.
///
/// The sibling of the staged gate above, and it exists for the same reason: a key
/// that parses and never reaches the walk is a setting a reader can write, read
/// back in an error message, and never see act.
#[test]
fn a_configured_pattern_is_applied_on_the_first_frame() {
    let scratch = support::Scratch::new("config-hide");
    scratch.write("src/a.rs", "one\ntwo\n");
    scratch.write("target/debug/build.log", "noise\n");
    scratch.git(&["add", "-A"]);
    scratch.git(&["commit", "-m", "init"]);
    scratch.write("src/a.rs", "one\nTWO\n");
    scratch.write("target/debug/build.log", "more noise\n");

    let worktree = scratch.worktree();
    let config = config::parse("hide = ^target/\n").expect("a config");

    let mut frame = worktree.frame();
    vigia::arm_frame(&mut frame, &config);
    frame.advance().expect("advance");

    let drawn: Vec<&str> = frame
        .files()
        .iter()
        .map(|change| change.path.as_str())
        .collect();
    assert_eq!(
        drawn,
        vec!["src/a.rs"],
        "a shell configured with a pattern walked every path anyway, so the key \
         sets a field nothing acts on"
    );
    assert_eq!(frame.hidden(), 1);

    // And a reader with no pattern gets the pane they have always had.
    let mut frame = worktree.frame();
    vigia::arm_frame(&mut frame, &Config::default());
    frame.advance().expect("advance");
    assert_eq!(frame.files().len(), 2, "the fixture changed two files");
    assert_eq!(frame.hidden(), 0);
}

/// A file the reader wrote by hand, with everything a rewrite must not touch.
const HAND_WRITTEN: &str = "\
# the pane I want
rail     = on    # from 134 columns
single   = off

hide = ^target/|\\.lock$
notes = off
";

#[test]
fn a_rewrite_keeps_every_comment_and_every_line_it_does_not_own() {
    let out = config::rewrite(HAND_WRITTEN, &[("single", "on")], true);

    for kept in [
        "# the pane I want",
        "# from 134 columns",
        "hide = ^target/|\\.lock$",
    ] {
        assert!(
            out.contains(kept),
            "the rewrite lost {kept:?}, which is the reader's and not the pane's:\n{out}"
        );
    }
    // The blank line the reader left, in the place they left it.
    assert!(
        out.contains("single   = on\n\nhide"),
        "the rewrite closed up the reader's blank line:\n{out}"
    );
    assert!(
        out.contains("single   = on"),
        "the key the pane owns did not move:\n{out}"
    );
    assert!(
        !out.contains("single   = off"),
        "the old value is still there:\n{out}"
    );
}

#[test]
fn rewrite_appends_missing() {
    // A key the file lacks is added as one line at the end, and nothing else is.
    let out = config::rewrite(HAND_WRITTEN, &[("wrap", "on")], true);
    assert_eq!(
        out,
        format!("{HAND_WRITTEN}wrap = on\n"),
        "the write changed more than the one key it was given"
    );
    assert!(config::parse(&out).expect("it parses").wrap);
    // Without `append`, a key the file lacks stays absent.
    assert_eq!(
        config::rewrite(HAND_WRITTEN, &[("wrap", "off")], false),
        HAND_WRITTEN,
        "a reset added a line the file did not have"
    );
}

#[test]
fn a_file_notepad_saved_survives_a_rewrite() {
    // U+FEFF is `Cf` rather than `White_Space`, so it survives every trim and lands
    // inside the first key. `parse` has stripped it since the first Windows reader
    // hit it. Left in place here, the first key would be unrecognised, appended a
    // second time, and the next launch would refuse the reader's own file with a
    // repeated key it never wrote. The pane would then not start at all.
    let saved = "\u{FEFF}rail = off\nsingle = on\n";
    let out = config::rewrite(saved, &[("rail", "on")], true);

    assert!(
        out.starts_with('\u{FEFF}'),
        "the mark the reader's editor writes is gone, so their editor puts it back \
         and every flip churns the first line: {out:?}"
    );
    assert_eq!(
        out.matches("rail").count(),
        1,
        "the first key was appended a second time:\n{out}"
    );
    assert!(
        config::parse(&out).expect("the rewrite still parses").rail,
        "the flip did not land"
    );
}

#[test]
fn a_file_written_on_windows_stays_written_on_windows() {
    // Every line ending is the reader's, kept as they wrote it. Converting them
    // would be a whole-file diff on the first flip, and their editor would convert
    // it back on the first save, so the two would churn the file between them
    // forever.
    let theirs = "# mine\r\nrail = off\r\nsingle = on\r\n";
    let out = config::rewrite(theirs, &[("rail", "on"), ("wrap", "on")], true);

    assert!(
        !out.contains('\n') || out.matches("\r\n").count() == out.matches('\n').count(),
        "a line lost its ending, so the file is half one kind and half the \
         other: {out:?}"
    );
    assert!(
        out.contains("rail = on\r\n"),
        "the flip did not land, or landed without the reader's ending: {out:?}"
    );
    assert!(
        out.contains("# mine\r\n"),
        "the comment lost its ending: {out:?}"
    );
    // And the keys it had to append took the reader's ending too.
    assert!(
        out.contains("wrap = on\r\n"),
        "an appended key was written with the wrong ending: {out:?}"
    );
}

#[test]
fn a_save_refuses_a_file_that_no_longer_parses() {
    // Between the launch and the flip a reader may have edited the file by hand.
    // Writing over that is this program deciding what their file should say, and
    // the error it hands back is the parser's own, so the footer names the line.
    let home = support::Scratch::new("config-refuse-bad");
    let path = home.root().join("config");
    std::fs::write(&path, "rail = off\nrail = on\n").expect("seed a file it refuses");

    let refused =
        config::write_keys(&path, &[("rail", "on")], true).expect_err("a write over a bad file");
    assert_matches!(
        &refused, ConfigError::RepeatedKey { key, .. } if key == "rail",
        "the refusal is not the parser's own: {refused:?}"
    );
    assert_eq!(
        std::fs::read_to_string(&path).expect("read it back"),
        "rail = off\nrail = on\n",
        "the reader's file was written over anyway"
    );
}

#[test]
fn a_rewrite_adds_no_line_the_reader_did_not_have() {
    // The shapes a real file arrives in, each one a reader's editor rather than a
    // hypothetical. Every one must parse, and none may gain a blank line: a file
    // that grows one on every flip is a file this program is slowly rewriting.
    for (what, source, ends) in [
        // An editor that saved a mark and nothing else.
        ("a mark alone", "\u{FEFF}", "\n"),
        ("a mark and a comment", "\u{FEFF}# mine\n", "\n"),
        // The reader's last line with no ending, which every editor allows.
        ("no trailing ending", "rail = off", "\n"),
        (
            "no trailing ending on Windows",
            "rail = off\r\nsingle = off",
            "\r\n",
        ),
        // Both kinds in one file, which is what a repository shared between two
        // machines produces. The first is the one the appended keys take.
        ("both kinds", "rail = off\r\nsingle = off\n", "\r\n"),
    ] {
        let wanted = [("wrap", "off")];
        let out = config::rewrite(source, &wanted, true);
        assert!(
            config::parse(&out).is_ok(),
            "{what}: the rewrite made a file the next launch refuses:\n{out:?}"
        );
        assert!(
            !out.contains("\n\n") && !out.contains("\r\n\r\n"),
            "{what}: the rewrite added a blank line:\n{out:?}"
        );
        // And the mark keeps the line it was on. A file that is nothing but a mark
        // has no line to end, so ending one leaves the mark alone on the first row
        // and every flip after it has a blank first line to carry.
        assert!(
            !out.lines()
                .next()
                .is_some_and(|first| first.trim_matches('\u{FEFF}').trim().is_empty()),
            "{what}: the rewrite left the first line with nothing on it:\n{out:?}"
        );
        assert!(
            out.ends_with(&format!("wrap = off{ends}")),
            "{what}: the appended keys did not take the {ends:?} the file opens \
             with:\n{out:?}"
        );
        // And a second pass is the first, so a flip a minute later changes nothing
        // but the word the reader flipped.
        assert_eq!(
            config::rewrite(&out, &wanted, true),
            out,
            "{what}: the rewrite is not settled after one pass"
        );
    }
}

#[test]
fn a_repeated_key_is_the_readers_mistake_and_the_rewrite_leaves_it() {
    // `parse` refuses a file that sets a key twice, and says which lines. A rewrite
    // must not quietly repair that: the reader has to see the line they wrote when
    // the next launch names it, so only the first occurrence takes the new value and
    // the second is theirs, byte for byte.
    let doubled = "rail = off
single = on
rail = off
";
    let out = config::rewrite(doubled, &[("rail", "on")], true);
    let rails: Vec<&str> = out
        .lines()
        .filter(|line| line.trim_start().starts_with("rail"))
        .collect();
    assert_eq!(
        rails,
        vec!["rail = on", "rail = off"],
        "the rewrite did not leave the reader's second line alone:
{out}"
    );
    // And the file is still the one the next launch will refuse, so nothing was
    // repaired behind their back.
    assert_matches!(
        config::parse(&out),
        Err(ConfigError::RepeatedKey { key, .. }) if key == "rail",
        "the rewrite made a file `parse` accepts out of one it refuses:\n{out}"
    );
}

#[test]
fn a_rewrite_of_a_file_it_wrote_is_the_same_file() {
    // Idempotence, which is what stops a file growing a line every time a reader
    // changes a row.
    let wanted = [("single", "on"), ("wrap", "on")];
    let once = config::rewrite(HAND_WRITTEN, &wanted, true);
    let twice = config::rewrite(&once, &wanted, true);
    assert_eq!(once, twice, "a second rewrite is not the first:\n{once}");

    // And from nothing: a reader who never had a file gets one line per key.
    let fresh = config::rewrite("", &wanted, true);
    assert_eq!(fresh, "single = on\nwrap = on\n");
}

#[test]
fn a_save_lands_whole_and_says_which_file_it_could_not_write() {
    let scratch = support::Scratch::new("config-save");
    let path = scratch.root().join("nested/vigia/config");
    let config = Config {
        rail: true,
        ..Config::default()
    };

    config::write_keys(&path, &[("rail", "on")], true)
        .expect("a write into a directory nobody made");
    assert_eq!(
        std::fs::read_to_string(&path).expect("the file"),
        "rail = on\n",
        "a first write is not one line"
    );
    assert_eq!(
        config::load(&path).expect("the saved file parses"),
        config,
        "what was saved is not what reads back"
    );
    // Nothing beside it: temp-and-rename leaves no temp behind.
    let beside: Vec<String> = std::fs::read_dir(path.parent().expect("a parent"))
        .expect("read the directory")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        beside,
        vec!["config".to_owned()],
        "the save left a file behind"
    );

    // A directory where the file should be is a write that cannot land, and the
    // error names the path rather than only the reason.
    let blocked = scratch.root().join("blocked");
    std::fs::create_dir_all(blocked.join("config")).expect("make the blocking directory");
    let refused = config::write_keys(&blocked.join("config"), &[("rail", "on")], true)
        .expect_err("a blocked write");
    assert!(
        refused.to_string().contains("config"),
        "the refusal does not name the file: {refused}"
    );
    // And it says why before it says where. The footer takes a notice's tail off at
    // the width it has, and a path is longer than the reason on every machine.
    assert!(
        !refused
            .to_string()
            .starts_with(&blocked.display().to_string()),
        "the refusal leads with the path, so a narrow pane cuts the reason off it: {refused}"
    );
}

/// A link is the reader's own arrangement, and a rename lands on the entry
/// rather than on what it points at.
#[test]
fn a_save_writes_through_a_link_rather_than_over_it() {
    // A dotfile manager owns the entry in the config directory and points it at a
    // file in the tree it tracks. Replacing the entry orphans that file, and the
    // pane then writes somewhere the reader does not keep, with nothing on screen
    // to say the arrangement is gone.
    let scratch = support::Scratch::new("config-link");
    let kept = scratch.root().join("dotfiles/config");
    std::fs::create_dir_all(kept.parent().expect("a parent")).expect("the tracked tree");
    std::fs::write(&kept, "# mine\nrail = off\n").expect("seed the tracked file");

    let link = scratch.root().join("config");
    if !support::linked_file(&kept, &link) {
        return;
    }

    let config = Config {
        rail: true,
        ..Config::default()
    };
    config::write_keys(&link, &[("rail", "on")], true).expect("a write through the link");

    assert!(
        std::fs::symlink_metadata(&link)
            .expect("the link")
            .is_symlink(),
        "the save replaced the reader's link with a file of its own"
    );
    let written = std::fs::read_to_string(&kept).expect("the tracked file");
    assert!(
        written.starts_with("# mine\n") && written.contains("rail = on"),
        "the file the link points at was not the file that was written: {written:?}"
    );
    assert_eq!(
        config::load(&link).expect("the saved file parses"),
        config,
        "what was saved is not what reads back through the link"
    );
}

/// A link laid down before what it points at exists is still the reader's link.
#[test]
fn a_save_through_a_link_with_nothing_behind_it_makes_what_it_names() {
    // A dotfiles tree whose links are made before it is checked out, which is the
    // one shape the path resolving above cannot answer: nothing to resolve to, and
    // the fallback it would otherwise take is the link itself.
    // Both shapes a link is written in. A tool that manages a tree writes the
    // relative one as often as the whole path, and only one of them is resolved
    // against the directory the link itself sits in.
    for (what, from_its_own_directory) in [("a whole path", false), ("a relative path", true)] {
        let scratch = support::Scratch::new(&format!("config-dangling-{from_its_own_directory}"));
        let kept = scratch.root().join("dotfiles/config");
        let link = scratch.root().join("config");
        let relative = std::path::Path::new("dotfiles").join("config");
        let names: &std::path::Path = if from_its_own_directory {
            &relative
        } else {
            &kept
        };
        if !support::linked_file(names, &link) {
            return;
        }
        assert!(
            !kept.exists(),
            "{what}: the fixture made the file it is about to write"
        );

        let config = Config {
            rail: true,
            ..Config::default()
        };
        config::write_keys(&link, &[("rail", "on")], true)
            .expect("a write through a link with nothing behind it");

        assert!(
            std::fs::symlink_metadata(&link)
                .expect("the link")
                .is_symlink(),
            "{what}: the save replaced the reader's link with a file of its own"
        );
        assert!(
            kept.exists(),
            "{what}: the file the link names was not the file that was made"
        );
        assert_eq!(
            config::load(&link).expect("the saved file parses"),
            config,
            "{what}: what was saved is not what reads back through the link"
        );
    }
}

#[test]
fn pictures_and_update_keys() {
    let read = config::parse("pictures = halfblocks\nupdate = off\n").expect("it parses");
    assert_eq!(config::PICTURES[read.pictures], "halfblocks");
    assert!(!read.update, "update = off was not read");
    for (key, word) in [
        ("pictures", "auto"),
        ("pictures", "kitty"),
        ("update", "auto"),
    ] {
        let one = config::parse(&format!("{key} = {word}\n")).expect("it parses");
        assert_eq!(config::word_for(key, &one), Some(word), "{key} = {word}");
    }
}

#[test]
fn rewrite_keeps_spacing() {
    // Only the word changes: the reader's spacing around it is theirs.
    for (source, wanted) in [
        ("rail     = on    # wide\n", "rail     = off    # wide\n"),
        ("rail=on\t# tab\n", "rail=off\t# tab\n"),
        ("rail =   on\n", "rail =   off\n"),
    ] {
        assert_eq!(config::rewrite(source, &[("rail", "off")], true), wanted);
    }
}

#[test]
fn alert_once_per_cause() {
    // One alert for each cause until a write lands, however the causes alternate.
    let unwritable = || {
        Err(ConfigError::Unwritable {
            path: "config".into(),
            why: "denied".to_owned(),
        })
    };
    let invalid = || Err(ConfigError::MissingValue { line: 1 });
    let mut said = Default::default();
    let alerts = [unwritable(), invalid(), unwritable(), invalid()]
        .into_iter()
        .filter_map(|result| config::alert(&mut said, result))
        .count();
    assert_eq!(alerts, 2, "a cause already said alerted again");
    assert!(config::alert(&mut said, Ok(())).is_none());
    assert!(
        config::alert(&mut said, unwritable()).is_some(),
        "a write that landed did not clear what was said"
    );
}

/// A file in a folder of its own, holding `source`.
fn reread_file(name: &str, source: &str) -> (support::Scratch, std::path::PathBuf) {
    let home = support::Scratch::new(name);
    let path = home.root().join("config");
    std::fs::write(&path, source).expect("seed the file");
    (home, path)
}

/// What one read asked for, as the keys it named.
fn keys_of(reread: config::Reread) -> Vec<&'static str> {
    match reread {
        config::Reread::Adopt { keys, .. } => keys,
        other => panic!("expected keys, got {other:?}"),
    }
}

#[test]
fn reload_takes_edits() {
    // An edit by hand is taken key by key, a line deleted by hand puts its key back
    // to the shipped value, and a value already read is not taken again.
    let (_home, path) = reread_file("reload-edits", "rail = off\nwrap = off\n");
    let mut file = config::Watched::new(config::load(&path).expect("parses"));
    let now = std::time::Instant::now();
    std::fs::write(&path, "rail = on\nwrap = off\nhide = ^target/\n").expect("edit");
    assert_eq!(keys_of(file.read(&path, now)), ["rail", "hide"]);
    assert_eq!(
        file.read(&path, now),
        config::Reread::Quiet,
        "a value already read was taken again"
    );
    std::fs::write(&path, "wrap = off\n").expect("delete two lines");
    let config::Reread::Adopt { to, keys } = file.read(&path, now) else {
        panic!("a deleted line was not an edit");
    };
    assert_eq!(keys, ["rail", "hide"]);
    assert!(
        !to.rail && to.hide.is_none(),
        "a deleted line is the shipped value"
    );
}

#[test]
fn reload_file_gone() {
    // A file that is gone changes nothing and says nothing, and coming back as it
    // was is no edit.
    let (_home, path) = reread_file("reload-gone", "rail = off\n");
    let mut file = config::Watched::new(config::load(&path).expect("parses"));
    let now = std::time::Instant::now();
    std::fs::remove_file(&path).expect("remove");
    assert_eq!(file.read(&path, now), config::Reread::Quiet);
    assert_eq!(file.due(), None, "a gone file armed a re-read");
    std::fs::write(&path, "rail = off\n").expect("put back");
    assert_eq!(file.read(&path, now), config::Reread::Quiet);
}

#[test]
fn reload_mid_save() {
    // A file caught mid-save is read again after the window, and alerts only if it
    // is still bad then.
    let (_home, path) = reread_file("reload-mid-save", "rail = off\n");
    let mut file = config::Watched::new(config::load(&path).expect("parses"));
    let start = std::time::Instant::now();
    // Cut inside the key. A cut inside the value reads as an unknown word, which is valid.
    std::fs::write(&path, "rai").expect("half a save");
    assert_eq!(file.read(&path, start), config::Reread::Quiet);
    assert_eq!(file.due(), Some(start + config::REREAD));
    std::fs::write(&path, "rail = on\n").expect("the rest of it");
    let later = start + config::REREAD / 2;
    assert_eq!(keys_of(file.read(&path, later)), ["rail"]);
    assert_eq!(file.due(), None, "a good read left the re-read armed");

    std::fs::write(&path, "rai").expect("a bad save");
    assert_eq!(file.read(&path, start), config::Reread::Quiet);
    let due = file.due().expect("armed");
    assert!(
        matches!(file.read(&path, due), config::Reread::Alert(_)),
        "a file still bad after the window was not said"
    );
    assert_eq!(
        file.read(&path, due),
        config::Reread::Quiet,
        "a second wake armed nothing"
    );
    let again = file.due().expect("armed again");
    assert_eq!(
        file.read(&path, again),
        config::Reread::Quiet,
        "the same cause was said twice"
    );
    assert!(
        file.wrote(
            &[("rail", "on")],
            Err(ConfigError::MissingValue { line: 1 })
        )
        .is_none(),
        "a write refused for the cause a read said was said again"
    );
}

#[test]
fn reload_after_own_write() {
    // After the pane writes one key, a hand edit of another takes only that one.
    let (_home, path) = reread_file("reload-own-write", "rail = on\nwrap = on\n");
    let mut file = config::Watched::new(config::load(&path).expect("parses"));
    let now = std::time::Instant::now();
    assert!(file.write(&path, &[("rail", "off")], true).is_none());
    assert_eq!(
        file.read(&path, now),
        config::Reread::Quiet,
        "the pane's own write came back as an edit"
    );
    let edited = read_back(&path).replace("wrap = on", "wrap = off");
    std::fs::write(&path, edited).expect("edit");
    assert_eq!(keys_of(file.read(&path, now)), ["wrap"]);
}

fn read_back(path: &std::path::Path) -> String {
    std::fs::read_to_string(path).expect("read it back")
}

#[test]
fn reload_write_after_gone() {
    // The pane's write into a deleted file comes back as nothing, rather than
    // every key it did not write going back to the shipped value.
    let (_home, path) = reread_file("reload-write-gone", "rail = on\nwrap = on\n");
    let mut file = config::Watched::new(config::load(&path).expect("parses"));
    let now = std::time::Instant::now();
    std::fs::remove_file(&path).expect("remove");
    assert_eq!(file.read(&path, now), config::Reread::Quiet);
    assert!(file.write(&path, &[("single", "on")], true).is_none());
    assert_eq!(
        file.read(&path, now),
        config::Reread::Quiet,
        "the pane's own write into a deleted file reset other keys"
    );
}

#[test]
fn reload_refused_key() {
    // A key the pane could not take, such as a staged walk that failed, is taken
    // again on the next read rather than counted as read.
    let (_home, path) = reread_file("reload-refused", "");
    let mut file = config::Watched::new(config::load(&path).expect("parses"));
    let now = std::time::Instant::now();
    std::fs::write(&path, "staged = on\n").expect("edit");
    assert_eq!(keys_of(file.read(&path, now)), ["staged"]);
    file.refused("staged", &Config::default());
    assert_eq!(
        keys_of(file.read(&path, now)),
        ["staged"],
        "a key the pane refused was not offered again"
    );
}

#[test]
fn watch_alert_once() {
    // A watch that cannot be armed is said once per cause, however often it is
    // tried again, and a watch that arms clears it.
    let mut file = config::Watched::new(Config::default());
    let limit = || Err("too many watches".to_owned());
    assert_eq!(
        file.armed(limit()).as_deref(),
        Some("not watching the config file: too many watches")
    );
    assert_eq!(file.armed(limit()), None, "the same cause was said again");
    assert!(
        file.armed(Err("gone".to_owned())).is_some(),
        "a new cause was not said"
    );
    assert_eq!(file.armed(Ok(())), None);
    assert!(
        file.armed(Err("gone".to_owned())).is_some(),
        "a cause after a watch that armed was not said"
    );
}

/// The lines this version does not use: a key it does not know, and a known key
/// with a word it does not read. Comments, blank lines, `hide`, every `update`
/// word (read as off) and every word a key takes are in use.
const MIXED: &str = "\u{FEFF}# my pane\r\n\
    rail = on   # wide\r\n\
    sparks = dense\r\n\
    \r\n\
    wrapp = on\r\n\
    wrap = maybe\r\n\
    pictures = kitty\r\n\
    pictures2 = x\r\n\
    update = later\r\n\
    hide = ^target/\r\n\
    icons = off";

#[test]
fn unused_lines_counted() {
    assert_eq!(config::unused(MIXED), 4);
    assert_eq!(
        config::unused("rail = on\npictures = sixel\nupdate = off\n"),
        0
    );
    assert_eq!(config::unused(""), 0);
    assert_eq!(config::unused("sparks =\nglow = # later\n"), 2);
}

#[test]
fn unused_lines_removed() {
    assert_eq!(
        config::without_unused(MIXED),
        "\u{FEFF}# my pane\r\n\
         rail = on   # wide\r\n\
         \r\n\
         pictures = kitty\r\n\
         update = later\r\n\
         hide = ^target/\r\n\
         icons = off",
        "a line in use changed, or one not in use stayed"
    );
    assert_eq!(config::without_unused("sparks = dense"), "");
    assert_eq!(
        config::without_unused("\u{FEFF}sparks = dense\n"),
        "\u{FEFF}"
    );
}

#[test]
fn unused_file_cleaned() {
    let home = home_with("cleanup", Some(MIXED));
    let path = home.join(".config").join("vigia").join("config");
    assert_eq!(config::remove_unused(&path).expect("the cleanup"), 4);
    let left = std::fs::read_to_string(&path).expect("the file");
    assert_eq!(left, config::without_unused(MIXED));
    assert_eq!(
        config::from_env(home_env(&home)).expect("the file still parses"),
        config::parse(MIXED).expect("the old file parsed"),
        "removing unused lines changed a setting"
    );
    assert_eq!(config::remove_unused(&path).expect("a second cleanup"), 0);

    let absent = home_with("cleanup-absent", None);
    let path = absent.join(".config").join("vigia").join("config");
    assert_eq!(config::remove_unused(&path).expect("no file"), 0);
    assert!(
        !path.exists(),
        "a cleanup with nothing to remove made a file"
    );

    let broken = "sparks = dense\nrail\n";
    let home = home_with("cleanup-broken", Some(broken));
    let path = home.join(".config").join("vigia").join("config");
    assert!(
        config::remove_unused(&path).is_err(),
        "a file that does not parse was cleaned"
    );
    assert_eq!(
        std::fs::read_to_string(&path).expect("the file"),
        broken,
        "a file that does not parse was rewritten"
    );
}
