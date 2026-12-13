# Patches to hayro 0.10.0

Base: `hayro` 0.10.0 from crates.io, sha256 `6bedb47ffdb2c83fcd15defb207cec51560fdc3bb00a69b971d367bb0756a4c5`.

Upstream: `https://github.com/LaurenzV/hayro` at tag `hayro-v0.10.0`, in `hayro/`.

Suite: `none`.

This directory is that crate as published, with the patches in `patches/` applied in order, and nothing else. Its code is unchanged: it is forked only so that it depends on `vigia-hayro-interpret`, which leads to the decode limit in `vendor/hayro-syntax`, and so a `cargo install vigia` gets that limit. A crate that kept upstream's dependency would pull a second, unlimited `hayro-syntax` beside the fork.

## `0001-name-the-fork.patch`

The manifest only, with a change notice at its top: the package is named `vigia-hayro`, its dependency is `vigia-hayro-interpret` under its upstream name, with a path for this workspace that `cargo publish` drops, a description that points at upstream, docs.rs and repository links for the fork, and `Cargo.toml.orig`, `PATCHES.md` and `patches/` left out of the package.

## `0002-fork-notice.patch`

`README.md`, which crates.io shows as the fork's page: a notice at the top that this is a fork kept for vigia, not affiliated with or endorsed by hayro or its author, with a link to upstream and a line saying to use hayro instead. Upstream's badges are removed. Upstream's text follows unchanged.

## Licence

Upstream is MIT OR Apache-2.0, and so is this fork, whose code is unchanged; upstream's copyright and both licence files are kept.

## Left out

The registry's `.cargo-ok`, `.cargo_vcs_info.json` and `Cargo.lock` are not copied. Every other file is as published.

## Versions and when it goes

See `vendor/hayro-syntax/PATCHES.md`.
