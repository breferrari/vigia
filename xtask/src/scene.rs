//! The scene bed's repository and everything written into it, for the bed
//! itself and for the tests that scroll over it. `SPEC.md` §7.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use image::ImageFormat;

use crate::assets;

/// A raster format the image states are written in, and where.
pub struct Raster {
    pub format: ImageFormat,
    pub folder: &'static str,
    pub ext: &'static str,
}

impl Raster {
    pub fn file(&self, name: &str) -> String {
        format!("{}/{name}.{}", self.folder, self.ext)
    }
}

pub const RASTERS: [Raster; 4] = [
    Raster {
        format: ImageFormat::Png,
        folder: "png",
        ext: "png",
    },
    Raster {
        format: ImageFormat::Jpeg,
        folder: "jpeg",
        ext: "jpg",
    },
    Raster {
        format: ImageFormat::Gif,
        folder: "gif",
        ext: "gif",
    },
    Raster {
        format: ImageFormat::WebP,
        folder: "webp",
        ext: "webp",
    },
];

/// A PNG `width` by `height` from `seed`, with the pixel at `(x, y)`
/// recoloured.
pub fn png_with_pixel(width: u32, height: u32, seed: u8, (x, y): (u32, u32)) -> Vec<u8> {
    let mut image = assets::gradient(width, height, seed);
    image.put_pixel(x, y, image::Rgba([255, 0, 255, 255]));
    assets::encode_image(&image, ImageFormat::Png)
}

/// Source text of `count` numbered lines, each tagged by `tag_of` its number.
pub fn lines<'a>(count: usize, tag_of: impl Fn(usize) -> &'a str) -> String {
    (1..=count)
        .map(|n| format!("fn line_{n}() -> &'static str {{ \"{}\" }}\n", tag_of(n)))
        .collect()
}

/// `count` lines tagged `base`, with `edits` lines from `from` on tagged
/// `edited`.
pub fn edited(count: usize, from: usize, edits: usize) -> String {
    lines(count, |n| {
        if (from..from + edits).contains(&n) {
            "edited"
        } else {
            "base"
        }
    })
}

/// Lines of `src/huge.rs`, enough that reading it takes several frames.
pub const HUGE: usize = 60_000;

/// The seed of the LFS object, and of its pointer's oid.
pub const LFS_SEED: u8 = 0xab;

/// The LFS object the committed pointer names.
pub fn lfs_object() -> Vec<u8> {
    assets::png(96, 64, LFS_SEED)
}

pub const MISSING_SEED: u8 = 0x22;
/// The worktree's picture for the missing object, unlike the committed one.
pub const MISSING_NEW_SEED: u8 = 0x23;

/// The LFS object `lfs/missing.png`'s pointer names, which only `replay` lands.
pub fn missing_object() -> Vec<u8> {
    assets::png(96, 64, MISSING_SEED)
}

/// Where the store keeps the object `oid`.
pub fn object_path(oid: &str) -> String {
    format!(".git/lfs/objects/{}/{}/{oid}", &oid[0..2], &oid[2..4])
}

/// A two-frame GIF whose first frame comes from `seed`.
pub fn two_frame_gif(seed: u8) -> Vec<u8> {
    assets::animated_gif(&[
        assets::gradient(48, 32, seed),
        assets::gradient(48, 32, seed.wrapping_add(100)),
    ])
}

/// Twelve pages, each its own colour, with `page` (from 1) from `seed`.
pub fn twelve_pages(page: usize, seed: u8) -> Vec<u8> {
    let ops: Vec<Vec<u8>> = (1..=12)
        .map(|n| assets::icon_ops(if n == page { seed } else { n as u8 * 10 }))
        .collect();
    let pages: Vec<(u32, u32, &[u8])> = ops.iter().map(|ops| (24, 24, ops.as_slice())).collect();
    assets::pdf(&pages)
}

/// `count` pages, all alike.
pub fn repeated_pages(count: usize) -> Vec<u8> {
    let ops = assets::icon_ops(1);
    assets::pdf(&vec![(24, 24, ops.as_slice()); count])
}

/// A page whose one 10 KB content stream is listed `repeat` times: a short
/// file with a long page.
pub fn heavy_pdf(repeat: usize) -> Vec<u8> {
    let mut ops = assets::icon_ops(200);
    ops.push(b'\n');
    while ops.len() < 10_000 {
        ops.extend_from_slice(b"0.5 0.5 0.5 rg 1 1 3 3 re f\n");
    }
    assets::pdf_doc(&[(24, 24, &ops)], "", repeat, &[], "")
}

/// A 4 MiB PDF, past what the frame path sizes itself.
pub fn large_pdf() -> Vec<u8> {
    let mut ops = assets::icon_ops(200);
    ops.push(b'\n');
    while ops.len() < 4 << 20 {
        ops.extend_from_slice(b"0.5 0.5 0.5 rg 1 1 3 3 re f\n");
    }
    assets::pdf(&[(24, 24, &ops)])
}

/// Bytes that are binary and no image: NULs, from `seed`.
pub fn blob(seed: u8) -> Vec<u8> {
    (0..512u32)
        .map(|n| {
            if n % 7 == 0 {
                0
            } else {
                (n as u8).wrapping_mul(seed)
            }
        })
        .collect()
}

/// The bed's repository, and how to write into it.
pub struct Scene {
    pub dir: PathBuf,
}

impl Scene {
    /// A new repository at `dir`, configured as every fixture repository is,
    /// so nothing of the reader's own git config changes what it shows.
    pub fn new(dir: &Path) -> Self {
        let scene = Self {
            dir: dir.to_path_buf(),
        };
        scene.git(&["init", "-q", "-b", "main"]);
        for (key, value) in assets::GIT_CONFIG {
            scene.git(&["config", key, value]);
        }
        scene
    }

    pub fn git(&self, args: &[&str]) {
        // An installed git-lfs marks its driver required in the global
        // config, and the bed's own commands must get past the missing one
        // it names for the pane.
        let out = Command::new("git")
            .arg("-C")
            .arg(&self.dir)
            .args(["-c", "filter.lfs.required=false"])
            .args(args)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// `rela` under the scene's directory, refusing a path that would leave
    /// it.
    pub fn inside(&self, rela: &str) -> PathBuf {
        let rela = Path::new(rela);
        assert!(
            rela.components()
                .all(|part| matches!(part, std::path::Component::Normal(_))),
            "{} would leave the scene",
            rela.display()
        );
        self.dir.join(rela)
    }

    pub fn write(&self, rela: &str, bytes: impl AsRef<[u8]>) {
        let path = self.inside(rela);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create the scene's folders");
        }
        std::fs::write(&path, bytes).expect("write a scene file");
    }

    pub fn remove(&self, rela: &str) {
        std::fs::remove_file(self.inside(rela)).expect("remove a scene file");
    }

    /// Stage `before` renamed to `after`, then change `after` in the working
    /// tree: the staged run shows the rename and the unstaged run the change.
    pub fn rename_then_change(&self, raster: &Raster) {
        let (before, after) = (raster.file("before"), raster.file("after"));
        self.remove(&before);
        self.write(&after, assets::encoded(raster.format, 96, 64, 40));
        self.git(&["add", "--", &before, &after]);
        self.write(&after, assets::encoded(raster.format, 96, 64, 41));
    }

    /// Every file the changes start from, committed.
    pub fn baseline(&self) {
        self.write("src/deleted.rs", lines(10, |_| "base"));
        for (name, count) in [("small", 20), ("medium", 40), ("large", 80)] {
            self.write(&format!("src/{name}.rs"), edited(count, 0, 0));
        }
        self.write("src/huge.rs", edited(HUGE, 0, 0));
        self.write("src/feature.rs", "");
        for raster in &RASTERS {
            let format = raster.format;
            self.write(&raster.file("deleted"), assets::encoded(format, 96, 64, 10));
            self.write(
                &raster.file("modified"),
                assets::encoded(format, 96, 64, 20),
            );
            self.write(&raster.file("resized"), assets::encoded(format, 48, 32, 30));
            self.write(&raster.file("before"), assets::encoded(format, 96, 64, 40));
        }
        self.write("png/one-pixel.png", assets::png(96, 64, 50));
        self.write("png/original.png", assets::edited_png(96, 64).0);
        self.write(
            "png/profile.png",
            assets::profiled_png(96, 64, 60, b"profile one"),
        );
        self.write("gif/animated.gif", two_frame_gif(70));
        for name in ["truncated", "truncated-header", "corrupt", "too-large"] {
            self.write(&format!("broken/{name}.png"), assets::png(48, 32, 80));
        }
        self.write("bin/blob.dat", blob(1));
        self.write("svg/icon.svg", assets::icon_svg(1));
        self.write("svg/label.svg", assets::labelled_svg("Save"));
        self.write("svg/costly.svg", assets::icon_svg(3));
        for name in ["modified", "deleted", "cut", "locked", "heavy", "large"] {
            self.write(&format!("pdf/{name}.pdf"), assets::icon_pdf(1));
        }
        self.write("pdf/page-three.pdf", twelve_pages(3, 30));
        self.write("pdf/pages.pdf", repeated_pages(12));
        self.write("pdf/fewer.pdf", repeated_pages(13));
        // Committed as text before the attribute exists, so no filter runs.
        let object = lfs_object();
        let (oid, pointer) = assets::lfs_pointer(&object, LFS_SEED);
        self.write("lfs/pointer.png", pointer);
        let (_, unchanged) = assets::lfs_pointer(&assets::png(32, 32, 0x11), 0x11);
        self.write("lfs/unchanged.png", unchanged);
        let (_, missing) = assets::lfs_pointer(&missing_object(), MISSING_SEED);
        self.write("lfs/missing.png", missing);
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", "baseline"]);
        self.write(
            ".gitattributes",
            "lfs/*.png filter=lfs diff=lfs merge=lfs -text\n",
        );
        self.git(&["add", ".gitattributes"]);
        self.git(&["commit", "-q", "-m", "lfs attribute"]);
        self.write(&object_path(&oid), object);
        self.write("lfs/missing.png", assets::png(96, 64, MISSING_NEW_SEED));
        self.git(&["config", "filter.lfs.process", "no-such-filter-process"]);
        self.racy("lfs/unchanged.png");
    }

    /// Make `rela`'s index entry racily clean: the index gets the file's own
    /// timestamp, so status must read the file again whatever the
    /// filesystem's timestamp resolution.
    pub fn racy(&self, rela: &str) {
        let modified = std::fs::metadata(self.inside(rela))
            .and_then(|meta| meta.modified())
            .expect("read a scene file's timestamp");
        std::fs::File::options()
            .write(true)
            .open(self.dir.join(".git/index"))
            .and_then(|index| index.set_modified(modified))
            .expect("set the index's timestamp");
    }

    /// Every change of `static`, written at once.
    pub fn changes(&self) {
        self.write("src/added.rs", lines(12, |_| "new"));
        self.remove("src/deleted.rs");
        self.write("src/small.rs", edited(20, 10, 1));
        self.write("src/medium.rs", edited(40, 12, 8));
        self.write("src/large.rs", edited(80, 20, 40));
        self.write("src/huge.rs", edited(HUGE, 1, HUGE));
        for raster in &RASTERS {
            let format = raster.format;
            // Several times the deleted one's size, so git, and the pane, never
            // weigh the two as a rename.
            self.write(&raster.file("added"), assets::encoded(format, 300, 200, 15));
            self.remove(&raster.file("deleted"));
            self.write(
                &raster.file("modified"),
                assets::encoded(format, 96, 64, 25),
            );
            self.write(&raster.file("resized"), assets::encoded(format, 64, 40, 30));
            self.rename_then_change(raster);
        }
        self.write("png/one-pixel.png", png_with_pixel(96, 64, 50, (40, 30)));
        self.remove("png/original.png");
        self.write("png/moved.png", assets::edited_png(96, 64).1);
        self.write(
            "png/profile.png",
            assets::profiled_png(96, 64, 60, b"profile two"),
        );
        self.write("gif/animated.gif", two_frame_gif(90));
        let whole = assets::png(48, 32, 81);
        self.write("broken/truncated.png", &whole[..whole.len() / 2]);
        self.write("broken/truncated-header.png", &whole[..20]);
        self.write("broken/corrupt.png", assets::corrupt_png(48, 32, 81));
        self.write("broken/too-large.png", assets::claimed_png(20_000, 20_000));
        self.write("lfs/pointer.png", assets::png(96, 64, 0xcd));
        self.write("bin/blob.dat", blob(2));
        self.write("svg/icon.svg", assets::icon_svg(2));
        self.write("svg/label.svg", assets::labelled_svg("Load"));
        self.write("svg/costly.svg", assets::costly_svg());
        self.write("pdf/modified.pdf", assets::icon_pdf(200));
        // Unlike the deleted one, so the two are not paired as a rename.
        self.write("pdf/added.pdf", twelve_pages(5, 77));
        self.remove("pdf/deleted.pdf");
        self.write("pdf/page-three.pdf", twelve_pages(3, 250));
        self.write("pdf/pages.pdf", repeated_pages(13));
        self.write("pdf/fewer.pdf", repeated_pages(12));
        let whole = assets::icon_pdf(2);
        // Each with a few NULs past its end, as a real PDF's streams carry.
        self.write("pdf/cut.pdf", [&whole[..60], b"\0\0\0"].concat());
        self.write(
            "pdf/locked.pdf",
            [assets::locked_pdf(), b"%\0\0\0\n".to_vec()].concat(),
        );
        self.write("pdf/heavy.pdf", heavy_pdf(2_400));
        self.write("pdf/large.pdf", large_pdf());
        // After the last index write: status must read it again and neither
        // start the driver nor list it.
        self.racy("lfs/unchanged.png");
    }

    /// The bursts of `replay`, each pause scaled by `pace`, with one line said
    /// per burst.
    pub fn replay(&self, pace: f64, mut say: impl FnMut(&str)) {
        let pause = |seconds: f64| std::thread::sleep(Duration::from_secs_f64(seconds * pace));
        say("an agent writes src/feature.rs, line by line");
        for count in 1..=12 {
            self.write("src/feature.rs", lines(count, |_| "feature"));
            pause(0.15);
        }
        pause(3.0);
        say("png/modified.png rewritten");
        self.write("png/modified.png", assets::png(96, 64, 25));
        pause(3.0);
        say("src/huge.rs rewritten five times: dim, with … for its counts, until read");
        for burst in 0..5 {
            self.write("src/huge.rs", lines(HUGE, |_| ["one", "two"][burst % 2]));
            pause(0.4);
        }
        pause(3.0);
        say("svg/new.svg added");
        self.write("svg/new.svg", assets::icon_svg(4));
        pause(3.0);
        say("png/before.png renamed to png/after.png and staged, then changed");
        self.rename_then_change(&RASTERS[0]);
        pause(3.0);
        say("jpeg/deleted.jpg and src/deleted.rs deleted");
        self.remove("jpeg/deleted.jpg");
        self.remove("src/deleted.rs");
        pause(3.0);
        say("broken/flaky.png written corrupt, then fixed");
        self.write("broken/flaky.png", assets::corrupt_png(48, 32, 83));
        pause(2.0);
        self.write("broken/flaky.png", assets::png(48, 32, 83));
        pause(3.0);
        say("gif/animated.gif changed");
        self.write("gif/animated.gif", two_frame_gif(90));
        pause(3.0);
        say("lfs/missing.png's object arrives, as git lfs fetch leaves it");
        let (oid, _) = assets::lfs_pointer(&missing_object(), MISSING_SEED);
        self.write(&object_path(&oid), missing_object());
        say("done");
    }
}
