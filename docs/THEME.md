# Theming vigia

Every colour the pane draws is a theme key. This file is the reference. It covers how a palette is chosen, what a theme file can say, what every key colours, and what each rung of the colour ladder does to it. `crates/vigia/tests/theme_docs.rs` holds it against the code. That test fails when a key exists that this file does not document, or the reverse.

## Choosing a palette

`VIGIA_THEME` names a built-in (`ansi`, `dark`, `light`, `system`) or points at a theme file by path. A built-in name wins over a file of the same name in the working directory. When the variable is unset, `~/.config/vigia/theme` is read if it exists (resolved from `HOME`, then `USERPROFILE`). Otherwise the terminal is asked for its background: a dark answer picks `dark` and a light one `light`. With no answer the palette is `ansi`.

`ansi` is the fallback because it is the only palette that is correct on a terminal whose background nothing detected. Its sixteen names resolve to your terminal's own scheme, so the pane matches the terminal beside it instead of fighting it. The cost is that `ansi` never draws row washes, at any depth, because a wash has to assume a background, and the contract of that palette is that it assumes none.

`system` is `ansi` with the washes back. At startup it asks the terminal for its background, its foreground and its sixteen palette entries, and it mixes each diff wash from the background toward the terminal's own green or red, far enough to be seen. The pane then matches the terminal beside it and still washes changed rows. A terminal that does not answer gets `ansi`, and so does Windows, where nothing is asked. `base = system` in a theme file starts from `ansi` too, because a file is read without the answer.

`VIGIA_COLOR` overrides the detected colour depth (`truecolor`, `256`, `ansi`, `none`), and `NO_COLOR` turns colour off entirely. Depth and palette are separate axes: the palette decides what can be drawn, and the depth decides how finely it can be expressed.

## The theme file

One `key = value` per line. `#` starts a comment, either alone on a line or after a value. A `base = <built-in>` line, which must come before any key, starts the palette from that built-in instead of from the default, so a file can say only what it changes.

A value is, in order: an optional foreground colour, an optional `on <colour>` background, and any number of modifiers. Each part is optional, but the value must say something.

```
added      = #3fb950
added_row  = on #0f2c1c
path_hover = underline
alert      = #f85149 on #2d1418 bold
```

A colour is `#rrggbb`, a 256-palette index `0` to `255`, one of the sixteen ANSI names (`black`, `red`, ..., `bright-white`), or `default` for the terminal's own colour. The modifiers are `bold`, `dim`, `italic`, `underline`, `reverse`.

**A value edits the key's current style rather than replacing it.** `added = bold` makes additions bold and keeps their colour. Only the parts the value names are overwritten. A key this version does not know is skipped, so a theme written for a newer version still opens. So is a colour, modifier or `base` palette it does not know: that key keeps the base's style, and an unknown `base` keeps the default palette. Your own key lines still apply on top of that default palette, so after moving to an older version, odd colours can come from lines written for the palette it lacks. A mistyped key or word is skipped the same way, without a message. A line with no `=`, an empty value, or a `base` after another key or a second time stops the shell with the line number.

## The keys

What follows groups the keys by surface. The docblocks in `crates/vigia/src/theme.rs` carry the full reasoning for each key. This table carries the role.

### Chrome

| key | colours |
|---|---|
| `chrome` | the header and footer lines |
| `chrome_dim` | secondary chrome text: key hints, the follow marker, readouts, and the chrome rows' background |
| `note` | a stand-in for content there is no diff for, binary and conflict, and the footer's word when it has news rather than a problem. Not your notes, which the seven below carry |
| `note_frame` | the note box's border and both its labels |
| `note_line` | the number of a diff line carrying a note, drawn bold |
| `note_open` | a note the agent has not read, on the bar and the status word |
| `note_seen` | a note the agent has read, and one it has resolved while that departs |
| `note_changed` | a note whose line was edited under it |
| `note_gone` | a note whose line has left the diff |
| `note_reply` | the agent's answer under a note: the arrow that opens it and the text after it |
| `alert` | something went wrong and the reader is meant to know |

The four state keys tell one note's state from another's at a glance, on the `▎` and the word together. Where there is no colour at all, the four collapse and the word tells them apart, as it did before these keys existed. `note_changed` alone also dims, so it survives that rung.

### The file list

| key | colours |
|---|---|
| `path` | a changed file's path, at the freshest recency |
| `path_live` | a path that changed inside the glance window but not in the last tick |
| `path_cold` | a path nothing has written since watching began |
| `path_hover` | a listed path the pointer rests on: the pointer's own colour, underlined |
| `path_current` | what the listed row the caret marks adds to its path, patched onto the style the row already took: `bold` by default, so `path_current = italic` makes it bold and italic, and a colour recolours it. A theme cannot remove the bold, since a value only adds modifiers |
| `pulse` | the `●` marking the file written last |
| `note_mark` | the `✎` marking a file whose note the agent has not answered |
| `note_mark_reply` | the `↳` marking one the agent has answered and nobody has resolved |
| `note_mark_resolved` | the `✓` marking one just resolved, for as long as its departure draws |
| `kind` | the letter naming what happened to a file |
| `staged` | the kind letter and run label of a staged change, in git's own green |

The three mark keys share a single reserved column and are told apart by their glyph before their colour, so the state survives a palette with no colour at all. They default to the inks the note surface itself uses. They are separate keys because a mark beside the pulse and a bar under a diff line are different roles on different backgrounds.

### The sparkline

| key | colours |
|---|---|
| `spark` | a sparkline bucket at the quietest of the three stops |
| `spark_warm` | a bucket at a third or more of the screen's busiest |
| `spark_hot` | a bucket at two thirds or more of it |
| `spark_track` | a bucket nothing was written in |

### The heat strip

| key | colours |
|---|---|
| `heat_track` | a slice nothing changed in |
| `heat_added` | a slice holding additions |
| `heat_added_warm` | the same, busier |
| `heat_added_hot` | the same, in the file's busiest band |
| `heat_removed` | a slice holding removals |
| `heat_removed_warm` | the same, busier |
| `heat_removed_hot` | the same, in the file's busiest band |
| `heat_mixed` | a slice holding both |
| `heat_mixed_warm` | the same, busier |
| `heat_mixed_hot` | the same, in the file's busiest band |
| `heat_note` | a slice holding an unresolved note, whatever else changed in it |

`heat_note` says a conversation is in this part of the file and not which state it is in, because a slice already carries magnitude, and a second meaning in the same cell is where a busy slice stops looking different from a noted one. The row's own mark carries the state.

### The scrollbar

| key | colours |
|---|---|
| `bar` | the thumb: where in the whole a region is looking |
| `bar_active` | the same mark while the reader is holding or keying it |
| `bar_hover` | the same mark while the pointer merely rests on it |
| `bar_track` | the unfilled part, drawn rather than left blank |

### The diff

| key | colours |
|---|---|
| `hunk` | a hunk's `@@` header |
| `gutter` | line numbers |
| `added` | an added line's sigil |
| `removed` | a removed line's sigil |
| `context` | an unchanged line shown for orientation |
| `added_row` | the wash behind an added line, drawn only at truecolour |
| `removed_row` | the same, behind a removed line |
| `added_word` | the hotter wash on the bytes of an added line that actually changed, when it pairs with a removal |
| `removed_word` | the same, inside a removed line |
| `added_gutter` | the line-number cells of an added line, one tone off the wash (the two-tone gutter) |
| `removed_gutter` | the same, on a removed line |
| `added_bar` | the sigil column's cell on an added line, the wash's stand-in below truecolour |
| `removed_bar` | the same, on a removed line |
| `picture_changed` | a picture's changed pixels, in its third panel. An RGB colour (`#rrggbb` or `on #rrggbb`, and the `on` one when both are set), kept at every depth because it colours pixels. Unset or named, it takes `removed_bar`'s colour at truecolour, and a fixed red otherwise |
| `selection` | the wash over rows a drag is crossing. It stands in for the diff wash for as long as the button is down, and on `ansi` it reverses the row instead of colouring it |

### Syntax

| key | colours |
|---|---|
| `keyword` | `fn`, `if`, `pub`, `mut` |
| `type_name` | a type's name |
| `function` | a function's name |
| `variable` | a binding, a parameter, a field |
| `constant` | a named constant, and a language literal |
| `string` | a string literal |
| `number` | a numeric literal |
| `comment` | a comment |

## How colour degrades

The depth ladder resolves every key on the way out of theme loading, so a palette never has to know the terminal:

- **truecolor**: everything as written.
- **256**: each RGB value quantised to the 6x6x6 cube or the grey ramp.
- **16 colours** (the default when nothing advertises more): backgrounds are dropped, so the row washes disappear and `added_bar` / `removed_bar` carry the row signal. Foregrounds map to the sixteen names.
- **`NO_COLOR` / `none`**: no colour at all. Glyphs and modifiers carry everything.

## What lands next

`SPEC.md` §11.2 B18 rules the 2026 vocabulary in, and each build adds its keys to this file as it lands: the diff washes and word emphasis with their gutter tones ([#321](https://github.com/breferrari/vigia/issues/321)), gradient stops for the glance ramps ([#322](https://github.com/breferrari/vigia/issues/322)), the segmented chrome and icon accents ([#323](https://github.com/breferrari/vigia/issues/323)), and the terminal-derived system palette ([#325](https://github.com/breferrari/vigia/issues/325)). A build that introduces a colour this file cannot name fails its own gate.
