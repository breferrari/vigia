# Patches to hayro-syntax 0.10.0

Base: `hayro-syntax` 0.10.0 from crates.io, sha256 `c55fe29b7de834c2dd0f248c06ac6f2d67e6943ddfecfc409bdba7d58fdc4f9e`.

Upstream: `https://github.com/LaurenzV/hayro` at tag `hayro-syntax-v0.10.0`, in `hayro-syntax/`.

Suite: `cargo test --locked -p hayro-syntax -p hayro-font -p hayro-interpret -p hayro -- --skip pdf_version_header --skip pdf_version_catalog`.

The two skipped tests read PDFs from `hayro-tests/downloads/`, a corpus upstream downloads separately and does not commit. The suite runs `hayro-font`, `hayro-interpret` and `hayro` too, since all three build on the patched crate. All four tags and all four published crates are upstream commit `3edadef1`, so the clone holds what the forks ship.

This directory is that crate as published, with the patches in `patches/` applied in order, and nothing else. It is published to crates.io as `vigia-hayro-syntax`, and the workspace, `vigia-hayro-font` and `vigia-hayro-interpret` take it under the name `hayro-syntax`, so a `cargo install vigia` gets the decode limit too. `.github/scripts/forks.sh` rebuilds this directory from the published crate and the patches, and fails on any difference.

## `0001-decode-limit.patch`

The decode limit, so it can be dropped when upstream ships one ([LaurenzV/hayro#1301](https://github.com/LaurenzV/hayro/pull/1301)).

`src/limit.rs` is new. `with_decode_limit(bytes, work)` runs `work` with a byte budget for everything decoded on this thread, and returns `Err(DecodeLimitExceeded)` when any decode inside it passed the budget. Inside another limit the smaller one holds, and what the inner call decodes is spent from the outer one. Outside any limit nothing is limited, so code that never calls it behaves as upstream does. It needs `std` for its thread-local.

The budget is checked where each decode produces its output:

- `src/object/stream.rs`: `Stream::decoded_image` spends the output of each filter in the chain, and fails with `StreamDecode` past the budget. Every stream decode goes through it.
- `src/filter/lzw_flate.rs`, `run_length.rs`, `ascii_85.rs`: Flate, LZW, RunLength and ASCII85 grow their output through `limit::room`, which admits the bytes before the buffer grows, grows capacity in powers of two and never past what is left. A bomb stops at the limit, and the largest buffer a growth copies from is at most half of it when the limit is a power of two. Flate's inflate reports a stream stopped at the limit apart from a broken one, so the retry upstream makes for a broken stream is not made for it. The retry's 32 KiB of leading zeros are not output, and `limit::room_past` leaves them out of the count. The patch covers both of upstream's inflaters. `hayro-interpret` turns on the `unsafe` feature, so the vigia binary inflates with `zlib-rs`; `vigia-core` built alone inflates with `miniz_oxide`. CI runs the limit's tests on both. ASCII85 no longer sizes its output from its input up front.
- `src/filter/dct.rs`, `jpx.rs`, `jbig2.rs`, `ccitt.rs`: check the image's dimensions and component count, at the most bytes a sample can take while it decodes, before any pixel is decoded, with a checked multiply. JBIG2's page size comes from `hayro_jbig2::Page::new_embedded`, which reads the segment headers, and the check sits between it and `Page::decode`; the decoder's own memory limit, which bounds its symbol dictionaries and regions, is set no higher than what the decode limit leaves. CCITT without `/Rows` decodes until its data ends, so it also grows its output a row at a time through `limit::room`, and stops adding rows past the limit.
- `src/lib.rs`: exports `with_decode_limit` and `DecodeLimitExceeded` under `std`, and, hidden, `inflate_capacity`, which reports whether an inflate stopped at the limit, the capacity its output reached and the largest buffer a growth copied from, for tests of the limit. `src/filter/mod.rs` makes `lzw_flate` visible in the crate for it.

The predictor's row overflow that 0.8.0 needed a patch for is fixed upstream in 0.10.0: `src/filter/predictor.rs` computes the row length with a checked multiply and refuses a row of zero. vigia's `pdf_predictor_row_frame` test stays as a guard on that fix.

## `0002-name-the-fork.patch`

The manifest only, with a change notice at its top: the package is named `vigia-hayro-syntax`, with a description that points at upstream, docs.rs and repository links for the fork, and `Cargo.toml.orig`, `PATCHES.md` and `patches/` left out of the package. The library is still named `hayro_syntax`.

## `0003-fork-notice.patch`

`README.md`, which crates.io shows as the fork's page: a notice at the top that this is a fork kept for vigia, not affiliated with or endorsed by hayro or its author, with a link to upstream and a line saying to use hayro-syntax instead. Upstream's badges are removed. Upstream's text follows unchanged.

## `0004-change-notices.patch`

A one-line comment at the top of every file `0001` changes, and of `src/limit.rs`, which it adds, saying the file was changed or added for this fork. It is kept apart from `0001`, so `0001` stays the change that would go upstream.

## Licence

Upstream is MIT OR Apache-2.0, and so is this fork. Upstream's copyright and both licence files are kept, and every file the fork changes carries a notice saying so (`0004`), as Apache-2.0 §4(b) asks.

## Left out

The registry's `.cargo-ok`, `.cargo_vcs_info.json` and `Cargo.lock` are not copied. Every other file is as published.

## Versions

`vigia-hayro-syntax`, `vigia-hayro-interpret` and `vigia-hayro` are 0.10.0 and `vigia-hayro-font` is 0.6.0, as upstream's are. Each requires the forks below it exactly, so a change to any one is published as a new patch version of every fork above it too. They are published by hand, in the order `vigia-hayro-syntax`, `vigia-hayro-font`, `vigia-hayro-interpret`, `vigia-hayro`, before the vigia release that requires them; the workspace excludes them, so a release publishes none of them. The fork READMEs link this file at the tag `vigia-hayro-0.10.0`, which is pushed when they are published.

## When it goes

When a hayro release carries the decode limit, the workspace takes that release, the four `vendor/hayro*` directories are deleted, and the published `vigia-hayro-syntax`, `vigia-hayro-font`, `vigia-hayro-interpret` and `vigia-hayro` versions are yanked.
