//! Every registered name must reach an implementation, even with missing arguments.
#![allow(clippy::unwrap_used)]

#[path = "support/mex_image.rs"]
mod image;

use max_mex::{HostCall, Intrinsics, VmError};
use max_paths::SysPath;
use max_session::mex::{
    files::FileIntrinsics,
    misc::{self, MiscIntrinsics, StaticData},
    registry::{self, Binding},
    scalars,
    terminal::{self, TerminalIntrinsics},
};
use std::{collections::BTreeSet, time::Duration};

struct Endpoint;
impl terminal::Terminal for Endpoint {
    fn request(
        &mut self,
        _: terminal::Request,
        _: Duration,
    ) -> Result<terminal::Response, VmError> {
        Ok(terminal::Response::Done)
    }
}
impl misc::Services for Endpoint {
    fn request(&mut self, _: misc::Request, _: Duration) -> Result<misc::Response, VmError> {
        Ok(misc::Response::Number(0))
    }
}

struct Host {
    terminal: TerminalIntrinsics<Endpoint>,
    files: FileIntrinsics,
    misc: MiscIntrinsics<Endpoint>,
}

impl Intrinsics for Host {
    fn invoke(&mut self, name: &str, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
        let recognized = match registry::binding(name) {
            Some(Binding::Terminal) => self.terminal.dispatch(name, call)?,
            Some(Binding::Scalar) => scalars::invoke(name, call)?,
            Some(Binding::File) => self.files.dispatch(name, call)?,
            Some(Binding::Misc | Binding::Stub) => self.misc.dispatch(name, call)?,
            Some(Binding::Service) | None => false,
        };
        if recognized {
            Ok(())
        } else {
            Err(VmError::Import(name.into()))
        }
    }
}

#[test]
fn legacy_names_reach_dispatch_and_unknown_names_fail() {
    let root = tempfile::tempdir().unwrap();
    let mut host = Host {
        terminal: TerminalIntrinsics::new(Endpoint),
        files: FileIntrinsics::new(SysPath::new(root.path()).unwrap()),
        misc: MiscIntrinsics::new(Endpoint, StaticData::default()),
    };
    let mut names = BTreeSet::new();
    for (name, binding) in registry::legacy() {
        assert!(names.insert(name), "duplicate registered name {name}");
        if binding == Binding::Service {
            continue;
        } // Seeded service coverage is in mex_services.
        let result = image::try_invoke(name, &[], &mut host, |_| {});
        assert!(
            !matches!(result, Err(VmError::Import(_))),
            "{name} was not dispatched"
        );
    }
    assert!(matches!(
        image::try_invoke("unregistered_intrinsic", &[], &mut host, |_| {}),
        Err(VmError::Import(_))
    ));
}
