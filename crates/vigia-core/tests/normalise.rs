//! Does the diff normalise the working-tree side the way git does?

mod support;

use std::assert_matches;
use support::{Numstat, Scratch, changes_sorted, delta, numbered_lines};
use vigia_core::{ChangeKind, Error, Frame, Worktree};

/// The reported case: a CRLF worktree file over an LF blob, and no real edit.
#[test]
fn a_crlf_worktree_file_whose_blob_is_lf_diffs_as_no_change() {
    let scratch = Scratch::crlf_worktree("normalise-clean", Some("* text=auto eol=lf\n"));
    scratch.write("a.txt", numbered_lines(20));
    scratch.commit_all("initial");

    // What an editor on Windows does to a file the attributes say is LF.
    scratch.write_crlf("a.txt", &numbered_lines(20));

    assert_eq!(
        scratch.git_numstat("a.txt"),
        Numstat::Unchanged,
        "the fixture is wrong: git has to call this file unchanged, or there is \
         nothing here to disagree with git about"
    );

    let worktree = scratch.worktree();
    let changes = changes_sorted(&worktree);
    let change = changes
        .iter()
        .find(|c| c.path == "a.txt")
        .expect("status lists the file, exactly as `git status` does");

    let diff = worktree.diff(change).expect("diff");
    assert_eq!(
        (diff.added, diff.removed),
        (0, 0),
        "git reports no change and this reported +{} −{}, so a file that changed \
         nothing draws as a rewrite",
        diff.added,
        diff.removed
    );
    assert!(diff.hunks.is_empty(), "no change means no hunks to draw");
}

/// The commoner and worse case: the plain installed default, no `.gitattributes`
/// anywhere, where a checkout puts CRLF on disk against an LF blob.
#[test]
fn a_one_line_edit_inside_a_crlf_file_diffs_as_one_line() {
    let scratch = Scratch::crlf_worktree("normalise-edit", None);
    scratch.write("a.txt", numbered_lines(20));
    scratch.commit_all("initial");
    scratch.checkout("a.txt");

    let on_disk = std::fs::read(scratch.path_of("a.txt")).expect("read");
    assert!(
        on_disk.windows(2).any(|w| w == b"\r\n"),
        "the fixture is wrong: a checkout under autocrlf=true has to leave CRLF \
         on disk, or the filter has nothing to do"
    );

    // One line, edited in place, in the terminator the file already uses.
    scratch.write_crlf(
        "a.txt",
        &numbered_lines(20).replace("line 10\n", "CHANGED\n"),
    );

    assert_eq!(
        scratch.git_numstat("a.txt"),
        Numstat::Lines(1, 1),
        "the oracle disagrees with the fixture's own description of itself"
    );

    let worktree = scratch.worktree();
    let changes = changes_sorted(&worktree);
    let diff = worktree.diff(&changes[0]).expect("diff");

    assert_eq!(
        (diff.added, diff.removed),
        (1, 1),
        "git reports one line either way and this reported +{} −{}",
        diff.added,
        diff.removed
    );
    assert_eq!(diff.hunks.len(), 1, "one edit is one hunk");
}

/// The oracle at full strength: hunk boundaries, not just totals.
#[test]
fn a_normalised_diff_matches_git_hunk_for_hunk() {
    const TOTAL_LINES: usize = 60;
    const FIRST_EDIT: u32 = 20;

    for gap in 0..=10u32 {
        let scratch = Scratch::crlf_worktree(&format!("normalise-gap-{gap}"), None);
        scratch.write("a.txt", numbered_lines(TOTAL_LINES));
        scratch.commit_all("initial");
        scratch.checkout("a.txt");

        let second_edit = FIRST_EDIT + gap + 1;
        let edited = numbered_lines(TOTAL_LINES)
            .replace(&format!("line {FIRST_EDIT}\n"), "FIRST\n")
            .replace(&format!("line {second_edit}\n"), "SECOND\n");
        scratch.write_crlf("a.txt", &edited);

        let worktree = scratch.worktree();
        let changes = changes_sorted(&worktree);
        let diff = worktree.diff(&changes[0]).expect("diff");

        let ours: Vec<(u32, u32, u32, u32)> = diff
            .hunks
            .iter()
            .map(|h| (h.old_start, h.old_lines, h.new_start, h.new_lines))
            .collect();

        assert_eq!(
            ours,
            scratch.git_hunk_headers("a.txt"),
            "disagreed with git over a CRLF worktree when {gap} unchanged lines \
             separate the edits"
        );
    }
}

/// Normalisation follows the attributes rather than the platform.
#[test]
fn text_unset_stops_normalising() {
    let changed = |attributes: Option<&str>, name: &str| -> (u32, u32) {
        let scratch = Scratch::crlf_worktree(name, attributes);
        scratch.write("a.txt", numbered_lines(20));
        scratch.commit_all("initial");
        scratch.write_crlf("a.txt", &numbered_lines(20));

        let worktree = scratch.worktree();
        let changes = changes_sorted(&worktree);
        let change = changes
            .iter()
            .find(|c| c.path == "a.txt")
            .expect("the rewritten file is changed");
        let diff = worktree.diff(change).expect("diff");
        (diff.added, diff.removed)
    };

    assert_eq!(
        changed(None, "normalise-attr-off"),
        (0, 0),
        "line endings alone are not a change when git would normalise them"
    );
    assert_eq!(
        changed(Some("a.txt -text\n"), "normalise-attr-text"),
        (20, 20),
        "`-text` turns conversion off, so every line really \
         does differ; reporting no change here would mean the attributes are \
         being ignored"
    );
}

/// A `.gitattributes` written mid-session reaches the very next frame.
#[test]
fn attributes_written_mid_session_reach_the_next_frame() {
    let scratch = one_line_changed("normalise-restat");

    let diff_of = |worktree: &Worktree| -> (u32, u32) {
        let mut frame = worktree.frame();
        frame.advance().expect("advance");
        let at = frame
            .files()
            .iter()
            .position(|c| c.path == "a.txt")
            .expect("a.txt is changed");
        let (_, diff) = frame.diff(at).expect("diff");
        (diff.added, diff.removed)
    };

    let worktree = scratch.worktree();
    assert_eq!(
        diff_of(&worktree),
        (1, 1),
        "the fixture is wrong: the edit has to normalise to one line before the \
         attributes change, or there is no stale answer to catch"
    );

    // The agent in the other pane unsets `text` on the file, so
    // the CRLF difference stops being normalised away.
    scratch.write(".gitattributes", "a.txt -text\n");

    let restarted = diff_of(&scratch.worktree());
    assert_eq!(
        restarted,
        (20, 20),
        "the control is wrong: a restart has to see the new attributes, or this \
         test cannot tell a stale filter from a correct one"
    );
    assert_eq!(
        diff_of(&worktree),
        restarted,
        "the running session drew +{} −{} where a restart draws +{} −{}, so the \
         filter is answering from `.gitattributes` that no longer exists",
        diff_of(&worktree).0,
        diff_of(&worktree).1,
        restarted.0,
        restarted.1
    );
}

#[test]
fn a_running_frame_drops_what_it_cached_when_attributes_change() {
    // The gate above cannot see a cache, and that is why this one exists.
    let scratch = one_line_changed("normalise-carried");

    let worktree = scratch.worktree();
    let mut frame = worktree.frame();

    // One frame, held. Settle it so the artefacts are provable, and prove they
    // are being carried rather than recomputed: without this the assertions
    // below pass against a frame that caches nothing at all.
    let rows = |frame: &mut Frame| frame.height(|_, span| span.lines as usize).expect("height");
    let primed = support::settle_spans(&mut frame);
    assert_eq!(primed, 1, "the fixture is not one changed file");
    let carried = rows(&mut frame);

    // And the diff cache is populated too, before anything changes.
    let at = frame
        .files()
        .iter()
        .position(|c| c.path == "a.txt")
        .expect("a.txt is changed");
    let (_, diff) = frame.diff(at).expect("diff");
    let stale = (diff.added, diff.removed);

    let before = frame.stats();
    frame.advance().expect("advance");
    let idle = rows(&mut frame);
    let (_, diff) = frame.diff(at).expect("diff");
    let idle_diff = (diff.added, diff.removed);
    let cost = delta(before, frame.stats());
    assert_eq!(
        cost.measured, 0,
        "an idle tick re-measured, so no span is carried and this test cannot \
         tell a stale height from a fresh one"
    );
    assert_eq!(
        cost.computed, 0,
        "an idle tick recomputed the diff, so none is carried either and the \
         diff half below cannot tell a dropped cache from a kept one"
    );
    assert_eq!(idle, carried, "an idle tick changed the height");
    assert_eq!(idle_diff, stale, "an idle tick changed the diff");

    // The agent in the other pane marks the file binary. `a.txt` is untouched:
    // same length, same modification time, same index blob.
    scratch.write(".gitattributes", "a.txt binary\n");

    let truth = {
        let mut cold = worktree.frame();
        cold.advance().expect("advance");
        rows(&mut cold)
    };
    assert_ne!(
        truth, carried,
        "the control is wrong: the attributes change has to move the height, or \
         this test cannot tell a dropped cache from a kept one"
    );

    frame.advance().expect("advance");
    assert_eq!(
        rows(&mut frame),
        truth,
        "the running frame reports a height computed under attributes that no \
         longer apply, and nothing will correct it until that file is touched"
    );

    // And the diff cache with it, which is the same hole one artefact over. The
    // diff asked for here was computed and cached before the attributes moved,
    // so a frame that kept it answers with the stale pair.
    let at = frame
        .files()
        .iter()
        .position(|c| c.path == "a.txt")
        .expect("a.txt is still changed");
    let (_, diff) = frame.diff(at).expect("diff");
    let (added, removed) = (diff.added, diff.removed);
    let mut cold = worktree.frame();
    cold.advance().expect("advance");
    let (_, fresh) = cold.diff(at).expect("diff");
    let truth_diff = (fresh.added, fresh.removed);
    assert_ne!(
        truth_diff, stale,
        "the control is wrong: the attributes change has to move the diff too, \
         or the assertion below cannot tell a dropped cache from a kept one"
    );
    assert_eq!(
        (added, removed),
        truth_diff,
        "the running frame drew +{added} −{removed} where a restart draws +{} \
         −{}, so a diff computed under the old attributes survived them",
        fresh.added,
        fresh.removed
    );
}

/// A configured external clean driver is not executed.
#[test]
fn an_external_clean_driver_is_never_run() {
    let scratch = Scratch::crlf_worktree("normalise-driver", None);
    scratch.write("a.txt", numbered_lines(20));
    scratch.commit_all("initial");
    scratch.checkout("a.txt");

    scratch.git(&["config", "filter.shout.clean", "sed s/line/SHOUT/"]);
    scratch.git(&["config", "filter.shout.required", "true"]);
    scratch.write(".gitattributes", "a.txt filter=shout\n");
    scratch.write_crlf(
        "a.txt",
        &numbered_lines(20).replace("line 10\n", "CHANGED\n"),
    );

    assert_eq!(
        scratch.git_numstat("a.txt"),
        Numstat::Lines(20, 20),
        "the fixture is wrong: git has to run the driver and see every line \
         change, or there is no spawning to decline"
    );

    let worktree = scratch.worktree();
    let changes = changes_sorted(&worktree);
    let a = changes
        .iter()
        .find(|c| c.path == "a.txt")
        .expect("a.txt is changed");
    let diff = worktree
        .diff(a)
        .expect("a required driver we decline to run must not fail the frame");

    assert_eq!(
        (diff.added, diff.removed),
        (1, 1),
        "reported +{} −{}. 20/20 would mean the driver ran, which is a process \
         per file per frame and is what §6 forbids",
        diff.added,
        diff.removed
    );
}

/// `core.safecrlf` does not reach the diff, because it guards writing.
#[test]
fn safecrlf_does_not_fail_a_frame() {
    let scratch = Scratch::crlf_worktree("normalise-safecrlf", None);
    scratch.write("a.txt", numbered_lines(20));
    scratch.commit_all("initial");
    scratch.checkout("a.txt");
    // After the baseline commit on purpose: under `safecrlf=true` even `git add`
    // refuses this content, so the fixture cannot be built with it set earlier.
    scratch.git(&["config", "core.safecrlf", "true"]);

    let mixed = numbered_lines(20)
        .replace('\n', "\r\n")
        .replace("line 7\r\n", "line 7\n");
    std::fs::write(scratch.path_of("a.txt"), mixed).expect("write the mixed fixture");

    assert_eq!(
        scratch.git_numstat("a.txt"),
        Numstat::Unchanged,
        "the fixture is wrong: git has to diff this file happily, or there is no \
         disagreement to be had about whether we may refuse it"
    );

    let worktree = scratch.worktree();
    let changes = changes_sorted(&worktree);
    let change = changes
        .iter()
        .find(|c| c.path == "a.txt")
        .expect("a.txt is reported by status");

    let diff = worktree
        .diff(change)
        .expect("a round-trip guard on writing must not fail a frame that reads");
    assert_eq!(
        (diff.added, diff.removed),
        (0, 0),
        "reported +{} −{} where git reports no change",
        diff.added,
        diff.removed
    );
}

/// A path whose attributes name something unhonourable reports that path.
#[test]
fn an_unhonourable_attribute_names_the_file_it_came_from() {
    let scratch = Scratch::crlf_worktree("normalise-bad-encoding", None);
    scratch.write("a.txt", numbered_lines(20));
    scratch.commit_all("initial");
    scratch.write(
        ".gitattributes",
        "a.txt working-tree-encoding=NOT-AN-ENCODING\n",
    );
    scratch.write_crlf("a.txt", &numbered_lines(20).replace("line 3\n", "X\n"));

    let worktree = scratch.worktree();
    let changes = changes_sorted(&worktree);
    let change = changes
        .iter()
        .find(|c| c.path == "a.txt")
        .expect("a.txt is changed");

    let error = worktree
        .diff(change)
        .expect_err("an encoding that does not exist produced a diff anyway");
    match error {
        Error::Filter { path, .. } => assert_eq!(
            path, "a.txt",
            "the failure has to name the file, since it is one path's and not \
             the repository's"
        ),
        other => panic!("reported {other:?}, which is not one path's failure"),
    }
}

/// The two labels v1.2.3 decoded through the web's encoding labels, which `gix`
/// does not resolve, decode as v1.2.3 decoded them. The blob holds the text in
/// UTF-8 and the worktree the same text in the legacy bytes, so only an exact
/// decode diffs as nothing: raw bytes would differ, and a refused label errors.
#[test]
fn aliased_encoding_names() {
    // KOI8-R: 0x80 to 0xBF decode too (`─`, `÷`, `ё`, `╓`, `Ё`), where iconv's
    // own `koi8` refuses them, and 0xA4 is `є` in KOI8-U. CP949: `갂` is past
    // EUC-KR.
    let koi8: (&[u8], &str) = (&[0xC1, 0x80, 0x9F, 0xA3, 0xA4, 0xB3], "а─÷ё╓Ё");
    let cp949: (&[u8], &str) = (&[0xC7, 0xD1, 0xB1, 0xDB, 0x81, 0x41], "한글갂");
    for (label, (bytes, text)) in [
        ("koi8", koi8),
        ("KOI8", koi8),
        ("ks_c_5601-1987", cp949),
        ("KS_C_5601-1987", cp949),
    ] {
        let diff = decoded(
            &format!("a.txt working-tree-encoding={label}\n"),
            bytes,
            text,
        );
        assert_eq!(
            diff,
            Ok((0, 0)),
            "{label}: not decoded as v1.2.3 decoded it"
        );
    }
}

/// The other attributes on an aliased file still apply as written.
#[test]
fn aliased_keeps_attributes() {
    let crlf = |attributes: &str| {
        let bytes = [0xC1, b'\r', b'\n', 0xC2, b'\r', b'\n'];
        let line = format!("a.txt working-tree-encoding=koi8 {attributes}\n");
        decoded(&line, &bytes, "а\nб\n")
    };
    assert_eq!(
        crlf("text eol=crlf"),
        Ok((0, 0)),
        "`text` stopped normalising"
    );
    assert_eq!(
        crlf("-text"),
        Ok((2, 2)),
        "`-text` was lost, so the line endings were normalised"
    );
    // The pane runs no driver, so `filter=` beside the label is carried and
    // changes nothing.
    assert_eq!(
        crlf("filter=strip text eol=crlf"),
        Ok((0, 0)),
        "`filter=` broke the attributes rewritten around it"
    );

    let ident = decoded(
        "a.txt working-tree-encoding=koi8 ident\n",
        b"$Id: 0123456789abcdef0123456789abcdef01234567 $\n\xC1\n",
        "$Id$\nа\n",
    );
    assert_eq!(ident, Ok((0, 0)), "`ident` was lost");
}

/// What changed in `a.txt`, committed as `text` in UTF-8 and changed on disk
/// to `bytes` under `attributes`, as lines added and removed: none when it is
/// not listed.
fn decoded(attributes: &str, bytes: &[u8], text: &str) -> Result<(u32, u32), String> {
    let scratch = Scratch::new("normalise-aliased-encoding");
    scratch.write("a.txt", text);
    scratch.commit_all("initial");
    // After the commit, because git on Linux refuses to add a file marked
    // `ks_c_5601-1987`.
    scratch.write(".gitattributes", attributes);
    scratch.write("a.txt", bytes);
    let worktree = scratch.worktree();
    let changes = changes_sorted(&worktree);
    let Some(change) = changes.iter().find(|c| c.path == "a.txt") else {
        return Ok((0, 0));
    };
    let diff = worktree
        .diff(change)
        .map_err(|error| format!("{error:?}"))?;
    Ok((diff.added, diff.removed))
}

/// A filter that cannot be assembled fails the diff rather than falling back.
#[test]
fn a_filter_that_cannot_be_built_fails_the_diff() {
    let scratch = Scratch::crlf_worktree("normalise-broken-index", None);
    scratch.write("a.txt", numbered_lines(20));
    scratch.commit_all("initial");
    scratch.checkout("a.txt");
    scratch.write_crlf("a.txt", &numbered_lines(20).replace("line 3\n", "X\n"));

    // Enumerated while the index is still good. The diff opens its own worktree,
    // since a walk builds a filter where git-lfs is configured.
    let changes = changes_sorted(&scratch.worktree());
    let change = changes
        .iter()
        .find(|c| c.path == "a.txt")
        .expect("a.txt is changed")
        .clone();

    std::fs::write(scratch.path_of(".git/index"), vec![0xABu8; 128]).expect("corrupt the index");

    let error = scratch
        .worktree()
        .diff(&change)
        .expect_err("an unbuildable filter was reported as a successful diff");
    assert_matches!(
        error,
        Error::FilterSetup(_),
        "reported {error:?}, so a filter that could not be built either fell back \
         to the raw bytes or was mistaken for some other failure"
    );
}

/// Normalising costs no extra read and no extra `stat`.
#[test]
fn normalising_costs_no_extra_read_or_probe() {
    const FILES: usize = 8;
    const LINES: usize = 200;

    let cost = |scratch: &Scratch, crlf: bool| {
        for f in 0..FILES {
            scratch.write(&format!("src/mod_{f}.rs"), numbered_lines(LINES));
        }
        scratch.commit_all("baseline");
        for f in 0..FILES {
            let path = format!("src/mod_{f}.rs");
            if crlf {
                scratch.checkout(&path);
            }
            let edited = numbered_lines(LINES).replace("line 100\n", "CHANGED\n");
            if crlf {
                scratch.write_crlf(&path, &edited);
            } else {
                scratch.write(&path, &edited);
            }
        }

        let worktree = scratch.worktree();
        let mut frame = worktree.frame();
        support::materialise(&mut frame);
        assert_eq!(
            frame.files().len(),
            FILES,
            "the fixture is not {FILES} files"
        );
        frame.stats()
    };

    let lf = cost(&Scratch::new("normalise-cost-lf"), false);
    let crlf = cost(&Scratch::crlf_worktree("normalise-cost-crlf", None), true);

    assert!(
        lf.bytes > 0,
        "a cold frame compared nothing, so nothing was measured"
    );
    assert_eq!(
        lf.computed, crlf.computed,
        "the two fixtures did not do the same work, so their costs are not \
         comparable"
    );
    assert_eq!(
        crlf.bytes,
        lf.bytes,
        "a CRLF worktree compared {} bytes against {} for its LF twin, a \
         difference of {}, so the working-tree side reached the diff unnormalised",
        crlf.bytes,
        lf.bytes,
        crlf.bytes as i64 - lf.bytes as i64
    );
    assert_eq!(
        crlf.probes, lf.probes,
        "normalising took {} probes against {} without it, so it is stat-ing the \
         file it was handed",
        crlf.probes, lf.probes
    );
}

/// A running frame against a restarted one, after `change` rewrites something
/// under `.git` that decides what the clean filter does to `a.txt`. `setup`
/// runs before the frame opens.
fn follows_git_state(name: &str, setup: impl Fn(&Scratch), change: impl Fn(&Scratch)) {
    let scratch = one_line_changed(name);
    setup(&scratch);

    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    support::settle_spans(&mut frame);
    let at = |frame: &Frame| {
        frame
            .files()
            .iter()
            .position(|c| c.path == "a.txt")
            .expect("a.txt is changed")
    };
    let rows = |frame: &mut Frame| frame.height(|_, span| span.lines as usize).expect("height");
    let read = |frame: &mut Frame| {
        let height = rows(frame);
        let (_, diff) = frame.diff(at(frame)).expect("diff");
        (height, diff.added, diff.removed, diff.binary)
    };
    let stale = read(&mut frame);

    // Carried before the change, or a frame that caches nothing passes below.
    let before = frame.stats();
    frame.advance().expect("advance");
    assert_eq!(read(&mut frame), stale, "an idle tick moved the diff");
    let idle = delta(before, frame.stats());
    assert_eq!(
        (idle.computed, idle.measured),
        (0, 0),
        "an idle tick recomputed, so nothing is carried and this cannot tell a \
         dropped cache from a kept one"
    );

    change(&scratch);

    let restarted = scratch.worktree();
    let mut cold = restarted.frame();
    cold.advance().expect("advance");
    let truth = read(&mut cold);
    assert_ne!(
        truth, stale,
        "the control is wrong: the change has to move the diff"
    );

    frame.advance().expect("advance");
    assert_eq!(
        read(&mut frame),
        truth,
        "the running frame kept a height or diff computed under git state that changed"
    );

    support::settle_spans(&mut frame);
    let before = frame.stats();
    frame.advance().expect("advance");
    assert_eq!(read(&mut frame), truth, "an idle tick moved the diff");
    assert_eq!(
        delta(before, frame.stats()).computed,
        0,
        "an idle tick after the change recomputed, so it reloaded again"
    );
}

/// The info/attributes file that marks `a.txt` binary.
fn mark_binary(scratch: &Scratch) {
    std::fs::create_dir_all(scratch.path_of(".git/info")).expect("info dir");
    std::fs::write(scratch.path_of(".git/info/attributes"), "a.txt binary\n")
        .expect("write info/attributes");
}

#[test]
fn autocrlf_change_followed() {
    follows_git_state(
        "normalise-autocrlf",
        |_| {},
        |scratch| {
            scratch.git(&["config", "core.autocrlf", "false"]);
        },
    );
}

#[test]
fn info_attributes_followed() {
    follows_git_state("normalise-info-attributes", |_| {}, mark_binary);
}

#[test]
fn info_attributes_removed() {
    follows_git_state("normalise-info-removed", mark_binary, |scratch| {
        std::fs::remove_file(scratch.path_of(".git/info/attributes"))
            .expect("remove info/attributes");
    });
}

/// `a.txt` committed with LF under `core.autocrlf=true`, held in CRLF with
/// line 10 changed.
fn one_line_changed(name: &str) -> Scratch {
    let scratch = Scratch::crlf_worktree(name, None);
    scratch.write("a.txt", numbered_lines(20));
    scratch.commit_all("initial");
    scratch.checkout("a.txt");
    scratch.write_crlf(
        "a.txt",
        &numbered_lines(20).replace("line 10\n", "CHANGED\n"),
    );
    scratch
}

/// A frame built after the config changed, on a worktree opened before it,
/// still diffs under the new config. A server that builds a frame per request
/// lives exactly like this.
#[test]
fn late_frame_follows() {
    let scratch = one_line_changed("normalise-late-frame");
    let worktree = scratch.worktree();
    scratch.git(&["config", "core.autocrlf", "false"]);

    let diff_of = |worktree: &Worktree| {
        let mut frame = worktree.frame();
        frame.advance().expect("advance");
        let at = frame
            .files()
            .iter()
            .position(|c| c.path == "a.txt")
            .expect("a.txt is changed");
        let (_, diff) = frame.diff(at).expect("diff");
        (diff.added, diff.removed)
    };
    let truth = diff_of(&scratch.worktree());
    assert_eq!(
        diff_of(&worktree),
        truth,
        "a frame built after the change diffed under the config the worktree opened with"
    );
}

/// A file that differs from its blob only in line endings is listed or not by
/// the config in force now, in a running frame as in a fresh one.
#[test]
fn status_follows_config() {
    let scratch = Scratch::crlf_worktree("normalise-status-config", None);
    scratch.write("a.txt", numbered_lines(20));
    scratch.commit_all("initial");
    scratch.checkout("a.txt");
    // The same bytes again, so the index's stat no longer vouches for them and
    // the walk has to compare content.
    scratch.write_crlf("a.txt", &numbered_lines(20));

    let listed = |frame: &Frame| frame.files().iter().any(|c| c.path == "a.txt");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    assert!(
        !listed(&frame),
        "the control is wrong: under core.autocrlf=true a.txt is unchanged"
    );

    scratch.git(&["config", "core.autocrlf", "false"]);
    let restarted = scratch.worktree();
    let mut cold = restarted.frame();
    cold.advance().expect("advance");
    assert!(
        listed(&cold),
        "the control is wrong: under core.autocrlf=false a.txt is changed"
    );

    frame.advance().expect("advance");
    assert!(
        listed(&frame),
        "the running frame listed files under the config it was opened with"
    );
}

/// A config gix cannot load keeps the one before it, and still lets an
/// info/attributes change and a later mended config reach the running frame.
#[test]
fn broken_config_followed() {
    let scratch = one_line_changed("normalise-broken-config");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let read = |frame: &mut Frame| {
        frame.advance().expect("advance");
        let at = frame
            .files()
            .iter()
            .position(|c| c.path == "a.txt")
            .expect("a.txt is changed");
        let (_, diff) = frame.diff(at).expect("diff");
        (diff.added, diff.removed, diff.binary)
    };
    support::settle_spans(&mut frame);
    let stale = read(&mut frame);
    let before = frame.stats();
    assert_eq!(read(&mut frame), stale, "an idle tick moved the diff");
    assert_eq!(
        delta(before, frame.stats()).computed,
        0,
        "an idle tick recomputed, so this cannot tell a dropped cache from a kept one"
    );

    // An include git reads with the config, and gix fails on.
    std::fs::write(scratch.path_of(".git/extra"), "[core\n").expect("write include");
    scratch.git(&["config", "core.autocrlf", "false"]);
    scratch.git(&["config", "include.path", "extra"]);
    assert_eq!(read(&mut frame), stale, "the reload was expected to fail");

    support::settle_spans(&mut frame);
    mark_binary(&scratch);
    assert!(
        read(&mut frame).2,
        "an info/attributes change kept the diffs cached before it while the config failed"
    );

    std::fs::remove_file(scratch.path_of(".git/info/attributes")).expect("unmark");
    assert_eq!(
        read(&mut frame),
        stale,
        "the reload was expected to fail still"
    );

    // The included file alone, so no fingerprinted file moves: only the retry
    // and the reload count can bring the frame round.
    support::settle_spans(&mut frame);
    std::fs::write(scratch.path_of(".git/extra"), "").expect("mend include");
    let truth = read(&mut scratch.worktree().frame());
    assert_ne!(
        truth, stale,
        "the control is wrong: the change has to move the diff"
    );
    assert_eq!(
        read(&mut frame),
        truth,
        "a mended include never reached the running frame"
    );
}

/// A config caught between a writer's steps, missing or empty, is not loaded
/// as no config at all.
#[test]
fn missing_config_skipped() {
    let scratch = one_line_changed("normalise-missing-config");
    // A key no system config sets, so losing the local one shows.
    let marks = scratch.path_of(".git/marks");
    std::fs::write(&marks, "a.txt binary\n").expect("write attributes");
    let marks = marks.to_str().expect("utf-8 path").replace('\\', "/");
    scratch.git(&["config", "core.attributesFile", &marks]);

    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let binary = |frame: &mut Frame| {
        frame.advance().expect("advance");
        let at = frame
            .files()
            .iter()
            .position(|c| c.path == "a.txt")
            .expect("a.txt is changed");
        frame.diff(at).expect("diff").1.binary
    };
    assert!(
        binary(&mut frame),
        "the control is wrong: core.attributesFile marks a.txt binary"
    );

    let config = scratch.path_of(".git/config");
    let bytes = std::fs::read(&config).expect("read config");
    std::fs::remove_file(&config).expect("remove config");
    let missing = binary(&mut frame);
    std::fs::write(&config, "").expect("truncate config");
    let empty = binary(&mut frame);
    std::fs::write(&config, bytes).expect("restore config");
    assert!(missing, "a missing config was loaded as none");
    assert!(empty, "an empty config was loaded as none");
}

/// Each encoding family gix builds in: western, legacy and asian.
#[test]
fn encoding_families() {
    // `é` in WINDOWS-1252, `а` in KOI8-R, `日本` in SHIFT-JIS.
    let cases: [(&str, &[u8]); 3] = [
        ("WINDOWS-1252", &[0xE9]),
        ("KOI8-R", &[0xC1]),
        ("SHIFT-JIS", &[0x93, 0xFA, 0x96, 0x7B]),
    ];
    for (encoding, word) in cases {
        let scratch = Scratch::new("normalise-legacy-encoding");
        scratch.write(
            ".gitattributes",
            format!("a.txt working-tree-encoding={encoding}\n"),
        );
        let mut before = Vec::new();
        for n in 0..20 {
            before.extend_from_slice(format!("line {n} ").as_bytes());
            before.extend_from_slice(word);
            before.push(b'\n');
        }
        scratch.write("a.txt", &before);
        scratch.commit_all("initial");
        let mut after = before.clone();
        after.extend_from_slice(word);
        after.push(b'\n');
        scratch.write("a.txt", &after);
        assert_eq!(
            scratch.git_numstat("a.txt"),
            Numstat::Lines(1, 0),
            "{encoding}: the fixture is wrong: git has to read one added line"
        );

        let worktree = scratch.worktree();
        let changes = changes_sorted(&worktree);
        let change = changes
            .iter()
            .find(|c| c.path == "a.txt")
            .unwrap_or_else(|| panic!("{encoding}: a.txt is not reported"));
        let diff = worktree
            .diff(change)
            .unwrap_or_else(|error| panic!("{encoding}: the diff failed: {error:?}"));
        assert_eq!(
            (diff.added, diff.removed),
            (1, 0),
            "{encoding}: git reports one added line"
        );
    }
}

/// Files committed under `KOI8-R` and `CP949`, then marked with the names v1.2.3
/// also read, plus one marked with a name nothing reads, and one ordinary file.
fn relabelled(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    scratch.write(
        ".gitattributes",
        "koi8.txt working-tree-encoding=KOI8-R\n\
         kept.txt working-tree-encoding=KOI8-R\n\
         gone.txt working-tree-encoding=KOI8-R\n\
         ks.txt working-tree-encoding=CP949\n",
    );
    // `а`, then `가`.
    for path in ["koi8.txt", "kept.txt", "gone.txt"] {
        scratch.write(path, [0xC1, b'\n']);
    }
    scratch.write("ks.txt", [0xB0, 0xA1, b'\n']);
    scratch.write("odd.txt", "ab\n");
    scratch.write("top.rs", "one\n");
    // Stamped before the index, so a stat that matches is trusted rather than
    // re-checked as git re-checks a file written in the index's own second.
    let past = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
    std::fs::File::options()
        .write(true)
        .open(scratch.root().join("odd.txt"))
        .and_then(|file| file.set_modified(past))
        .expect("stamp odd.txt");
    scratch.commit_all("initial");
    scratch.write(
        ".gitattributes",
        "koi8.txt working-tree-encoding=koi8\n\
         kept.txt working-tree-encoding=KOI8\n\
         gone.txt working-tree-encoding=koi8\n\
         ks.txt working-tree-encoding=ks_c_5601-1987\n\
         odd.txt working-tree-encoding=x-no-such-encoding\n",
    );
    scratch
}

/// An edit that keeps a file's size makes `gix` convert it, and a name `gix`
/// cannot resolve fails that conversion. Those files are decided as git
/// decides them, beside everything else, in one walk.
#[test]
fn unresolved_encoding_walk() {
    let scratch = relabelled("normalise-unresolved-walk");
    // Same size: `б`, `각`, and the same bytes written again.
    scratch.write("koi8.txt", [0xC2, b'\n']);
    scratch.write("ks.txt", [0xB0, 0xA2, b'\n']);
    scratch.write("kept.txt", [0xC1, b'\n']);
    scratch.write("odd.txt", "ac\n");
    scratch.write("top.rs", "two\n");
    std::fs::remove_file(scratch.root().join("gone.txt")).expect("remove");

    let worktree = scratch.worktree();
    let walks = worktree.status_walks();
    let changes = worktree
        .changes()
        .expect("one file in an encoding gix cannot name takes the whole walk down")
        .map(|c| c.expect("change"))
        .collect::<Vec<_>>();
    let kinds: Vec<(&str, &ChangeKind)> =
        changes.iter().map(|c| (c.path.as_str(), &c.kind)).collect();
    assert_eq!(
        kinds,
        [
            (".gitattributes", &ChangeKind::Modified),
            ("gone.txt", &ChangeKind::Removed),
            ("koi8.txt", &ChangeKind::Modified),
            ("ks.txt", &ChangeKind::Modified),
            ("odd.txt", &ChangeKind::Modified),
            ("top.rs", &ChangeKind::Modified),
        ],
        "not what git lists: kept.txt holds what was committed"
    );
    // A removal takes no second walk to pair.
    assert_eq!(
        worktree.status_walks() - walks,
        1,
        "the walk walks other than once"
    );

    for path in ["koi8.txt", "ks.txt"] {
        let change = changes.iter().find(|c| c.path == path).expect("listed");
        let diff = worktree
            .diff(change)
            .unwrap_or_else(|e| panic!("{path}: {e:?}"));
        assert_eq!((diff.added, diff.removed), (1, 1), "{path}: not decoded");
    }
    let odd = changes
        .iter()
        .find(|c| c.path == "odd.txt")
        .expect("listed");
    let error = format!(
        "{:?}",
        worktree.diff(odd).expect_err("an unknown name decodes")
    );
    assert!(
        error.contains("odd.txt") && error.contains("isn't available"),
        "the diff does not say why: {error}"
    );

    let walks = worktree.status_walks();
    let again = worktree.changes().expect("changes").count();
    assert_eq!(again, changes.len(), "the next walk lists something else");
    assert_eq!(
        worktree.status_walks() - walks,
        1,
        "the next walk walks other than once"
    );

    // As after an entry moves.
    worktree.retry_untracked();
    let walks = worktree.status_walks();
    let again = worktree.changes().expect("changes").count();
    assert_eq!(again, changes.len(), "a retry lists something else");
    assert_eq!(
        worktree.status_walks() - walks,
        1,
        "a retry walks other than once"
    );
}

/// An unresolved-label file that changed neither content nor mode is not
/// listed, and a mode change alone is.
#[cfg(unix)]
#[test]
fn unresolved_encoding_mode() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = relabelled("normalise-unresolved-mode");
    scratch.write("kept.txt", [0xC1, b'\n']);
    let exec = scratch.root().join("koi8.txt");
    std::fs::set_permissions(&exec, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    scratch.write("ks.txt", [0xB0, 0xA2, b'\n']);

    let worktree = scratch.worktree();
    let walks = worktree.status_walks();
    let listed: Vec<String> = changes_sorted(&worktree)
        .into_iter()
        .map(|c| c.path)
        .collect();
    assert_eq!(
        listed,
        [".gitattributes", "koi8.txt", "ks.txt"],
        "kept.txt was touched only, and koi8.txt changed mode"
    );
    assert_eq!(
        worktree.status_walks() - walks,
        1,
        "the walk walks other than once"
    );
}

/// An unresolved-label file that becomes a link, a folder, or reached through
/// a link lists as the walk lists one: a type change, then a removal twice.
#[cfg(unix)]
#[test]
fn unresolved_encoding_kinds() {
    let scratch = Scratch::new("normalise-unresolved-kinds");
    scratch.write(
        ".gitattributes",
        "link.txt working-tree-encoding=KOI8-R\n\
         folder.txt working-tree-encoding=KOI8-R\n\
         sub/a.txt working-tree-encoding=KOI8-R\n",
    );
    for path in ["link.txt", "folder.txt", "sub/a.txt", "real/a.txt"] {
        scratch.write(path, [0xC1, b'\n']);
    }
    scratch.write("odd.txt", "ab\n");
    scratch.commit_all("initial");
    scratch.write(
        ".gitattributes",
        "link.txt working-tree-encoding=koi8\n\
         folder.txt working-tree-encoding=koi8\n\
         sub/a.txt working-tree-encoding=koi8\n\
         odd.txt working-tree-encoding=x-no-such-encoding\n",
    );
    // Same size, so the walk converts them.
    scratch.write("odd.txt", "ac\n");
    for path in ["link.txt", "folder.txt", "sub/a.txt"] {
        scratch.write(path, [0xC2, b'\n']);
    }
    let worktree = scratch.worktree();
    changes_sorted(&worktree);
    let root = scratch.root();
    std::fs::remove_file(root.join("link.txt")).expect("remove");
    std::os::unix::fs::symlink("real/a.txt", root.join("link.txt")).expect("link");
    std::fs::remove_file(root.join("folder.txt")).expect("remove");
    scratch.write("folder.txt/inside", "x\n");
    std::fs::remove_dir_all(root.join("sub")).expect("remove");
    std::os::unix::fs::symlink("real", root.join("sub")).expect("link");

    let changes = changes_sorted(&worktree);
    let kind = |path: &str| {
        changes
            .iter()
            .find(|c| c.path == path)
            .map(|c| c.kind.clone())
    };
    assert_eq!(
        kind("link.txt"),
        Some(ChangeKind::TypeChange),
        "a file now a link"
    );
    assert_eq!(
        kind("folder.txt"),
        Some(ChangeKind::Removed),
        "a file now a folder"
    );
    assert_eq!(
        kind("sub/a.txt"),
        Some(ChangeKind::Removed),
        "a file reached through a link"
    );
}

/// Pairing renames converts every untracked file, and one in an encoding `gix`
/// cannot resolve still lists, with every other untracked file.
#[test]
fn unresolved_untracked() {
    let scratch = Scratch::new("normalise-unresolved-untracked");
    scratch.write("gone.rs", "one\n");
    scratch.write("top.rs", "one\n");
    scratch.commit_all("initial");
    scratch.write(".gitattributes", "*.txt working-tree-encoding=koi8\n");
    scratch.write("new.txt", [0xC1, b'\n']);
    std::fs::remove_file(scratch.root().join("gone.rs")).expect("remove");

    let worktree = scratch.worktree();
    let listed = |worktree: &Worktree| -> Vec<(String, ChangeKind)> {
        changes_sorted(worktree)
            .into_iter()
            .map(|c| (c.path, c.kind))
            .collect()
    };
    let expected = [
        (".gitattributes".to_owned(), ChangeKind::Added),
        ("gone.rs".to_owned(), ChangeKind::Removed),
        ("new.txt".to_owned(), ChangeKind::Added),
    ];
    assert_eq!(
        listed(&worktree),
        expected,
        "the untracked files are dropped"
    );
    assert_eq!(
        worktree.untracked_lost(),
        None,
        "the pane says untracked files are lost"
    );

    let walks = worktree.status_walks();
    assert_eq!(
        listed(&worktree),
        expected,
        "the next walk lists something else"
    );
    assert_eq!(
        worktree.status_walks() - walks,
        1,
        "the next walk walks other than once"
    );
}

/// An untracked file nothing can convert leaves a file moved beside it paired
/// by its bytes, with nothing scored.
#[test]
fn unconvertible_beside_move() {
    let scratch = Scratch::new("normalise-unconvertible-move");
    scratch.write("a.rs", "one\ntwo\n");
    scratch.commit_all("initial");
    scratch.write(
        ".gitattributes",
        "*.txt working-tree-encoding=x-no-such-encoding\n",
    );
    scratch.write("new.txt", "ab\n");
    scratch.write("moved/b.rs", "one\ntwo\n");
    scratch.remove("a.rs");

    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let listed: Vec<(&str, &ChangeKind)> = frame
        .files()
        .iter()
        .map(|c| (c.path.as_str(), &c.kind))
        .collect();
    let from = "a.rs".to_owned();
    assert_eq!(
        listed,
        [
            (".gitattributes", &ChangeKind::Added),
            ("moved/b.rs", &ChangeKind::Renamed { from }),
            ("new.txt", &ChangeKind::Added),
        ],
        "one file nothing converts undid the other's rename"
    );
    assert_eq!(
        frame.stats().pairs_scored,
        0,
        "an unchanged move was scored rather than paired by its bytes"
    );
}

/// A `filter` section git cannot read leaves a file moved unchanged paired: the
/// walk runs no filter, so it needs none of them.
#[test]
fn broken_filter_beside_move() {
    let scratch = Scratch::new("normalise-broken-filter-move");
    scratch.write("a.rs", "one\ntwo\n");
    scratch.commit_all("initial");
    scratch.write("moved/b.rs", "one\ntwo\n");
    scratch.remove("a.rs");
    scratch.git(&["config", "filter.odd.required", "maybe"]);
    let changes = changes_sorted(&scratch.worktree());
    let from = "a.rs".to_owned();
    assert_eq!(changes.len(), 1, "the move is not one rename: {changes:?}");
    assert_eq!(changes[0].kind, ChangeKind::Renamed { from });
}

/// A file with an unresolved label replaced by a fifo is never opened.
#[cfg(unix)]
#[test]
fn unresolved_fifo() {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::mpsc;
    use std::time::Duration;

    let scratch = Scratch::new("normalise-unresolved-fifo");
    scratch.write(".gitattributes", "run.txt working-tree-encoding=KOI8-R\n");
    scratch.write("run.txt", [0xC1, b'\n']);
    let run = scratch.root().join("run.txt");
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    scratch.write("odd.txt", "ab\n");
    scratch.commit_all("initial");
    scratch.write(
        ".gitattributes",
        "run.txt working-tree-encoding=koi8\nodd.txt working-tree-encoding=koi8\n",
    );
    // Same size, so the walk converts both.
    scratch.write("run.txt", [0xC2, b'\n']);
    scratch.write("odd.txt", "ac\n");
    let worktree = scratch.worktree();
    changes_sorted(&worktree);
    std::fs::remove_file(&run).expect("remove");
    let made = std::process::Command::new("mkfifo")
        .args(["-m", "755"])
        .arg(&run)
        .status()
        .is_ok_and(|status| status.success());
    if !made {
        return;
    }

    let root = scratch.root().to_path_buf();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let worktree = vigia_core::Worktree::discover(&root).expect("discover");
        let changes = changes_sorted(&worktree);
        let change = changes.iter().find(|c| c.path == "run.txt").cloned();
        let read = change.map(|change| worktree.diff(&change).is_ok());
        let _ = tx.send(read);
    });
    // Detached on purpose: a thread parked in `open` never returns.
    match rx.recv_timeout(support::ceiling(Duration::from_secs(10))) {
        Ok(read) => assert_eq!(
            read,
            Some(true),
            "the fifo is not listed, or its diff fails"
        ),
        Err(mpsc::RecvTimeoutError::Timeout) => panic!("the walk is inside an open of the fifo"),
        Err(mpsc::RecvTimeoutError::Disconnected) => panic!("the walk panicked"),
    }
}

/// An unresolved-label file that leaves the index lists as the walk lists it.
#[test]
fn unresolved_untracked_again() {
    let scratch = relabelled("normalise-unresolved-rm");
    scratch.write("koi8.txt", [0xC2, b'\n']);
    let worktree = scratch.worktree();
    changes_sorted(&worktree);
    scratch.git(&["rm", "-q", "--cached", "koi8.txt"]);
    worktree.retry_untracked();
    let kind = changes_sorted(&worktree)
        .into_iter()
        .find(|c| c.path == "koi8.txt")
        .map(|c| c.kind);
    assert_eq!(
        kind,
        Some(ChangeKind::Added),
        "a file no longer tracked is hidden"
    );
}

/// Only a file the walk would read is listed, however many carry the label.
#[test]
fn unresolved_few() {
    let scratch = Scratch::new("normalise-unresolved-few");
    scratch.write(".gitattributes", "*.txt working-tree-encoding=KOI8-R\n");
    for n in 0..40 {
        scratch.write(&format!("f{n}.txt"), [0xC1, b'\n']);
    }
    // Stamped before the index, so the walk trusts their stat.
    let past = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
    for n in 0..40 {
        std::fs::File::options()
            .write(true)
            .open(scratch.root().join(format!("f{n}.txt")))
            .and_then(|file| file.set_modified(past))
            .expect("stamp");
    }
    scratch.commit_all("initial");
    scratch.write(".gitattributes", "*.txt working-tree-encoding=koi8\n");
    scratch.write("f0.txt", [0xC2, b'\n']);
    let worktree = scratch.worktree();
    let listed: Vec<String> = changes_sorted(&worktree)
        .into_iter()
        .map(|c| c.path)
        .collect();
    assert_eq!(listed, [".gitattributes", "f0.txt"], "not what git lists");
}

/// An unresolved-label file that comes into conflict lists as the conflict it
/// is.
#[test]
fn unresolved_conflict() {
    let scratch = relabelled("normalise-unresolved-conflict");
    scratch.write("koi8.txt", [0xC2, b'\n']);
    let worktree = scratch.worktree();
    changes_sorted(&worktree);

    scratch.git(&["checkout", "-q", "--", "."]);
    scratch.git(&["checkout", "-q", "-b", "side"]);
    scratch.write("koi8.txt", [0xC3, b'\n']);
    scratch.git(&["commit", "-q", "-am", "side"]);
    scratch.git(&["checkout", "-q", "-"]);
    scratch.write("koi8.txt", [0xC4, b'\n']);
    scratch.git(&["commit", "-q", "-am", "main"]);
    let _ = std::process::Command::new("git")
        .args(["merge", "-q", "side"])
        .current_dir(scratch.root())
        .output();
    worktree.retry_untracked();
    let kind = changes_sorted(&worktree)
        .into_iter()
        .find(|c| c.path == "koi8.txt")
        .map(|c| c.kind);
    assert_eq!(kind, Some(ChangeKind::Conflict), "the conflict is hidden");
}

/// A file under an aliased label, renamed to a path outside the label's
/// pattern, lists as one rename.
#[test]
fn unresolved_renamed_out() {
    let scratch = Scratch::new("normalise-unresolved-renamed-out");
    scratch.write(".gitattributes", "a.txt working-tree-encoding=KOI8-R\n");
    scratch.write("a.txt", "hello\n");
    scratch.commit_all("initial");
    scratch.write(".gitattributes", "a.txt working-tree-encoding=koi8\n");
    // Read by the walk, which converts it under the label `gix` cannot resolve.
    scratch.write("a.txt", "hello\n");
    let worktree = scratch.worktree();
    changes_sorted(&worktree);

    let root = scratch.root();
    std::fs::rename(root.join("a.txt"), root.join("b.md")).expect("rename");
    let kinds: Vec<(String, ChangeKind)> = changes_sorted(&worktree)
        .into_iter()
        .map(|c| (c.path, c.kind))
        .collect();
    assert_eq!(
        kinds,
        [
            (".gitattributes".to_owned(), ChangeKind::Modified),
            (
                "b.md".to_owned(),
                ChangeKind::Renamed {
                    from: "a.txt".to_owned()
                }
            ),
        ],
        "the rename is not paired"
    );
}

/// An unresolved-label file rewritten with other line endings changes size
/// but not its stored content. Its size alone lists it, as `git status` does.
#[test]
fn unresolved_size_moved() {
    let scratch = Scratch::new("normalise-unresolved-size");
    scratch.write(
        ".gitattributes",
        "a.txt text working-tree-encoding=KOI8-R\n",
    );
    scratch.write("a.txt", "one\ntwo\n");
    scratch.commit_all("initial");
    scratch.write(".gitattributes", "a.txt text working-tree-encoding=koi8\n");
    scratch.git(&["add", ".gitattributes"]);
    scratch.git(&["commit", "-q", "-m", "relabel"]);
    scratch.write("a.txt", "one\r\ntwo\r\n");

    let git: Vec<String> = scratch
        .git(&["status", "--porcelain", "--untracked-files=all"])
        .lines()
        .map(|line| line[3..].to_owned())
        .collect();
    assert_eq!(git, ["a.txt"], "the fixture is wrong: git does not list it");
    let listed: Vec<String> = changes_sorted(&scratch.worktree())
        .into_iter()
        .map(|c| c.path)
        .collect();
    assert_eq!(listed, git, "not what git lists");
}
