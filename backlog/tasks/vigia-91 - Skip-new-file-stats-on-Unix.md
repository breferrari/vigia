---
id: VIGIA-91
title: Skip new-file stats on Unix
status: To Do
assignee: []
created_date: '2026-12-25T08:47:20Z'
updated_date: '2026-12-25T08:52:25Z'
field_updated_at:
  content: '2026-12-25T08:52:25.142Z'
labels: []
milestone: m-0
dependencies: []
ordinal: 20500
workflow_history:
  - at: '2026-12-25T08:47:22Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
On macOS and Linux a tick still takes one `stat` for every new file, to know whether its line count holds. VIGIA-9 removed that on Windows alone.

Status walk plus height walk with nothing changed since the last tick, release, p50, against a 16ms frame:

| New files | macOS, M1 Max | Linux runner |
|---|---|---|
| 2,000 | 8.5ms | 4.3ms |
| 10,000 | 38.4ms, 22.2 of it the `stat` calls | 25.4ms, 10.1 of it the `stat` calls |

macOS measured at a91aa76f and Linux at 096c1b55, both by 2026-12-23 (https://github.com/breferrari/vigia/issues/19, https://github.com/breferrari/vigia/issues/1094).

The Windows method reads each folder once and takes the length and the time of every file from the listing. `std` cannot carry it over: a Unix folder listing gives a name and a type, and `DirEntry::metadata` there is an `lstat` of its own. Checked 2026-12-25. Unverified: `getattrlistbulk` on macOS lists times too, and needs `unsafe` in the core or a crate that wraps it, which is a spec change. No Linux call that does the same was looked for.

At 10,000 files the walk alone is about 16ms on both, so removing the `stat` calls is not enough by itself.

Done when a tick over 10,000 unchanged new files fits the 16ms frame on macOS and Linux, or it is shown that it cannot.
<!-- SECTION:DESCRIPTION:END -->
