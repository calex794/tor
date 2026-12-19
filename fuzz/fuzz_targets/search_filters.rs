#![no_main]
use libfuzzer_sys::fuzz_target;
use tor_fuzz::search_filters::check_search_filters;

fuzz_target!(|data: &[u8]| {
    check_search_filters(data);
});
