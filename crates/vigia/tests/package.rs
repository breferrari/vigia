//! What the published `.crate` carries, and what the release pipeline does.

#[path = "support/mod.rs"]
mod screen;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// The two shapes a test uses to read outside this package.
const PATH_ATTRIBUTE: &str = concat!("#[path = \"..", "/../");
const CLIMBING_LITERAL: &str = concat!("\"..", "/..");
/// One level up reaches a sibling crate, which is outside this package just as
/// surely as the repository root is.
const SIBLING_LITERAL: &str = concat!("join(\"..", "\")");

/// How many of `vigia`'s test files read outside the package.
const ESCAPING_FILES: usize = 49;

/// The English spelling of [`ESCAPING_FILES`], which is how the prose says it.
const ESCAPING_FILES_SPELLED: &str = "forty-nine";

/// The repository root, two levels above this package.
fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the repository root is two levels above this package")
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

/// Every `.rs` file directly under this package's `tests/`, by file name.
fn test_files() -> Vec<(String, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut found: Vec<(String, String)> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .map(|entry| entry.expect("a readable directory entry").path())
        .filter(|path| path.extension().is_some_and(|e| e == "rs"))
        .map(|path| {
            let name = path
                .file_name()
                .expect("a file with an extension has a name")
                .to_string_lossy()
                .into_owned();
            (name, read(&path))
        })
        .collect();
    found.sort();
    // Twenty-two today.
    assert!(
        found.len() >= 20,
        "found only {} test files, which means the scan is looking in the wrong \
         place and every assertion built on it is vacuous",
        found.len()
    );
    found
}

/// Does this test's source read anything outside the package?
fn escapes(source: &str) -> bool {
    source.contains(PATH_ATTRIBUTE)
        || (source.contains("CARGO_MANIFEST_DIR")
            && (source.contains(CLIMBING_LITERAL) || source.contains(SIBLING_LITERAL)))
}

/// Every test file that reads outside the package, by name, sorted.
fn escaping_tests() -> Vec<String> {
    let escaping: Vec<String> = test_files()
        .into_iter()
        .filter(|(_, source)| escapes(source))
        .map(|(name, _)| name)
        .collect();

    // Exactly this many, not at least.
    assert_eq!(
        escaping.len(),
        ESCAPING_FILES,
        "the three documents that state this count all say {ESCAPING_FILES}. \
         Found {}: {escaping:?}. Update them together",
        escaping.len()
    );
    // This file must be among them, which is the check with the sharpest teeth:
    // `package.rs` reads the spec and three workflows, so if the scanner stops seeing
    // it, the scanner is broken rather than the repository clean.
    assert!(
        escaping.iter().any(|name| name == "package.rs"),
        "the scanner no longer detects its own escape, so it has stopped \
         working: {escaping:?}"
    );

    escaping
}

/// The entries of a TOML array declared as `key = [ … ]`.
fn toml_array(source: &str, key: &str) -> Vec<String> {
    // Comments first, on the same rule as `without_comments` for YAML: a `#` anywhere
    // inside a multi-line array would otherwise be split on commas along with
    // everything else and produce entries made of prose.
    let source = without_comments(source);
    let start = source
        .find(&format!("\n{key} = ["))
        .unwrap_or_else(|| panic!("expected a `{key} = [` array in this manifest"));
    let open = source[start..].find('[').expect("the array opens") + start;
    let close = source[open..]
        .find(']')
        .unwrap_or_else(|| panic!("the `{key}` array is never closed"))
        + open;
    source[open + 1..close]
        .split(',')
        .map(|entry| entry.trim().trim_matches('"').to_owned())
        .filter(|entry| !entry.is_empty())
        .collect()
}

/// The shell commands a workflow actually runs, one string per step.
fn run_commands(yaml: &str) -> Vec<String> {
    let lines: Vec<&str> = yaml.lines().collect();
    let mut commands = Vec::new();
    let mut index = 0;

    while index < lines.len() {
        let line = lines[index];
        let trimmed = line.trim_start();
        // `- run:` as well as `run:`, since the first step of a list carries the dash
        // on the same line as its first key.
        let (rest, indent) = if let Some(rest) = trimmed.strip_prefix("- run:") {
            (rest, line.len() - trimmed.len() + 2)
        } else if let Some(rest) = trimmed.strip_prefix("run:") {
            (rest, line.len() - trimmed.len())
        } else {
            index += 1;
            continue;
        };
        let rest = rest.trim();

        // `|`, `>`, and either with a chomping indicator (`|-`, `|+`, `>-`) or
        // an explicit indentation digit. All are ordinary YAML and `|-` in
        // particular is what a formatter or a careful author writes, so reading
        // only the bare forms turned a legitimate rewrite into a red claiming
        // the file had no publish command.
        let is_block = rest.is_empty()
            || (rest.starts_with(['|', '>'])
                && rest[1..]
                    .chars()
                    .all(|c| matches!(c, '-' | '+' | '0'..='9')));

        // Both arms absorb the continuation lines, and only the block one did at first.
        let mut collected: Vec<String> = if is_block {
            Vec::new()
        } else {
            vec![rest.to_owned()]
        };
        index += 1;
        while index < lines.len() {
            let next = lines[index];
            if next.trim().is_empty() {
                index += 1;
                continue;
            }
            let next_indent = next.len() - next.trim_start().len();
            if next_indent <= indent {
                break;
            }
            collected.push(next.trim().to_owned());
            index += 1;
        }
        let mut body = collected.join("\n");

        // Shell line continuations, so a flag on the next physical line belongs
        // to the same command.
        while let Some(at) = body.find("\\\n") {
            body.replace_range(at..at + 2, " ");
        }
        commands.push(body.split_whitespace().collect::<Vec<_>>().join(" "));
    }

    commands
}

/// Did `cargo package` fail because this machine cannot reach the registry,
/// rather than because the manifest is broken?
fn registry_unreachable(stderr: &str) -> bool {
    const MARKERS: [&str; 7] = [
        "offline mode",
        "failed to fetch",
        "failed to download",
        "network failure",
        "spurious network error",
        "could not connect",
        "could not resolve",
    ];
    // Only the lines cargo failed on.
    let lowered = stderr.to_lowercase();
    lowered
        .lines()
        .filter(|line| !line.trim_start().starts_with("warning:"))
        .any(|line| MARKERS.iter().any(|marker| line.contains(marker)))
}

/// Assert that `preflight` carries a create-then-delete write probe against
/// `repo`, anchored on the shell variable naming the ref it creates.
fn assert_write_probe(preflight: &str, ref_var: &str, repo: &str) {
    // `refs/` rather than `refs/heads/`: the two probes deliberately sit in
    // different namespaces, since only one of them needs to avoid raising a
    // branch event, and the anchor is about which probe this is rather than
    // where it writes.
    let opens = format!("{ref_var}=\"refs/");
    let creates = format!("repos/{repo}/git/refs");
    let undoes = format!("repos/{repo}/git/${{{ref_var}}}");

    let at = preflight
        .find(&opens)
        .unwrap_or_else(|| panic!("no probe names a ref in `{ref_var}`: {preflight}"));
    let created = preflight.find(&creates).unwrap_or_else(|| {
        panic!(
            "the pre-flight must attempt a real write to {repo}. Reading it, or \
             reading a permissions field about it, both pass for a token that \
             cannot push: {preflight}"
        )
    });
    let undone = preflight.find(&undoes).unwrap_or_else(|| {
        panic!(
            "the write probe against {repo} must undo itself, or every run leaves a branch behind"
        )
    });
    assert!(
        at < created && created < undone,
        "the {repo} probe is out of order: it must name the ref, create it, then delete it"
    );

    // The verb, not only the endpoint. Naming the URL alone leaves the probe
    // green after its create is quietly changed to a read, and reading proves
    // nothing here: reading a public repository needs no grant at all.
    assert!(
        preflight[at..created].contains("-X POST"),
        "the probe of {repo} is not a write: {}",
        &preflight[at..created]
    );
    assert!(
        preflight[created..undone].contains("-X DELETE"),
        "the probe of {repo} does not delete the ref it created: {}",
        &preflight[created..undone]
    );
    // And the create is checked, or a 403 passes silently: `curl` exits 0 on
    // one, and the delete that follows would be undoing a ref never made.
    let checked = &preflight[created..undone];
    assert!(
        checked.contains(r#"!= "201""#),
        "nothing checks that the write probe against {repo} succeeded: {checked}"
    );
    assert!(
        checked.contains("exit 1"),
        "the write probe against {repo} notices a failed create and continues \
         anyway, which is a probe that reports rather than guards: {checked}"
    );
}

/// The hand-off's dispatch of the release. The push step dispatches bump.yml too,
/// when the default branch moved under it, so the file's first dispatch is not this.
fn hand_off_dispatch(bump: &str) -> String {
    run_commands(step_block(bump, "hand off to the release"))
        .into_iter()
        .find(|command| command.contains("gh workflow run"))
        .expect("bump.yml dispatches the release")
}

/// The step named `name`, from its `- name:` to the next step's.
fn step_block<'a>(bump: &'a str, name: &str) -> &'a str {
    let header = format!("- name: {name}");
    let at = bump
        .find(&header)
        .unwrap_or_else(|| panic!("the workflow has no step named `{name}`"));
    let rest = &bump[at + header.len()..];
    rest.find("\n      - ").map_or(rest, |end| &rest[..end])
}

/// The mapping keys sitting at exactly `indent` columns, unquoted.
fn keys_at_indent(text: &str, indent: usize) -> Vec<String> {
    text.lines()
        .filter(|line| {
            line.len() > indent
                && line[..indent].chars().all(|c| c == ' ')
                && !line[indent..].starts_with(' ')
        })
        .filter_map(|line| line.trim().split_once(':'))
        .map(|(key, _)| {
            key.trim()
                .trim_matches(|c| c == '"' || c == '\'')
                .to_owned()
        })
        .collect()
}

/// A step that must run on every dispatch carries nothing that can skip it.
fn assert_step_always_runs(bump: &str, name: &str) {
    let keys = keys_at_indent(step_block(bump, name), 8);
    for key in ["if", "continue-on-error"] {
        assert!(
            !keys.contains(&key.to_owned()),
            "the `{name}` step carries a `{key}:`, so it can be skipped or its \
             failure ignored while every gate reading its commands stays green"
        );
    }
}

/// The step named `name` runs only when this is not a rehearsal.
fn assert_step_skips_a_rehearsal(bump: &str, name: &str) {
    let block = step_block(bump, name);
    let at = block
        .find("        if:")
        .unwrap_or_else(|| panic!("the `{name}` step has no `if:` at all"));
    let condition = block[at..]
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .trim_start_matches("if:")
        .trim();
    // The whole condition, not a substring of it. `!inputs.rehearse ||
    // github.event_name == 'workflow_dispatch'` contains the needle and is
    // always true, so a `contains` check licenses the exact thing it forbids.
    assert_eq!(
        condition, "${{ !inputs.rehearse }}",
        "the `{name}` step's condition is `{condition}`, which is not simply \
         `not a rehearsal`, so a rehearsal may move the default branch it \
         promises to leave alone"
    );
}

/// One job, carrying nothing that can skip it.
fn assert_one_job_that_always_runs(bump: &str) {
    let jobs = &bump[bump.find("\njobs:").expect("bump.yml defines jobs")..];
    let names = keys_at_indent(jobs, 2);
    assert_eq!(
        names.len(),
        1,
        "bump.yml defines {} jobs ({names:?}); the gates below reason about one, \
         and a second job that nothing `needs:` runs the commit whether or not \
         the tokens were checked",
        names.len()
    );

    let job = keys_at_indent(jobs, 4);
    for key in ["if", "continue-on-error"] {
        assert!(
            !job.contains(&key.to_owned()),
            "the bump job carries a `{key}:`, which skips or forgives every step \
             in it at once, including the pre-flight"
        );
    }
}

/// `first` appears before `second` in the workflow's text.
fn assert_precedes(bump: &str, first: &str, second: &str, why: &str) {
    let at = bump
        .find(first)
        .unwrap_or_else(|| panic!("`{first}` is not in bump.yml at all"));
    let then = bump
        .find(second)
        .unwrap_or_else(|| panic!("`{second}` is not in bump.yml at all"));
    assert!(at < then, "{why}");
}

/// Text with its `#` comments removed, so a `contains` check cannot be
/// satisfied by prose *about* the thing instead of the thing.
fn without_comments(text: &str) -> String {
    text.lines()
        .map(|line| line.split_once('#').map_or(line, |(code, _)| code))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The `exclude` patterns in this package's manifest.
fn exclude_patterns() -> Vec<String> {
    toml_array(
        &read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")),
        "exclude",
    )
}

/// Does `pattern` cover `tests/<name>`?
fn covers(pattern: &str, name: &str) -> bool {
    let target = format!("tests/{name}");
    match pattern.strip_suffix("**") {
        Some(prefix) => target.starts_with(prefix),
        None => {
            assert!(
                !pattern.contains('*'),
                "`{pattern}` uses a glob shape this gate cannot evaluate; teach \
                 `covers` about it rather than letting it answer no"
            );
            pattern == target
        }
    }
}

/// The files that hold the spec, in section order.
const SPEC_FILES: [&str; 7] = [
    ".specify/memory/constitution.md",
    "specs/005-glanceability/spec.md",
    "specs/006-architecture/spec.md",
    "specs/007-testing/spec.md",
    "specs/009-distribution/spec.md",
    "specs/011-behaviour/spec.md",
    "specs/011-behaviour/undecided.md",
];

/// The spec as one text.
fn spec() -> String {
    SPEC_FILES.into_iter().map(repo_file).collect()
}

/// Read a workspace-level file by repository-relative path.
fn repo_file(relative: &str) -> String {
    read(&repo_root().join(relative))
}

/// Every workspace member, as (repository-relative directory, package name).
fn workspace_members() -> Vec<(String, String)> {
    toml_array(&repo_file("Cargo.toml"), "members")
        .into_iter()
        .map(|dir| {
            // Comments stripped first, which is the rule every other parser in this
            // file follows and the one a line-prefix scan needs most: a `# name =
            // "the-old-name"` sitting between `[package]` and the real field is exactly
            // what someone leaves behind while renaming a crate, and `find_map` would
            // take it.
            let manifest = without_comments(&repo_file(&format!("{dir}/Cargo.toml")));
            let package = manifest
                .split_once("[package]")
                .unwrap_or_else(|| panic!("{dir}/Cargo.toml has no [package] section"))
                .1
                .lines()
                .find_map(|line| line.trim().strip_prefix("name = "))
                .map(|name| name.trim().trim_matches('"').to_owned())
                .unwrap_or_else(|| panic!("{dir}/Cargo.toml declares no package name"));
            (dir, package)
        })
        .collect()
}

/// The members `cargo publish --workspace` actually ships: every workspace
/// member whose manifest does not declare `publish = false`.
fn published_members() -> Vec<(String, String)> {
    workspace_members()
        .into_iter()
        .filter(|(dir, _)| {
            !without_comments(&repo_file(&format!("{dir}/Cargo.toml")))
                .split_once("[package]")
                .map(|(_, rest)| rest)
                .unwrap_or_default()
                .lines()
                .take_while(|line| !line.trim_start().starts_with('['))
                .any(|line| line.trim().starts_with("publish = false"))
        })
        .collect()
}

/// Whether a `cargo package --list` names `file` at the package root.
fn listed_has(listed: &str, file: &str) -> bool {
    listed.lines().any(|line| line.trim() == file)
}

/// `cargo package --list` for one member, or `None` if the registry is away.
fn package_list(package: &str, gate: &str) -> Option<String> {
    let output = Command::new(env!("CARGO"))
        .args(["package", "--list", "--allow-dirty", "-p", package])
        .current_dir(repo_root())
        // Colour off, or the classifier below cannot see a `warning:`.
        .env("CARGO_TERM_COLOR", "never")
        .output();

    let output = match output {
        Ok(output) if output.status.success() => output,
        Ok(output) => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                registry_unreachable(&stderr),
                "`cargo package --list -p {package}` failed for a reason that is \
                 not the registry being unreachable, so this is the gate firing \
                 rather than the gate being unavailable:\n{stderr}"
            );
            eprintln!(
                "::warning::SKIPPED {gate}: the registry index is unreachable, so \
                 this gate proved nothing about {package} on this run. \
                 RELEASE-SMOKE.md §1 covers it by hand.\n{stderr}"
            );
            return None;
        }
        Err(e) => panic!("could not run cargo at all: {e}"),
    };

    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Every test that reads outside this package is excluded from the package.
#[test]
fn every_test_that_reads_outside_the_package_is_excluded_from_it() {
    let patterns = exclude_patterns();
    let escaping = escaping_tests();

    for name in &escaping {
        assert!(
            patterns.iter().any(|p| covers(p, name)),
            "tests/{name} reads outside the package but no `exclude` pattern \
             covers it, so a published .crate would carry a test that cannot \
             compile. Patterns are {patterns:?}"
        );
    }
}

/// Spec §9 names every test file that escapes, and the naming is checked
/// rather than trusted.
#[test]
fn the_spec_names_every_test_that_escapes_the_package() {
    let spec = spec();
    let bullet = spec
        .lines()
        .find(|line| line.contains("A published `.crate` does not carry"))
        .expect("spec §9 carries the escape bullet");

    for name in escaping_tests() {
        assert!(
            bullet.contains(&format!("`{name}`")),
            "tests/{name} escapes the package and spec §9's escape bullet \
             does not name it. That bullet was wrong by a factor of four for \
             two phases for exactly this reason"
        );
    }

    // And every document that states the count states the right one.
    for (path, text, phrase) in [
        (
            "specs/009-distribution/spec.md",
            spec.as_str(),
            format!("{ESCAPING_FILES_SPELLED} of `vigia`'s test files"),
        ),
        (
            "crates/vigia/Cargo.toml",
            &read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")),
            format!("counts {ESCAPING_FILES_SPELLED} *files*"),
        ),
        (
            "RELEASE-SMOKE.md",
            &repo_file("RELEASE-SMOKE.md"),
            format!("{ESCAPING_FILES_SPELLED} test files that read"),
        ),
    ] {
        assert!(
            text.contains(&phrase),
            "{path} should say {phrase:?}, matching the {ESCAPING_FILES} \
             counted from disk. All three move together"
        );
    }
}

/// The command scan reads commands and nothing else.
#[test]
fn only_the_commands_a_workflow_runs_are_read_as_commands() {
    let inline = run_commands("    steps:\n      - run: cargo publish --workspace\n");
    assert_eq!(inline, vec!["cargo publish --workspace"]);

    // A block scalar, which is what a step becomes the moment it needs a
    // `set -euo pipefail`. The first version of the scan returned nothing here.
    let block = run_commands(
        "      - name: publish\n        run: |\n          set -euo pipefail\n          cargo publish --workspace --locked\n      - name: next\n",
    );
    assert_eq!(
        block,
        vec!["set -euo pipefail cargo publish --workspace --locked"],
        "a block body is one command, and the step after it is not part of it"
    );

    // A `name:` quoting the command is not the command. The second version of
    // the scan matched this and so passed while the real step did nothing.
    let decoy = run_commands(
        "      - name: publish (was cargo publish --workspace --locked, split for retries)\n        run: echo skip\n",
    );
    assert_eq!(
        decoy,
        vec!["echo skip"],
        "a step's name may say anything; only its `run:` is a command"
    );

    // A continuation, so a flag on the second physical line is still part of
    // the command. `--dry-run` hidden this way passed the gate that exists to
    // reject it.
    let continued = run_commands(
        "        run: |\n          cargo publish --workspace --locked \\\n            --dry-run\n",
    );
    assert_eq!(
        continued,
        vec!["cargo publish --workspace --locked --dry-run"],
        "a `\\` continuation joins, or a flag on the next line is invisible"
    );

    // A continuation after the *inline* form.
    let inline_continued = run_commands(
        "        run: cargo publish --workspace --locked \\\n          --dry-run\n        env:\n          TOKEN: x\n",
    );
    assert_eq!(
        inline_continued,
        vec!["cargo publish --workspace --locked --dry-run"],
        "an inline command continues onto more-indented lines, and stops at the \
         next sibling key"
    );

    // A chomping indicator is still a block scalar. Reading `|-` as the command
    // itself dropped the body and reported the file had no publish in it.
    let chomped = run_commands("        run: |-\n          cargo publish --workspace --locked\n");
    assert_eq!(
        chomped,
        vec!["cargo publish --workspace --locked"],
        "`|-` is ordinary YAML and must read as a block, not as a command"
    );

    // The dash form bounds its body by the *key's* column, not the dash's.
    // Measuring from the dash swallowed the step's sibling keys.
    let dashed = run_commands(
        "      - run: |\n          cargo publish --workspace\n        env:\n          TOKEN: x\n",
    );
    assert_eq!(
        dashed,
        vec!["cargo publish --workspace"],
        "`env:` is a sibling key of `run:`, not part of the command"
    );

    // And the real file yields exactly one command containing a publish.
    let real = run_commands(&without_comments(&repo_file(
        ".github/workflows/publish-crates-io.yml",
    )));
    assert_eq!(
        real.iter()
            .filter(|command| command.contains("cargo publish"))
            .count(),
        1,
        "the real workflow should hold exactly one publish: {real:?}"
    );
}

/// The skip condition is checked against stderr cargo really produced.
#[test]
fn the_unreachable_registry_is_told_apart_from_a_broken_manifest() {
    // Captured: `CARGO_HOME=<empty> CARGO_NET_OFFLINE=true cargo package --list`
    let cold_offline = "error: no matching package named `notify` found\n\
         location searched: crates.io index\n\
         required by package `vigia-core v0.1.0 (…/crates/vigia-core)`\n\
         As a reminder, you're using offline mode (--offline) which can \
         sometimes cause surprising resolution failures, if this error is too \
         confusing you may wish to retry without `--offline`.";
    assert!(
        registry_unreachable(cold_offline),
        "the offline shape must skip, or an offline developer gets a red they \
         cannot act on"
    );

    // Captured: the same command with `readme = "READMEE.md"` in the manifest.
    let broken_manifest = "error: readme `READMEE.md` does not appear to exist (relative to \
         `…/crates/vigia`).\nPlease update the readme setting in the manifest \
         at `…/crates/vigia/Cargo.toml`.";
    assert!(
        !registry_unreachable(broken_manifest),
        "a broken manifest must fire the gate; skipping here is exactly the \
         defect that let a one-character typo turn the package gate green"
    );

    // The capitalised forms, since cargo does not capitalise consistently and
    // the match is case-insensitive for that reason rather than by habit.
    assert!(
        registry_unreachable("Could not connect to server"),
        "cargo capitalises this one mid-sentence"
    );
    assert!(
        registry_unreachable("Caused by: [5] Could not resolve proxy name"),
        "the proxy shape is a resolution failure too"
    );

    // And an unrelated failure is not swallowed.
    assert!(
        !registry_unreachable("error: failed to parse manifest at `Cargo.toml`"),
        "a manifest parse error is the gate firing, not the gate being \
         unavailable"
    );

    // Every marker is exercised, because a marker nobody has ever matched is the thing
    // this whole function was rewritten to stop being.
    for marker in [
        "error: failed to fetch `https://github.com/rust-lang/crates.io-index`",
        "error: failed to download from `https://crates.io/api/v1/crates/gix`",
        "Caused by: network failure seems to have happened",
        "error: spurious network error (3 tries remaining)",
    ] {
        assert!(
            registry_unreachable(marker),
            "{marker:?} should read as an unreachable registry"
        );
    }

    // A *recovered* blip must not vouch for a later, unrelated failure. Cargo
    // prints the warning and carries on, so this transcript ends in a broken
    // manifest and has to fire the gate despite the network line above it.
    let recovered_then_broken = "warning: spurious network error (3 tries remaining)\n\
         error: readme `READMEE.md` does not appear to exist";
    assert!(
        !registry_unreachable(recovered_then_broken),
        "a warning cargo recovered from must not excuse the error it then hit"
    );
}

/// The internal dependency's pinned version is the workspace version.
#[test]
fn the_internal_dependency_tracks_the_workspace_version() {
    let root = repo_file("Cargo.toml");
    let clean = without_comments(&root);

    // Scoped to the `[workspace.package]` block, not the first `version = ` in the
    // file.
    let package_block = clean
        .split("\n[workspace.package]")
        .nth(1)
        .expect("the root manifest declares [workspace.package]");
    let package_block = package_block
        .split_once("\n[")
        .map_or(package_block, |(block, _)| block);

    let workspace_version = package_block
        .lines()
        .find_map(|line| line.trim().strip_prefix("version = "))
        .map(|value| value.trim().trim_matches('"').to_owned())
        .expect("[workspace.package] declares a version");

    // Taken to the next `"` rather than to the end of the line, because the keys
    // inside an inline table have no required order: writing
    // `{ version = "0.1.0", path = … }` is equally valid TOML and the
    // end-of-line form read it as `0.1.0", path = "crates/vigia-core`, which
    // reports a stale pin that is not stale.
    let pinned = clean
        .lines()
        .find(|line| line.trim_start().starts_with("vigia-core = {"))
        .and_then(|line| line.split_once("version = \""))
        .and_then(|(_, rest)| rest.split_once('"'))
        .map(|(version, _)| version.to_owned())
        .expect("[workspace.dependencies] pins vigia-core by version");

    assert_eq!(
        pinned, workspace_version,
        "vigia-core is pinned at {pinned} while the workspace is {workspace_version}; \
         `cargo publish --workspace` would ship a vigia that depends on an older \
         vigia-core, permanently and without anything else going red"
    );

    // Non-vacuity: both reads must have found a real version rather than an
    // empty string, which would compare equal and prove nothing.
    assert!(
        workspace_version.contains('.'),
        "parsed {workspace_version:?} as the workspace version, which is not one"
    );

    // And the shell must still *use* the workspace entry.
    let shell = read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"));
    assert!(
        without_comments(&shell).contains("vigia-core.workspace = true"),
        "crates/vigia/Cargo.toml no longer takes vigia-core from \
         [workspace.dependencies], so the pin checked above is not the one \
         being published"
    );
}

#[test]
fn no_stable_api() {
    let manifest = repo_file("crates/vigia-core/Cargo.toml");
    let description = manifest
        .lines()
        .find(|line| line.starts_with("description = "))
        .expect("vigia-core has a description");
    let docs = repo_file("crates/vigia-core/src/lib.rs");
    let opening: Vec<&str> = docs
        .lines()
        .map_while(|line| line.strip_prefix("//! "))
        .collect();

    for (place, text) in [
        ("the description", description),
        ("the first paragraph of the docs", &opening.join(" ")),
    ] {
        assert!(
            text.to_lowercase().contains("no stable api"),
            "{place} of vigia-core does not say that it has no stable API: {text:?}"
        );
    }
}

/// Nothing in `exclude` has quietly stopped matching anything.
#[test]
fn nothing_excluded_has_since_stopped_existing() {
    let names: Vec<String> = test_files().into_iter().map(|(name, _)| name).collect();

    // Both arms of `covers` are exercised here rather than left to whatever `exclude`
    // happens to hold.
    assert!(covers("tests/**", "soak.rs"), "the glob arm covers a test");
    assert!(
        covers("tests/soak.rs", "soak.rs"),
        "the literal arm matches"
    );
    assert!(
        !covers("tests/soak.rs", "cli.rs"),
        "the literal arm is exact"
    );
    assert!(!covers("benches/**", "soak.rs"), "a glob elsewhere misses");

    // And the third arm, the one that refuses to guess.
    let unknown = std::panic::catch_unwind(|| covers("tests/*.rs", "soak.rs"));
    assert!(
        unknown.is_err(),
        "a mid-string glob must be refused loudly, not answered `no`, or a \
         pattern this gate cannot evaluate reads as an escape it has caught"
    );

    // Only patterns aimed at `tests/` are checked against test names.
    for pattern in exclude_patterns()
        .into_iter()
        .filter(|pattern| pattern.starts_with("tests/"))
    {
        assert!(
            names.iter().any(|name| covers(&pattern, name)),
            "the `exclude` pattern `{pattern}` matches nothing under tests/, so \
             it is protecting nothing. Either the files moved or the pattern is \
             a leftover"
        );
    }
}

/// The profile the release is built with is the profile the budgets are measured
/// against.
#[test]
fn the_profile_that_ships_is_the_profile_the_budgets_measure() {
    let root = repo_file("Cargo.toml");
    let start = root
        .find("\n[profile.dist]")
        .expect("the workspace declares [profile.dist]");
    let block = &root[start + 1..];
    let block = block
        .find("\n[")
        .map_or(block, |end| &block[..end])
        .trim_end();

    let settings: Vec<&str> = block
        .lines()
        .skip(1)
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();

    assert_eq!(
        settings,
        vec!["inherits = \"release\""],
        "[profile.dist] must inherit `release` and add nothing, or the budgets \
         stop describing the shipped binary"
    );

    // The scan above ends the block at the next `\n[`, so a sub-table like
    // `[profile.dist.package."gix"]` would sit *outside* what it read and tune the
    // release build without this assertion ever seeing it.
    assert!(
        !root.contains("\n[profile.dist."),
        "a [profile.dist.*] sub-table overrides the shipped profile where the \
         block scan above cannot see it; the budgets would stop describing the \
         binary and this gate would stay green"
    );
}

/// The release pipeline actually sends both crates to the registry.
#[test]
fn the_release_pipeline_publishes_to_the_registry() {
    const JOB: &str = "./publish-crates-io";
    const WORKFLOW: &str = ".github/workflows/publish-crates-io.yml";

    let jobs = toml_array(&repo_file("Cargo.toml"), "publish-jobs");
    assert!(
        jobs.iter().any(|entry| entry == JOB),
        "[workspace.metadata.dist] publish-jobs must name {JOB}, or nothing \
         publishes to crates.io on a tag. It holds {jobs:?}"
    );

    // Comment-stripped, because this repository comments heavily and the paragraph
    // above the `run:` line in that workflow quotes the very command asserted here.
    let job = without_comments(&repo_file(WORKFLOW));
    assert!(
        job.contains("workflow_call"),
        "{WORKFLOW} must be a reusable workflow; dist calls it with `uses:`"
    );

    // Only a `run:` body counts as publishing.
    let commands = run_commands(&job);
    let publishes: Vec<&String> = commands
        .iter()
        .filter(|command| command.contains("cargo publish"))
        .collect();

    assert_eq!(
        publishes.len(),
        1,
        "{WORKFLOW} must run exactly one `cargo publish`, found {publishes:?} \
         among {commands:?}"
    );
    let publish = publishes[0];
    assert!(
        publish.contains("--workspace"),
        "{publish:?} must publish with `--workspace`, which orders the two \
         crates and waits for the index; sequential `-p` calls need a sleep of \
         no knowable length"
    );
    assert!(
        publish.contains("--locked"),
        "{publish:?} must publish with `--locked`, or the published crates are \
         built against whatever the registry offers on the day rather than the \
         resolution this repository tested"
    );

    // The one flag that makes this whole job a no-op.
    assert!(
        !publish.contains("--dry-run"),
        "{publish:?} carries --dry-run, so the release would do everything \
         except the publish and report success"
    );

    // `--workspace` publishes every member that does not opt out, so what the workspace
    // *holds* is part of what the release ships.
    let members = toml_array(&repo_file("Cargo.toml"), "members");
    assert_eq!(
        members,
        vec!["crates/vigia-core", "crates/vigia", "xtask"],
        "the workspace member list moved. `cargo publish --workspace` ships \
         every member that does not carry `publish = false`, and a published \
         name is claimed forever, so decide the new list here rather than at \
         the tag"
    );
    assert_eq!(
        published_members().len(),
        2,
        "the set of *published* members moved; the engine/shell split is two \
         crates, and a third publish is a decision, not a side effect"
    );

    // dist generates release.yml from the config above, so this asserts the generated
    // file is current rather than that the config is right.
    let release = without_comments(&repo_file(".github/workflows/release.yml"));
    assert!(
        release.contains("uses: ./.github/workflows/publish-crates-io.yml"),
        "release.yml does not call the registry job; run `dist generate`"
    );
    assert!(
        release.contains("- custom-publish-crates-io"),
        "release.yml must schedule the registry job at all; run `dist generate`"
    );

    // The mechanism is asserted rather than the conclusion, because the obvious
    // ordering claim is false: `announce` waiting on the publish job does not stop a
    // release half-shipping.
    let gh_release_line = release
        .lines()
        .find(|line| line.contains("gh release create"))
        .expect(
            "release.yml no longer creates the GitHub release where this gate \
             expects it, so the ordering documented in publish-crates-io.yml \
             and spec §9 needs re-reading against the new generated file",
        );
    assert!(
        !gh_release_line.contains("--draft"),
        "the release is created as a draft now, so it is *not* public before \
         the registry job and the documented cost of that ordering is wrong in \
         four places. Better behaviour, but it has to be written down \
         deliberately rather than become true by accident: {gh_release_line}"
    );
    // The flag can also arrive through a variable, which is exactly how the prerelease
    // flag on that same line is passed, so reading the literal alone is defeated by
    // dist's own idiom.
    assert!(
        !release.to_uppercase().contains("DRAFT"),
        "release.yml mentions a draft somewhere, and the ordering documented \
         in publish-crates-io.yml and spec §9 assumes the GitHub release is \
         public the moment `host` finishes"
    );

    // And the registry job genuinely waits for the artifacts, which is the
    // half of the ordering that is load bearing: publishing a crate before its
    // binaries built would spend the irreversible step on a release that may
    // still fail.
    let registry_job = release
        .split_once("custom-publish-crates-io:")
        .map(|(_, rest)| rest)
        .expect("dist names the custom publish job after its workflow");
    let needs = registry_job
        .split_once("uses:")
        .map(|(needs, _)| needs)
        .expect("a custom job is scheduled with `uses:`");
    assert!(
        needs.contains("host"),
        "the registry job no longer waits on `host`, so it could publish \
         permanently before the artifacts exist: {needs}"
    );
}

/// A bump whose push lost a race with a merge starts the release again, and any other
/// rejected push fails.
#[test]
fn a_bump_that_lost_a_race_is_dispatched_again() {
    let bump = without_comments(&repo_file(".github/workflows/bump.yml"));
    let commit = step_block(&bump, "commit the bump");
    let moved = commit
        .find(r#"[ "$now" = "$(git rev-parse HEAD~1)" ]"#)
        .expect("the push step does not check whether the default branch moved");
    let retry = commit
        .find("gh workflow run bump.yml")
        .expect("the push step does not dispatch the release again");
    assert!(
        moved < retry,
        "the release is dispatched again before checking the default branch moved"
    );
    let landed = commit
        .find(r#"[ "$now" = "$(git rev-parse HEAD)" ] && exit 0"#)
        .expect("a push that landed but reported failure is taken for a lost race");
    assert!(
        landed < retry,
        "a push that landed is dispatched again, stranding its version"
    );
    assert!(
        commit[retry..].contains("exit 1"),
        "a retried run carries on, so the hand-off runs on a bump that never landed"
    );
}

/// The button that cuts a release reaches the workflow that performs one.
#[test]
fn the_release_button_reaches_the_release() {
    let root = repo_file("Cargo.toml");
    assert!(
        without_comments(&root).contains("dispatch-releases = true"),
        "bump.yml starts the release by dispatching it, so the release must be \
         dispatchable. Without this setting dist generates a tag-push trigger \
         and the button bumps the version and releases nothing"
    );

    let release = without_comments(&repo_file(".github/workflows/release.yml"));
    assert!(
        release.contains("workflow_dispatch:"),
        "release.yml has no workflow_dispatch to receive the dispatch; run \
         `dist generate`"
    );

    // The bump must name the workflow that exists, by file name, since `gh
    // workflow run` takes one and a typo there is a 404 at release time.
    let bump = without_comments(&repo_file(".github/workflows/bump.yml"));
    let commands = run_commands(&bump);
    let dispatch = hand_off_dispatch(&bump);

    // The word immediately after `gh workflow run`, not a mention anywhere in
    // the step. A `run: |` body is one string here, and that body ends with an
    // `echo` naming `release.yml` for the log. Asserting `contains` over the
    // whole block therefore passed against `gh workflow run releases.yml`,
    // matching the echo while the dispatch went to a workflow that does not
    // exist, which is a release that silently never happens. Caught by mutation,
    // and it is the third time in this file that a mention has stood in for the
    // thing.
    let target = dispatch
        .split_whitespace()
        .skip_while(|word| *word != "run")
        .nth(1)
        .expect("`gh workflow run` names a workflow");
    assert_eq!(
        target, "release.yml",
        "the bump dispatches {target}, which is not the release workflow"
    );
    assert!(
        dispatch.contains("-f tag="),
        "release.yml's dispatch takes a `tag` input and treats its absence as \
         nothing to do: {dispatch}"
    );

    // And the rehearsal word is dist's, not ours. `release.yml` decides whether
    // to publish by comparing the tag against the literal `dry-run`, so a bump
    // that spelled it differently would publish during a rehearsal.
    assert!(
        bump.contains("dry-run"),
        "the rehearsal path must pass the tag dist reads as build-but-do-not-\
         publish, which is the literal `dry-run`"
    );
    assert!(
        release.contains("'dry-run'"),
        "release.yml no longer compares the tag against `dry-run`, so the \
         rehearsal in bump.yml may now publish"
    );

    let preflight = commands
        .iter()
        .find(|command| command.contains(r#"-z "${HOMEBREW_TAP_TOKEN"#))
        .expect(
            "bump.yml must guard on the tap token being empty before it bumps \
             anything, in the form only the check has",
        );
    // An actual write, not a report about one.
    assert_write_probe(preflight, "probe", "${tap}");

    // And it has to run before the commit, or it reports a problem the version
    // has already moved past.
    assert_precedes(
        &bump,
        r#"-z "${HOMEBREW_TAP_TOKEN"#,
        "git commit",
        "the token pre-flight runs after the commit, so a bad token would be \
         found only once main already carries the new version",
    );

    assert!(
        !bump.contains("CARGO_REGISTRY_TOKEN"),
        "bump.yml reads a registry token. The registry job signs in by OIDC, so \
         there is no such secret and the check would stop every release"
    );
}

#[test]
fn registry_sign_in() {
    let job = without_comments(&repo_file(".github/workflows/publish-crates-io.yml"));
    assert!(
        !job.contains("secrets."),
        "the registry job reads a repository secret; its token comes from the \
         sign-in step"
    );
    assert!(
        job.contains("\n      id-token: write"),
        "the registry job does not ask for `id-token: write`. Its own \
         `permissions:` replaces what release.yml grants, so the sign-in fails \
         once the binaries are public"
    );

    let sign_in = step_block(&job, "sign in to crates.io");
    assert!(
        sign_in.contains("id: auth") && sign_in.contains("rust-lang/crates-io-auth-action@"),
        "the sign-in step does not run the crates.io action as `auth`: {sign_in}"
    );
    assert_step_always_runs(&job, "sign in to crates.io");
    assert_step_always_runs(&job, "publish");
    assert!(
        step_block(&job, "publish")
            .contains("CARGO_REGISTRY_TOKEN: ${{ steps.auth.outputs.token }}"),
        "the publish step does not take its token from the sign-in step"
    );
    assert_precedes(
        &job,
        "- name: sign in to crates.io",
        "- name: publish",
        "the publish runs before the sign-in, so it has no token",
    );
}

/// The push that moves `main` carries a token that can, and it is checked first.
#[test]
fn the_push_that_moves_main_is_authorised_before_the_version_does() {
    let bump = without_comments(&repo_file(".github/workflows/bump.yml"));
    let commands = run_commands(&bump);

    let preflight = commands
        .iter()
        .find(|command| command.contains(r#"-z "${RELEASE_TOKEN"#))
        .expect(
            "bump.yml must guard on the push token being empty before it bumps \
             anything, in the form only the check has",
        );

    // A real write to *this* repository, told apart from the tap's probe by the
    // repository it names.
    assert_write_probe(preflight, "mine", "${GITHUB_REPOSITORY}");

    // The other half of the bypass, because the write probe does not imply it.
    let admin = preflight
        .find(".permissions.admin")
        .expect("nothing reads the standing of the account behind RELEASE_TOKEN");
    let stops = preflight[admin..]
        .find("::notice::")
        .map_or(preflight.len(), |end| admin + end);
    let standing = &preflight[admin..stops];
    assert!(
        standing.contains(r#"!= "true""#) && standing.contains("exit 1"),
        "the admin standing is read and not acted on, so a token whose owner \
         cannot bypass the required checks passes this step: {standing}"
    );

    // And none of it can be skipped out from under the commit: not the step,
    // not the job it sits in, and not by moving it into a job nothing waits for.
    assert_one_job_that_always_runs(&bump);
    for always in [
        "this runs on main or not at all",
        "the tokens can do what the release will ask of them",
        "hand off to the release",
    ] {
        assert_step_always_runs(&bump, always);
    }

    // And the rehearsal still leaves the default branch alone, which is the one
    // promise the whole rehearsal path makes.
    assert_step_skips_a_rehearsal(&bump, "commit the bump");

    // No step anywhere forgives its own failure.
    assert!(
        !keys_at_indent(&bump, 8).contains(&"continue-on-error".to_owned()),
        "a step in bump.yml carries `continue-on-error:`, so the release can \
         proceed past a step that failed"
    );

    // The commit happens before the dispatch. Reordering them dispatches a
    // release for a version the default branch does not carry yet, which
    // publishes the old code under the new number.
    assert_precedes(
        &bump,
        "git commit",
        "gh workflow run release.yml",
        "bump.yml dispatches the release before it commits the version, so the \
         release would build whatever the default branch carried beforehand",
    );

    // A rehearsal dispatches `dry-run` and a real release does not, and the polarity is
    // the assertion.
    let dispatch = hand_off_dispatch(&bump);
    assert!(
        dispatch.contains(r#"if [ "${IN_REHEARSE}" = "true" ]; then tag=dry-run"#)
            && step_block(&bump, "hand off to the release")
                .contains("IN_REHEARSE: ${{ inputs.rehearse }}"),
        "the rehearsal's tag no longer depends on `rehearse` being true in the \
         way this gate can read. A flipped comparison here publishes for real \
         on every rehearsal: {dispatch}"
    );

    // The checkout persists no credentials, and this is the assertion the push
    // assertion above rests on.
    assert!(
        bump.contains("persist-credentials: false"),
        "the checkout persists the workflow's token into .git/config, where git \
         prefers it over the token in the push URL: the push would authenticate \
         as the bot and be rejected, with this whole pre-flight passing"
    );

    // The remote the push names carries the token. This is the assertion the
    // whole gate exists for: `git push origin` is what failed, it is one word
    // away from what ships, and every check above passes with it restored.
    let commit = commands
        .iter()
        .find(|command| command.contains("git commit -m"))
        .expect("bump.yml commits the version it raised");
    let remote = commit
        .split("git push")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .expect("bump.yml pushes the commit it made");
    assert!(
        remote.contains("RELEASE_TOKEN"),
        "the bump pushes to `{remote}`, which carries the workflow's own token. \
         That push is rejected by branch protection and cannot ever be accepted, \
         because a GITHUB_TOKEN push triggers no workflow and so can never carry \
         the checks main requires"
    );

    // And it pushes the bump at the default branch.
    let refspec = commit
        .split("git push")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().nth(1))
        .expect("the push names what it is pushing");
    assert!(
        refspec.contains("HEAD:") && refspec.contains("DEFAULT"),
        "the bump pushes `{refspec}` rather than HEAD at the default branch, so \
         the version would land where nothing releases it"
    );

    // And the whole check runs before the commit, on the same reasoning as the
    // gate above it: found afterwards, the version has already moved.
    assert_precedes(
        &bump,
        r#"-z "${RELEASE_TOKEN"#,
        "git commit",
        "the push token is checked after the commit, so a token that cannot \
         move main would be found only once the version had already moved",
    );
}

/// The tarball cargo would actually upload carries no tests.
#[test]
fn the_packaged_artifact_carries_no_tests() {
    let Some(listed) = package_list("vigia", "the_packaged_artifact_carries_no_tests") else {
        return;
    };

    let tests: Vec<&str> = listed
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("tests/"))
        .collect();

    assert!(
        tests.is_empty(),
        "the .crate would carry {tests:?}, and every one of them reaches for \
         something the tarball does not contain"
    );

    // The other direction, so the assertion above cannot pass because the list came
    // back empty.
    assert!(
        listed.contains("src/main.rs"),
        "the package list has no src/main.rs in it, so it is not the list this \
         gate thinks it is reading:\n{listed}"
    );
    assert!(
        listed_has(&listed, "README.md"),
        "README.md is not in the package; `readme` inheritance from the \
         workspace has stopped resolving:\n{listed}"
    );
}

/// Every published crate carries the licence text, not only its SPDX name.
#[test]
fn every_published_crate_ships_the_licence() {
    for (dir, package) in published_members() {
        let Some(listed) = package_list(&package, "every_published_crate_ships_the_licence") else {
            return;
        };

        assert!(
            listed_has(&listed, "LICENSE"),
            "the .crate for {package} carries no LICENSE, so `cargo install` and \
             a vendored copy get the SPDX name with none of the text behind it. \
             `{dir}/LICENSE` is what puts it there, because cargo takes a licence \
             from the package directory and nowhere else:\n{listed}"
        );

        // The other direction, so the assertion above cannot pass because the
        // list came back empty or came from a package this gate did not mean.
        assert!(
            listed_has(&listed, "README.md"),
            "the package list for {package} has no README.md in it, so it is not \
             the list this gate thinks it is reading:\n{listed}"
        );

        // And the grammar dump, for the engine.
        if package == "vigia-core" {
            assert!(
                listed_has(&listed, "assets/syntaxes.bin"),
                "the .crate for {package} carries no assets/syntaxes.bin, and \
                 `Highlighter::new` embeds it with `include_bytes!`, so the \
                 published crate would not build at all:\n{listed}"
            );
            // And the roster, for the same reason one level over.
            assert!(
                listed_has(&listed, "assets/GRAMMARS.txt"),
                "the .crate for {package} carries no assets/GRAMMARS.txt, and \
                 its published test suite embeds it with `include_str!`:\n{listed}"
            );
            // And the attribution, which is the one whose reason lives outside this
            // repository.
            assert!(
                listed_has(&listed, "assets/NOTICE.md"),
                "the .crate for {package} carries no assets/NOTICE.md, so it \
                 ships a few hundred vendored grammars with none of their \
                 attribution:\n{listed}"
            );
        }
    }
}

/// The licence each crate ships is this repository's, byte for byte.
#[test]
fn the_licence_each_crate_ships_is_the_repository_licence() {
    let root = repo_file("LICENSE");

    // Non-vacuity, on the same rule as the package lists above: an empty or
    // truncated root file would make every comparison below pass by matching
    // nothing against nothing, and three empty files are byte-identical.
    assert!(
        root.contains("MIT License") && root.lines().count() > 15,
        "the repository LICENSE is not the text this gate thinks it is \
         comparing against, so the comparisons below prove nothing"
    );

    for (dir, package) in published_members() {
        let shipped = repo_file(&format!("{dir}/LICENSE"));
        assert_eq!(
            shipped, root,
            "{dir}/LICENSE has drifted from the repository LICENSE, so {package} \
             would publish terms that are not this project's. It is a copy \
             because cargo takes a licence from the package directory only, and \
             this is the gate that stops a copy becoming a second licence"
        );
    }
}

/// Drives the version raise against `manifest`, in a scratch directory of its
/// own. Returns whether it passed and the manifest it left behind.
#[cfg(unix)]
fn raise_version(case: &str, next: &str, manifest: &str) -> (bool, String) {
    let script = repo_root().join(".github/scripts/raise-version.sh");
    let dir =
        std::env::temp_dir().join(format!("vigia-raise-version-{}-{case}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("create {}: {e}", dir.display()));
    let path = dir.join("Cargo.toml");
    std::fs::write(&path, manifest).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));

    let passed = Command::new("sh")
        .arg(&script)
        .arg(next)
        .arg(&path)
        .output()
        .unwrap_or_else(|e| panic!("run {}: {e}", script.display()))
        .status
        .success();
    let left = read(&path);
    let _ = std::fs::remove_dir_all(&dir);
    (passed, left)
}

/// The raise moves both version strings and counts only the lines it moved.
#[cfg(unix)]
#[test]
fn the_version_raise_counts_the_lines_it_moved_and_nothing_else() {
    // The shape that refused a correct release: the manifest also pins the
    // release tool, and a minor landed on the tool's own number.
    let pinned = "[workspace.package]\n\
                  version = \"0.31.1\"\n\
                  \n\
                  [workspace.dependencies]\n\
                  vigia-core = { path = \"crates/vigia-core\", version = \"0.31.1\" }\n\
                  \n\
                  [workspace.metadata.dist]\n\
                  cargo-dist-version = \"0.32.0\"\n";
    let (passed, left) = raise_version("pinned", "0.32.0", pinned);
    assert!(
        passed,
        "a version equal to a pinned tool's is refused, and the release with it:\n{left}"
    );
    assert!(
        left.contains("\nversion = \"0.32.0\"\n")
            && left.contains("vigia-core = { path = \"crates/vigia-core\", version = \"0.32.0\" }")
            && left.contains("cargo-dist-version = \"0.32.0\""),
        "the raise moved the wrong lines:\n{left}"
    );

    // The real manifest, so the patterns are known to match the lines they
    // claim to, and to touch nothing else in it.
    let before = repo_file("Cargo.toml");
    let (passed, after) = raise_version("real", "9.9.9", &before);
    assert!(
        passed,
        "the raise refuses the repository's own manifest:\n{after}"
    );
    let moved: Vec<&str> = before
        .lines()
        .zip(after.lines())
        .filter(|(was, is)| was != is)
        .map(|(_, is)| is)
        .collect();
    assert_eq!(
        moved,
        [
            "version = \"9.9.9\"",
            "vigia-core = { path = \"crates/vigia-core\", version = \"9.9.9\" }",
        ],
        "the raise changed lines other than the two it is for"
    );

    // And the check still fails the case it exists for: a line the pattern does
    // not match stays at the old number, and the raise says so instead of
    // handing a half-moved manifest to the commit.
    let unmoved = "[workspace.package]\n\
                   version = \"0.31.1\"\n\
                   \n\
                   [workspace.dependencies]\n\
                   vigia-core = { version = \"0.31.1\", path = \"crates/vigia-core\" }\n";
    let (passed, left) = raise_version("unmoved", "0.32.0", unmoved);
    assert!(
        !passed,
        "a dependency line the pattern cannot move passed the check:\n{left}"
    );
}

/// The release raises the version through the script the gate above proves.
#[test]
fn the_bump_workflow_runs_the_script_the_gate_proves() {
    let bump = without_comments(&repo_file(".github/workflows/bump.yml"));
    let step = step_block(&bump, "raise the version");
    assert!(
        step.contains("NEXT: ${{ steps.version.outputs.next }}")
            && step.contains("sh .github/scripts/raise-version.sh \"$NEXT\""),
        "bump.yml's raise step does not run raise-version.sh with the computed version, \
         so the gate over the script proves nothing about the release: {step}"
    );
    // The gate that drives the script is Unix only, which is sound while the
    // job that runs it stays on a Unix runner.
    let runs_on = bump
        .lines()
        .find_map(|l| l.trim().strip_prefix("runs-on:"))
        .map(str::trim)
        .expect("bump.yml declares a runner");
    assert_eq!(
        runs_on, "ubuntu-latest",
        "the bump moved to {runs_on:?}, so the Unix-only gate over raise-version.sh \
         no longer covers where it runs"
    );
}

/// Every release section's heading, newest first, as `(version, date)`.
///
/// A line match rather than a parse, because the heading is the whole of what
/// has to be right: `dist` finds the section by the version inside it and
/// reads nothing else to decide which one to publish.
fn changelog_headings() -> Vec<(String, String)> {
    repo_file("CHANGELOG.md")
        .lines()
        .filter_map(|line| line.strip_prefix("## ["))
        .map(|rest| {
            let (version, date) = rest.split_once("] - ").unwrap_or_else(|| {
                panic!("a changelog heading reads `## [{rest}`, which carries no version and date")
            });
            (version.to_owned(), date.trim().to_owned())
        })
        .collect()
}

/// The notes the release publishes are the ones for the version it ships.
///
/// `dist` reads CHANGELOG.md, matches the section whose heading carries the
/// version being released, and puts it above the install instructions in the
/// body. **A version it finds no section for is not an error there**: the body
/// falls back to the install instructions alone and nothing warns, in the log
/// or on the release, so a release that had nothing to say and a release whose
/// notes went missing are the same release to whoever reads it. This is what
/// tells them apart, and the bump runs it between writing the section and
/// committing it, which is before anything irreversible.
#[test]
fn the_changelog_names_the_version_the_manifest_carries() {
    let manifest = repo_file("Cargo.toml");
    let version = manifest
        .lines()
        .find_map(|line| line.strip_prefix("version = \""))
        .and_then(|rest| rest.split('"').next())
        .expect("the workspace manifest carries a version");

    let headings = changelog_headings();
    let (newest, date) = headings
        .first()
        .expect("CHANGELOG.md carries at least one release section");
    assert_eq!(
        newest, version,
        "the manifest is at {version} and the newest section in CHANGELOG.md is \
         {newest}. dist matches the section by version and falls back to the \
         install instructions when it finds none, so this release would ship \
         telling nobody what changed"
    );
    assert!(
        date.len() == 10 && date.starts_with("20") && date.split('-').count() == 3,
        "the newest changelog heading dates the release {date:?}, which is not an \
         ISO date"
    );
}

/// The file reads newest first, which is the order a new section is written in.
///
/// The generator inserts above the first heading it finds rather than sorting,
/// so a file that is out of order stays out of order and puts the next release
/// in the middle of the list.
#[test]
fn the_changelog_runs_newest_first() {
    let semver = |version: &str| -> (u64, u64, u64) {
        let mut parts = version.split('.').map(|part| {
            part.parse::<u64>()
                .unwrap_or_else(|_| panic!("{version} is not three numbers"))
        });
        let mut next = || parts.next().unwrap_or_else(|| panic!("{version} is short"));
        (next(), next(), next())
    };

    let headings = changelog_headings();
    assert!(
        headings.len() > 1,
        "CHANGELOG.md holds {} section(s), so this gate is passing on nothing",
        headings.len()
    );

    let out_of_order: Vec<String> = headings
        .windows(2)
        .filter(|pair| semver(&pair[0].0) <= semver(&pair[1].0))
        .map(|pair| format!("  {} sits above {}", pair[0].0, pair[1].0))
        .collect();
    assert!(
        out_of_order.is_empty(),
        "CHANGELOG.md is not in descending version order, so the next release is \
         written into the middle of it:\n{}",
        out_of_order.join("\n")
    );
}

/// The release writes the section it publishes, and commits it.
///
/// Four claims, and none implies the others. That the notes come from the
/// script the gate below drives. That the range starts at the previous
/// release. That the checkout is deep enough for that range to resolve, since
/// a shallow one carries no tags and would leave the section holding the whole
/// history or nothing. And that the file reaches the commit: a release that
/// writes the section and leaves it behind publishes the notes once and loses
/// them, so the next release starts from a file that never saw this one.
#[test]
fn the_bump_writes_the_changelog_it_publishes() {
    let bump = without_comments(&repo_file(".github/workflows/bump.yml"));
    let step = step_block(&bump, "write the changelog section");
    assert!(
        step.contains("sh .github/scripts/changelog-entry.sh"),
        "bump.yml's changelog step does not run changelog-entry.sh, so the gate \
         over the script proves nothing about the release: {step}"
    );
    assert!(
        step.contains("grep '^Release-note:'") && step.contains("--format='%B'"),
        "bump.yml's changelog step does not read Release-note lines from commit \
         bodies, so a PR title always becomes the note: {step}"
    );
    assert!(
        step.contains("sed -n 's/^Release-note:/Description-note:/p'"),
        "bump.yml's changelog step does not pass the description's notes beside \
         the commit's, so a note the squash lost goes unseen: {step}"
    );
    assert!(
        step.contains("--json labels") && step.contains("\\t%s\\t%s\\n"),
        "bump.yml's changelog step does not pass each pull request's labels to \
         the script, so the label cannot decide what the release says: {step}"
    );
    assert!(
        step.contains("commits/${sha}/pulls"),
        "bump.yml's changelog step does not look a commit up by SHA, so a subject \
         with no (#n) reaches the script with no pull request: {step}"
    );
    assert!(
        step.contains("git describe --tags --abbrev=0"),
        "bump.yml's changelog step does not start the range at the previous \
         release: {step}"
    );
    assert!(
        step.contains("git describe --tags --abbrev=0 --match 'v[0-9]*'"),
        "bump.yml's changelog step finds the previous release by any tag, not \
         only a version tag: {step}"
    );
    assert!(
        step.contains("if [ \"$previous\" != \"v${CURRENT}\" ]; then"),
        "bump.yml's changelog step does not stop when the tag it found is not \
         the version being raised: {step}"
    );
    assert!(
        step.contains(
            "git log -1 --format='%B' \"$sha\" | tr -d '\\r' | grep '^Release-note-replaces:'"
        ),
        "bump.yml's changelog step does not pass Release-note-replaces lines, so a \
         retired note still ships: {step}"
    );
    assert!(
        step_block(&bump, "commit the bump")
            .contains("git rm -q --ignore-unmatch .github/release-summary.md"),
        "the release commit leaves the summary behind, so the next release opens \
         with this one's"
    );
    assert!(
        bump.contains("fetch-depth: 0"),
        "bump.yml checks out without `fetch-depth: 0`, so it holds no tags and \
         the range the notes are written from cannot reach the previous release"
    );

    // A step that can be skipped is a release that can ship without notes, and
    // the fallback that follows is silent.
    assert_step_always_runs(&bump, "write the changelog section");
    assert_precedes(
        &bump,
        "name: write the changelog section",
        "name: commit the bump",
        "bump.yml commits before it writes the changelog section, so the section \
         is written into a tree nothing commits",
    );

    let commit = step_block(&bump, "commit the bump");
    assert!(
        commit.contains("git add Cargo.toml Cargo.lock CHANGELOG.md"),
        "the bump commits without CHANGELOG.md, so the section it just wrote \
         reaches the release body and never reaches the default branch: {commit}"
    );
}

/// Drives the generator against fixed records, in a scratch directory of its
/// own. Returns whether it passed, the file it left behind, and what it said.
///
/// Read to end rather than waited on, because with the log captured a `wait`
/// would block on a pipe nothing is draining.
#[cfg(unix)]
fn changelog_entry(
    case: &str,
    version: &str,
    subjects: &str,
    changelog: &str,
) -> (bool, String, String) {
    changelog_summary(case, version, subjects, changelog, None)
}

/// [`changelog_entry`], with `summary` as the release summary file when given.
#[cfg(unix)]
fn changelog_summary(
    case: &str,
    version: &str,
    subjects: &str,
    changelog: &str,
    summary: Option<&str>,
) -> (bool, String, String) {
    use std::io::Write;
    use std::process::Stdio;

    let script = repo_root().join(".github/scripts/changelog-entry.sh");
    let dir = std::env::temp_dir().join(format!("vigia-changelog-{}-{case}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("create {}: {e}", dir.display()));
    let path = dir.join("CHANGELOG.md");
    std::fs::write(&path, changelog).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
    // A file a trailer could glob to, were the script to expand one.
    std::fs::write(dir.join("#41=#50"), "").expect("write the glob bait");
    let summary_path = dir.join("release-summary.md");
    if let Some(summary) = summary {
        std::fs::write(&summary_path, summary).expect("write the summary");
    }

    let mut child = Command::new("sh")
        .current_dir(&dir)
        .arg(&script)
        .arg(version)
        .arg("2026-01-01")
        .arg(&path)
        .arg(&summary_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("run {}: {e}", script.display()));
    // A script that exits before reading everything closes the pipe first; its
    // exit status and output are what the cases judge.
    if let Err(e) = child
        .stdin
        .take()
        .expect("the child's stdin is a pipe")
        .write_all(subjects.as_bytes())
    {
        assert_eq!(
            e.kind(),
            std::io::ErrorKind::BrokenPipe,
            "the subjects reach the script: {e}"
        );
    }
    let out = child.wait_with_output().expect("the script exits");

    let left = read(&path);
    let _ = std::fs::remove_dir_all(&dir);
    (
        out.status.success(),
        left,
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

/// One changelog before any release under test writes to it.
#[cfg(unix)]
const CHANGELOG_BEFORE: &str = "# Changelog\n\n## [0.1.0] - 2026-01-01\n\n- First.\n";

/// The bullets the generator wrote under `version`.
#[cfg(unix)]
fn bullets<'a>(changelog: &'a str, version: &str) -> Vec<&'a str> {
    let heading = format!("## [{version}]");
    changelog
        .lines()
        .skip_while(|line| !line.starts_with(&heading))
        .skip(1)
        .take_while(|line| !line.starts_with("## ["))
        .filter(|line| line.starts_with("- "))
        .collect()
}

/// The label decides, and the subject's wording decides nothing.
///
/// One subject, twice: the same factory sentence is dropped under `internal`
/// and written under `release`. The old subject list would have passed it
/// both times, since it carries no prefix and no word the list knew.
#[cfg(unix)]
#[test]
fn label_decides() {
    let records = "#10\tinternal\tGive each main commit its own CI group (#10)\n\
                   #11\trelease\tGive each main commit its own CI group (#11)\n\
                   #12\trelease,bug\tA click on the position token opens the list (#508) (#12)\n";
    let (passed, left, said) = changelog_entry("label", "0.2.0", records, CHANGELOG_BEFORE);
    assert!(passed, "the generator refused a labelled range:\n{said}");
    assert_eq!(
        bullets(&left, "0.2.0"),
        [
            "- Give each main commit its own CI group",
            "- A click on the position token opens the list",
        ],
        "the label did not decide the section:\n{left}"
    );
    assert!(
        said.contains("skipped as internal: #10"),
        "the log does not name the skipped pull request:\n{said}"
    );
    assert!(
        !said.contains("#11") && !said.contains("#12"),
        "the log names a kept pull request as skipped:\n{said}"
    );

    // A section already written is the better text, so it is not overwritten.
    let (passed, left, _) = changelog_entry(
        "existing",
        "0.1.0",
        "#1\trelease\tA change (#1)\n",
        CHANGELOG_BEFORE,
    );
    assert!(
        !passed && left == CHANGELOG_BEFORE,
        "the generator overwrote a section that was already written:\n{left}"
    );
}

/// A `Release-note:` line is the bullet, not the subject, and `none` on an
/// `internal` pull request writes nothing.
#[cfg(unix)]
#[test]
fn note_wins() {
    let records = "#20\trelease\tRelease-note: Paint nothing for idle pointer motion\n\
                   #21\tinternal\tRelease-note: none\n\
                   #22\trelease\tRelease-note: Show the staged count on an empty pane (#9)\n\
                   #23\trelease\tThe pane stops showing what is gone (#23)\n";
    let (passed, left, said) = changelog_entry("notes", "0.2.0", records, CHANGELOG_BEFORE);
    assert!(passed, "the generator refused a noted range:\n{said}");
    assert_eq!(
        bullets(&left, "0.2.0"),
        [
            "- Paint nothing for idle pointer motion",
            "- Show the staged count on an empty pane",
            "- The pane stops showing what is gone",
        ],
        "notes were not written as they stand, in order:\n{left}"
    );
    assert!(
        said.contains("Release-note: none: #21"),
        "the log does not name the pull request whose note is none:\n{said}"
    );
}

/// A note one pull request repeats is written once; two notes are both written.
#[cfg(unix)]
#[test]
fn note_repeated() {
    let records = "#807\trelease\tRelease-note: Highlights COBOL, CUE, Caddyfile and JCL, and colours async and await in Rust as keywords.\n\
                   #807\trelease\tRelease-note: Highlights COBOL, CUE, Caddyfile and JCL, and colours async and await in Rust as keywords.\n\
                   #31\trelease\tRelease-note: Pairs a large move\n\
                   #31\trelease\tRelease-note: Sizes a deleted file\n\
                   #33\trelease\tRelease-note: Lists a moved file (#9)\n\
                   #33\trelease\tRelease-note: Lists a moved file\n";
    let (passed, left, said) = changelog_entry("repeated", "0.2.0", records, CHANGELOG_BEFORE);
    assert!(passed, "the generator refused a repeated note:\n{said}");
    assert_eq!(
        bullets(&left, "0.2.0"),
        [
            "- Highlights COBOL, CUE, Caddyfile and JCL, and colours async and await in Rust as keywords.",
            "- Pairs a large move",
            "- Sizes a deleted file",
            "- Lists a moved file",
        ],
        "a note repeated within one pull request was written twice, or a \
         different note was dropped:\n{left}"
    );
    assert!(
        said.contains("skipped, repeated note: #807"),
        "the log does not name the pull request whose note repeated:\n{said}"
    );
}

/// The squash of a stacked pull request lists the notes of those below it. Each
/// is written once, for the oldest, and never counts as the upper one's own.
#[cfg(unix)]
#[test]
fn stacked_notes() {
    let records = "#53\tinternal\tRelease-note: none\n\
                   #53\tinternal\tRelease-note: Shows an ended agent\n\
                   #53\tinternal\tDescription-note: none\n\
                   #52\trelease\tRelease-note: Shows an ended agent\n\
                   #52\trelease\tDescription-note: Lists your notes\n\
                   #51\trelease\tRelease-note: Shows an ended agent (#9)\n\
                   #51\trelease\tRelease-note: Sends to one agent\n\
                   #51\trelease\tDescription-note: Sends to one agent\n\
                   #51\trelease\tDescription-note: Sends to an agent\n\
                   #50\trelease\tRelease-note: Shows an ended agent\n\
                   #49\tinternal\tRelease-note: Sends to one agent\n";
    let (passed, left, said) = changelog_entry("stacked", "0.2.0", records, CHANGELOG_BEFORE);
    assert!(passed, "the generator refused a stacked range:\n{said}");
    let mut lines = bullets(&left, "0.2.0");
    lines.sort_unstable();
    assert_eq!(
        lines,
        [
            "- Lists your notes",
            "- Sends to one agent",
            "- Shows an ended agent",
        ],
        "a stacked note was written twice, or a pull request lost its own:\n{left}"
    );
    for line in [
        "skipped, the note of #50: #53",
        "written from the description: #52",
        "::warning::#51 has a note in its description that its commit lacks: Sends to an agent",
    ] {
        assert!(said.contains(line), "the log lacks `{line}`:\n{said}");
    }
    assert!(
        !said.contains("lacks: Sends to one agent") && !said.contains("::warning::#52"),
        "the log warns about a note that was written:\n{said}"
    );

    for (case, records, why) in [
        (
            "stacked-empty",
            "#52\trelease\tRelease-note: Shows an ended agent\n\
             #52\trelease\tDescription-note: Shows an ended agent\n\
             #50\trelease\tRelease-note: Shows an ended agent\n",
            "::error::#52 carries only notes of other pull requests",
        ),
        (
            "stacked-replaced",
            "#52\tinternal\tRelease-note: Shows an ended agent\n\
             #51\trelease\tRelease-note: Sends to one agent\n\
             #51\trelease\tRelease-note-replaces: #50\n\
             #50\trelease\tRelease-note: Shows an ended agent\n",
            "::error::#52 is labelled internal",
        ),
        (
            "stacked-unlabelled",
            "#52\t\tRelease-note: Shows an ended agent\n\
             #50\trelease\tRelease-note: Shows an ended agent\n",
            "::error::#52 carries Release-note:",
        ),
    ] {
        let (passed, _, said) = changelog_entry(case, "0.2.0", records, CHANGELOG_BEFORE);
        assert!(!passed && said.contains(why), "{case} passed:\n{said}");
    }
}

/// `Release-note-replaces:` drops the named pull requests' entries, keeps the
/// rest, and fails on a number the range does not hold.
#[cfg(unix)]
#[test]
fn note_replaces() {
    let records = "#40\trelease\tRelease-note: PDFs draw in every build\n\
                   #40\trelease\tRelease-note-replaces: #41\n\
                   #40\trelease\tRelease-note-replaces: #42, #44\n\
                   #44\trelease\tRelease-note: Another old line\n\
                   #41\trelease\tRelease-note: PDFs draw with a feature\n\
                   #42\trelease\tA build without PDFs shows them as binary (#42)\n\
                   #43\trelease\tRelease-note: A key moves\n";
    let (passed, left, said) = changelog_entry("replaces", "0.2.0", records, CHANGELOG_BEFORE);
    assert!(passed, "the generator refused a replacing range:\n{said}");
    assert_eq!(
        bullets(&left, "0.2.0"),
        ["- PDFs draw in every build", "- A key moves"],
        "the replaced entries were not dropped, or a kept one was:\n{left}"
    );
    assert!(
        said.contains("replaced by #40: #41")
            && said.contains("replaced by #40: #42")
            && said.contains("replaced by #40: #44"),
        "the log does not name what was replaced:\n{said}"
    );

    for (case, line, why) in [
        (
            "replaces-unknown",
            "Release-note-replaces: #99",
            "#99, which has no record",
        ),
        (
            "replaces-bare",
            "Release-note-replaces: 41",
            "41, which is not a pull request number",
        ),
        (
            "replaces-prefix",
            "Release-note-replaces: #4",
            "#4, which has no record",
        ),
        (
            "replaces-self",
            "Release-note-replaces: #50",
            "replaces itself",
        ),
        (
            "replaces-glob",
            "Release-note-replaces: #*",
            "#*, which is not a pull request number",
        ),
    ] {
        let records = format!(
            "#50\trelease\tRelease-note: A key moves\n#50\trelease\t{line}\n#41\trelease\tOld (#41)\n"
        );
        let (passed, left, said) = changelog_entry(case, "0.2.0", &records, CHANGELOG_BEFORE);
        assert!(
            !passed && left == CHANGELOG_BEFORE,
            "{case}: a replacement the range cannot honour cut a version:\n{left}"
        );
        assert!(
            said.contains("::error::#50 replaces") && said.contains(why),
            "{case}: the refusal does not say why:\n{said}"
        );
    }
}

/// A bad replacement and an unlabelled pull request in one range are both
/// named before the bump stops.
#[cfg(unix)]
#[test]
fn replaces_named_with_rest() {
    let records = "#80\trelease\tRelease-note: A key moves\n\
                   #80\trelease\tRelease-note-replaces: #99\n\
                   #81\t\tUnlabelled (#81)\n";
    let (passed, left, said) = changelog_entry("replaces-rest", "0.2.0", records, CHANGELOG_BEFORE);
    assert!(
        !passed && left == CHANGELOG_BEFORE,
        "the range cut a version:\n{left}"
    );
    assert!(
        said.contains("#80 replaces #99") && said.contains("#81 is labelled neither"),
        "one failure hid the other:\n{said}"
    );
}

/// A release summary file opens the section above the bullets; without one
/// the section is the bullets alone; an empty one fails.
#[cfg(unix)]
#[test]
fn release_summary() {
    let records = "#60\trelease\tRelease-note: A key moves\n";
    let (passed, left, said) = changelog_summary(
        "summary",
        "0.2.0",
        records,
        CHANGELOG_BEFORE,
        Some("Pictures no longer hold up the pane.\n\n"),
    );
    assert!(passed, "the generator refused a summary:\n{said}");
    assert!(
        left.contains(
            "## [0.2.0] - 2026-01-01\n\nPictures no longer hold up the pane.\n\n- A key moves\n"
        ),
        "the summary does not open the section above the bullets:\n{left}"
    );
    let (passed, left, _) = changelog_entry("no-summary", "0.2.0", records, CHANGELOG_BEFORE);
    assert!(
        passed && left.contains("## [0.2.0] - 2026-01-01\n\n- A key moves\n"),
        "without a summary the section is not the bullets alone:\n{left}"
    );
    let (passed, left, said) = changelog_summary(
        "empty-summary",
        "0.2.0",
        records,
        CHANGELOG_BEFORE,
        Some(" \n\n"),
    );
    assert!(
        !passed && left == CHANGELOG_BEFORE && said.contains("is empty"),
        "an empty summary did not fail the bump:\n{said}"
    );
}

/// A label and a trailer that disagree fail the bump, and so does a pull
/// request with no label or both. Every failure in the range is named.
#[cfg(unix)]
#[test]
fn intent_conflict_fails() {
    let records = "#30\trelease\tRelease-note: none\n\
                   #31\tinternal\tRelease-note: A key moves\n\
                   #32\t\tRelease-note: A key moves\n\
                   #33\trelease,internal\tBoth labels (#33)\n\
                   #34\trelease\tA good one (#34)\n";
    let (passed, left, said) = changelog_entry("conflict", "0.2.0", records, CHANGELOG_BEFORE);
    assert!(
        !passed && left == CHANGELOG_BEFORE,
        "a range with a disagreement cut a version:\n{left}"
    );
    for (who, why) in [
        ("#30", "none and is labelled release"),
        ("#31", "labelled internal and carries Release-note"),
        ("#32", "no release label"),
        ("#33", "both release and internal"),
    ] {
        assert!(
            said.contains(&format!("::error::{who} ")) && said.contains(why),
            "the refusal does not name {who} ({why}):\n{said}"
        );
    }
    assert!(
        !said.contains("::error::#34"),
        "the refusal names a pull request that was right:\n{said}"
    );
}

/// A squashed release PR with follow-up commits carries one real note and a
/// `none` per later commit. The note is written and the `none` lines skipped;
/// a release PR with only `none` still fails, whatever other PRs carry.
#[cfg(unix)]
#[test]
fn mixed_notes_pass() {
    let records = "#40\trelease\tRelease-note: none\n\
                   #40\trelease\tRelease-note: A real line\n\
                   #40\trelease\tRelease-note: none\n";
    let (passed, left, said) = changelog_entry("mixed", "0.2.0", records, CHANGELOG_BEFORE);
    assert!(
        passed,
        "a release PR with a real note and follow-up nones failed:\n{said}"
    );
    assert_eq!(
        bullets(&left, "0.2.0"),
        ["- A real line"],
        "the mixed PR did not write its one note:\n{left}"
    );

    let (passed, _, said) = changelog_entry(
        "only-none",
        "0.2.0",
        "#40\trelease\tRelease-note: A real line\n\
         #41\trelease\tRelease-note: none\n",
        CHANGELOG_BEFORE,
    );
    assert!(
        !passed && said.contains("::error::#41 "),
        "a release PR with only Release-note: none passed:\n{said}"
    );
}

/// A pull request with neither label fails the bump and is named, whatever
/// its subject says. A commit with no pull request is named by its SHA.
#[cfg(unix)]
#[test]
fn unlabelled_fails() {
    let records = "#40\trelease\tThe pane draws a thing (#40)\n\
                   #41\t\tGive each main commit its own CI group (#41)\n\
                   #42\tbug\tThe pane draws another thing (#42)\n\
                   abc1234\t\tA direct push\n";
    let (passed, left, said) = changelog_entry("unlabelled", "0.2.0", records, CHANGELOG_BEFORE);
    assert!(
        !passed && left == CHANGELOG_BEFORE,
        "an unlabelled pull request cut a version:\n{left}"
    );
    for who in ["#41", "#42", "abc1234"] {
        assert!(
            said.contains(&format!(
                "::error::{who} is labelled neither release nor internal"
            )),
            "the refusal does not name {who}:\n{said}"
        );
    }
    assert!(
        !said.contains("::error::#40"),
        "the refusal names the labelled pull request:\n{said}"
    );
}

/// A range that keeps nothing is refused, so the bump stops before a version
/// is cut. An empty range is refused the same way.
#[cfg(unix)]
#[test]
fn all_internal_refused() {
    let records = "#50\tinternal\tdocs: tidy the README (#50)\n\
                   #51\tinternal\tRelease-note: none\n";
    let (passed, left, said) = changelog_entry("process", "0.2.0", records, CHANGELOG_BEFORE);
    assert!(
        !passed && left == CHANGELOG_BEFORE,
        "a process-only range cut a version:\n{left}"
    );
    assert!(
        said.contains("nothing user-facing"),
        "the refusal says nothing:\n{said}"
    );

    let (passed, left, said) = changelog_entry("empty", "0.2.0", "", CHANGELOG_BEFORE);
    assert!(
        !passed && left == CHANGELOG_BEFORE && said.contains("nothing user-facing"),
        "an empty range cut a version:\n{said}"
    );

    // One labelled subject is enough to release, trailer or not.
    let records = "#52\tinternal\tdocs: tidy the README (#52)\n\
                   #53\trelease\tThe pane draws a thing (#53)\n";
    let (passed, left, _) = changelog_entry("one-visible", "0.2.0", records, CHANGELOG_BEFORE);
    assert!(passed, "a range with a visible change was refused:\n{left}");
}

/// A kept line in contract phrasing is released with a warning, not refused.
#[cfg(unix)]
#[test]
fn dialect_subject_warned() {
    let records =
        "#60\trelease\tThe third word is only, and it is the reading that goes inert (#60)\n";
    let (passed, left, said) = changelog_entry("dialect", "0.2.0", records, CHANGELOG_BEFORE);
    assert!(passed, "a riddle subject blocked the release:\n{left}");
    assert!(
        said.contains("::warning::contract phrasing in the release notes: The third word"),
        "the riddle subject was not named:\n{said}"
    );
}

/// A record without its three fields is refused, not read as a subject.
#[cfg(unix)]
#[test]
fn bare_subject_refused() {
    let records = "The pane draws a thing (#70)\n";
    let (passed, left, said) = changelog_entry("bare", "0.2.0", records, CHANGELOG_BEFORE);
    assert!(
        !passed && left == CHANGELOG_BEFORE && said.contains("malformed record"),
        "a bare subject reached the section without a label:\n{said}"
    );
}

/// Runs `.github/scripts/<script> base` in a scratch repository, with `env`
/// set. `commits` runs after one base commit tagged `base` that holds `files`.
/// Returns whether it passed and what it said.
#[cfg(unix)]
fn run_in_scratch(
    case: &str,
    files: &[(&str, &str)],
    commits: &[(&str, &str)],
    script: &str,
    env: &[(&str, &str)],
) -> (bool, String) {
    let dir = std::env::temp_dir().join(format!("vigia-{script}-{}-{case}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("create {}: {e}", dir.display()));
    for (path, text) in files {
        let at = dir.join(path);
        std::fs::create_dir_all(at.parent().expect("a file has a parent")).expect("fixture dir");
        std::fs::write(at, text).expect("write the fixture");
    }
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(&dir)
            .output()
            .expect("git runs");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-q", "--allow-empty", "-m", "base"]);
    git(&["tag", "base"]);
    for (subject, body) in commits {
        let mut args = vec!["commit", "-q", "--allow-empty", "-m", subject];
        if !body.is_empty() {
            args.extend(["-m", body]);
        }
        git(&args);
    }
    let out = Command::new("sh")
        .arg(repo_root().join(".github/scripts").join(script))
        .arg("base")
        .envs(env.iter().copied())
        .current_dir(&dir)
        .output()
        .unwrap_or_else(|e| panic!("{script} runs: {e}"));
    let _ = std::fs::remove_dir_all(&dir);
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

/// Runs `title-check.sh` in a scratch repository: one base commit, then
/// `commits` as `(subject, body)`. Returns whether it passed and what it said.
#[cfg(unix)]
fn title_check(case: &str, title: &str, commits: &[(&str, &str)]) -> (bool, String) {
    run_in_scratch(case, &[], commits, "title-check.sh", &[("TITLE", title)])
}

/// CI rejects contract phrasing in a title or subject unless a commit body
/// carries `Release-note:`. The PR body does not count, since squash drops it.
#[cfg(unix)]
#[test]
fn title_check_rejects() {
    const RIDDLE: &str = "Nothing keeps a toggle, and remember is what does";

    let (passed, said) = title_check("title", RIDDLE, &[("Remember toggles", "")]);
    assert!(!passed, "a riddle title with no note passed:\n{said}");

    let (passed, said) = title_check("subject", "Remember toggles", &[(RIDDLE, "")]);
    assert!(
        !passed,
        "a riddle commit subject with no note passed:\n{said}"
    );

    let (passed, said) = title_check(
        "rescued",
        RIDDLE,
        &[(RIDDLE, "Release-note: Remember toggles between runs")],
    );
    assert!(
        passed,
        "a riddle title and subject with a note in the same commit failed:\n{said}"
    );

    let (passed, said) = title_check(
        "other-commit",
        "Remember toggles",
        &[
            ("docs: plain", "Release-note: Remember toggles between runs"),
            (RIDDLE, ""),
        ],
    );
    assert!(
        !passed,
        "a trailer on one commit excused another commit's riddle subject:\n{said}"
    );

    let (passed, said) = title_check(
        "plain",
        "Remember toggles between runs",
        &[("Remember toggles", "")],
    );
    assert!(passed, "a plain title failed:\n{said}");

    let (passed, said) = title_check("code", "Rename `is what does` helper", &[("Rename it", "")]);
    assert!(passed, "a phrase inside backticks failed:\n{said}");
}

/// A `Release-note:` that starts with a list marker is refused, in a commit or
/// in the pull request body: the changelog would draw it as an empty nested
/// list and lose the marker.
#[cfg(unix)]
#[test]
fn note_marker_rejected() {
    assert!(
        repo_file(".github/workflows/ci.yml")
            .contains("BODY: ${{ github.event.pull_request.body }}"),
        "ci.yml no longer hands the title check the pull request's body"
    );
    const PLAIN: &str = "Release-note: The `-` key opens the last worktree";
    let check = |case: &str, commit: &str, body: &str| {
        run_in_scratch(
            case,
            &[],
            &[("Open the last worktree", commit)],
            "title-check.sh",
            &[("TITLE", "Open the last worktree"), ("BODY", body)],
        )
    };

    for (case, note) in [
        ("dash", "Release-note: - opens the last worktree"),
        ("star", "Release-note: * opens the last worktree"),
        ("plus", "Release-note:\t+ opens the last worktree"),
        ("bare", "Release-note: -"),
    ] {
        for (place, commit, body) in [("commit", note, ""), ("body", "", note)] {
            let (passed, said) = check(&format!("{case}-{place}"), commit, body);
            assert!(
                !passed && said.contains("list marker"),
                "{note:?} in the {place} passed:\n{said}"
            );
        }
    }

    let second = format!("{PLAIN}\nRelease-note: - opens it again");
    let (passed, said) = check("second", &second, "");
    assert!(!passed, "a marker on the second note passed:\n{said}");

    let crlf = "What changed.\r\n\r\nRelease-note: -\r\n";
    let (passed, said) = check("crlf", "", crlf);
    assert!(
        !passed && !said.contains('\r'),
        "a marker in a CRLF body passed, or its carriage return was printed:\n{said:?}"
    );

    let (passed, said) = check("both", PLAIN, "Release-note: - opens it");
    assert!(
        !passed,
        "a commit's plain note excused the body's marker:\n{said}"
    );

    for (case, note) in [
        ("code", PLAIN),
        ("negative", "Release-note: -1 no longer shows as a count"),
        ("flag", "Release-note: --version prints the commit"),
        ("bold", "Release-note: **Worktrees** open from the menu"),
        ("none", "Release-note: none"),
    ] {
        let (passed, said) = check(case, note, &format!("- a list\r\n\r\n{note}\r\n"));
        assert!(passed, "{note:?} was refused:\n{said}");
    }
}

/// The skill every pass reads first, and the most it may weigh in bytes.
/// Growing past the ceiling fails the build. It gets about 500 bytes, two or
/// three sentences, on the reader's instruction of 2026-09-30.
///
/// `AGENTS.md`, the spec and the rulings under `backlog/decisions/` carry no byte ceiling. A size cap fails a clearer
/// sentence and passes a shorter one that dropped an exception, which is the
/// wrong way round for a contract. What the contract must keep is every
/// invariant, and [`SPEC_INVARIANTS`] holds that instead.
///
/// A ledger is not prose and carries no ceiling. [`LEDGERS`] says which and why.
const WRITTEN_LAYER_BUDGET: [(&str, usize); 1] = [(".claude/skills/next-task/SKILL.md", 22_400)];

/// Every invariant id the spec's table declares. One leaving fails the build.
///
/// The row shape is the one `preflight.sh` reads: a table row whose first cell
/// is the bold id.
const SPEC_INVARIANTS: [&str; 11] = [
    "I1", "I2a", "I2b", "I3", "I4", "I5", "I6", "I7", "I8", "I9", "I10",
];

/// The invariant ids whose table row is missing from `spec`.
fn missing_invariants(spec: &str) -> Vec<&'static str> {
    SPEC_INVARIANTS
        .into_iter()
        .filter(|id| {
            let cell = format!("| **{id}**");
            !spec.lines().any(|line| line.starts_with(&cell))
        })
        .collect()
}

/// The documents in [`WRITTEN_LAYER_BUDGET`] that `weigh` puts over their ceiling.
fn over_budget(weigh: impl Fn(&str) -> usize) -> Vec<String> {
    WRITTEN_LAYER_BUDGET
        .into_iter()
        .filter_map(|(name, ceiling)| {
            let bytes = weigh(name);
            (bytes > ceiling)
                .then(|| format!(" {name}: {bytes} bytes against a ceiling of {ceiling}"))
        })
        .collect()
}

/// The documents that record events rather than argue positions.
///
/// A revocation entry exists because a ruling was withdrawn. It is no judgement
/// about how much prose the project needs and cannot be declined to fit, so a
/// byte ceiling over it prices a record against somebody's still-true prose and
/// produces a mandatory raise with no decision in it.
const LEDGERS: [&str; 1] = ["backlog/docs/Revocations.md"];

/// The task ids under `backlog/` that more than one file carries.
fn shared_task_ids(root: &Path) -> Vec<String> {
    let mut seen = std::collections::BTreeMap::<String, usize>::new();
    for folder in ["backlog/tasks", "backlog/completed"] {
        let Ok(files) = std::fs::read_dir(root.join(folder)) else {
            continue;
        };
        for file in files.flatten() {
            if file.path().extension().is_none_or(|kind| kind != "md") {
                continue;
            }
            let text = read(&file.path());
            let id = text
                .lines()
                .skip(1)
                .take_while(|line| *line != "---")
                .find_map(|line| line.strip_prefix("id: "));
            if let Some(id) = id {
                *seen.entry(id.trim().to_uppercase()).or_default() += 1;
            }
        }
    }
    seen.into_iter()
        .filter_map(|(id, files)| (files > 1).then_some(id))
        .collect()
}

/// No two tasks share an id.
#[test]
fn task_ids_unique() {
    let shared = shared_task_ids(&repo_root());
    assert!(
        shared.is_empty(),
        "more than one task file carries {}. Two checkouts that had not fetched \
         each other each took the next free number. `tools/backlog doctor --fix` \
         renumbers the newer one",
        shared.join(" and ")
    );
}

/// A ledger carries no byte ceiling.
#[test]
fn no_ledger_carries_a_byte_ceiling() {
    let capped: Vec<&str> = LEDGERS
        .into_iter()
        .filter(|ledger| WRITTEN_LAYER_BUDGET.iter().any(|(name, _)| name == ledger))
        .collect();
    assert!(
        capped.is_empty(),
        "the budget gives a byte ceiling to {}. A row in a ledger exists because \
         a ruling was withdrawn, so it cannot be declined \
         to fit and the ceiling can only ever be raised. Take it out rather than \
         raising it again",
        capped.join(" and ")
    );
}

/// How many keys the config file accepts, as the prose spells it.
///
/// Moves with `config::KEYS`, and the gate below is what says so: the wrong word
/// here fails against the document, and the wrong word there fails against this.
const CONFIG_KEYS_SPELLED: &str = "Ten toggles";

/// The spec names every key the config file accepts, and counts them right.
///
/// The count is checked as well as the list because the count is what went wrong:
/// the document said five for as long as it took two more keys to land, with every
/// one of the five it named still true. A gate over the names alone stays green
/// through exactly that.
///
/// The names are checked in one direction only. That paragraph spells `on` and
/// `off` in the same grammar, so walking its backticks back to the array would
/// need a stop-list, and a stop-list goes stale the way the count did.
#[test]
fn the_spec_names_every_key_the_config_file_accepts() {
    let spec = spec();
    let paragraph = |anchor: &str| {
        spec.lines()
            .find(|line| line.contains(anchor))
            .unwrap_or_else(|| panic!("the spec carries the paragraph beginning {anchor:?}"))
    };
    // Two paragraphs carry the count and only one carries the names: §11.1
    // describes the file and §11.2 B6 rules on it.
    let describes = paragraph("The view toggles are a preference too");
    let rules = paragraph("gestures are excluded on purpose");

    let missing: Vec<&str> = vigia::config::KEYS
        .into_iter()
        .chain(vigia::config::VALUES)
        .filter(|key| !spec.contains(&format!("`{key}`")))
        .collect();
    assert!(
        missing.is_empty(),
        "the config file accepts {missing:?} and the spec never names them, so the \
         document describes a surface the binary no longer has"
    );
    let missing: Vec<&str> = vigia::config::KEYS
        .into_iter()
        .filter(|key| !describes.contains(&format!("`{key}`")))
        .collect();
    assert!(
        missing.is_empty(),
        "§11.1's paragraph for the file does not name {missing:?}, so a reader \
         following the document's own list gets a smaller pane than the binary \
         offers:\n{describes}"
    );

    for stated in [describes, rules] {
        assert!(
            stated.contains(CONFIG_KEYS_SPELLED),
            "the config file accepts {} keys, which this file spells \
             {CONFIG_KEYS_SPELLED:?}, and the spec counts them otherwise:\n{stated}",
            vigia::config::KEYS.len()
        );
    }
}

/// The config doc's block is a config file, and it teaches every key.
///
/// The block is handed to the parser rather than scanned: a scan of a documented
/// example is a scan of prose unless it parses. The parser skips an unknown key,
/// so each key the block names is also checked against the two lists.
#[test]
fn the_config_doc_teaches_a_config_file_that_parses_and_names_every_key() {
    let readme = repo_file("docs/CONFIG.md");
    let block = readme
        .split_once("# ~/.config/vigia/config")
        .and_then(|(_, rest)| rest.split_once("```"))
        .map(|(block, _)| block)
        .expect("docs/CONFIG.md shows a reader what to put in ~/.config/vigia/config");

    let parsed = vigia::config::parse(block).unwrap_or_else(|why| {
        panic!("docs/CONFIG.md teaches a config file the binary refuses: {why}\n{block}")
    });
    // What makes the parse an assertion rather than a formality: a block of
    // nothing but comments parses cleanly and teaches nobody anything.
    assert_ne!(
        parsed,
        vigia::Config::default(),
        "README.md's config block parses to the pane a reader already has, so no \
         line of it was read as a setting:\n{block}"
    );

    let unknown: Vec<&str> = block
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(named, _)| named.trim())
        .filter(|key| !vigia::config::KEYS.contains(key) && !vigia::config::VALUES.contains(key))
        .collect();
    assert!(
        unknown.is_empty(),
        "docs/CONFIG.md teaches {unknown:?}, which the binary skips:\n{block}"
    );
    // And each word, which the parser also skips when it does not know it.
    for line in block
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
    {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, word) = (key.trim(), value.split('#').next().unwrap_or("").trim());
        if key != "hide" {
            assert_eq!(
                vigia::config::word_for(key, &parsed),
                Some(word),
                "docs/CONFIG.md teaches `{key} = {word}`, which the binary skips"
            );
        }
    }

    let missing: Vec<&str> = vigia::config::KEYS
        .into_iter()
        .chain(vigia::config::VALUES)
        .filter(|key| {
            !block
                .lines()
                .filter_map(|line| line.split_once('='))
                .any(|(named, _)| named.trim() == *key)
        })
        .collect();
    assert!(
        missing.is_empty(),
        "the config file accepts {missing:?} and README.md's block never names \
         them, so a reader is taught a surface smaller than the binary's:\n{block}"
    );
}

/// Every gesture that a config key also reaches has a row in `docs/KEYS.md`'s
/// key table.
///
/// The other half of the config block's gate, one vocabulary over: the block
/// teaches what a reader *writes* and this table teaches what they *press*, and a
/// key whose gesture went unlisted is a key a reader can set and never discover.
/// The reverse direction belongs to `sheet.rs::every_gesture_the_readme_teaches_is_named_on_the_sheet`,
/// since the table also teaches gestures no config key reaches.
#[test]
fn key_table_complete() {
    let readme = repo_file("docs/KEYS.md");

    // The table follows a bold caption and a row's left cell is what a reader
    // looks for. `sheet.rs::documented_gestures` reads both tables the same way;
    // only the keyboard one can carry a config key's gesture.
    //
    // The end is the first line that is neither blank nor a row, which is the
    // table's own shape rather than the markup around it: these were cells of an
    // HTML table until a nested table could not be made to fit the column, and a
    // gate anchored on `</td>` reads to the end of the file the day that goes.
    let mut taught: Vec<String> = Vec::new();
    let mut inside = false;
    for line in readme.lines() {
        let trimmed = line.trim();
        if trimmed == "**Keys**" {
            inside = true;
            continue;
        }
        if inside && !trimmed.is_empty() && !trimmed.starts_with('|') {
            break;
        }
        if !inside || !trimmed.starts_with('|') || trimmed.contains("---") {
            continue;
        }
        let Some(cell) = trimmed.split('|').nth(1) else {
            continue;
        };
        taught.extend(cell.replace('`', " ").split_whitespace().map(str::to_owned));
    }

    // Non-vacuity: an extractor that found nothing would pass every assertion
    // below, and a change to the table's shape is exactly how that happens.
    assert!(
        taught.len() >= vigia::config::KEYS.len(),
        "docs/KEYS.md's key table parsed to {} cells, so this gate is reading the \
         document's shape wrongly rather than reading its rows",
        taught.len()
    );

    let missing: Vec<&str> = screen::actions_keys_reach()
        .iter()
        .filter_map(|action| match screen::place_of(action) {
            screen::Place::Key { gesture, .. } => Some(gesture),
            screen::Place::Excluded(_) | screen::Place::Neither(_) => None,
        })
        .filter(|gesture| !taught.iter().any(|cell| cell == gesture))
        .collect();
    assert!(
        missing.is_empty(),
        "the config file can set what {missing:?} press and docs/KEYS.md's key table \
         never names them, so a reader can configure a gesture they cannot find"
    );
}

/// The length the spec gives the box's arrival is the length the pane runs it over.
///
/// The number is the whole of the ruling. The box answers a gutter the reader
/// pressed a moment earlier, so it takes a receipt's length rather than the
/// diff's, and the two are three hundred milliseconds apart. Nothing about what
/// is drawn changes with the number, so no assertion over the effect can see a
/// constant re-borrowed from the wrong one: the whole `arriving` suite stays
/// green with the box back at the diff's 250ms.
#[test]
fn the_box_arrives_over_the_length_the_spec_gives_it() {
    let spec = spec();
    let ruled = spec
        .lines()
        .find(|line| line.contains("The box arrives over the "))
        .expect("the spec rules how long the box takes to arrive");
    let stated: u128 = ruled
        .split_once("The box arrives over the ")
        .and_then(|(_, rest)| rest.split_once("ms "))
        .and_then(|(figure, _)| figure.parse().ok())
        .expect("that ruling states the length in whole milliseconds");

    assert_eq!(
        stated,
        vigia::BOX_ARRIVING.as_millis(),
        "the spec gives the box {stated}ms to arrive and it is drawn over {}ms",
        vigia::BOX_ARRIVING.as_millis()
    );
    // Against the voice table rather than against `SAID_ARRIVING`: the constant
    // is defined as that one, so an assertion between them holds by spelling
    // and says nothing about the ruling, which is that this box is a receipt.
    let voiced: u128 = spec
        .lines()
        .find(|line| line.trim_start().starts_with("| Said |"))
        .and_then(|row| row.rsplit('|').nth(1))
        .and_then(|cell| cell.trim().strip_suffix("ms"))
        .and_then(|figure| figure.parse().ok())
        .expect("the spec's voice table gives Said a length in whole milliseconds");
    assert_eq!(
        stated, voiced,
        "the box is given {stated}ms and a receipt takes {voiced}ms. It answers a gesture and finds the reader looking, so the two are one number"
    );
}

/// A resolve holds the agent's line for as long as the spec gives it.
///
/// The same shape as the box's gate above and for the same reason: the number is
/// the whole of the ruling, and nothing drawn changes with it, so no assertion
/// over the effect can see it. Every gate inside the behaviour asks the ledger
/// or the effect for its own length and stays green at any value.
///
/// The sentences are read rather than the two constants compared, because
/// `RESOLVED_DEPARTURE` is defined as `ARRIVED_LINGER` and an assertion between
/// them would hold by spelling. What is being checked is the ruling: a resolve
/// lands while the reader is in the other pane, which is an announcement's case.
///
/// `README.md` is read beside the spec because it is the copy nothing else
/// gates, and it is the one that went on telling a reader three seconds after
/// the pane had stopped meaning it.
#[test]
fn a_resolve_holds_the_line_for_the_length_the_spec_gives_it() {
    let spec = spec();
    let phrase = |line: Option<&str>, after: &str, upto: &str| {
        line.and_then(|line| line.split_once(after))
            .and_then(|(_, rest)| rest.split_once(upto))
            .map(|(phrase, _)| phrase.to_owned())
    };
    // §11.1 B21's own sentence, and the §5.1 rule the length comes from. The
    // whole of the departure and not the beat inside it, because that is what
    // `RESOLVED_DEPARTURE` is: its two ends come out of it, as a notice's do out
    // of its linger.
    let held = phrase(
        spec.lines()
            .find(|line| line.contains("A resolve is a departure")),
        "A resolve is a departure ",
        " long",
    )
    .expect("the spec rules how long a resolve's departure is");
    let stays = phrase(
        spec.lines()
            .find(|line| line.contains("**An announcement stays ")),
        "**An announcement stays ",
        "**",
    )
    .expect("the spec rules how long an announcement stays");
    assert_eq!(
        held, stays,
        "a resolve is given {held:?} and an announcement stays {stays:?}. The \
         agent answers minutes after the note was written, so the line lands \
         while the reader is reading the other pane, and the two are one length"
    );

    let told = phrase(
        repo_file("docs/NOTES.md")
            .lines()
            .find(|line| line.contains("**When the agent resolves one**")),
        "holds for ",
        ",",
    )
    .expect("docs/NOTES.md tells a reader how long the answer holds");
    assert_eq!(
        told, held,
        "docs/NOTES.md tells a reader the answer holds {told:?} and the spec gives it \
         {held:?}"
    );

    let minute = std::time::Duration::from_secs(60);
    assert_eq!(held, "a minute", "the length above is no longer a minute");
    assert_eq!(
        vigia::RESOLVED_DEPARTURE,
        minute,
        "the spec gives a resolve {held} and the pane departs after {:?}",
        vigia::RESOLVED_DEPARTURE
    );
}

/// The graviola release whose `verify_cpu_features` the shell's guard mirrors.
///
/// Bumping this means re-reading `low/x86_64/cpu.rs` and `low/aarch64/cpu.rs`
/// in the new release and bringing `update.rs::provider_runs_here` into line.
const GRAVIOLA_MIRRORED: &str = "0.4.6";

/// The mirrored CPU-feature list is pinned to the release it was read from.
///
/// The guard exists because graviola asserts rather than degrades and a panic
/// outside a picture's catch aborts, so a feature added upstream is a dead
/// monitor on hardware nobody here can test. A caret range would take that
/// silently, and no test of the guard's own behaviour can see it: the guard
/// keeps answering, about the wrong list.
#[test]
fn the_cpu_guard_still_mirrors_the_release_it_was_read_from() {
    let lock = repo_file("Cargo.lock");
    let resolved = lock_packages(&lock)
        .find_map(|(name, version)| (name == "graviola").then_some(version))
        .flatten()
        .map(str::to_owned)
        .expect("Cargo.lock resolves graviola");

    assert_eq!(
        resolved, GRAVIOLA_MIRRORED,
        "graviola moved to {resolved}. Re-read `verify_cpu_features` in `low/x86_64/cpu.rs` and `low/aarch64/cpu.rs`, bring `update.rs::provider_runs_here` into line with whatever it asserts on now, then move this constant. A feature added there and missed here is an abort on a reader's machine"
    );

    // Comment markers stripped and whitespace collapsed, so the phrase is found
    // wherever the docblock happens to break its lines.
    let guard = read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src/update.rs"));
    let prose: String = guard
        .lines()
        .map(|line| line.trim().trim_start_matches('/').trim())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        prose.contains(&format!("graviola {GRAVIOLA_MIRRORED}")),
        "the guard no longer names the release its list came from, so the next reader cannot tell which source to check it against"
    );
}

/// Each capped document weighs no more than its ceiling.
#[test]
fn the_written_layer_stays_under_its_budget() {
    let root = repo_root();
    let over = over_budget(|name| read(&root.join(name)).len());
    assert!(
        over.is_empty(),
        "grew past its ceiling:\n{}\n\nCut a sentence rather than raising the number. \
         This gate is for the skill only: AGENTS.md, the spec and backlog/decisions/ have \
         no byte cap.",
        over.join("\n")
    );
}

/// A document one byte over its ceiling is reported.
#[test]
fn ceiling_overflow_fails() {
    let over = over_budget(|name| {
        WRITTEN_LAYER_BUDGET
            .iter()
            .find(|(capped, _)| *capped == name)
            .map(|(_, ceiling)| ceiling + 1)
            .expect("every name weighed is in the budget")
    });
    assert_eq!(
        over.len(),
        WRITTEN_LAYER_BUDGET.len(),
        "a byte over the ceiling went unreported: {over:?}"
    );
}

/// The spec's table declares every invariant.
#[test]
fn spec_invariant_ids() {
    let missing = missing_invariants(&spec());
    assert!(
        missing.is_empty(),
        "the spec's invariant table no longer has a row for {}. An invariant is \
         deleted by a ruling in backlog/decisions/ and a change to this list, never by an edit \
         that lost the row",
        missing.join(", ")
    );
}

/// A spec that grew by a paragraph still passes.
#[test]
fn spec_grows_freely() {
    let paragraph = "The pane redraws when the worktree changes and at no other time. ";
    let mut longer = spec();
    while longer.len() < 404_954 + 2_048 {
        longer.push_str(paragraph);
    }
    assert!(
        missing_invariants(&longer).is_empty(),
        "a spec 2k bytes past its last capped size must pass: only a lost invariant fails"
    );
}

/// The contract carries no byte ceiling.
#[test]
fn contract_uncapped() {
    let capped: Vec<&str> = WRITTEN_LAYER_BUDGET
        .into_iter()
        .map(|(name, _)| name)
        .filter(|name| {
            SPEC_FILES.contains(name)
                || SPEC_SECTIONS.iter().any(|(_, file)| file == name)
                || name.starts_with("backlog/decisions/")
        })
        .collect();
    assert!(
        capped.is_empty(),
        "{} is back under a byte ceiling. A size cap fails a clearer sentence and \
         passes one that dropped an exception; `spec_invariant_ids` is the gate instead",
        capped.join(" and ")
    );
}

/// Where each numbered section of the spec is.
const SPEC_SECTIONS: [(&str, &str); 12] = [
    ("## 0. ", ".specify/memory/constitution.md"),
    ("## 1. ", ".specify/memory/constitution.md"),
    ("## 2. ", ".specify/memory/constitution.md"),
    ("## 3. ", ".specify/memory/constitution.md"),
    ("## 4. ", ".specify/memory/constitution.md"),
    ("## 5. ", "specs/005-glanceability/spec.md"),
    ("## 6. ", "specs/006-architecture/spec.md"),
    ("## 7. ", "specs/007-testing/spec.md"),
    ("## 8. ", "backlog/docs/Phases.md"),
    ("## 9. ", "specs/009-distribution/spec.md"),
    ("## 10. ", "backlog/docs/Open-questions.md"),
    ("## 11. ", "specs/011-behaviour/spec.md"),
];

/// The ruling ids of §11.2. There was never a B9.
const SPEC_RULINGS: [u8; 23] = [
    1, 2, 3, 4, 5, 6, 7, 8, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24,
];

/// The headings and ruling ids from [`SPEC_SECTIONS`] and [`SPEC_RULINGS`]
/// that `read` does not find exactly once in their file.
fn lost_sections(read: impl Fn(&str) -> String) -> Vec<String> {
    let once = |file: &str, lead: &str| {
        read(file)
            .lines()
            .filter(|line| line.starts_with(lead))
            .count()
            == 1
    };
    let sections = SPEC_SECTIONS
        .into_iter()
        .filter(|(heading, file)| !once(file, heading))
        .map(|(heading, file)| format!("{} in {file}", heading.trim()));
    let rulings = SPEC_RULINGS
        .into_iter()
        .filter(|id| !once("specs/011-behaviour/undecided.md", &format!("**B{id} — ")))
        .map(|id| format!("B{id} in specs/011-behaviour/undecided.md"));
    let parts = [
        ("### 11.1 ", "specs/011-behaviour/spec.md"),
        ("### 11.2 ", "specs/011-behaviour/undecided.md"),
    ]
    .into_iter()
    .filter(|(heading, file)| !once(file, heading))
    .map(|(heading, file)| format!("{} in {file}", heading.trim()));
    sections.chain(parts).chain(rulings).collect()
}

/// Every numbered section and ruling id is in its file, once.
#[test]
fn spec_sections_present() {
    let lost = lost_sections(repo_file);
    assert!(
        lost.is_empty(),
        "not found exactly once: {}. Code and tests cite the spec by these \
         numbers, so a section or a ruling keeps its number and its file",
        lost.join(", ")
    );
}

/// A spec that lost a section heading or a ruling id fails.
#[test]
fn lost_section_fails() {
    let lost = lost_sections(|file| {
        repo_file(file)
            .lines()
            .filter(|line| !line.starts_with("## 6. ") && !line.starts_with("**B14 — "))
            .collect::<Vec<_>>()
            .join("\n")
    });
    assert_eq!(
        lost,
        [
            "## 6. in specs/006-architecture/spec.md",
            "B14 in specs/011-behaviour/undecided.md"
        ],
        "deleting §6's heading and B14 must be the two things this gate reports"
    );
}

/// A spec that lost an invariant's row fails.
#[test]
fn lost_invariant_fails() {
    let spec = spec();
    let without: String = spec
        .lines()
        .filter(|line| !line.starts_with("| **I7**"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        missing_invariants(&without),
        ["I7"],
        "deleting I7's row must be the one thing this gate reports"
    );
}

/// The upgrade `docs/INSTALL.md` teaches a Windows reader moves the binary aside.
///
/// The assertion that matters is the absence. Stopping the servers frees the
/// same path, so it reads like the obvious fix and was this defect's first
/// workaround, which is exactly why a later edit would reach for it again.
#[test]
fn the_windows_upgrade_note_moves_the_binary_rather_than_stopping_it() {
    // Both ends bounded, and to the block rather than the file: stopping a hung
    // pane is fair advice elsewhere, and it is only the upgrade that must not
    // reach for it.
    let install = repo_file("docs/INSTALL.md");
    let block = section(&install, "\n## Upgrading on Windows");

    assert!(
        block.contains("Move-Item") && block.contains("vigia.exe"),
        "the upgrade no longer moves vigia.exe aside, so it no longer frees the \
         path by renaming:\n{block}"
    );
    assert!(
        !block.contains("Stop-Process"),
        "the upgrade tells a reader to stop the servers. That frees the path and \
         leaves every open session half-connected, which is the worse of the two \
         failures and the one no surface explains."
    );
}

/// The README says what the pane is before it says how to install it.
///
/// Bounded to the half above the **first install command** rather than above a
/// heading: installing is a step of the tour now rather than a section of its own,
/// and the rule was always about what a reader has read before being asked to
/// install. Both tokens appear far below it too, so a search over the whole file
/// passes today and would have passed on the day the defect was reported.
#[test]
fn the_readme_names_what_the_pane_is_before_installation() {
    let readme = repo_file("README.md");
    let (above, _) = readme
        .split_once("brew install")
        .expect("README.md no longer tells a reader how to install");

    for wanted in ["`?`", vigia::CONFIG_FILE] {
        assert!(
            above.contains(wanted),
            "a reader meets {wanted} for the first time below the install \
             heading, which is past the point they have decided whether this is \
             for them"
        );
    }
}

/// The spec quotes what the sheet says the pane is, in the words it says it.
///
/// The document's copy is the one a session reads before changing the drawer, so
/// a spelling that moved in the code and not here leaves the contract describing
/// a sheet the binary no longer draws.
#[test]
fn the_spec_quotes_the_sheets_purpose_lines() {
    let spec = spec();
    let missing: Vec<&str> = vigia::SHEET_PURPOSE
        .into_iter()
        .filter(|line| !spec.contains(line))
        .collect();
    assert!(
        missing.is_empty(),
        "the sheet opens on {missing:?} and the spec quotes neither, so the \
         document describes a surface the binary no longer has"
    );
}

/// Every direct dependency of every workspace member, as (name, dev), sorted
/// and unique. Members depending on each other are left out.
fn direct_dependencies() -> &'static [(String, bool)] {
    static FOUND: OnceLock<Vec<(String, bool)>> = OnceLock::new();
    FOUND.get_or_init(|| {
        let output = Command::new(env!("CARGO"))
            .args([
                "metadata",
                "--format-version",
                "1",
                "--no-deps",
                "--offline",
            ])
            .current_dir(repo_root())
            .output()
            .expect("cargo runs");
        assert!(
            output.status.success(),
            "`cargo metadata` failed:
{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let metadata: serde_json::Value =
            serde_json::from_slice(&output.stdout).expect("cargo metadata answers JSON");
        let members: BTreeSet<&str> = metadata["packages"]
            .as_array()
            .expect("metadata lists packages")
            .iter()
            .filter_map(|package| package["name"].as_str())
            .collect();

        let found: BTreeSet<(String, bool)> = metadata["packages"]
            .as_array()
            .expect("metadata lists packages")
            .iter()
            .flat_map(|package| package["dependencies"].as_array().expect("a list"))
            // A path dependency on another member is the workspace, not a
            // dependency; a fork under `vendor/` is one like any other.
            .filter(|dependency| {
                !dependency["name"]
                    .as_str()
                    .is_some_and(|name| members.contains(name))
            })
            // A renamed dependency by both names, the crate's and the code's.
            .flat_map(|dependency| {
                let dev = dependency["kind"] == "dev";
                [dependency["name"].as_str(), dependency["rename"].as_str()]
                    .into_iter()
                    .flatten()
                    .map(move |name| (name.to_owned(), dev))
            })
            .collect();
        assert!(
            found.len() >= 15,
            "found only {} dependencies, so the scan is broken and every assertion              built on it is vacuous",
            found.len()
        );
        found.into_iter().collect()
    })
}

/// The text of one `## ` section of a document, heading included.
fn section<'a>(document: &'a str, heading: &str) -> &'a str {
    let start = document
        .find(heading)
        .unwrap_or_else(|| panic!("no section headed {heading:?}"));
    let rest = &document[start + heading.len()..];
    let end = rest
        .find("\n## ")
        .map_or(document.len(), |i| start + heading.len() + i);
    &document[start..end]
}

/// Spec §6 names every direct dependency, dev and build ones included.
#[test]
fn dependencies_in_spec() {
    let spec = spec();
    let architecture = section(&spec, "\n## 6. ");
    let missing: BTreeSet<&str> = direct_dependencies()
        .iter()
        .map(|(name, _)| name.as_str())
        .filter(|name| !architecture.contains(&format!("`{name}`")))
        .collect();
    assert!(
        missing.is_empty(),
        "the manifests declare {missing:?} and spec §6 never names them. §6 \
         names every direct dependency with what it buys and what it adds to the graph"
    );
}

/// The fuzz workflow's path filter names files that exist.
#[test]
fn fuzz_paths_exist() {
    let workflow = repo_file(".github/workflows/fuzz.yml");
    let filter = workflow
        .split("paths:")
        .nth(1)
        .and_then(|rest| rest.split("schedule:").next())
        .expect("a path filter");
    let paths: Vec<&str> = filter
        .lines()
        .filter_map(|line| line.trim().strip_prefix("- "))
        .collect();
    assert!(paths.len() > 5, "found only {paths:?}");
    for path in paths {
        let fixed = path.split('*').next().expect("a first part");
        let (folder, start) = fixed.rsplit_once('/').unwrap_or(("", fixed));
        let found = std::fs::read_dir(repo_root().join(folder)).is_ok_and(|entries| {
            entries
                .flatten()
                .any(|entry| entry.file_name().to_string_lossy().starts_with(start))
        });
        assert!(found, "fuzz.yml filters on {path}, which is gone");
    }
}

/// The packages in `lock` that could run a picture's decode on a thread of
/// their own, or in C: a thread pool, or a codec built on a native library.
fn threaded_codecs(lock: &str) -> Vec<String> {
    const CODECS: [&str; 10] = [
        "png", "jpeg", "jpg", "gif", "webp", "tiff", "avif", "heif", "dav1d", "turbo",
    ];
    lock_packages(lock)
        .filter_map(|(name, _)| {
            let native = name.ends_with("-sys") && CODECS.iter().any(|codec| name.contains(codec));
            (name == "rayon" || native).then(|| name.to_owned())
        })
        .collect()
}

/// The panic hook tells a picture builder apart by its thread's name, so a
/// decoder that panics on a thread of its own would abort the pane after all.
#[test]
fn codecs_on_worker() {
    assert_eq!(
        threaded_codecs(&repo_file("Cargo.lock")),
        Vec::<String>::new(),
        "a decode could now run outside a picture's catch, where the panic hook aborts"
    );
    let fixture = "[[package]]\nname = \"rayon\"\n\n[[package]]\nname = \"libwebp-sys\"\n\n[[package]]\nname = \"png\"\n";
    assert_eq!(
        threaded_codecs(fixture),
        ["rayon", "libwebp-sys"],
        "the check no longer sees a thread pool or a native codec"
    );
}

/// Each package in a lock, by name and version.
fn lock_packages(lock: &str) -> impl Iterator<Item = (&str, Option<&str>)> {
    lock.split("[[package]]").filter_map(|block| {
        let field = |key: &str| {
            block.lines().find_map(|line| {
                line.trim()
                    .strip_prefix(key)?
                    .strip_prefix(" = ")
                    .map(|value| value.trim_matches('"'))
            })
        };
        Some((field("name")?, field("version")))
    })
}

/// The versions of `crate_name` the lock resolves, sorted.
fn versions_of<'a>(lock: &'a str, crate_name: &str) -> Vec<&'a str> {
    let mut versions: Vec<&str> = lock_packages(lock)
        .filter(|(name, _)| *name == crate_name)
        .filter_map(|(_, version)| version)
        .collect();
    versions.sort_unstable();
    versions
}

/// The versions SPEC §6 names for `crate_name` in its list of the font
/// crates' copies: "`skrifa` 0.49.0 and 0.50.0".
fn named_versions<'a>(spec: &'a str, crate_name: &str) -> Vec<&'a str> {
    let sentence = spec
        .split("The lock holds exactly these copies")
        .nth(1)
        .and_then(|rest| rest.split(". ").next())
        .expect("SPEC §6 names the font crates' copies");
    let mut versions: Vec<&str> = sentence
        .split(&format!("`{crate_name}` "))
        .nth(1)
        .map(|rest| {
            rest.split([',', '`'])
                .next()
                .unwrap_or_default()
                .split(" and ")
                .map(str::trim)
                .collect()
        })
        .unwrap_or_default();
    versions.sort_unstable();
    versions
}

#[test]
fn font_copies_named() {
    // `hayro` and `usvg` share a `skrifa`. A copy SPEC does not name means the
    // two have parted.
    let (lock, spec) = (repo_file("Cargo.lock"), spec());
    for crate_name in ["skrifa", "read-fonts", "fearless_simd"] {
        let named = named_versions(&spec, crate_name);
        assert!(!named.is_empty(), "SPEC §6 names no copy of {crate_name}");
        assert_eq!(
            versions_of(&lock, crate_name),
            named,
            "the lock's copies of {crate_name} are not the ones SPEC §6 names"
        );
    }
    let three = "[[package]]\nname = \"skrifa\"\nversion = \"0.44.0\"\n\n[[package]]\nname = \"skrifa\"\nversion = \"0.45.0\"\n\n[[package]]\nname = \"skrifa\"\nversion = \"0.46.2\"\n";
    assert_eq!(
        versions_of(three, "skrifa"),
        ["0.44.0", "0.45.0", "0.46.2"],
        "the check no longer sees every copy"
    );
}

/// PDFs are on in every build of vigia, `cargo install` included, and
/// vigia-core leaves them to whoever depends on it.
#[test]
fn pdf_feature_shipped() {
    let vigia = without_comments(&repo_file("crates/vigia/Cargo.toml"));
    let default = vigia
        .lines()
        .find(|line| line.trim_start().starts_with("default = ["))
        .unwrap_or_default();
    assert!(
        default.contains("\"pdf\""),
        "vigia's default features leave PDFs out: {default:?}"
    );
    assert!(
        vigia.contains("\npdf = [\"dep:hayro\", \"vigia-core/pdf\"]"),
        "vigia's pdf feature no longer turns PDFs on in both crates"
    );
    let root = without_comments(&repo_file("Cargo.toml"));
    let dist = root
        .split_once("[workspace.metadata.dist]")
        .map(|(_, rest)| rest.split("\n[").next().unwrap_or(rest))
        .expect("Cargo.toml has a dist section");
    assert!(
        !dist.contains("default-features"),
        "the release binaries are built without the default features: {dist}"
    );
    let core = without_comments(&repo_file("crates/vigia-core/Cargo.toml"));
    assert!(
        core.contains("\npdf = [") && !core.contains("\ndefault = ["),
        "vigia-core turns PDFs on for every crate that depends on it"
    );
}

/// Each fork under `vendor/` replaces the crate it forks in vigia's graph,
/// so no type or thread-local exists twice. `forks.sh` checks the rest of a
/// fork, which needs the network.
#[test]
fn forks_replace_crates() {
    let output = Command::new(env!("CARGO"))
        .args([
            "tree",
            "-p",
            "vigia",
            "-e",
            "normal",
            "--target",
            "all",
            "--all-features",
            "--prefix",
            "none",
            "--format",
            "{p}",
            "--offline",
        ])
        .current_dir(repo_root())
        .output()
        .expect("cargo runs");
    assert!(output.status.success(), "`cargo tree` failed");
    let graph = String::from_utf8_lossy(&output.stdout);
    let mut forks = 0;
    for entry in std::fs::read_dir(repo_root().join("vendor"))
        .expect("read vendor/")
        .flatten()
    {
        if !entry.path().join("patches").is_dir() {
            continue;
        }
        let patches = std::fs::read_to_string(entry.path().join("PATCHES.md")).expect("PATCHES.md");
        let base = patches
            .lines()
            .find_map(|line| line.strip_prefix("Base: `"))
            .and_then(|rest| rest.split_once('`'))
            .map(|(name, _)| name.to_owned())
            .expect("PATCHES.md names its base crate");
        let manifest =
            std::fs::read_to_string(entry.path().join("Cargo.toml")).expect("Cargo.toml");
        let fork = manifest
            .lines()
            .find_map(|line| line.strip_prefix("name = \""))
            .and_then(|rest| rest.strip_suffix('"'))
            .expect("the fork has a name");
        assert!(
            graph
                .lines()
                .any(|line| line.starts_with(&format!("{fork} v"))),
            "vigia's graph does not hold the fork {fork}"
        );
        assert!(
            !graph
                .lines()
                .any(|line| line.starts_with(&format!("{base} v"))),
            "vigia's graph holds {base} beside its fork {fork}"
        );
        forks += 1;
    }
    assert!(forks > 0, "no fork was found, so this test checks nothing");
    // Upstream `syntect` is held beside the fork in two places, `xtask` for
    // `two-face`'s types and `vigia-core`'s tests to compare against; both stay
    // the version the fork is cut from.
    let base =
        std::fs::read_to_string(repo_root().join("vendor/syntect/PATCHES.md")).expect("PATCHES.md");
    let version = base
        .lines()
        .find_map(|line| line.strip_prefix("Base: `syntect` "))
        .and_then(|rest| rest.split_whitespace().next())
        .expect("a Base line for syntect");
    assert!(
        repo_file("xtask/Cargo.toml").contains(&format!("syntect = {{ version = \"={version}\"")),
        "xtask's syntect is not the {version} the fork is cut from"
    );
    assert!(
        repo_file("crates/vigia-core/Cargo.toml").contains(&format!(
            "syntect-upstream = {{ package = \"syntect\", version = \"={version}\""
        )),
        "vigia-core's syntect-upstream is not the {version} the fork is cut from"
    );
}

/// The workspace patches no crate: a `[patch]` reaches a checkout and never a
/// crates.io build, so a fix carried that way ships to half the installs.
#[test]
fn no_patch_section() {
    for file in ["Cargo.toml", ".cargo/config.toml", ".cargo/config"] {
        let Ok(text) = std::fs::read_to_string(repo_root().join(file)) else {
            continue;
        };
        assert!(
            !text
                .lines()
                .map(str::trim_start)
                .any(|line| { line.starts_with("[patch") || line.starts_with("patch.") }),
            "{file} takes a patch; publish the fix as a vendor/ fork instead"
        );
    }
}

/// Each job under `jobs:`, by name, with its own lines.
fn jobs_of(workflow: &str) -> Vec<(String, String)> {
    let Some((_, rest)) = workflow.split_once("\njobs:") else {
        return Vec::new();
    };
    // `jobs:` is the last top-level key in every workflow here.
    let names = keys_at_indent(rest, 2);
    names
        .iter()
        .map(|name| {
            let from = rest
                .split_once(&format!("\n  {name}:\n"))
                .map_or("", |(_, rest)| rest);
            let next = names
                .iter()
                .filter_map(|other| from.find(&format!("\n  {other}:\n")))
                .min()
                .unwrap_or(from.len());
            (name.clone(), from[..next].to_owned())
        })
        .collect()
}

/// Each release archive is attested and each binary carries its crate list.
#[test]
fn release_attested() {
    let manifest = repo_file("Cargo.toml");
    for setting in ["github-attestations = true", "cargo-auditable = true"] {
        assert!(
            manifest.lines().any(|line| line == setting),
            "[workspace.metadata.dist] does not set {setting}"
        );
    }
    let release = without_comments(&repo_file(".github/workflows/release.yml"));
    let jobs = jobs_of(&release);
    let attesting: Vec<&str> = jobs
        .iter()
        .filter(|(_, block)| block.contains("\"attestations\": \"write\""))
        .map(|(job, _)| job.as_str())
        .collect();
    assert_eq!(
        attesting,
        ["host"],
        "the attestation scopes reach other jobs"
    );
    let host = jobs
        .iter()
        .find(|(job, _)| job == "host")
        .map(|(_, block)| block.as_str())
        .expect("dist's host job");
    assert!(
        host.contains("uses: actions/attest@"),
        "the host job attests nothing"
    );
    let signing: Vec<&str> = jobs
        .iter()
        .filter(|(_, block)| block.contains("\"id-token\": \"write\""))
        .map(|(job, _)| job.as_str())
        .collect();
    assert_eq!(
        signing,
        ["host", "custom-publish-crates-io"],
        "an OIDC token reaches a job that neither attests nor publishes"
    );
    assert!(
        jobs.iter()
            .any(|(job, block)| job == "build-local-artifacts"
                && block.contains("Install cargo-auditable")),
        "the build job builds without cargo-auditable"
    );
    // No job that can sign as this repository runs a script fetched unpinned.
    for (job, block) in &jobs {
        let signs = block.contains("\"id-token\": \"write\"")
            || block.contains("\"attestations\": \"write\"");
        assert!(
            !signs
                || !(block.contains("curl ") || block.contains("| sh") || block.contains("| iex")),
            "job `{job}` holds a signing scope and runs a fetched script"
        );
    }
}

/// A scratch vendor tree holding `forks`, each `(dir, name, needs)`, and a
/// registry holding `published`. Runs the fork check over them.
#[cfg(unix)]
fn forks_published(case: &str, forks: &[(&str, &str, &str)], published: &[&str]) -> (bool, String) {
    let script = repo_root().join(".github/scripts/forks-published.sh");
    let root = std::env::temp_dir().join(format!("vigia-forks-{}-{case}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let write = |path: PathBuf, text: String| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
    };
    for (dir, name, needs) in forks {
        let fork = root.join("vendor").join(dir);
        std::fs::create_dir_all(fork.join("patches")).unwrap();
        let base = name.strip_prefix("vigia-").unwrap_or(name);
        write(
            fork.join("PATCHES.md"),
            format!("Base: `{base}` 1.0.0 from crates.io\n"),
        );
        let mut manifest = format!("[package]\nname = \"{name}\"\nversion = \"1.0.0\"\n");
        if !needs.is_empty() {
            manifest +=
                &format!("\n[dependencies.dep]\npackage = \"{needs}\"\nversion = \"1.0.0\"\n");
        }
        write(fork.join("Cargo.toml"), manifest);
    }
    for name in published {
        write(
            root.join(format!("registry/crates/{name}/{name}-1.0.0.crate")),
            String::new(),
        );
    }
    let out = Command::new("sh")
        .arg(&script)
        .arg(&root)
        .env(
            "REGISTRY",
            format!("file://{}", root.join("registry").display()),
        )
        .output()
        .unwrap_or_else(|e| panic!("run {}: {e}", script.display()));
    let _ = std::fs::remove_dir_all(&root);
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

/// The check names every missing fork, in the order to publish them.
#[cfg(unix)]
#[test]
fn forks_published_check() {
    let forks = [
        ("c", "vigia-c", "vigia-b"),
        ("a", "vigia-a", ""),
        ("b", "vigia-b", "vigia-a"),
        ("same", "same", ""),
    ];
    let (passed, said) = forks_published("missing", &forks, &["vigia-a"]);
    assert!(!passed, "a missing fork passed the check: {said}");
    let b = said.find("publish vigia-b 1.0.0 first").expect(&said);
    let c = said.find("publish vigia-c 1.0.0 first").expect(&said);
    assert!(
        b < c,
        "vigia-c needs vigia-b, so it is named after it: {said}"
    );
    assert!(
        !said.contains("publish vigia-a") && !said.contains("publish same"),
        "a published fork, or a [patch] under upstream's name, was refused: {said}"
    );
    let (passed, said) = forks_published("all", &forks, &["vigia-a", "vigia-b", "vigia-c"]);
    assert!(
        passed,
        "every fork is published and the check refused: {said}"
    );
}

/// The release runs the fork check before any step that writes.
#[test]
fn fork_check_runs_first() {
    let bump = without_comments(&repo_file(".github/workflows/bump.yml"));
    let step = step_block(&bump, "the forks are on crates.io");
    assert!(
        step.contains("sh .github/scripts/forks-published.sh"),
        "bump.yml's fork step does not run the checked script: {step}"
    );
    let at = |name: &str| {
        bump.find(&format!("- name: {name}"))
            .unwrap_or_else(|| panic!("bump.yml has no step {name:?}"))
    };
    assert!(
        at("the forks are on crates.io")
            < at("the tokens can do what the release will ask of them"),
        "the fork check runs after the token pre-flight, which writes a probe ref to the tap"
    );
}

/// The tech pack installs the hooks `docs/NOTES.md` gives as the standard
/// block, each running the same word.
#[test]
fn pack_hooks_documented() {
    let notes = repo_file("docs/NOTES.md");
    let block = notes
        .split("```json\n")
        .nth(1)
        .and_then(|rest| rest.split("```").next())
        .expect("docs/NOTES.md gives a hook block");
    let block: serde_json::Value = serde_json::from_str(block).expect("the block is JSON");
    let mut told: Vec<(String, String)> = block["hooks"]
        .as_object()
        .expect("hooks by event")
        .iter()
        .map(|(event, groups)| {
            let command = groups[0]["hooks"][0]["command"].as_str().expect("command");
            (event.clone(), command.to_owned())
        })
        .collect();

    let pack = repo_file("techpack.yaml");
    let after = |line: &str, key: &str| line.trim().strip_prefix(key).map(str::to_owned);
    let mut installed = Vec::new();
    let mut event = None;
    for line in pack.lines() {
        event = after(line, "hookEvent: ").or(event);
        if let Some(script) = after(line, "source: .techpack/hooks/") {
            let script = repo_file(&format!(".techpack/hooks/{script}"));
            let command = script
                .lines()
                .find_map(|line| {
                    line.strip_suffix(" || exit 0")
                        .filter(|it| it.starts_with("vigia "))
                })
                .expect("the script runs vigia");
            installed.push((event.take().expect("an event"), command.to_owned()));
        }
    }
    // The events mcs does not know go in through a settings file, which runs the
    // scripts mcs installed.
    let settings: serde_json::Value =
        serde_json::from_str(&repo_file(".techpack/settings.json")).expect("JSON");
    for (event, groups) in settings["hooks"].as_object().expect("hooks by event") {
        let word = if event == "PostToolUse" {
            "pending"
        } else {
            "register"
        };
        assert_eq!(
            groups[0]["hooks"][0]["command"],
            format!("bash ~/.claude/hooks/vigia/{word}.sh || exit 0")
        );
        installed.push((event.clone(), format!("vigia mcp {word}")));
    }
    told.sort();
    installed.sort();
    assert_eq!(installed, told, "the pack and docs/NOTES.md disagree");
}
