//! Imperator calls travel through the same terminal downsampling and output mask.
#![allow(clippy::unwrap_used)]

#[path = "support/mex_image.rs"]
mod image;

use image::{Arg::*, invoke, try_invoke};
use imp_mex::{HostCall, Intrinsics, Limits, Program, Vm, VmError};
use imp_session::mex::{
    extensions,
    terminal::{Request, Response, Terminal, TerminalIntrinsics},
};
use imp_term::{
    Capabilities, ColourDepth, OutputCharset, TerminalEncoder, VideoMode, avatar::AvatarTranslator,
};
use std::time::Duration;

struct Endpoint {
    translator: AvatarTranslator,
    output: Vec<u8>,
}
impl Terminal for Endpoint {
    fn request(&mut self, request: Request, _: Duration) -> Result<Response, VmError> {
        match request {
            Request::Output(bytes) => {
                self.output.extend(self.translator.translate(&bytes));
                Ok(Response::Done)
            }
            _ => Err(VmError::Arguments),
        }
    }
}

struct Host {
    terminal: TerminalIntrinsics<Endpoint>,
    caps: Capabilities,
}
impl Intrinsics for Host {
    fn invoke(&mut self, name: &str, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
        if extensions::invoke(name, call, &self.caps, &mut self.terminal)?
            || self.terminal.dispatch(name, call)?
        {
            Ok(())
        } else {
            Err(VmError::Import(name.into()))
        }
    }
}

fn host(ansi: bool, depth: ColourDepth) -> Host {
    let mode = if ansi {
        VideoMode::Ansi
    } else {
        VideoMode::Tty
    };
    Host {
        terminal: TerminalIntrinsics::new(Endpoint {
            translator: AvatarTranslator::new(
                TerminalEncoder::new(mode, OutputCharset::Cp437).with_colour(depth, false),
            ),
            output: Vec::new(),
        }),
        caps: Capabilities {
            ansi,
            colour_depth: depth,
            ..Capabilities::default()
        },
    }
}

#[test]
fn vm_colour_script_outputs_exact_depth_specific_sequences() {
    for (ansi, depth, bits, expected) in [
        (false, ColourDepth::Classic16, 0, "X"),
        (true, ColourDepth::Classic16, 4, "\x1b[31;40;25mX"),
        (
            true,
            ColourDepth::Indexed256,
            8,
            "\x1b[38;5;196;48;5;16;25mX",
        ),
        (
            true,
            ColourDepth::TrueColor,
            24,
            "\x1b[38;2;255;0;0;48;2;0;0;0;25mX",
        ),
    ] {
        let mut host = host(ansi, depth);
        assert_eq!(invoke("v4_colour_depth", &[], &mut host, |_| {}), bits);
        invoke(
            "v4_colour_rgb",
            &[Dword(0x00ff_0000), Dword(0)],
            &mut host,
            |_| {},
        );
        invoke("__printSTRING", &[Text(b"X")], &mut host, |_| {});
        assert_eq!(
            host.terminal.terminal.output,
            expected.as_bytes(),
            "{depth:?}, ansi={ansi}"
        );
    }
}

#[test]
fn capabilities_masks_invalid_components_and_output_suppression() {
    let mut host = host(true, ColourDepth::TrueColor);
    host.caps.rip = Some("015410".into());
    host.caps.utf8 = Some(true);
    host.caps.hyperlinks = true;
    invoke("v4_term_capabilities", &[], &mut host, |vm| {
        let bytes = vm.global("test").unwrap();
        assert_eq!(
            u32::from_le_bytes(bytes[900..904].try_into().unwrap()),
            0b0010_0111
        );
    });
    for args in [vec![Word(256), Word(0)], vec![Word(0), Word(256)]] {
        assert!(matches!(
            try_invoke("v4_colour_indexed", &args, &mut host, |_| {}),
            Err(VmError::Host(_))
        ));
    }
    assert!(matches!(
        try_invoke(
            "v4_colour_rgb",
            &[Dword(0x0100_0000), Dword(0)],
            &mut host,
            |_| {}
        ),
        Err(VmError::Host(_))
    ));
    invoke("set_output", &[Word(2)], &mut host, |_| {});
    invoke(
        "v4_colour_indexed",
        &[Word(200), Word(0)],
        &mut host,
        |_| {},
    );
    invoke("v4_colour_reset", &[], &mut host, |_| {});
    assert_eq!(host.terminal.terminal.output, [] as [u8; 0]);
}

#[test]
#[ignore = "requires a locally compiled original v4colour.mex; see docs/mex-extensions.md"]
fn original_compiler_colour_script_runs_at_every_depth() {
    let path = std::env::var_os("IMP_MEX_COLOUR_VM").unwrap();
    let program = Program::parse(&std::fs::read(path).unwrap()).unwrap();
    for (ansi, depth, bits, expected) in [
        (false, ColourDepth::Classic16, 0, "X"),
        (true, ColourDepth::Classic16, 4, "\x1b[31;40;25mX"),
        (
            true,
            ColourDepth::Indexed256,
            8,
            "\x1b[38;5;196;48;5;16;25mX",
        ),
        (
            true,
            ColourDepth::TrueColor,
            24,
            "\x1b[38;2;255;0;0;48;2;0;0;0;25mX",
        ),
    ] {
        let mut host = host(ansi, depth);
        assert_eq!(
            Vm::new(&program)
                .unwrap()
                .run(b"", &mut host, Limits::default())
                .unwrap(),
            bits
        );
        assert_eq!(host.terminal.terminal.output, expected.as_bytes());
    }
}
