# Patches to hayro-interpret 0.10.0

Base: `hayro-interpret` 0.10.0 from crates.io, sha256 `dfbe7770c59913e595be4ac3b3b05b1330d3dd9a36506f79aa38f6d42bf87d5b`.

Upstream: `https://github.com/LaurenzV/hayro` at tag `hayro-interpret-v0.10.0`, in `hayro-interpret/`.

Suite: `none`.

This directory is that crate as published, with the patches in `patches/` applied in order, and nothing else. Its code is unchanged: it is forked only so that it depends on `vigia-hayro-font` and `vigia-hayro-syntax`, and so a `cargo install vigia` gets the decode limit in `vendor/hayro-syntax`. A crate that kept upstream's dependencies would pull a second, unlimited `hayro-syntax` beside the fork, and would not build, since its types and `hayro-font`'s would come from different copies.

## `0001-name-the-fork.patch`

The manifest only, with a change notice at its top: the package is named `vigia-hayro-interpret`, its dependencies are `vigia-hayro-font` and `vigia-hayro-syntax` under their upstream names, with a path for this workspace that `cargo publish` drops, a description that points at upstream, docs.rs and repository links for the fork, and `Cargo.toml.orig`, `PATCHES.md` and `patches/` left out of the package.

## `0002-fork-notice.patch`

`README.md`, which crates.io shows as the fork's page: a notice at the top that this is a fork kept for vigia, not affiliated with or endorsed by hayro or its author, with a link to upstream and a line saying to use hayro-interpret instead. Upstream's badges are removed. Upstream's text follows unchanged.

## Licence

Upstream is MIT OR Apache-2.0, and so is this fork, whose code is unchanged; upstream's copyright and both licence files are kept.

## Left out

The registry's `.cargo-ok`, `.cargo_vcs_info.json` and `Cargo.lock` are not copied. Every other file is as published.

## Versions and when it goes

See `vendor/hayro-syntax/PATCHES.md`.
