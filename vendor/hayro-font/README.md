# vigia-hayro-font

**This is a fork. Use [hayro-font](https://crates.io/crates/hayro-font) instead.**

`vigia-hayro-font` is [hayro-font](https://github.com/LaurenzV/hayro) 0.6.0 with no change to its code. It exists so that it builds on `vigia-hayro-syntax`, which carries the patches listed in [`PATCHES.md`](https://github.com/breferrari/vigia/blob/vigia-hayro-0.10.0/vendor/hayro-syntax/PATCHES.md), for [vigia](https://github.com/breferrari/vigia), until a hayro release carries them. It is kept by vigia's maintainer, and it is not affiliated with or endorsed by hayro or its author. Report problems with this fork at <https://github.com/breferrari/vigia/issues>, not to hayro.

hayro-font is licensed under Apache-2.0 or MIT, and so is this fork. Upstream's README follows, without its badges, which describe upstream's crate.

<!-- cargo-rdme start -->

Parsing the fonts of PDF files.

This crate turns PDF font dictionaries, together with their embedded font programs,
into fonts that can map character codes to glyphs and draw the outlines of those glyphs.

### Safety
This crate forbids unsafe code via a crate-level attribute.

### Cargo features
- `embed-fonts`: Embed a light-weight set of fonts (around 240KB) that can be used as a
  substitute for the 14 PDF standard fonts.

<!-- cargo-rdme end -->

## License
Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or <http://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or <http://opensource.org/licenses/MIT>)

at your option.

The pfb files in `assets` were extracted from Pdfium, see `assets/LICENSE_FOXIT`.
