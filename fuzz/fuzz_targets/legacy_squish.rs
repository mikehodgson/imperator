#![no_main]

use imp_legacy::squish::{SquishHeader, read_index, read_squish};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = SquishHeader::parse(data);
    let _ = read_index(data);
    let _ = read_squish(data, data);
});
