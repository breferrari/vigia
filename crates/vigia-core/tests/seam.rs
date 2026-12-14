//! Every call `vigia-core` makes into `gix` is in `src/git.rs` or `src/git/`.
//!
//! Outside them, a path through `gix::` may name a type, trait, variant or
//! constant, which is a name that starts with a capital letter, and nothing
//! else: a name that starts with a small letter is a function or a module, and
//! a `use` of a module is how a call would get in without being seen. Comments,
//! strings and `#[cfg(test)]` items are not read. A method called on a `gix`
//! value is not caught: this reads text, not types.

use std::path::{Path, PathBuf};

/// One path through `gix::` that breaks the rule, with where it is.
#[derive(Debug, PartialEq, Eq)]
struct Found {
    line: usize,
    path: String,
}

/// `source` with every comment, string and character literal blanked to
/// spaces, newlines kept so line numbers still hold.
fn code_only(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = bytes.to_vec();
    let blank = |out: &mut Vec<u8>, from: usize, to: usize| {
        for byte in &mut out[from..to] {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
    };
    let mut at = 0;
    while at < bytes.len() {
        let rest = &bytes[at..];
        if rest.starts_with(b"//") {
            let end = rest
                .iter()
                .position(|&b| b == b'\n')
                .map_or(bytes.len(), |n| at + n);
            blank(&mut out, at, end);
            at = end;
        } else if rest.starts_with(b"/*") {
            let mut depth = 0;
            let mut end = at;
            while end < bytes.len() {
                if bytes[end..].starts_with(b"/*") {
                    depth += 1;
                    end += 2;
                } else if bytes[end..].starts_with(b"*/") {
                    depth -= 1;
                    end += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    end += 1;
                }
            }
            blank(&mut out, at, end);
            at = end;
        } else if let Some(end) = raw_string_end(bytes, at) {
            blank(&mut out, at, end);
            at = end;
        } else if rest[0] == b'"' && !ident_before(bytes, at)
            || rest.starts_with(b"b\"") && !ident_before(bytes, at)
        {
            let mut end = at + if rest[0] == b'b' { 2 } else { 1 };
            while end < bytes.len() && bytes[end] != b'"' {
                end += if bytes[end] == b'\\' { 2 } else { 1 };
            }
            blank(&mut out, at, (end + 1).min(bytes.len()));
            at = end + 1;
        } else if rest[0] == b'\'' {
            // A character literal closes within a few bytes; a lifetime does not close.
            let close = rest[1..]
                .iter()
                .take(12)
                .enumerate()
                .find(|&(n, &b)| b == b'\'' && (n != 1 || rest[1] == b'\\' || rest[2] == b'\''))
                .map(|(n, _)| n + 1);
            match close {
                Some(n) if rest[1] == b'\\' || n == 2 || !rest[1].is_ascii() => {
                    blank(&mut out, at, at + n + 1);
                    at += n + 1;
                }
                _ => at += 1,
            }
        } else {
            at += 1;
        }
    }
    String::from_utf8(out).expect("blanking keeps UTF-8 whole")
}

/// Where a raw string starting at `at` ends, if one does.
fn raw_string_end(bytes: &[u8], at: usize) -> Option<usize> {
    if ident_before(bytes, at) {
        return None;
    }
    let mut start = at;
    if bytes.get(start) == Some(&b'b') {
        start += 1;
    }
    if bytes.get(start) != Some(&b'r') {
        return None;
    }
    let hashes = bytes[start + 1..]
        .iter()
        .take_while(|&&b| b == b'#')
        .count();
    let open = start + 1 + hashes;
    if bytes.get(open) != Some(&b'"') {
        return None;
    }
    let close: Vec<u8> = std::iter::once(b'"')
        .chain(std::iter::repeat_n(b'#', hashes))
        .collect();
    let end = bytes[open + 1..]
        .windows(close.len())
        .position(|window| window == close.as_slice())?;
    Some(open + 1 + end + close.len())
}

fn ident_before(bytes: &[u8], at: usize) -> bool {
    at > 0 && (bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_')
}

/// `code` with every `#[cfg(test)]` item blanked.
fn without_tests(code: &str) -> String {
    let mut out = code.as_bytes().to_vec();
    let mut from = 0;
    while let Some(found) = code[from..].find("#[cfg(test)]") {
        let start = from + found;
        let after = &code[start..];
        let brace = after.find('{');
        let semi = after.find(';');
        let end = match (brace, semi) {
            (Some(b), Some(s)) if s < b => start + s + 1,
            (Some(b), _) => {
                let mut depth = 0;
                let mut end = start + b;
                for (n, ch) in code[start + b..].char_indices() {
                    match ch {
                        '{' => depth += 1,
                        '}' => {
                            depth -= 1;
                            if depth == 0 {
                                end = start + b + n + 1;
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                end
            }
            (None, Some(s)) => start + s + 1,
            (None, None) => code.len(),
        };
        for byte in &mut out[start..end] {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
        from = end;
    }
    String::from_utf8(out).expect("blanking keeps UTF-8 whole")
}

/// Every path through `gix::` in `code` that names something other than a
/// capitalised item, and every `use` of `gix` that brings in such a name.
fn breaches(code: &str) -> Vec<Found> {
    let bytes = code.as_bytes();
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(n) = code[from..].find("gix::") {
        let start = from + n;
        from = start + 5;
        if start > 0
            && (bytes[start - 1].is_ascii_alphanumeric()
                || bytes[start - 1] == b'_'
                || bytes[start - 1] == b':')
        {
            continue;
        }
        let line = code[..start].matches('\n').count() + 1;
        let in_use = code[..start]
            .rsplit([';', '{', '}'])
            .next()
            .is_some_and(|stmt| {
                let stmt = stmt.trim_start();
                let stmt = stmt
                    .strip_prefix("pub(crate) ")
                    .or_else(|| stmt.strip_prefix("pub "))
                    .unwrap_or(stmt);
                stmt.starts_with("use ")
            });
        if in_use {
            let end = start + code[start..].find(';').unwrap_or(code.len() - start);
            for name in imported(&code[start..end]) {
                found.push(Found {
                    line,
                    path: format!("use {name}"),
                });
            }
            continue;
        }
        let mut end = start;
        let mut last = String::new();
        loop {
            if !code[end..].starts_with("::") && end != start {
                break;
            }
            if end != start {
                end += 2;
            }
            if code[end..].starts_with('<') {
                break;
            }
            let ident: String = code[end..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if ident.is_empty() {
                break;
            }
            end += ident.len();
            last = ident;
        }
        if last.starts_with(|c: char| c.is_ascii_lowercase()) && last != "gix" {
            found.push(Found {
                line,
                path: code[start..end].to_owned(),
            });
        }
    }
    found
}

/// The names a `use gix::...` brings in that are not capitalised, `self`
/// excepted. A glob counts, since it can bring in anything.
fn imported(path: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut word = String::new();
    for ch in path.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            word.push(ch);
            continue;
        }
        if !word.is_empty() {
            tokens.push(std::mem::take(&mut word));
        }
        if !ch.is_whitespace() {
            tokens.push(ch.to_string());
        }
    }
    if !word.is_empty() {
        tokens.push(word);
    }
    let mut out = Vec::new();
    for (n, token) in tokens.iter().enumerate() {
        let next = tokens.get(n + 1).map(String::as_str);
        let before = n
            .checked_sub(1)
            .and_then(|m| tokens.get(m))
            .map(String::as_str);
        if token == "*" {
            out.push(token.clone());
            continue;
        }
        let is_word = token.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
        if !is_word || token == "as" || before == Some("as") || next == Some(":") {
            continue;
        }
        if token != "self" && !token.starts_with(|c: char| c.is_ascii_uppercase()) {
            out.push(token.clone());
        }
    }
    out
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("read src") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn gix_calls_in_git() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    sources(&src, &mut files);
    files.sort();
    let mut report = Vec::new();
    let mut read = 0;
    for file in &files {
        let rela = file.strip_prefix(&src).expect("under src");
        if rela == Path::new("git.rs") || rela.starts_with("git") {
            continue;
        }
        read += 1;
        let source = std::fs::read_to_string(file).expect("read a source");
        for found in breaches(&without_tests(&code_only(&source))) {
            report.push(format!(
                "src/{}:{}: `{}` calls into gix outside the gix module; move it into src/git.rs with a `Depends on:` line",
                rela.display(),
                found.line,
                found.path
            ));
        }
    }
    assert!(
        read > 10,
        "read {read} sources, so the walk of src/ is not reading the crate"
    );
    assert!(report.is_empty(), "\n{}", report.join("\n"));
}

#[test]
fn scanner_reads_code_only() {
    let source = r##"
// gix::open(".") in a comment
/* gix::open(".") /* nested */ gix::discover(".") */
fn f(repo: &gix::Repository) -> gix::ObjectId {
    let _ = "gix::open(\".\")";
    let _ = r#"gix::open(".")"#;
    let _ = 'g';
    let mode = gix::index::entry::Mode::DIR;
    g::<'_>(gix::hash::Kind::Sha1)
}
#[cfg(test)]
mod tests {
    fn t() { gix::open(".").unwrap(); }
}
use gix::bstr::{BString, ByteSlice};
use gix::status::index_worktree::{Item, iter::Summary};
"##;
    assert_eq!(
        breaches(&without_tests(&code_only(source))),
        Vec::<Found>::new()
    );

    let calls = r"
fn g() {
    let repo = gix::open(path);
    let id = gix::Id::detach(x);
    let f = gix::path::from_byte_slice;
}
use gix::path;
use gix::bstr::{BString, ByteSlice as B, *};
";
    let found: Vec<String> = breaches(&without_tests(&code_only(calls)))
        .into_iter()
        .map(|f| f.path)
        .collect();
    assert_eq!(
        found,
        [
            "gix::open",
            "gix::Id::detach",
            "gix::path::from_byte_slice",
            "use path",
            "use *",
        ]
    );
}
