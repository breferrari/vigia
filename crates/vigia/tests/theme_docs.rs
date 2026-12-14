//! `docs/THEME.md` documents every theme key, and this gate is what makes that
//! sentence stay true instead of rotting the way per-hand checklists do.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use vigia::theme::Theme;

fn doc() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/THEME.md");
    fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("docs/THEME.md is unreadable at {}: {err}", path.display()))
}

/// The keys the document claims, read from its table rows only.
fn documented(source: &str) -> BTreeSet<String> {
    source
        .lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("| `")?;
            let (key, _) = rest.split_once('`')?;
            Some(key.to_owned())
        })
        .collect()
}

#[test]
fn every_theme_key_has_a_row_in_the_reference() {
    let documented = documented(&doc());
    let missing: Vec<&str> = Theme::KEYS
        .iter()
        .copied()
        .filter(|key| !documented.contains(*key))
        .collect();
    assert!(
        missing.is_empty(),
        "keys with no row in docs/THEME.md: {missing:?}"
    );
}

#[test]
fn every_row_in_the_reference_is_a_key() {
    let stale: Vec<String> = documented(&doc())
        .into_iter()
        .filter(|key| !Theme::KEYS.contains(&key.as_str()))
        .collect();
    assert!(
        stale.is_empty(),
        "docs/THEME.md documents keys the palette does not have: {stale:?}"
    );
}

#[test]
fn the_reference_reads_keys_from_rows_at_all() {
    // The extractor above is the load-bearing part of both gates, and a change to the
    // document's table style would empty it, making both pass over a document that
    // documents nothing.
    assert!(
        documented(&doc()).len() >= Theme::KEYS.len(),
        "the table extractor found fewer rows than there are keys; \
         if the document's table style changed, change documented() with it"
    );
}

/// The theme file the README shows parses as written.
#[test]
fn readme_theme_parses() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../README.md");
    let readme = fs::read_to_string(&path).expect("README.md is readable");
    let (_, rest) = readme
        .split_once("```ini\n")
        .expect("the README shows a theme file");
    let (example, _) = rest.split_once("```").expect("the block closes");
    assert!(
        example.contains("base"),
        "the first ini block in the README is not the theme example:\n{example}"
    );
    let whole = vigia::theme::parse(example)
        .unwrap_or_else(|err| panic!("the README's theme file does not parse: {err}\n{example}"));
    // The parser skips a key or word it does not know, so each line has to change
    // something on its own. Against two bases, since a line may restate one of them.
    let bases = ["base = ansi", "base = dark"].map(|base| {
        let theme = vigia::theme::parse(&format!("{base}\n")).expect("the base parses");
        (base, theme)
    });
    for line in example.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') || line.starts_with("base") {
            continue;
        }
        let read = bases.iter().any(|(base, theme)| {
            vigia::theme::parse(&format!("{base}\n{line}\n"))
                .ok()
                .as_ref()
                != Some(theme)
        });
        assert!(read, "the README teaches {line:?}, which the binary skips");
    }
    assert_ne!(
        whole,
        vigia::Theme::ansi(),
        "the README's theme file changes nothing"
    );
}
