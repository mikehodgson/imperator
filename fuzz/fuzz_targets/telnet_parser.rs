#![no_main]

use imp_net::telnet::TelnetCodec;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    for binary in [false, true] {
        let mut codec = TelnetCodec::new();
        let _ = codec.start();
        let (mut decoded, mut replies, mut events) = (Vec::new(), Vec::new(), Vec::new());
        codec.decode(data, binary, &mut decoded, &mut replies, &mut events);
    }
});
