#![no_main]
use libfuzzer_sys::fuzz_target;
use tor_fuzz::finance_allocation::check_finance_allocation;

fuzz_target!(|data: &[u8]| {
    check_finance_allocation(data);
});
