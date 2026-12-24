---
id: VIGIA-65
title: Remove what is deprecated at the next major version
status: To Do
assignee: []
created_date: '2026-12-24T17:16:17Z'
labels: []
milestone: m-2
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/913
type: task
ordinal: 65000
workflow_history:
  - at: '2026-12-24T17:16:19Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Things to remove at the next major version, kept until then so a minor or patch release changes no public shape:

- `vigia::ConfigError::UnknownKey`, `UnknownValue` and `UnknownChoice`. Nothing returns them since the config parser skips an unknown key or value (#911, #912). They are marked deprecated.

Add a line here for each item deprecated for the same reason.

**From the roadmap** (Phase 13 — testable by construction): Remove what is deprecated at the next major version

**Comments on the issue**

*2026-12-14, breferrari:*

Also `vigia::ThemeError::UnknownKey`, `UnknownColour`, `UnknownModifier` and `UnknownBase`: the theme parser skips an unknown key, word or palette since the change for #911 reached the theme file.
<!-- SECTION:DESCRIPTION:END -->
