#![no_main]
use libfuzzer_sys::fuzz_target;
use tor_fuzz::account_validation::check_account_validation;

fuzz_target!(|data: &[u8]| {
    check_account_validation(data);
});
