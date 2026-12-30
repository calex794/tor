#![no_main]
use libfuzzer_sys::fuzz_target;
use tor_fuzz::reading_progress::check_reading_progress;

fuzz_target!(|data: &[u8]| {
    check_reading_progress(data);
});
