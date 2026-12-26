#![no_main]
use libfuzzer_sys::fuzz_target;
use tor_fuzz::mail_feedback::check_mail_feedback;

fuzz_target!(|data: &[u8]| {
    check_mail_feedback(data);
});
