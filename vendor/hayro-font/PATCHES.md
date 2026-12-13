# Patches to hayro-font 0.6.0

Base: `hayro-font` 0.6.0 from crates.io, sha256 `7280853684e279fa21a972f6d7da39df7a4833a055c27fa5af95412b721a6c08`.

Upstream: `https://github.com/LaurenzV/hayro` at tag `hayro-font-v0.6.0`, in `hayro-font/`.

Suite: `none`.

This directory is that crate as published, with the patches in `patches/` applied in order, and nothing else. Its code is unchanged: it is forked only so that it depends on `vigia-hayro-syntax`. `hayro-interpret` 0.10.0 takes its font types from `hayro-font`, which depends on upstream `hayro-syntax`, so without this fork vigia's build holds two `hayro_syntax` crates and `vigia-hayro-interpret` does not compile.

## `0001-name-the-fork.patch`

The manifest only, with a change notice at its top: the package is named `vigia-hayro-font`, its dependency is `vigia-hayro-syntax` under its upstream name, with a path for this workspace that `cargo publish` drops, a description that points at upstream, docs.rs and repository links for the fork, and `Cargo.toml.orig`, `PATCHES.md` and `patches/` left out of the package.

## `0002-fork-notice.patch`

`README.md`, which crates.io shows as the fork's page: a notice at the top that this is a fork kept for vigia, not affiliated with or endorsed by hayro or its author, with a link to upstream and a line saying to use hayro-font instead. Upstream's badges are removed. Upstream's text follows unchanged.

## Licence

Upstream is MIT OR Apache-2.0, and so is this fork, whose code is unchanged; upstream's copyright and both licence files are kept.

## Left out

The registry's `.cargo-ok`, `.cargo_vcs_info.json` and `Cargo.lock` are not copied. Every other file is as published.

## Versions and when it goes

See `vendor/hayro-syntax/PATCHES.md`.
