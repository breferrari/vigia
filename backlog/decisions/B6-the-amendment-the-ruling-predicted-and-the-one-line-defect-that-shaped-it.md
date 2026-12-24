---
id: decision-23
title: >-
  B6 — the amendment the ruling predicted, and the one-line defect that shaped
  it
date: '2026-12-24T20:33:25Z'
status: accepted
---
`SPEC.md` §11.2 B6 is the ruling and §11.1 is the behaviour. This entry says why the result is two files, not three more keys in one.

**B6 predicted this amendment and named the test it must pass.** Its closing line reads *"there is nowhere to put a setting that is neither of those… the next setting that is neither a preference about you nor a fact about the terminal in front of you will find it again."* A view default is not in that gap. It is B6's **first** kind, a preference about you, and B6 already rules that those live in a file. So the amendment **applies** the taxonomy and does not widen it. B7 is still the only candidate that has ever been in the gap.

That kept the change cheap. Widening B6 would have needed the argument B7 was refused for. Applying it needed only a place to look.

**A defect decided the shape, and the defect is one line of `theme::from_env`.** That function resolves `VIGIA_THEME` first, and a built-in name wins outright:

```rust
match Theme::named(named) {
    Some(built_in) => built_in,
    None => load(Path::new(named))?,
}
```

So `VIGIA_THEME=dark` **never opens the theme file**. If the view keys sat beside the colours, a reader naming a palette for one session would silently lose their view defaults, through a gesture unrelated to the settings it discards. That is a setting that does nothing, with no way to find out why.

The tidiness argument points the same way and is the weaker one: a file called `theme` holding `rail on` reads as a mistake. It is recorded second because it would not be enough on its own.

**The two files share everything that costs something**: one format, one discovery rule (`HOME` then `USERPROFILE`, each checked for emptiness before the next is tried), one error path, and one report-before-the-takeover order. They do not share a subject. So the amendment adds a place to look and three keys to look for. The `VIGIA_GLYPHS` amendment had the same shape: it added a detector, not a surface.

**`follow` is excluded because of I5.** *Correct with zero interaction* is a promise about the program. A file that could turn following off would make it a promise about one reader's configuration. Every combination of the three included keys is a legitimate pane. A pane that has stopped following is not.

**No variable joins them.** A variable exists to say *not this time*, which is the whole job of `VIGIA_THEME`. Here `m`, `r` and `s` already say it, one press each, named on the gestures sheet. A variable would be a second spelling of something the pane says better. B6's count of one variable is unchanged. Only its count of files moved.
