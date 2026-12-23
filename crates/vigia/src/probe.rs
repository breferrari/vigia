//! What the pane did and when, for a test that times it from inside: nothing
//! is called unless the test set a hook. `SPEC.md` §7.

use std::sync::OnceLock;

/// One thing the pane did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// The loop took one key, wheel step or other input event.
    Input,
    /// Every input taken so far is in the pane's state.
    Applied,
    /// This many bytes of text were handed to the writer.
    Handed(usize),
    /// A frame was drawn, its bytes handed over.
    Drawn,
    /// A frame was held back, for the terminal is behind.
    Held,
    /// This many bytes of text were written to the terminal.
    Wrote(usize),
}

static HOOK: OnceLock<fn(Mark)> = OnceLock::new();

/// Call `hook` for every mark from now on. The first hook stays.
pub fn set(hook: fn(Mark)) {
    let _ = HOOK.set(hook);
}

/// Tell the hook of `mark`, if there is one.
pub(crate) fn mark(mark: Mark) {
    if let Some(hook) = HOOK.get() {
        hook(mark);
    }
}
