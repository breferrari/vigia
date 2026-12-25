//! What the fuzz targets call to build a picture.

use super::*;

/// Whether the change from `before` to `after` drew a panel.
pub fn draw(name: &str, before: Option<&[u8]>, after: &[u8]) -> bool {
    let thread = std::thread::current().id();
    let dir = std::env::temp_dir().join(format!("vigia-fuzz-{}-{thread:?}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a scratch folder");
    let write = |side: &str, bytes: &[u8]| {
        let path = dir.join(format!("{side}-{name}"));
        std::fs::write(&path, bytes).expect("a scratch file");
        Source::File(path)
    };
    let sized = |bytes: &[u8]| vigia_core::fuzz::side(name, bytes);
    let picture = Picture {
        before: before.and_then(sized),
        after: sized(after),
    };
    if picture.after.is_none() || picture.before.is_some() != before.is_some() {
        return false;
    }
    let cell = (10, 20);
    let Some(shape) = shape(&picture, 60, 12, cell, true) else {
        return false;
    };
    let job = Job {
        key: Arc::new(Key::of(name, &picture, shape)),
        sources: Sources {
            before: before.map(|bytes| write("before", bytes)),
            after: Some(write("after", after)),
        },
        sides: (picture.before, picture.after),
        look: Look {
            cell: Some(cell),
            ..Look::default()
        },
    };
    let inks = Inks {
        canvas: (0, 0, 0),
        changed: (255, 0, 0),
    };
    let encode = Encode {
        picker: &Picker::halfblocks(),
        compress: false,
        exact: false,
    };
    let run = |charged| {
        pool::run(&job, charged, &|| true, &|| false, &|_| true, |leave| {
            build(&job, inks, &encode, leave)
        })
    };
    let built = || match run(pool::price(&job).min(pool::LARGE)) {
        Err(Stop::Dearer(_)) => run(pool::LARGE),
        ended => ended,
    };
    let drawn = std::thread::scope(|scope| {
        let builder = std::thread::Builder::new().stack_size(nesting::STACK);
        let building = builder.spawn_scoped(scope, built).expect("a builder");
        building.join().expect("a contained build")
    });
    let _ = std::fs::remove_dir_all(&dir);
    drawn.is_ok_and(|built| !built.panels.is_empty())
}
