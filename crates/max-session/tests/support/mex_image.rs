#![allow(dead_code, clippy::unwrap_used)]

use max_mex::{Intrinsics, Limits, Program, Vm, VmError};

pub enum Arg<'a> {
    Byte(u8),
    Word(u16),
    Dword(u32),
    Text(&'a [u8]),
    Ref(u32),
}

pub fn invoke(
    name: &str,
    args: &[Arg<'_>],
    host: &mut impl Intrinsics,
    inspect: impl FnOnce(&Vm<'_>),
) -> i16 {
    try_invoke(name, args, host, inspect).unwrap()
}

pub fn try_invoke(
    name: &str,
    args: &[Arg<'_>],
    host: &mut impl Intrinsics,
    inspect: impl FnOnce(&Vm<'_>),
) -> Result<i16, VmError> {
    fn symbol(bytes: &mut Vec<u8>, name: &str, number: u32) {
        bytes.extend(name.as_bytes());
        bytes.resize(bytes.len() + 32 - name.len(), 0);
        bytes.extend(number.to_le_bytes());
    }
    let mut code = vec![[0u8; 22]];
    code[0][0] = 24;
    let mut literals = Vec::new();
    for arg in args.iter().rev() {
        let mut quad = [0; 22];
        quad[0] = 27;
        quad[2] = 1;
        match arg {
            Arg::Byte(value) => {
                quad[1] = 0;
                quad[4] = *value;
            }
            Arg::Word(value) => {
                quad[1] = 1;
                quad[4..6].copy_from_slice(&value.to_le_bytes());
            }
            Arg::Dword(value) => {
                quad[1] = 2;
                quad[4..8].copy_from_slice(&value.to_le_bytes());
            }
            Arg::Text(value) => {
                quad[1] = 3;
                let mut data = u16::try_from(value.len()).unwrap().to_le_bytes().to_vec();
                data.extend(*value);
                literals.push((code.len(), data));
            }
            Arg::Ref(offset) => {
                quad[0] = 28;
                quad[1] = 6;
                quad[2] = 2;
                quad[6..10].copy_from_slice(&(offset + 2).to_le_bytes());
            }
        }
        code.push(quad);
    }
    let mut call = [0; 22];
    call[0] = 29;
    let call_ip = u32::try_from(code.len()).unwrap();
    code.push(call);
    for (form, register, target) in [(2, 4000_u32, 900_u32), (3, 6000, 904)] {
        let mut capture = [0; 22];
        capture[0] = 14;
        capture[1] = form;
        capture[4] = 2;
        capture[6..10].copy_from_slice(&register.to_le_bytes());
        capture[12..16].copy_from_slice(&(target + 2).to_le_bytes());
        code.push(capture);
    }
    let mut ret = [0; 22];
    ret[0] = 25;
    code.push(ret);
    let mut bytes = b"MEX Virtual Machine\x1a".to_vec();
    for number in [
        u32::try_from(code.len()).unwrap(),
        1 + u32::try_from(literals.len()).unwrap(),
        1,
        1,
        32768,
        4096,
        1024 + literals
            .iter()
            .map(|(_, data)| u32::try_from(data.len()).unwrap())
            .sum::<u32>(),
    ] {
        bytes.extend(number.to_le_bytes());
    }
    for quad in code {
        bytes.extend(quad);
    }
    symbol(&mut bytes, "test", 1024);
    bytes.extend([1, 0]);
    bytes.extend(0u32.to_le_bytes());
    for (ip, data) in literals {
        symbol(&mut bytes, "", u32::try_from(data.len()).unwrap());
        bytes.extend([0, 1]);
        bytes.extend(1u32.to_le_bytes());
        bytes.extend(data);
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(u32::try_from(ip).unwrap().to_le_bytes());
    }
    symbol(&mut bytes, "main", 0);
    symbol(&mut bytes, name, 1);
    bytes.extend(call_ip.to_le_bytes());
    let program = Program::parse(&bytes).unwrap();
    let mut vm = Vm::new(&program).unwrap();
    let result = vm.run(b"", host, Limits::default())?;
    inspect(&vm);
    Ok(result)
}
