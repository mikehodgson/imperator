#![no_main]

use imp_legacy::callers::{Bbstat, CallRecord, read_callers, read_last_user};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = CallRecord::parse(data);
    let _ = Bbstat::parse(data);
    let _ = read_callers(data);
    let _ = read_last_user(data);
});
