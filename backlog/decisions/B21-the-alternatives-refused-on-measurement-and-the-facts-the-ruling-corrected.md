---
id: decision-25
title: >-
  B21 — the alternatives refused on measurement, and the facts the ruling
  corrected
date: '2026-12-24T20:33:30Z'
status: accepted
---
`SPEC.md` §11.2 B21 is the ruling. This is the trail, read and measured on 2026-09-05.

**`rmcp` 3.2.0 costs 28 crates, not a dozen.** `cargo tree` on `default-features = false, features = ["server", "transport-io"]` resolves 49 crates, and 28 of them are absent from this lock file. `tokio`, `futures` and `schemars` are among them, and a `syn` 3 sits beside the `syn` 2 already here. That feature set is pure Rust, with no `aws-lc-rs` and no `ring`. A hand-rolled server over `serde_json` adds nothing the lock file does not already hold. The switch reopens when elicitation or channels come to matter.

**`ratatui-textarea` 0.9.2 costs one crate in the lock file and six in the binary.** The same command on the `crossterm` feature alone resolves `ratatui-core`, `ratatui-crossterm`, `ratatui-widgets`, `unicode-segmentation` and `unicode-width`, and all of them are already in the lock. **Corrected 2026-09-06 when the build landed ([#419](https://github.com/breferrari/vigia/issues/419))**: `cargo tree -p vigia` over the build graph gained six crates on Windows and seven on musl, including `time` and its tree. The crate declares `ratatui-widgets` with that crate's defaults, and `calendar` is one of them. The lock file lists optional dependencies whether or not anything enables them, and the count above read the lock file. §6 carries the number that ships. The `tui-widgets` workspace was read and none of it was taken. `tui-scrollview` renders the whole content into a buffer of its full size on every frame, and I4 forbids that. `tui-popup` floats, and the ask is inline. `tui-prompts` is one line.

**Channels and `claude -p --resume` are not taken.** A channel server needs `--channels` on every session, and while the preview lasts it shows a full-screen warning for a server outside Anthropic's list. So the server is built one capability away from being a channel. `claude -p --resume <id>` interleaves two writers in one transcript and costs a `claude` process per note.

**Three facts in the issue were corrected against the documentation.** Messaging is on from v2.1.224 on macOS and Linux and from v2.1.234 on native Windows, not 234 and 243. Delivery into an idle interactive session is documented, so only the payload after the auth line is left for #420's probe. Own-child verification uses process evidence on Linux, process evidence or the token on macOS, and the token alone on Windows. The pane is not a child, so it passes that check only through the token.

**`.git` was refused as the store's home, on the writes gate and on the linked-worktree split.** A linked worktree's git dir is not its common dir, so one store per worktree under `.git` would be two places. The writes gate promises the tree is *left byte for byte as it was found*, and that promise outweighs the convenience.
