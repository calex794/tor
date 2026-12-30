#![no_main]
use libfuzzer_sys::fuzz_target;
use tor_fuzz::recommendation_feedback::check_recommendation_feedback;

fuzz_target!(|data: &[u8]| {
    check_recommendation_feedback(data);
});
