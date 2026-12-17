use std::{collections::BTreeMap, ops::Range};

use super::{Field, Form, Location, Op, Quad, Value, Vm, VmError, address, width};

const EMPTY: Field = Field([0; 6]);

struct Allocation {
    refs: usize,
    data: Vec<u8>,
}

pub(super) struct Heap {
    floor: u32,
    end: u32,
    blocks: BTreeMap<u32, Allocation>,
}

impl Heap {
    pub(super) fn new(floor: u32, capacity: u32) -> Self {
        Self {
            floor,
            end: floor + capacity,
            blocks: BTreeMap::new(),
        }
    }

    fn allocate(&mut self, bytes: &[u8]) -> Result<Field, VmError> {
        if bytes.is_empty() {
            return Ok(EMPTY);
        }
        let length = u16::try_from(bytes.len()).map_err(|_| VmError::Heap)?;
        let size = 2 + u32::from(length);
        let mut base = self.floor;
        for (&start, block) in &self.blocks {
            if start - base >= size {
                break;
            }
            base = start + u32::try_from(block.data.len()).map_err(|_| VmError::Heap)?;
        }
        if self.end - base < size {
            return Err(VmError::Heap);
        }
        let mut data = Vec::with_capacity(size as usize);
        data.extend(length.to_le_bytes());
        data.extend(bytes);
        self.blocks.insert(base, Allocation { refs: 1, data });
        Ok(address(0, 0, base))
    }

    pub(super) fn location(
        &self,
        start: usize,
        end: usize,
    ) -> Result<(u32, Range<usize>), VmError> {
        let start = u32::try_from(start).map_err(|_| VmError::Address)?;
        let (&base, block) = self
            .blocks
            .range(..=start)
            .next_back()
            .ok_or(VmError::Address)?;
        let end = end
            .checked_sub(base as usize)
            .filter(|end| *end <= block.data.len())
            .ok_or(VmError::Address)?;
        Ok((base, (start - base) as usize..end))
    }

    pub(super) fn payload(&self, base: u32) -> &[u8] {
        &self.blocks[&base].data
    }

    pub(super) fn payload_mut(&mut self, base: u32) -> Result<&mut [u8], VmError> {
        let block = self.blocks.get_mut(&base).ok_or(VmError::Address)?;
        if block.refs != 1 {
            return Err(VmError::Address);
        }
        Ok(&mut block.data)
    }

    fn is_heap(&self, descriptor: Field) -> bool {
        descriptor.0[0] == 0 && descriptor.offset() >= self.floor
    }

    fn retain(&mut self, descriptor: Field) -> Result<(), VmError> {
        if self.is_heap(descriptor) {
            let block = self
                .blocks
                .get_mut(&descriptor.offset())
                .ok_or(VmError::Address)?;
            block.refs = block.refs.checked_add(1).ok_or(VmError::Heap)?;
        }
        Ok(())
    }

    fn release(&mut self, descriptor: Field) {
        if descriptor.0[0] == 0
            && let Some(block) = self.blocks.get_mut(&descriptor.offset())
        {
            block.refs -= 1;
            if block.refs == 0 {
                self.blocks.remove(&descriptor.offset());
            }
        }
    }

    fn unique(&self, descriptor: Field) -> bool {
        descriptor.0[0] == 0
            && self
                .blocks
                .get(&descriptor.offset())
                .is_some_and(|block| block.refs == 1)
    }
}

impl Vm<'_> {
    pub(super) fn string_bytes(&self, descriptor: Field) -> Result<&[u8], VmError> {
        if descriptor.0[0] != 0 || descriptor.0[1] != 0 {
            return Err(VmError::Address);
        }
        let offset = descriptor.offset();
        if offset >= self.heap.floor {
            let block = self.heap.blocks.get(&offset).ok_or(VmError::Address)?;
            return Ok(&block.data[2..]);
        }
        let start = offset as usize;
        let length = self.read(descriptor, 2)?.number()? as usize;
        let end = start + 2 + length;
        if end > self.stack_floor {
            return Err(VmError::Address);
        }
        Ok(&self.data[start + 2..end])
    }

    pub(super) fn slot_range(&self, place: &Location, size: usize) -> Option<Range<usize>> {
        match place {
            Location::Data(range) => Some(range.clone()),
            Location::Register(index) => {
                let start = self.data.len() + index * 6;
                Some(start..start + size)
            }
            Location::Heap(_) => None,
        }
    }

    pub(super) fn release_strings(&mut self, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        let possible_overlaps = range.start.saturating_sub(5)..range.end;
        while let Some((&slot, &descriptor)) = self.strings.range(possible_overlaps.clone()).next()
        {
            self.strings.remove(&slot);
            self.heap.release(descriptor);
        }
    }

    pub(super) fn set_string(&mut self, place: Field, bytes: &[u8]) -> Result<(), VmError> {
        let new = self.heap.allocate(bytes)?;
        let result = self.install_string(place, new);
        if result.is_err() {
            self.heap.release(new);
        }
        result
    }

    pub(super) fn replace_string(&mut self, place: Field, new: Field) -> Result<(), VmError> {
        self.string_bytes(new)?;
        self.heap.retain(new)?;
        let result = self.install_string(place, new);
        if result.is_err() {
            self.heap.release(new);
        }
        result
    }

    fn install_string(&mut self, place: Field, new: Field) -> Result<(), VmError> {
        let location = self.location(place, 6)?;
        let slot = self.slot_range(&location, 6).ok_or(VmError::Address)?;
        self.write_at(location, &new.0)?;
        if self.heap.is_heap(new) {
            self.strings.insert(slot.start, new);
        }
        Ok(())
    }

    pub(super) fn push_typed(&mut self, value: Value, form: Form) -> Result<(), VmError> {
        if form == Form::String {
            self.string_bytes(value.field)?;
            self.heap.retain(value.field)?;
        }
        let result = self.push(value);
        if result.is_err() && form == Form::String {
            self.heap.release(value.field);
        } else if result.is_ok() && form == Form::String && self.heap.is_heap(value.field) {
            self.strings.insert(self.sp, value.field);
        }
        result
    }

    pub(super) fn pop_typed(&mut self, place: Field, form: Form) -> Result<(), VmError> {
        if form == Form::String || (form == Form::Address && self.strings.contains_key(&self.sp)) {
            let range = self.stack_top(6)?;
            let value = Value::from_bytes(&self.data[range]);
            self.string_bytes(value.field)?;
            self.heap.retain(value.field)?;
            self.pop(6)?;
            let result = self.install_string(place, value.field);
            if result.is_err() {
                self.heap.release(value.field);
            }
            result
        } else {
            let value = self.pop(width(form)?)?;
            self.write(place, value)
        }
    }

    pub(super) fn owns_string(&self, place: Field) -> Result<bool, VmError> {
        let place = self.location(place, 6)?;
        Ok(self
            .slot_range(&place, 6)
            .is_some_and(|slot| self.strings.contains_key(&slot.start)))
    }

    pub(super) fn string_op(&mut self, q: Quad) -> Result<(), VmError> {
        let left = self.operand(q, 0, Form::String)?.field;
        let data = self.string_bytes(left)?;
        match q.op {
            Op::Copy => self.replace_string(q.args[1], left),
            Op::Release if q.flags & 1 == 0 => self.replace_string(q.args[0], EMPTY),
            Op::Concat => {
                let mut joined = data.to_vec();
                joined.extend(self.string_bytes(self.operand(q, 1, Form::String)?.field)?);
                self.set_string(q.result, &joined)
            }
            Op::CharRead | Op::CharPlace => {
                let index = self.operand(q, 1, Form::Word)?.number()? as usize;
                if !(1..=65_000).contains(&index) {
                    return Err(VmError::StringIndex);
                }
                if q.op == Op::CharRead {
                    let byte = data.get(index - 1).copied().unwrap_or(b' ');
                    return self.write(q.result, Value::integer(u32::from(byte), 1));
                }
                if q.flags & 1 != 0 {
                    return Err(VmError::Operand);
                }
                let mut descriptor = left;
                if index > data.len() || !self.heap.unique(left) {
                    let mut owned = data.to_vec();
                    owned.resize(index.max(owned.len()), b' ');
                    self.set_string(q.args[0], &owned)?;
                    descriptor = self.read(q.args[0], 6)?.field;
                }
                let offset = descriptor.offset()
                    + 1
                    + u32::try_from(index).map_err(|_| VmError::StringIndex)?;
                self.write(
                    q.result,
                    Value {
                        field: address(0, 0, offset),
                        size: 6,
                    },
                )
            }
            op => {
                let other = self.string_bytes(self.operand(q, 1, Form::String)?.field)?;
                let order = compare(data, other);
                let result = match op {
                    Op::Sle => order.is_le(),
                    Op::Slt => order.is_lt(),
                    Op::Seq => order.is_eq(),
                    Op::Sne => order.is_ne(),
                    Op::Sge => order.is_ge(),
                    Op::Sgt => order.is_gt(),
                    _ => return Err(VmError::Operand),
                };
                self.write(q.result, Value::integer(u32::from(result), 2))
            }
        }
    }
}

fn compare(left: &[u8], right: &[u8]) -> std::cmp::Ordering {
    for (&a, &b) in left.iter().zip(right) {
        if a != b {
            return a.cmp(&b);
        }
        if a == 0 {
            break;
        }
    }
    left.len().cmp(&right.len())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::Op::*;
    use super::*;
    use crate::vm::tests::{program, quad, scalar};

    #[test]
    fn assignment_stack_and_character_writes_preserve_value_semantics() {
        let a = address(2, 0, 6000);
        let b = address(2, 0, 6001);
        let c = address(2, 0, 6002);
        let place = address(2, 0, 6003);
        let place_indirect = address(2, 1, 6003);
        let byte = address(2, 0, 1000);
        let zero = scalar(0);
        let p = program(vec![
            quad(Assign, Form::String, 0, a, b, zero),
            quad(Push, Form::String, 0, b, zero, zero),
            quad(Release, Form::String, 0, b, zero, zero),
            quad(Pop, Form::String, 0, c, zero, zero),
            quad(CharPlace, Form::Word, 4, c, scalar(1), place),
            quad(
                Assign,
                Form::Byte,
                1,
                scalar(u32::from(b'x')),
                place_indirect,
                zero,
            ),
            quad(CharPlace, Form::Word, 4, c, scalar(4), place),
            quad(
                Assign,
                Form::Byte,
                1,
                scalar(u32::from(b'!')),
                place_indirect,
                zero,
            ),
            quad(CharRead, Form::Word, 4, c, scalar(65000), byte),
            quad(CharRead, Form::Word, 4, c, scalar(65001), byte),
        ]);
        let mut vm = Vm::new(&p).unwrap();
        vm.set_string(a, b"ab").unwrap();
        for _ in 0..9 {
            vm.step().unwrap();
        }
        assert_eq!(
            vm.string_bytes(vm.read(a, 6).unwrap().field).unwrap(),
            b"ab"
        );
        assert_eq!(vm.string_bytes(vm.read(b, 6).unwrap().field).unwrap(), b"");
        assert_eq!(
            vm.string_bytes(vm.read(c, 6).unwrap().field).unwrap(),
            b"xb !"
        );
        assert_eq!(vm.read(byte, 1).unwrap().number(), Ok(u32::from(b' ')));
        assert_eq!(vm.step(), Err(VmError::StringIndex));
    }

    #[test]
    fn heap_reuses_space_across_thousands_of_copies_joins_and_releases() {
        let a = address(2, 0, 6000);
        let b = address(2, 0, 6001);
        let c = address(2, 0, 6002);
        let zero = scalar(0);
        let mut p = program(vec![
            quad(Copy, Form::String, 0, a, b, zero),
            quad(Concat, Form::String, 0, a, b, c),
            quad(Release, Form::String, 0, a, zero, zero),
            quad(Release, Form::String, 0, c, zero, zero),
            quad(Assign, Form::Address, 1, zero, b, zero),
            quad(Jump, Form::Void, 0, zero, zero, zero),
        ]);
        p.heap_size = 16;
        let mut vm = Vm::new(&p).unwrap();
        for _ in 0..5_000 {
            vm.set_string(a, b"abcd").unwrap();
            vm.step().unwrap();
            vm.step().unwrap();
            assert_eq!(
                vm.string_bytes(vm.read(c, 6).unwrap().field).unwrap(),
                b"abcdabcd"
            );
            assert_eq!(vm.set_string(c, b"e"), Err(VmError::Heap));
            for _ in 0..4 {
                vm.step().unwrap();
            }
        }
        assert!(vm.heap.blocks.is_empty());
    }

    #[test]
    fn string_comparisons_use_unsigned_c_prefix_and_length() {
        let a = address(2, 0, 6000);
        let b = address(2, 0, 6001);
        let result = address(2, 0, 2000);
        let comparisons = [Sle, Slt, Seq, Sne, Sge, Sgt];
        let p = program(
            comparisons
                .map(|op| quad(op, Form::String, 0, a, b, result))
                .to_vec(),
        );
        for (left, right, expected) in [
            (&b"a\0z"[..], &b"a\0y"[..], [1, 0, 1, 0, 1, 0]),
            (&b"a\0z"[..], &b"a\0"[..], [0, 0, 0, 1, 1, 1]),
            (&b"\xff"[..], &b"a"[..], [0, 0, 0, 1, 1, 1]),
            (&b"a"[..], &b"aa"[..], [1, 1, 0, 1, 0, 0]),
        ] {
            let mut vm = Vm::new(&p).unwrap();
            vm.set_string(a, left).unwrap();
            vm.set_string(b, right).unwrap();
            for value in expected {
                vm.step().unwrap();
                assert_eq!(vm.read(result, 2).unwrap().number(), Ok(value));
            }
        }
    }

    #[test]
    fn indexed_addresses_use_packed_offsets_and_check_storage_bounds() {
        let pointer = address(2, 0, 6000);
        let indirect = address(2, 1, 6000);
        let base = address(0, 0, 0);
        let zero = scalar(0);
        let mut p = program(vec![
            quad(Add, Form::Dword, 6, base, scalar(0x10004), pointer),
            quad(Assign, Form::Word, 1, scalar(42), indirect, zero),
            quad(Sub, Form::Word, 9, scalar(2), indirect, pointer),
            quad(Assign, Form::Word, 1, scalar(19), indirect, zero),
            quad(Add, Form::Word, 6, base, scalar(8), pointer),
            quad(Assign, Form::Word, 1, scalar(1), indirect, zero),
        ]);
        p.global_size = 6;
        let mut vm = Vm::new(&p).unwrap();
        for _ in 0..5 {
            vm.step().unwrap();
        }
        assert_eq!(&vm.data[..8], &[0, 0, 19, 0, 42, 0, 0, 0]);
        assert_eq!(vm.step(), Err(VmError::Address));
    }
}
