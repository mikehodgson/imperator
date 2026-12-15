use std::{
    collections::{BTreeMap, HashMap},
    time::{Duration, Instant},
};

use super::{Field, Form, Location, Op, Program, Quad, Value, Vm, VmError, address, direct, width};

const CONTROL_BYTES: usize = 8;

/// Budgets for a single VM run. The entry frame counts toward the depth.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Maximum quads executed, including calls and returns.
    pub instructions: u64,
    /// Maximum elapsed time, including time spent in the host.
    pub wall_time: Duration,
    /// Maximum active script frames.
    pub call_depth: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            instructions: 1_000_000,
            wall_time: Duration::from_secs(5),
            call_depth: 128,
        }
    }
}

/// Explicit host dispatch for names not defined by the script.
pub trait Intrinsics {
    /// Invokes a named intrinsic. Return [`VmError::Import`] for unknown names.
    ///
    /// # Errors
    ///
    /// Returns a typed error on host failure or invalid arguments.
    fn invoke(&mut self, name: &str, call: &mut HostCall<'_, '_>) -> Result<(), VmError>;
}

impl Intrinsics for () {
    fn invoke(&mut self, name: &str, _: &mut HostCall<'_, '_>) -> Result<(), VmError> {
        Err(VmError::Import(name.to_owned()))
    }
}

/// A checked pass-by-reference target in the current VM.
#[derive(Clone, Copy, Debug)]
pub struct Reference(Field);

/// One argument in callee order.
#[derive(Debug)]
pub enum Argument<'a> {
    /// An 8-bit value, preserving its raw bits.
    Byte(u8),
    /// A 16-bit value, preserving its raw bits.
    Word(u16),
    /// A 32-bit value, preserving its raw bits.
    Dword(u32),
    /// The byte payload of a string passed by value.
    String(&'a [u8]),
    /// An address passed by reference.
    Reference(Reference),
}

/// Access to packed arguments and return registers during a host call.
pub struct HostCall<'vm, 'program> {
    vm: &'vm mut Vm<'program>,
    cursor: usize,
    deadline: Option<Instant>,
}

impl HostCall<'_, '_> {
    /// Gets a reference to a named global of exactly `size` bytes, if declared.
    ///
    /// # Errors
    ///
    /// Returns [`VmError::Global`] for an incorrectly sized global, or an
    /// address error if its address is not representable.
    pub fn global_reference(&self, name: &str, size: usize) -> Result<Option<Reference>, VmError> {
        let Some(&(start, end)) = self.vm.globals.get(name) else {
            return Ok(None);
        };
        if end - start != size {
            return Err(VmError::Global(name.to_owned()));
        }
        let offset = u32::try_from(start).map_err(|_| VmError::Address)?;
        Ok(Some(Reference(address(0, 0, offset))))
    }

    /// Reads and consumes the next argument, nearest to the callee first.
    ///
    /// # Errors
    ///
    /// Returns an error if no further argument is available or it is invalid.
    pub fn argument(&mut self) -> Result<Argument<'_>, VmError> {
        let form = *self
            .vm
            .calls
            .args
            .get(&self.cursor)
            .ok_or(VmError::Arguments)?;
        let size = width(form)?;
        let end = self.cursor + size;
        let raw = self.vm.data.get(self.cursor..end).ok_or(VmError::Stack)?;
        let value = Value::from_bytes(raw);
        self.cursor = end;
        Ok(match form {
            Form::Byte => Argument::Byte(value.field.0[0]),
            Form::Word => Argument::Word(u16::from_le_bytes([value.field.0[0], value.field.0[1]])),
            Form::Dword => Argument::Dword(value.number()?),
            Form::String => Argument::String(self.vm.string_bytes(value.field)?),
            Form::Address => Argument::Reference(Reference(value.field)),
            _ => return Err(VmError::Arguments),
        })
    }

    /// Reads a referenced byte range, including fields within a packed record.
    ///
    /// # Errors
    ///
    /// Returns an error if the byte range is not readable.
    pub fn read(&self, reference: Reference, offset: u32, len: usize) -> Result<&[u8], VmError> {
        let field = ref_offset(reference, offset)?;
        match self.vm.location(field, len)? {
            Location::Data(range) => Ok(&self.vm.data[range]),
            Location::Heap((base, range)) => Ok(&self.vm.heap.payload(base)[range]),
            Location::Register(_) => Err(VmError::Address),
        }
    }

    /// Writes bytes to a referenced packed field.
    ///
    /// # Errors
    ///
    /// Returns an error if the field is not writable.
    pub fn write(
        &mut self,
        reference: Reference,
        offset: u32,
        bytes: &[u8],
    ) -> Result<(), VmError> {
        let field = ref_offset(reference, offset)?;
        self.vm.write_bytes(field, bytes)
    }

    /// Reads a referenced string field.
    ///
    /// # Errors
    ///
    /// Returns an error if the field or its descriptor is invalid.
    pub fn read_string(&self, reference: Reference, offset: u32) -> Result<&[u8], VmError> {
        self.vm
            .string_bytes(self.vm.read(ref_offset(reference, offset)?, 6)?.field)
    }

    /// Replaces a referenced string field, respecting heap ownership.
    ///
    /// # Errors
    ///
    /// Returns an error if the destination or allocation is invalid.
    pub fn write_string(
        &mut self,
        reference: Reference,
        offset: u32,
        bytes: &[u8],
    ) -> Result<(), VmError> {
        self.vm.set_string(ref_offset(reference, offset)?, bytes)
    }

    /// Sets the byte return register.
    pub fn return_byte(&mut self, value: u8) {
        self.vm.registers[0][0] = value;
    }

    /// Sets the word return register.
    pub fn return_word(&mut self, value: u16) {
        self.vm.registers[super::REGISTERS][..2].copy_from_slice(&value.to_le_bytes());
    }

    /// Sets the dword return register.
    pub fn return_dword(&mut self, value: u32) {
        self.vm.registers[2 * super::REGISTERS][..4].copy_from_slice(&value.to_le_bytes());
    }

    /// Sets the string return register.
    ///
    /// # Errors
    ///
    /// Returns an error if the string allocation fails.
    pub fn return_string(&mut self, bytes: &[u8]) -> Result<(), VmError> {
        self.vm.set_string(address(2, 0, 6000), bytes)
    }

    /// Time remaining for cooperative host code, or `None` for an unbounded step.
    #[must_use]
    pub fn remaining_time(&self) -> Option<Duration> {
        self.deadline
            .map(|deadline| deadline.saturating_duration_since(Instant::now()))
    }
}

fn ref_offset(reference: Reference, offset: u32) -> Result<Field, VmError> {
    let base = reference.0;
    if base.0[..2] != [0, 0] {
        return Err(VmError::Address);
    }
    Ok(address(
        0,
        0,
        base.offset().checked_add(offset).ok_or(VmError::Address)?,
    ))
}

#[derive(Clone, Copy)]
enum Target<'a> {
    Local(usize),
    Host(&'a str),
}

struct Frame {
    return_ip: Option<usize>,
    saved_bp: usize,
    args: usize,
    base: Option<usize>,
}

pub(super) struct Calls<'a> {
    entry: Option<usize>,
    sites: HashMap<usize, Target<'a>>,
    frames: Vec<Frame>,
    pub(super) args: BTreeMap<usize, Form>,
    started: bool,
}

impl<'a> Calls<'a> {
    pub(super) fn link(program: &'a Program) -> Result<Self, VmError> {
        let mut functions = HashMap::new();
        for definition in &program.functions {
            if functions
                .insert(definition.name.as_str(), definition.entry)
                .is_some()
            {
                return Err(VmError::DuplicateFunction(definition.name.clone()));
            }
        }
        let mut sites = HashMap::new();
        for group in &program.imports {
            let target = functions
                .get(group.name.as_str())
                .copied()
                .map_or(Target::Host(&group.name), Target::Local);
            sites.extend(group.sites.iter().map(|&ip| (ip, target)));
        }
        Ok(Self {
            entry: functions.get("main").copied(),
            sites,
            frames: Vec::new(),
            args: BTreeMap::new(),
            started: false,
        })
    }

    pub(super) fn stack_ceiling(&self, end: usize) -> usize {
        self.frames
            .last()
            .map_or(end, |frame| frame.base.unwrap_or(frame.args))
    }

    pub(super) fn clear_args(&mut self, start: usize, end: usize) {
        while let Some((&slot, _)) = self.args.range(start..end).next() {
            self.args.remove(&slot);
        }
    }
}

impl Vm<'_> {
    /// Executes `main` once, using the supplied invocation bytes and host.
    ///
    /// # Errors
    ///
    /// Returns an error on invalid bytecode, failed host calls, or exhausted budgets.
    pub fn run(
        &mut self,
        argv: &[u8],
        host: &mut impl Intrinsics,
        limits: Limits,
    ) -> Result<i16, VmError> {
        let result = self.run_main(argv, host, limits);
        if let Err(error) = &result {
            tracing::warn!(quad = self.ip.saturating_sub(1), %error, "MEX execution stopped");
        }
        result
    }

    fn run_main(
        &mut self,
        argv: &[u8],
        host: &mut impl Intrinsics,
        limits: Limits,
    ) -> Result<i16, VmError> {
        if self.calls.started || self.sp != self.data.len() || self.ip != 0 {
            return Err(VmError::AlreadyRun);
        }
        self.calls.started = true;
        let deadline = Instant::now()
            .checked_add(limits.wall_time)
            .ok_or(VmError::TimeLimit)?;
        let entry = self.calls.entry.ok_or(VmError::NoMain)?;
        self.push(Value {
            field: Field([0; 6]),
            size: 6,
        })?;
        self.set_string(
            address(0, 0, u32::try_from(self.sp).map_err(|_| VmError::Stack)?),
            argv,
        )?;
        self.calls.args.insert(self.sp, Form::String);
        self.begin_frame(entry, None, limits.call_depth)?;
        for _ in 0..limits.instructions {
            check_time(Some(deadline))?;
            self.execute(host, Some(deadline), limits.call_depth)?;
            if self.calls.frames.is_empty() {
                check_time(Some(deadline))?;
                let raw = self.registers[super::REGISTERS];
                return Ok(i16::from_le_bytes([raw[0], raw[1]]));
            }
        }
        Err(VmError::InstructionLimit)
    }

    fn begin_frame(
        &mut self,
        entry: usize,
        return_ip: Option<usize>,
        depth: usize,
    ) -> Result<(), VmError> {
        if self.calls.frames.len() >= depth {
            return Err(VmError::RecursionLimit);
        }
        if !self
            .code
            .get(entry)
            .is_some_and(|quad| quad.op == Op::Enter)
        {
            return Err(VmError::Code(entry));
        }
        self.calls.frames.push(Frame {
            return_ip,
            saved_bp: self.bp,
            args: self.sp,
            base: None,
        });
        self.ip = entry;
        Ok(())
    }

    pub(super) fn enter(&mut self, locals: usize) -> Result<(), VmError> {
        let frame = self.calls.frames.last_mut().ok_or(VmError::Frame)?;
        if frame.base.is_some() || self.sp != frame.args {
            return Err(VmError::Frame);
        }
        let bp = self.sp.checked_sub(CONTROL_BYTES).ok_or(VmError::Stack)?;
        let base = bp
            .checked_sub(locals)
            .filter(|start| *start >= self.stack_floor)
            .ok_or(VmError::Stack)?;
        self.data[base..self.sp].fill(0);
        self.bp = bp;
        self.sp = base;
        frame.base = Some(base);
        Ok(())
    }

    pub(super) fn ret(&mut self, quad: Quad) -> Result<(), VmError> {
        let frame = self.calls.frames.last().ok_or(VmError::Frame)?;
        if frame.base != Some(self.sp) || self.bp - self.sp != quad.result.number() as usize {
            return Err(VmError::Frame);
        }
        let bytes = quad.args[0].number() as usize;
        let end = if frame.return_ip.is_none() {
            if bytes != 0 && bytes != 6 {
                return Err(VmError::Frame);
            }
            self.data.len()
        } else {
            let ceiling = self
                .calls
                .frames
                .iter()
                .rev()
                .nth(1)
                .and_then(|caller| caller.base)
                .ok_or(VmError::Frame)?;
            let end = frame
                .args
                .checked_add(bytes)
                .filter(|end| *end <= ceiling)
                .ok_or(VmError::Stack)?;
            let mut cursor = frame.args;
            while cursor < end {
                cursor += width(*self.calls.args.get(&cursor).ok_or(VmError::Frame)?)?;
            }
            if cursor != end {
                return Err(VmError::Frame);
            }
            end
        };
        let frame = self.calls.frames.pop().ok_or(VmError::Frame)?;
        self.release_strings(self.sp..end);
        self.calls.clear_args(self.sp, end);
        self.sp = end;
        self.bp = frame.saved_bp;
        if let Some(ip) = frame.return_ip {
            self.ip = ip;
        }
        Ok(())
    }

    pub(super) fn argument(&mut self, quad: Quad) -> Result<(), VmError> {
        let form = if quad.flags & 2 != 0 || quad.op == Op::Ref {
            if quad.flags & 2 == 0 {
                return Err(VmError::Operand);
            }
            let raw = quad.args[0];
            let field = if raw.0[1] != 0 {
                self.read(direct(raw), 6)?.field
            } else {
                raw
            };
            let resolved = self.location(field, 1)?;
            let offset = match resolved {
                Location::Data(range) => range.start,
                Location::Heap((base, range)) => base as usize + range.start,
                Location::Register(_) => return Err(VmError::Address),
            };
            let field = address(0, 0, u32::try_from(offset).map_err(|_| VmError::Address)?);
            self.push(Value { field, size: 6 })?;
            Form::Address
        } else {
            let value = self.operand(quad, 0, quad.form)?;
            self.push_typed(value, quad.form)?;
            quad.form
        };
        self.calls.args.insert(self.sp, form);
        Ok(())
    }

    pub(super) fn call(
        &mut self,
        ip: usize,
        host: &mut impl Intrinsics,
        deadline: Option<Instant>,
        depth: usize,
    ) -> Result<(), VmError> {
        match self
            .calls
            .sites
            .get(&ip)
            .copied()
            .ok_or(VmError::Code(ip))?
        {
            Target::Local(entry) => self.begin_frame(entry, Some(self.ip), depth),
            Target::Host(name) => {
                check_time(deadline)?;
                let cursor = self.sp;
                let mut call = HostCall {
                    vm: self,
                    cursor,
                    deadline,
                };
                host.invoke(name, &mut call)?;
                let end = call.cursor;
                check_time(deadline)?;
                self.release_strings(self.sp..end);
                self.calls.clear_args(self.sp, end);
                self.sp = end;
                Ok(())
            }
        }
    }
}

fn check_time(deadline: Option<Instant>) -> Result<(), VmError> {
    if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
        Err(VmError::TimeLimit)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::{
        io::{self, Write},
        sync::{Arc, Mutex},
    };

    use super::{Op::*, *};
    use crate::{
        image::{Import, Symbol},
        vm::tests::{program, quad, scalar},
    };

    fn symbol(name: &str, entry: usize) -> Symbol {
        Symbol {
            name: name.to_owned(),
            entry,
        }
    }

    fn import(name: &str, sites: Vec<usize>) -> Import {
        Import {
            name: name.to_owned(),
            sites,
        }
    }

    #[test]
    fn frames_keep_arguments_packed_and_pass_references_through_nested_calls() {
        struct Host;
        impl Intrinsics for Host {
            fn invoke(&mut self, name: &str, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
                assert_eq!(name, "check");
                let Argument::Reference(target) = call.argument()? else {
                    return Err(VmError::Arguments);
                };
                assert_eq!(call.read(target, 0, 2)?, [11, 0]);
                assert!(matches!(call.argument()?, Argument::String(b"start")));
                assert!(matches!(call.argument(), Err(VmError::Arguments)));
                call.write(target, 0, &77u16.to_le_bytes())
            }
        }
        let zero = scalar(0);
        let local = address(1, 0, (-2i32).cast_unsigned());
        let formal_ref = address(1, 1, 8);
        let result = address(2, 0, 2000);
        let argv = address(1, 0, 8);
        let temp = address(2, 0, 6001);
        let mut p = program(vec![
            quad(Enter, Form::Void, 0, zero, zero, scalar(2)),
            quad(Copy, Form::String, 0, argv, temp, zero),
            quad(Push, Form::Address, 0, temp, zero, zero),
            quad(Assign, Form::Word, 1, scalar(42), local, zero),
            quad(Ref, Form::Word, 2, local, zero, zero),
            quad(Call, Form::Void, 0, zero, zero, zero),
            quad(Pop, Form::Address, 0, temp, zero, zero),
            quad(Arg, Form::String, 0, temp, zero, zero),
            quad(Ref, Form::Word, 2, local, zero, zero),
            quad(Call, Form::Void, 0, zero, zero, zero),
            quad(Assign, Form::Word, 0, local, result, zero),
            quad(Return, Form::Void, 0, scalar(6), zero, scalar(2)),
            quad(Enter, Form::Void, 0, zero, zero, zero),
            quad(Release, Form::String, 0, temp, zero, zero),
            quad(Arg, Form::Byte, 1, scalar(11), zero, zero),
            quad(Ref, Form::Word, 2, formal_ref, zero, zero),
            quad(Call, Form::Void, 0, zero, zero, zero),
            quad(Return, Form::Void, 0, scalar(6), zero, zero),
            quad(Enter, Form::Void, 0, zero, zero, zero),
            quad(B2W, Form::Byte, 0, address(1, 0, 14), zero, formal_ref),
            quad(Return, Form::Void, 0, scalar(7), zero, zero),
        ]);
        p.functions = vec![
            symbol("main", 0),
            symbol("forward", 12),
            symbol("update", 18),
        ];
        p.imports = vec![
            import("forward", vec![5]),
            import("update", vec![16]),
            import("check", vec![9]),
        ];
        let mut vm = Vm::new(&p).unwrap();
        assert_eq!(vm.run(b"start", &mut Host, Limits::default()), Ok(77));
        assert_eq!(
            Vm::new(&p)
                .unwrap()
                .run(b"start", &mut (), Limits::default()),
            Err(VmError::Import("check".to_owned()))
        );
    }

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
    fn runaway_code_stops_at_the_exact_budget_and_emits_a_warning() {
        let zero = scalar(0);
        let mut p = program(vec![
            quad(Enter, Form::Void, 0, zero, zero, zero),
            quad(Jump, Form::Void, 0, zero, zero, scalar(1)),
        ]);
        p.functions = vec![symbol("main", 0)];
        let log = Log::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        let mut vm = Vm::new(&p).unwrap();
        let limits = Limits {
            instructions: 15,
            ..Limits::default()
        };
        tracing::subscriber::with_default(subscriber, || {
            assert_eq!(vm.run(b"", &mut (), limits), Err(VmError::InstructionLimit));
        });
        let text = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
        assert!(
            text.contains("WARN") && text.contains("MEX instruction limit exceeded"),
            "{text}"
        );

        p.code[1] = quad(Return, Form::Void, 0, zero, zero, zero);
        for (instructions, result) in [(1, Err(VmError::InstructionLimit)), (2, Ok(0))] {
            assert_eq!(
                Vm::new(&p).unwrap().run(
                    b"",
                    &mut (),
                    Limits {
                        instructions,
                        ..limits
                    }
                ),
                result
            );
        }
    }

    #[test]
    fn wall_time_and_recursion_fail_with_distinct_errors() {
        let zero = scalar(0);
        let mut p = program(vec![
            quad(Enter, Form::Void, 0, zero, zero, zero),
            quad(Call, Form::Void, 0, zero, zero, zero),
        ]);
        p.functions = vec![symbol("main", 0)];
        p.imports = vec![import("main", vec![1])];
        let limits = Limits {
            call_depth: 4,
            ..Limits::default()
        };
        let mut vm = Vm::new(&p).unwrap();
        assert_eq!(vm.run(b"", &mut (), limits), Err(VmError::RecursionLimit));
        assert_eq!(vm.calls.frames.len(), 4);
        let mut vm = Vm::new(&p).unwrap();
        assert_eq!(
            vm.run(
                b"",
                &mut (),
                Limits {
                    wall_time: Duration::ZERO,
                    ..limits
                }
            ),
            Err(VmError::TimeLimit)
        );
        assert_eq!(vm.ip, 0);
    }
}
