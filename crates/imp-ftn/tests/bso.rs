//! BSO queue and busy-flag interoperability tests.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::Path;

use imp_core::ftn_address::FtnAddress;
use imp_ftn::bso::{AfterSend, Destination, Error, Flavour, FlowEntry, parse_flow};
use imp_paths::SysPath;

#[test]
fn bso_paths_follow_zone_point_and_flavour_rules() {
    let temp = tempfile::tempdir().unwrap();
    let paths = SysPath::new(temp.path()).unwrap();
    let node = FtnAddress::parse("2:244/1120").unwrap();
    let point = FtnAddress::parse("10:244/1120.4").unwrap();
    let normal = Destination::new(&paths, r"mail\outbound\", 2, &node).unwrap();
    let remote = Destination::new(&paths, r"mail\outbound\", 2, &point).unwrap();
    assert!(
        normal
            .packet(Flavour::Normal)
            .unwrap()
            .ends_with(Path::new("mail").join("outbound").join("00f40460.out"))
    );
    for (flavour, packet, flow) in [
        (Flavour::Crash, "00000004.cut", "00000004.clo"),
        (Flavour::Hold, "00000004.hut", "00000004.hlo"),
        (Flavour::Direct, "00000004.dut", "00000004.dlo"),
        (Flavour::Immediate, "00000004.iut", "00000004.ilo"),
    ] {
        let point_dir = Path::new("mail").join("outbound.00a").join("00f40460.pnt");
        assert!(
            remote
                .packet(flavour)
                .unwrap()
                .ends_with(point_dir.join(packet))
        );
        assert!(
            remote
                .flow(flavour)
                .unwrap()
                .ends_with(point_dir.join(flow))
        );
    }
}

#[test]
fn busy_flags_exclude_competing_writers_and_preserve_foreign_locks() {
    let temp = tempfile::tempdir().unwrap();
    let paths = SysPath::new(temp.path()).unwrap();
    let point = FtnAddress::parse("2:244/1120.4").unwrap();
    let dest = Destination::new(&paths, "outbound", 2, &point).unwrap();
    let flow = dest.flow(Flavour::Normal).unwrap();
    let flag = flow.with_extension("bsy");
    let busy = dest.lock().unwrap();
    assert!(matches!(dest.lock(), Err(Error::Busy(_))));
    fs::write(&flow, "~inactive\r\n#mail/old.mo0").unwrap();
    busy.append_flow(
        Flavour::Normal,
        &FlowEntry {
            path: "mail/next item.tic".into(),
            after_send: AfterSend::Delete,
        },
    )
    .unwrap();
    busy.release().unwrap();
    assert!(!flag.exists());
    assert_eq!(
        parse_flow(&fs::read_to_string(flow).unwrap()).unwrap(),
        [
            FlowEntry {
                path: "mail/old.mo0".into(),
                after_send: AfterSend::Truncate
            },
            FlowEntry {
                path: "mail/next item.tic".into(),
                after_send: AfterSend::Delete
            },
        ]
    );
    drop(dest.lock().unwrap());
    let foreign = flag.with_extension("BSY");
    fs::write(&foreign, b"mailer").unwrap();
    assert!(matches!(dest.lock(), Err(Error::Busy(_))));
    assert_eq!(fs::read(foreign).unwrap(), b"mailer");
}
