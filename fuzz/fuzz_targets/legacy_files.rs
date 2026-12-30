#![no_main]

use imp_legacy::files::{parse_files_bbs, read_dmp_string, read_file_index, read_files_dat};
use imp_legacy::lastread::{read_sdm_lastread, read_squish_lastread};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = parse_files_bbs(data);
    let _ = read_dmp_string(data, 1);
    let _ = read_files_dat(data, data);
    let _ = read_file_index(data);
    let _ = read_sdm_lastread(data);
    let _ = read_squish_lastread(data);
});
