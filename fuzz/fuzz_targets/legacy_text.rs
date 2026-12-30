#![no_main]

use imp_legacy::text::{control_kludges, cp437, split_kludges};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = cp437(data);
    let _ = control_kludges(data);
    let _ = split_kludges(data);
});
