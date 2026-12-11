#![no_main]
use libfuzzer_sys::fuzz_target;
use tor_fuzz::entitlement::check_direct_entitlement;

fuzz_target!(|data: &[u8]| {
    check_direct_entitlement(data);
});
