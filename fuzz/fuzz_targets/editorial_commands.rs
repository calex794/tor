#![no_main]
use libfuzzer_sys::fuzz_target;
use tor_fuzz::editorial_commands::check_editorial_commands;

fuzz_target!(|data: &[u8]| {
    check_editorial_commands(data);
});
