#![no_main]
use libfuzzer_sys::fuzz_target;
use tor_fuzz::finance_commands::check_finance_commands;

fuzz_target!(|data: &[u8]| {
    check_finance_commands(data);
});
