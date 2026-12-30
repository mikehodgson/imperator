#![no_main]

use imp_legacy::mecca::Decoder;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    for item in Decoder::new(data) {
        let _ = item;
    }
});
