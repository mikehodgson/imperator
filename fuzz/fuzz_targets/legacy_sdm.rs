#![no_main]

use imp_legacy::sdm::{SDM_HEADER_LEN, SdmHeader, SdmMessage, is_high_water_marker};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = SdmHeader::parse(data);
    let _ = SdmMessage::parse(1, data);
    let _ = is_high_water_marker(data);
    if let Some(body) = data.get(SDM_HEADER_LEN..) {
        let _ = imp_legacy::text::split_kludges(body);
    }
});
