---
id: VIGIA-22
title: Follow a mid-session theme flip once crossterm can deliver it
status: To Do
assignee: []
created_date: '2026-12-24T17:14:25Z'
labels:
  - enhancement
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/332
type: enhancement
ordinal: 22000
workflow_history:
  - at: '2026-12-24T17:14:27Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
The pane keeps its startup palette when the terminal flips between dark and light mid-session, and the upstream change this issue was waiting on does not fix that. crossterm-rs/crossterm#1106 merged on 2026-10-14, and it makes crossterm's unix parser treat an unrecognised `CSI ? … n` report (the mode 2031 colour-scheme notification, `CSI ? 997 ; 1 n`) as an error that resets the buffer. It still delivers no event for it. Checked 2026-10-19: crossterm 0.29.0 (2025-04-05) is still the latest release, and vigia locks it (`Cargo.lock:442-443`).

## What happens

- B18's adaptive theme ([#325](https://github.com/breferrari/vigia/issues/325)) shipped the startup half: OSC 11 is sent before the event reader exists (`crates/vigia/src/terminal.rs:276`, reply classified at `terminal.rs:303`), the detected dark or light palette is the default, and `ansi` is the silent fallback.
- The live half, following a theme flip mid-session (mode 2031 and its DSR 997 report, the mechanism yazi and OpenCode use), is not built. Nothing in `crates/vigia/src` subscribes to mode 2031 or reads a 997 report (no match for `2031` or `997`).
- crossterm 0.29.0's `parse_csi` returns `Ok(None)` for `CSI ? … n`, so the notification is never delivered (read 2026-09-30). The PR #1106 description says the same `Ok(None)` made the reader keep the buffer and drop all later input; after #1106 the report is an `Err` and is discarded. Neither version passes it through. crossterm has no `Event::Unknown` and no passthrough.
- A search of crossterm's tracker on 2026-10-19 found no issue or PR that adds a colour-scheme event. The nearest is crossterm-rs/crossterm#1037 (open), an OSC 10/11 query API, which is the startup half vigia already does itself.

## Why it matters

A pane left open across a day-night theme switch keeps the palette it started with until it is restarted. `VIGIA_THEME` (`crates/vigia/src/theme.rs:23`) remains the manual override.

## Ask

Decide what unblocks this now that the named upstream fix is not it. The options the original body named:

- crossterm grows a passthrough or a colour-scheme event. Nothing upstream is in flight for that (not verified beyond the search above).
- vigia owns the tty read loop itself, which is a much larger architectural question than a theme feature.

The 2026-09-30 ruling was to wait for upstream rather than patch crossterm or own the tty read. That ruling named #1106 as the fix it was waiting for, so it needs restating against what upstream actually merged.

## Done when

- The issue records what it is waiting for: a named upstream issue or PR that delivers the 997 report as an event, or a ruling to own the read, or a decision to close it.
- If built: with mode 2031 enabled, a `CSI ? 997 ; 1 n` / `CSI ? 997 ; 2 n` report mid-session switches the pane to the dark / light palette on the next frame, `VIGIA_THEME` still wins when set, and a test feeds both reports through the event path.

## Background

- The original body (filed during #325) described crossterm 0.29's unix parser (`src/event/sys/unix/parse.rs`, read in the registry cache during #325's plan) as returning an error for any unrecognised sequence and clearing its buffer. The 2026-09-30 check corrected that for this sequence: it returns `Ok(None)`. Either way the notification was destroyed before the application could observe it.
- Comment, 2026-09-30: "Checked 2026-09-30: still blocked. crossterm 0.29.0 is the latest release (2025-04-05). Its `parse_csi` returns `Ok(None)` for `CSI ? … n`, so the mode 2031 notification is never delivered. The upstream fix is crossterm-rs/crossterm#1106 (open). Ruled 2026-09-30, reader: wait for upstream rather than patch crossterm or own the tty read. Moved to the Shelf until a crossterm release carries it."
- crossterm-rs/crossterm#1106 ("fix(event): treat finished unknown CSI ? sequences as errors") fixes crossterm-rs/crossterm#1104 ("Unrecognised CSI ? … reports wedge the parser and swallow all later input"). It touches only `src/event/sys/unix/parse.rs`.
- `ROADMAP.md` still carries this in its Shelf table and deferral shelf ("Comes back when a crossterm release carries it"); the Shelf milestone was retired on 2026-10-19 and this issue is now in Phase 12.

**From the roadmap** (Phase 12 — correct at the edges): Follow a mid-session theme flip once crossterm can deliver it / A theme flip mid-session cannot reach the shell, and the blocker is crossterm's parser. **Moved to Phase 12, 2026-10-19**

**Comments on the issue**

*2026-09-29, breferrari:*

Checked 2026-09-30: still blocked. crossterm 0.29.0 is the latest release (2025-04-05). Its `parse_csi` returns `Ok(None)` for `CSI ? … n`, so the mode 2031 notification is never delivered. The upstream fix is crossterm-rs/crossterm#1106 (open). Ruled 2026-09-30, reader: wait for upstream rather than patch crossterm or own the tty read. Moved to the Shelf until a crossterm release carries it.
<!-- SECTION:DESCRIPTION:END -->
