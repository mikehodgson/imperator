use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
};

use crate::image::{Field, Form, Op, Program, Quad};

mod calls;
mod strings;
pub use calls::{Argument, HostCall, Intrinsics, Limits, Reference};
use strings::Heap;

const MAX_MEMORY: u32 = 16 * 1024 * 1024;
const REGISTERS: usize = 100;
const ARG1_LITERAL: u8 = 1;
const ARG1_ADDRESS: u8 = 2;

/// A bounded, isolated instance of a MEX program.
pub struct Vm<'a> {
    program: &'a Program,
    code: Vec<Quad>,
    data: Vec<u8>,
    globals: HashMap<&'a str, (usize, usize)>,
    registers: [[u8; 6]; REGISTERS * 4],
    stack_floor: usize,
    sp: usize,
    bp: usize,
    ip: usize,
    heap: Heap,
    strings: BTreeMap<usize, Field>,
    calls: calls::Calls<'a>,
}

/// Error executing or linking a MEX program.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum VmError {
    /// An allocation exceeds the supported VM memory.
    #[error("MEX memory limit exceeded")]
    Memory,
    /// No such named global exists or its requested width is wrong.
    #[error("unknown or wrong-sized MEX global {0:?}")]
    Global(String),
    /// A global record conflicts with another definition.
    #[error("duplicate MEX global {0:?}")]
    DuplicateGlobal(String),
    /// The requested memory range or register is not available.
    #[error("invalid MEX memory address")]
    Address,
    /// The stack overflowed or the instruction tried to pop past its end.
    #[error("MEX stack bounds exceeded")]
    Stack,
    /// The operand width or combination is not allowed for this operation.
    #[error("invalid MEX operand form")]
    Operand,
    /// The program attempted to divide or take a remainder by zero.
    #[error("MEX division by zero")]
    DivisionByZero,
    /// An allocation would exceed the declared string heap.
    #[error("MEX string heap exhausted")]
    Heap,
    /// A string character index is outside 1–65000.
    #[error("MEX string subscript out of bounds")]
    StringIndex,
    /// No instruction exists at the requested program counter.
    #[error("invalid MEX instruction address {0}")]
    Code(usize),
    /// The image has no entry point named `main`.
    #[error("MEX image has no main function")]
    NoMain,
    /// A second function definition has the same name.
    #[error("duplicate MEX function {0:?}")]
    DuplicateFunction(String),
    /// The call or return does not match its frame.
    #[error("invalid MEX call frame")]
    Frame,
    /// The host does not offer the requested intrinsic.
    #[error("unresolved MEX intrinsic {0:?}")]
    Import(String),
    /// A host argument does not match the requested width or form.
    #[error("invalid MEX intrinsic arguments")]
    Arguments,
    /// A host service failed or rejected an operation.
    #[error("MEX host error: {0}")]
    Host(String),
    /// The VM has already begun a run.
    #[error("MEX instance has already been run")]
    AlreadyRun,
    /// The script used its full instruction budget.
    #[error("MEX instruction limit exceeded")]
    InstructionLimit,
    /// The run reached its wall-clock deadline.
    #[error("MEX time limit exceeded")]
    TimeLimit,
    /// A further nested call would exceed the frame limit.
    #[error("MEX recursion limit exceeded")]
    RecursionLimit,
}

impl<'a> Vm<'a> {
    /// Links globals and allocates bounded VM memory. No host resources are opened.
    ///
    /// # Errors
    ///
    /// Returns an error if memory requirements are excessive or names conflict.
    pub fn new(program: &'a Program) -> Result<Self, VmError> {
        let global_end = program.global_size.checked_add(2).ok_or(VmError::Memory)?;
        let stack_end = global_end
            .checked_add(program.stack_size)
            .ok_or(VmError::Memory)?;
        if stack_end
            .checked_add(program.heap_size)
            .is_none_or(|end| end > MAX_MEMORY)
        {
            return Err(VmError::Memory);
        }
        let mut data = vec![0; stack_end as usize];
        let mut code = program.code.clone();
        let mut globals = HashMap::new();
        let mut base = 2;
        for global in &program.globals {
            let end = base + global.size;
            if let Some(initial) = &global.data {
                data[base as usize..end as usize].copy_from_slice(initial);
            }
            if !global.name.is_empty()
                && globals
                    .insert(global.name.as_str(), (base as usize, end as usize))
                    .is_some()
            {
                return Err(VmError::DuplicateGlobal(global.name.clone()));
            }
            for &(ip, operand) in &global.patches {
                let field = &mut code[ip].args[operand];
                let offset = field.offset().wrapping_add(base);
                field.0[2..].copy_from_slice(&offset.to_le_bytes());
            }
            base = end;
        }
        Ok(Self {
            program,
            code,
            data,
            globals,
            registers: [[0; 6]; REGISTERS * 4],
            stack_floor: global_end as usize,
            sp: stack_end as usize,
            bp: stack_end as usize,
            ip: 0,
            heap: Heap::new(stack_end, program.heap_size),
            strings: BTreeMap::new(),
            calls: calls::Calls::link(program)?,
        })
    }

    /// Reads a named global's raw byte storage.
    ///
    /// # Errors
    ///
    /// Returns [`VmError::Global`] if the global is absent.
    pub fn global(&self, name: &str) -> Result<&[u8], VmError> {
        Ok(&self.data[self.global_range(name)?])
    }

    /// Replaces the bytes of a named global without changing its size.
    ///
    /// # Errors
    ///
    /// Returns [`VmError::Global`] if the global is absent or has a different size.
    pub fn set_global(&mut self, name: &str, bytes: &[u8]) -> Result<(), VmError> {
        let range = self.global_range(name)?;
        if range.len() != bytes.len() {
            return Err(VmError::Global(name.to_owned()));
        }
        self.release_strings(range.clone());
        self.data[range].copy_from_slice(bytes);
        Ok(())
    }

    fn global_range(&self, name: &str) -> Result<Range<usize>, VmError> {
        self.globals
            .get(name)
            .map(|&(start, end)| start..end)
            .ok_or_else(|| VmError::Global(name.to_owned()))
    }

    /// Reads a string descriptor at a byte offset within a named global.
    ///
    /// # Errors
    ///
    /// Returns an error if the field or its descriptor is invalid.
    pub fn global_string(&self, name: &str, offset: usize) -> Result<&[u8], VmError> {
        self.string_bytes(self.read(self.global_string_slot(name, offset)?, 6)?.field)
    }

    /// Stores a byte string in a named global's string field.
    ///
    /// # Errors
    ///
    /// Returns an error if the field crosses the global boundary or the heap is full.
    pub fn set_global_string(
        &mut self,
        name: &str,
        offset: usize,
        bytes: &[u8],
    ) -> Result<(), VmError> {
        self.set_string(self.global_string_slot(name, offset)?, bytes)
    }

    fn global_string_slot(&self, name: &str, offset: usize) -> Result<Field, VmError> {
        let range = self.global_range(name)?;
        if offset.checked_add(6).is_none_or(|end| end > range.len()) {
            return Err(VmError::Global(name.to_owned()));
        }
        let start = u32::try_from(range.start + offset).map_err(|_| VmError::Address)?;
        Ok(address(0, 0, start))
    }

    /// Executes the next instruction.
    ///
    /// # Errors
    ///
    /// Returns a typed runtime error for invalid memory, stack, or operands.
    pub fn step(&mut self) -> Result<(), VmError> {
        self.execute(&mut (), None, usize::MAX)
    }

    fn execute(
        &mut self,
        host: &mut impl Intrinsics,
        deadline: Option<std::time::Instant>,
        depth: usize,
    ) -> Result<(), VmError> {
        let ip = self.ip;
        let quad = *self.code.get(ip).ok_or(VmError::Code(ip))?;
        self.ip += 1;
        match quad.op {
            Op::Add
            | Op::AddAlias
            | Op::Sub
            | Op::Mul
            | Op::Div
            | Op::Rem
            | Op::Shr
            | Op::Shl
            | Op::Band
            | Op::Bor
            | Op::Le
            | Op::Lt
            | Op::Eq
            | Op::Ne
            | Op::Ge
            | Op::Gt
            | Op::Or
            | Op::And => self.binary(quad),
            Op::Assign => {
                let value = self.operand(quad, 0, quad.form)?;
                if quad.form == Form::String {
                    self.replace_string(quad.args[1], value.field)
                } else {
                    self.write(quad.args[1], value)
                }
            }
            Op::B2W | Op::B2D | Op::W2B | Op::W2D | Op::D2B | Op::D2W => self.convert(quad),
            Op::Jump => {
                self.ip = quad.result.number() as usize;
                Ok(())
            }
            Op::Jz | Op::Jnz => {
                let value = self.operand(quad, 0, quad.form)?.number()?;
                if (value == 0) == (quad.op == Op::Jz) {
                    self.ip = quad.result.number() as usize;
                }
                Ok(())
            }
            Op::Push => {
                let value = self.operand(quad, 0, quad.form)?;
                let mut form = quad.form;
                if form == Form::Address
                    && quad.flags & (ARG1_LITERAL | ARG1_ADDRESS) == 0
                    && self.owns_string(quad.args[0])?
                {
                    form = Form::String;
                }
                self.push_typed(value, form)
            }
            Op::Pop => self.pop_typed(quad.args[0], quad.form),
            Op::Concat
            | Op::Sle
            | Op::Slt
            | Op::Seq
            | Op::Sne
            | Op::Sge
            | Op::Sgt
            | Op::Copy
            | Op::Release
            | Op::CharPlace
            | Op::CharRead => self.string_op(quad),
            Op::StartCall | Op::Range | Op::Nop => Ok(()),
            Op::Arg | Op::Ref => self.argument(quad),
            Op::Call => self.call(ip, host, deadline, depth),
            Op::Enter => self.enter(quad.result.number() as usize),
            Op::Return => self.ret(quad),
        }
    }

    /// Number of quads in the current program.
    pub fn instruction_count(&self) -> usize {
        self.program.code.len()
    }

    fn convert(&mut self, q: Quad) -> Result<(), VmError> {
        let (from, to) = match q.op {
            Op::B2W => (Form::Byte, 2),
            Op::B2D => (Form::Byte, 4),
            Op::W2B => (Form::Word, 1),
            Op::W2D => (Form::Word, 4),
            Op::D2B => (Form::Dword, 1),
            Op::D2W => (Form::Dword, 2),
            _ => return Err(VmError::Operand),
        };
        let value = self.operand(q, 0, from)?.number()?;
        let value = if q.flags & 0x10 == 0 {
            value
        } else {
            sign_extend(value, width(from)?)
        };
        self.write(q.result, Value::integer(value, to))
    }

    fn binary(&mut self, q: Quad) -> Result<(), VmError> {
        let size = width(q.form)?;
        let l = self.operand(q, 0, q.form)?;
        let r = self.operand(q, 1, q.form)?;
        if l.size == 6 || r.size == 6 {
            let (base, displacement) = if l.size == 6 { (l, r) } else { (r, l) };
            let delta = displacement.number()? & 0xffff;
            let offset = match q.op {
                Op::Add | Op::AddAlias => base.field.offset().wrapping_add(delta),
                Op::Sub => base.field.offset().wrapping_sub(delta),
                _ => return Err(VmError::Operand),
            };
            let field = address(base.field.0[0], base.field.0[1], offset);
            return self.write(q.result, Value { field, size: 6 });
        }
        let (value, size) = calculate(q.op, l.number()?, r.number()?, size, q.flags)?;
        self.write(q.result, Value::integer(value, size))
    }

    fn operand(&self, q: Quad, i: usize, form: Form) -> Result<Value, VmError> {
        let field = q.args[i];
        if q.flags & (ARG1_ADDRESS << (2 * i)) != 0 {
            let address = if field.0[1] != 0 {
                self.read(direct(field), 6)?.field
            } else {
                field
            };
            return Ok(Value {
                field: address,
                size: 6,
            });
        }
        let size = width(form)?;
        if q.flags & (ARG1_LITERAL << (2 * i)) != 0 {
            Ok(Value { field, size })
        } else {
            self.read(field, size)
        }
    }

    fn location(&self, mut addr: Field, size: usize) -> Result<Location, VmError> {
        for _ in 0..32 {
            if addr.0[1] == 0 {
                return self.direct_location(addr, size);
            }
            addr = self
                .value_at(self.direct_location(direct(addr), 6)?, 6)
                .field;
        }
        Err(VmError::Address)
    }

    fn direct_location(&self, addr: Field, size: usize) -> Result<Location, VmError> {
        let offset = addr.offset();
        if addr.0[0] == 2 {
            let bank = match size {
                1 => 0,
                2 => 1,
                4 => 2,
                6 => 3,
                _ => return Err(VmError::Operand),
            };
            let index = (offset as usize)
                .checked_sub(size * 1000)
                .filter(|n| *n < REGISTERS)
                .ok_or(VmError::Address)?;
            return Ok(Location::Register(bank * REGISTERS + index));
        }
        let start = match addr.0[0] {
            0 => Some(offset as usize),
            1 => self
                .bp
                .checked_add_signed(i32::from_le_bytes(offset.to_le_bytes()) as isize)
                .filter(|start| *start >= self.sp),
            _ => None,
        }
        .ok_or(VmError::Address)?;
        let end = start.checked_add(size).ok_or(VmError::Address)?;
        if addr.0[0] == 0 && start >= self.data.len() {
            return self.heap.location(start, end).map(Location::Heap);
        }
        if (end <= self.stack_floor || start >= self.sp) && end <= self.data.len() {
            Ok(Location::Data(start..end))
        } else {
            Err(VmError::Address)
        }
    }

    fn value_at(&self, location: Location, size: usize) -> Value {
        let source = match location {
            Location::Data(range) => &self.data[range],
            Location::Register(index) => &self.registers[index][..size],
            Location::Heap((base, range)) => &self.heap.payload(base)[range],
        };
        Value::from_bytes(source)
    }

    fn read(&self, addr: Field, size: usize) -> Result<Value, VmError> {
        Ok(self.value_at(self.location(addr, size)?, size))
    }

    fn write(&mut self, addr: Field, value: Value) -> Result<(), VmError> {
        self.write_bytes(addr, &value.field.0[..value.size])
    }

    fn write_bytes(&mut self, addr: Field, bytes: &[u8]) -> Result<(), VmError> {
        let location = self.location(addr, bytes.len())?;
        self.write_at(location, bytes)
    }

    fn write_at(&mut self, location: Location, bytes: &[u8]) -> Result<(), VmError> {
        if let Some(slots) = self.slot_range(&location, bytes.len()) {
            if slots.start < 2 {
                return Err(VmError::Address);
            }
            self.release_strings(slots);
        }
        let target = match location {
            Location::Data(range) => &mut self.data[range],
            Location::Register(index) => &mut self.registers[index][..bytes.len()],
            Location::Heap((base, range)) if range.start >= 2 => {
                &mut self.heap.payload_mut(base)?[range]
            }
            Location::Heap(_) => return Err(VmError::Address),
        };
        target.copy_from_slice(bytes);
        Ok(())
    }

    fn push(&mut self, value: Value) -> Result<(), VmError> {
        let sp = self
            .sp
            .checked_sub(value.size)
            .filter(|start| *start >= self.stack_floor)
            .ok_or(VmError::Stack)?;
        self.data[sp..self.sp].copy_from_slice(&value.field.0[..value.size]);
        self.sp = sp;
        Ok(())
    }

    fn pop(&mut self, size: usize) -> Result<Value, VmError> {
        let range = self.stack_top(size)?;
        let value = Value::from_bytes(&self.data[range.clone()]);
        self.sp = range.end;
        self.release_strings(range.clone());
        self.calls.clear_args(range.start, range.end);
        Ok(value)
    }

    fn stack_top(&self, size: usize) -> Result<Range<usize>, VmError> {
        let end = self
            .sp
            .checked_add(size)
            .filter(|end| *end <= self.calls.stack_ceiling(self.data.len()))
            .ok_or(VmError::Stack)?;
        Ok(self.sp..end)
    }
}

enum Location {
    Data(Range<usize>),
    Register(usize),
    Heap((u32, Range<usize>)),
}

#[derive(Clone, Copy)]
struct Value {
    field: Field,
    size: usize,
}

impl Value {
    fn from_bytes(bytes: &[u8]) -> Self {
        let mut field = [0; 6];
        field[..bytes.len()].copy_from_slice(bytes);
        Self {
            field: Field(field),
            size: bytes.len(),
        }
    }

    fn integer(bits: u32, size: usize) -> Self {
        Self::from_bytes(&bits.to_le_bytes()[..size])
    }

    fn number(self) -> Result<u32, VmError> {
        match self.size {
            1 => Ok(u32::from(self.field.0[0])),
            2 => Ok(u32::from(u16::from_le_bytes([
                self.field.0[0],
                self.field.0[1],
            ]))),
            4 => Ok(self.field.number()),
            _ => Err(VmError::Operand),
        }
    }
}

fn direct(mut address: Field) -> Field {
    address.0[1] = 0;
    address
}

fn address(segment: u8, indirect: u8, offset: u32) -> Field {
    let [a, b, c, d] = offset.to_le_bytes();
    Field([segment, indirect, a, b, c, d])
}

fn width(form: Form) -> Result<usize, VmError> {
    match form {
        Form::Byte => Ok(1),
        Form::Word => Ok(2),
        Form::Dword => Ok(4),
        Form::Address | Form::String => Ok(6),
        _ => Err(VmError::Operand),
    }
}

fn sign_extend(value: u32, size: usize) -> u32 {
    let shift = (4 - size) * 8;
    let signed = i32::from_le_bytes((value << shift).to_le_bytes()) >> shift;
    u32::from_le_bytes(signed.to_le_bytes())
}

fn calculate(
    op: Op,
    left: u32,
    right: u32,
    size: usize,
    flags: u8,
) -> Result<(u32, usize), VmError> {
    let signed = flags & 0x30 != 0;
    let l = i32::from_le_bytes(sign_extend(left, size).to_le_bytes());
    let r = i32::from_le_bytes(sign_extend(right, size).to_le_bytes());
    let order = if signed { l.cmp(&r) } else { left.cmp(&right) };
    let result = match op {
        Op::Add | Op::AddAlias => left.wrapping_add(right),
        Op::Sub => left.wrapping_sub(right),
        Op::Mul => left.wrapping_mul(right),
        Op::Div | Op::Rem if right == 0 => return Err(VmError::DivisionByZero),
        Op::Div if signed => u32::from_le_bytes(l.wrapping_div(r).to_le_bytes()),
        Op::Rem if signed => u32::from_le_bytes(l.wrapping_rem(r).to_le_bytes()),
        Op::Div => left / right,
        Op::Rem => left % right,
        Op::Shl => left.wrapping_shl(right),
        Op::Shr if flags & 0x10 != 0 => u32::from_le_bytes(l.wrapping_shr(right).to_le_bytes()),
        Op::Shr => left.wrapping_shr(right),
        Op::Band => left & right,
        Op::Bor => left | right,
        Op::Le => return Ok((u32::from(order.is_le()), 2)),
        Op::Lt => return Ok((u32::from(order.is_lt()), 2)),
        Op::Eq => return Ok((u32::from(order.is_eq()), 2)),
        Op::Ne => return Ok((u32::from(order.is_ne()), 2)),
        Op::Ge => return Ok((u32::from(order.is_ge()), 2)),
        Op::Gt => return Ok((u32::from(order.is_gt()), 2)),
        Op::Or => return Ok((u32::from(left != 0 || right != 0), 2)),
        Op::And => return Ok((u32::from(left != 0 && right != 0), 2)),
        _ => return Err(VmError::Operand),
    };
    Ok((result, size))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    pub(super) fn scalar(number: u32) -> Field {
        Value::integer(number, 4).field
    }

    pub(super) fn quad(op: Op, form: Form, flags: u8, a: Field, b: Field, out: Field) -> Quad {
        Quad {
            op,
            form,
            flags,
            args: [a, b],
            result: out,
        }
    }

    pub(super) fn program(code: Vec<Quad>) -> Program {
        Program {
            heap_size: 8192,
            stack_size: 2048,
            global_size: 0,
            code,
            globals: Vec::new(),
            functions: Vec::new(),
            imports: Vec::new(),
        }
    }

    #[test]
    fn scalar_ops_match_their_wire_width_and_sign_rules() {
        for (form, size, max) in [
            (Form::Byte, 1, 255),
            (Form::Word, 2, 65535),
            (Form::Dword, 4, u32::MAX),
        ] {
            use Op::*;
            let reg = address(2, 0, [0, 1000, 2000, 0, 4000][size]);
            let word = address(2, 0, 2000);
            for (op, a, b, flags, target, expected) in [
                (AddAlias, max, 2, 0, reg, 1),
                (Add, max, 1, 0, reg, 0),
                (Sub, 0, 1, 0, reg, max),
                (Mul, max, 2, 0, reg, max - 1),
                (Div, max - 6, 2, 0x20, reg, max - 2),
                (Rem, max - 6, 2, 0x10, reg, max),
                (Div, max, 2, 0, reg, max / 2),
                (Rem, max, 2, 0, reg, 1),
                (Shr, max - 1, 1, 0x10, reg, max),
                (Shr, max, 1, 0, reg, max / 2),
                (Shl, max, 33, 0, reg, max - 1),
                (Band, max, 2, 0, reg, 2),
                (Bor, 1, 2, 0, reg, 3),
                (Le, 1, 1, 0, word, 1),
                (Lt, max, 1, 0x20, word, 1),
                (Lt, max, 1, 0, word, 0),
                (Eq, max, max, 0, word, 1),
                (Ne, 1, 2, 0, word, 1),
                (Ge, 2, 2, 0, word, 1),
                (Gt, 2, 1, 0, word, 1),
                (Or, 0, 2, 0, word, 1),
                (And, 1, 0, 0, word, 0),
            ] {
                let p = program(vec![quad(
                    op,
                    form,
                    5 | flags,
                    scalar(a),
                    scalar(b),
                    target,
                )]);
                let mut vm = Vm::new(&p).unwrap();
                vm.step().unwrap();
                let out_width = if target.offset() == 2000 { 2 } else { size };
                assert_eq!(
                    vm.read(target, out_width).unwrap().number().unwrap(),
                    expected,
                    "{op:?} {form:?}"
                );
            }
        }
        let p = program(vec![quad(
            Op::Div,
            Form::Word,
            5,
            scalar(1),
            scalar(0),
            address(2, 0, 2000),
        )]);
        assert_eq!(Vm::new(&p).unwrap().step(), Err(VmError::DivisionByZero));
    }

    #[test]
    fn conversions_sign_extend_or_truncate_at_destination_width() {
        for (op, from, dest, bits, flags, expected) in [
            (Op::B2W, Form::Byte, 2, 0x80, 0x11, 0xff80),
            (Op::B2D, Form::Byte, 4, 0xff, 1, 0xff),
            (Op::W2B, Form::Word, 1, 0x1234, 1, 0x34),
            (Op::W2D, Form::Word, 4, 0x8000, 0x11, 0xffff_8000),
            (Op::D2B, Form::Dword, 1, 0xdead_beef, 1, 0xef),
            (Op::D2W, Form::Dword, 2, 0xdead_beef, 1, 0xbeef),
        ] {
            let register = address(2, 0, [0, 1000, 2000, 0, 4000][dest]);
            let p = program(vec![quad(
                op,
                from,
                flags,
                scalar(bits),
                scalar(0),
                register,
            )]);
            let mut vm = Vm::new(&p).unwrap();
            vm.step().unwrap();
            assert_eq!(vm.read(register, dest).unwrap().number().unwrap(), expected);
        }
    }

    #[test]
    fn branches_and_stack_move_full_width_values() {
        let src = address(2, 0, 4000);
        let dst = address(2, 0, 4001);
        let zero = scalar(0);
        let p = program(vec![
            quad(Op::Assign, Form::Dword, 1, scalar(0x1234_5678), src, zero),
            quad(Op::Jz, Form::Dword, 1, zero, zero, scalar(3)),
            quad(Op::Pop, Form::Dword, 0, dst, zero, zero),
            quad(Op::Push, Form::Dword, 0, src, zero, zero),
            quad(Op::Jnz, Form::Dword, 0, src, zero, scalar(6)),
            quad(Op::Pop, Form::Dword, 0, dst, zero, zero),
            quad(Op::Jump, Form::Byte, 0, zero, zero, scalar(8)),
            quad(Op::Pop, Form::Dword, 0, dst, zero, zero),
            quad(Op::Pop, Form::Dword, 0, dst, zero, zero),
            quad(Op::Range, Form::Word, 0, zero, zero, zero),
            quad(Op::StartCall, Form::Byte, 0, zero, zero, zero),
            quad(Op::Nop, Form::Byte, 0, zero, zero, zero),
            quad(Op::Pop, Form::Dword, 0, dst, zero, zero),
        ]);
        let mut vm = Vm::new(&p).unwrap();
        for _ in 0..9 {
            vm.step().unwrap();
        }
        assert_eq!(vm.read(dst, 4).unwrap().number().unwrap(), 0x1234_5678);
        assert_eq!(vm.step(), Err(VmError::Stack));
    }
}
