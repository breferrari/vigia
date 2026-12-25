//! What the fuzz targets found, run again, and proof that what they call
//! reaches the decoders. Spec §7.

#[path = "support/fuzz.rs"]
mod targets;

use std::path::Path;
use std::sync::Mutex;

#[cfg(feature = "pdf")]
use targets::PDF;
use targets::{ours, run};

fn png() -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbaImage::new(24, 24)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .expect("encode");
    bytes.into_inner()
}

#[test]
fn fuzz_fixtures_replay() {
    static OURS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if ours(info) {
            OURS.lock().expect("the list").push(info.to_string());
        }
        before(info);
    }));
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fuzz");
    let mut read = 0;
    for target in std::fs::read_dir(&root).expect("the fixtures").flatten() {
        let name = target.file_name().into_string().expect("a target's name");
        for input in std::fs::read_dir(target.path())
            .expect("a folder")
            .flatten()
        {
            run(&name, &std::fs::read(input.path()).expect("an input"));
            read += 1;
            let ours = std::mem::take(&mut *OURS.lock().expect("the list"));
            assert!(ours.is_empty(), "{}: {ours:?}", input.path().display());
        }
    }
    assert!(read > 0, "no fixture under {}", root.display());
}

#[test]
fn seams_draw() {
    let deep = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24">{}<rect width="9" height="9"/>{}</svg>"#,
        "<g>".repeat(900),
        "</g>".repeat(900)
    );
    assert!(run("raster", &png()), "no PNG drawn");
    assert!(run("svg", deep.as_bytes()), "no SVG drawn");
    #[cfg(feature = "pdf")]
    for page in ["0 0 9 9", "0 0 7 7"] {
        let after = PDF.replace("0 0 9 9", page);
        assert!(run("pdf", after.as_bytes()), "no PDF drawn");
    }
}

#[test]
fn wide_grey_undrawn() {
    let fixture = include_bytes!("fixtures/fuzz/raster/grey-over-limit.png");
    assert!(!run("raster", fixture), "drew past the decode limit");
}
