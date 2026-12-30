#![no_main]

use imp_legacy::users::{User, check_user_index, read_user_file, read_user_index};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let users = read_user_file(data);
    let index = read_user_index(data);
    let _ = User::parse(data);
    let _ = check_user_index(data, &index);
    let _ = users;
});
