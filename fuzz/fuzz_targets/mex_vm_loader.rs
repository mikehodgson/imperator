#![no_main]

use imp_mex::Program;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = Program::parse(data);
});
