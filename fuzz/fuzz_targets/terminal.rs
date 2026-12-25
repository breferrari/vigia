#![no_main]

libfuzzer_sys::fuzz_target!(init: vigia_fuzz::arm(), |bytes: &[u8]| {
    vigia_fuzz::run("terminal", bytes);
});
