#[path = "../../crates/vigia/tests/support/fuzz.rs"]
mod targets;

pub use targets::run;

/// Lets a contained panic of a dependency go on, as the pane does.
pub fn arm() {
    let stop = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if !vigia_core::left_to_catch(info) || targets::ours(info) {
            stop(info);
        }
    }));
}
