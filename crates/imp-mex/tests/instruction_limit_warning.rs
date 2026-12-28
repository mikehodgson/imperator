//! Isolate tracing callsite registration from other concurrently running VM tests.
#![allow(clippy::unwrap_used)]

use std::{
    io::{self, Write},
    sync::{Arc, Mutex},
};

use imp_mex::{Limits, Program, Vm, VmError};

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn instruction_limit_emits_a_warning() {
    let mut image = b"MEX Virtual Machine\x1a".to_vec();
    for value in [2_u32, 0, 1, 0, 8192, 2048, 0] {
        image.extend(value.to_le_bytes());
    }
    for op in [24, 25] {
        image.extend([op, 0, 0]);
        image.resize(image.len() + 19, 0);
    }
    image.extend(b"main");
    image.resize(image.len() + 28, 0);
    image.extend(0_u32.to_le_bytes());

    let program = Program::parse(&image).unwrap();
    let mut vm = Vm::new(&program).unwrap();
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        assert_eq!(
            vm.run(
                b"",
                &mut (),
                Limits {
                    instructions: 1,
                    ..Limits::default()
                }
            ),
            Err(VmError::InstructionLimit)
        );
    });
    let text = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    assert!(
        text.contains("WARN") && text.contains("MEX instruction limit exceeded"),
        "{text}"
    );
}
