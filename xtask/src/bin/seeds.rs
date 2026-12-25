//! Writes the seed corpus of every fuzz target.
//!
//! `cargo run -p xtask --bin seeds -- fuzz/corpus`

#[path = "../../../crates/vigia-core/tests/support/assets.rs"]
#[allow(dead_code)]
mod assets;
#[path = "../scene.rs"]
#[allow(dead_code)]
mod scene;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use image::ImageFormat;

/// Larger files leave a run too few inputs a second.
const LARGEST: usize = 16 * 1024;

const WIRE: [&str; 5] = [
    r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
    r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"notes","arguments":{"all":true}}}"#,
    r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"reply","arguments":{"id":"n-1","text":"done"}}}
{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"resolve","arguments":{"id":"n-1","note":"done"}}}"#,
    r#"{"jsonrpc":"2.0","id":6,"method":"resources/list"}
{"jsonrpc":"2.0","id":7,"method":"resources/read","params":{"uri":"vigia://notes"}}"#,
    r#"{"session_id":"s-1","hook_event_name":"SessionStart","cwd":"/tmp","source":"resume"}"#,
];

const TERMINAL: [&str; 4] = [
    "\x1b]11;rgb:0d0d/1111/1717\x1b\\",
    "\x1b]11;rgb:1e/1e/1e\x07\x1b]10;rgb:cccc/cccc/cccc\x07\x1b]4;1;rgb:cd/31/31\x07\x1b[?62;22c",
    "\x1b_Gi=31;OK\x1b\\\x1b[?62;4c\x1b[6;20;10t\x1b[0n",
    "\x1b[?1;2c",
];

fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    let mut seeds = Vec::new();
    for format in [
        ImageFormat::Bmp,
        ImageFormat::Ico,
        ImageFormat::Tiff,
        ImageFormat::Qoi,
        ImageFormat::Tga,
    ] {
        seeds.push(("raster", assets::encoded(format, 24, 24, 7)));
    }
    for bytes in bed() {
        let head = &bytes[..bytes.len().min(1024)];
        let holds = |mark: &[u8]| head.windows(mark.len()).any(|found| found == mark);
        if holds(b"%PDF-") {
            seeds.push(("pdf", bytes));
        } else if holds(b"git-lfs") {
            seeds.push(("lfs", bytes));
        } else if holds(b"<svg") {
            seeds.push(("svg_size", bytes.clone()));
            seeds.push(("svg", bytes));
        } else if image::guess_format(&bytes).is_ok() {
            seeds.push(("raster", bytes));
        }
    }
    let deep = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24">{}<rect width="9" height="9"/>{}</svg>"#,
        "<g>".repeat(900),
        "</g>".repeat(900)
    );
    let headed = r#"<?xml version="1.0"?><!-- a --><!DOCTYPE svg [<!ENTITY a "9">]><svg xmlns="http://www.w3.org/2000/svg" width="24pt" viewBox="0 0 24 24"><rect width="&a;" height="9"/></svg>"#;
    for svg in [deep, headed.to_owned()] {
        seeds.push(("svg_size", svg.clone().into_bytes()));
        seeds.push(("svg", svg.into_bytes()));
    }
    seeds.extend(WIRE.map(|text| ("wire", text.into())));
    seeds.extend(TERMINAL.map(|text| ("terminal", text.into())));
    seeds.retain(|(_, bytes)| bytes.len() <= LARGEST);
    seeds
}

/// Every file of the scene bed.
fn bed() -> Vec<Vec<u8>> {
    let dir = std::env::temp_dir().join(format!("vigia-seeds-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("make the scene's folder");
    let scene = scene::Scene::new(&dir);
    scene.baseline();
    scene.changes();
    let mut files = Vec::new();
    read(&dir, &mut files);
    let _ = std::fs::remove_dir_all(&dir);
    files
}

fn read(dir: &Path, files: &mut Vec<Vec<u8>>) {
    for entry in std::fs::read_dir(dir).expect("list the scene").flatten() {
        let path = entry.path();
        if path.is_dir() {
            if entry.file_name() != ".git" {
                read(&path, files);
            }
        } else {
            files.push(std::fs::read(&path).expect("read the scene"));
        }
    }
}

fn main() -> ExitCode {
    let Some(corpus) = std::env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("usage: cargo run -p xtask --bin seeds -- <corpus>");
        return ExitCode::from(2);
    };
    for (nth, (target, bytes)) in seeds().into_iter().enumerate() {
        let folder = corpus.join(target);
        std::fs::create_dir_all(&folder).expect("make the corpus");
        std::fs::write(folder.join(format!("seed-{nth}")), bytes).expect("write a seed");
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    #[test]
    fn seeds_for_every_target() {
        let manifest = include_str!("../../../fuzz/Cargo.toml");
        let targets: BTreeSet<&str> = manifest
            .split("[[bin]]\nname = \"")
            .skip(1)
            .filter_map(|bin| bin.split('"').next())
            .collect();
        let seeded: BTreeSet<&str> = super::seeds().iter().map(|(target, _)| *target).collect();
        assert_eq!(seeded, targets);
    }
}
