#![no_main]
use libfuzzer_sys::fuzz_target;
use tor_fuzz::media_decode::check_media_decode;

fuzz_target!(|data: &[u8]| {
    check_media_decode(data);
});
