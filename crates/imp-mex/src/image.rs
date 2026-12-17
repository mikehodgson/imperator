use std::{collections::HashMap, fmt};

pub(crate) const MAGIC: &[u8] = b"MEX Virtual Machine\x1a";
pub(crate) const QUAD_SIZE: usize = 22;

/// Rejection of a malformed MEX image.
#[derive(Debug, thiserror::Error)]
#[error("invalid MEX image at byte {offset:#x}: {reason}")]
pub struct Error {
    offset: usize,
    reason: &'static str,
}

macro_rules! wire_enum {
    ($ty:ident, $($variant:ident = $number:literal),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[repr(u8)]
        pub(crate) enum $ty { $($variant = $number),+ }
        impl $ty {
            fn decode(value: u8) -> Option<Self> {
                match value { $($number => Some(Self::$variant),)+ _ => None }
            }
        }
    };
}

wire_enum!(
    Op,
    AddAlias = 0,
    Add = 1,
    Sub = 2,
    Mul = 3,
    Div = 4,
    Rem = 5,
    Le = 6,
    Lt = 7,
    Eq = 8,
    Ne = 9,
    Ge = 10,
    Gt = 11,
    Or = 12,
    And = 13,
    Assign = 14,
    B2W = 15,
    B2D = 16,
    W2B = 17,
    W2D = 18,
    D2B = 19,
    D2W = 20,
    Jz = 21,
    Jnz = 22,
    Jump = 23,
    Enter = 24,
    Return = 25,
    StartCall = 26,
    Arg = 27,
    Ref = 28,
    Call = 29,
    Push = 30,
    Pop = 31,
    Range = 32,
    Shr = 33,
    Shl = 34,
    Band = 35,
    Bor = 36,
    Nop = 37,
    Concat = 38,
    Sle = 39,
    Slt = 40,
    Seq = 41,
    Sne = 42,
    Sge = 43,
    Sgt = 44,
    Copy = 45,
    Release = 46,
    CharPlace = 47,
    CharRead = 48,
);
wire_enum!(
    Form,
    Byte = 0,
    Word = 1,
    Dword = 2,
    String = 3,
    Array = 4,
    Struct = 5,
    Address = 6,
    Void = 7,
    Ellipsis = 8
);

#[derive(Debug, Clone, Copy)]
pub(crate) struct Field(pub(crate) [u8; 6]);

impl Field {
    pub(crate) fn number(self) -> u32 {
        let [a, b, c, d, _, _] = self.0;
        u32::from_le_bytes([a, b, c, d])
    }

    pub(crate) fn offset(self) -> u32 {
        let [_, _, a, b, c, d] = self.0;
        u32::from_le_bytes([a, b, c, d])
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Quad {
    pub(crate) op: Op,
    pub(crate) form: Form,
    pub(crate) flags: u8,
    pub(crate) args: [Field; 2],
    pub(crate) result: Field,
}

#[derive(Debug)]
pub(crate) struct Global {
    pub(crate) name: String,
    pub(crate) size: u32,
    pub(crate) exported: bool,
    pub(crate) data: Option<Vec<u8>>,
    pub(crate) patches: Vec<(usize, usize)>,
}

#[derive(Debug)]
pub(crate) struct Symbol {
    pub(crate) name: String,
    pub(crate) entry: usize,
}

#[derive(Debug)]
pub(crate) struct Import {
    pub(crate) name: String,
    pub(crate) sites: Vec<usize>,
}

/// A structurally validated, unlinked Maximus v3 MEX program.
#[derive(Debug)]
pub struct Program {
    pub(crate) heap_size: u32,
    pub(crate) stack_size: u32,
    pub(crate) global_size: u32,
    pub(crate) code: Vec<Quad>,
    pub(crate) globals: Vec<Global>,
    pub(crate) functions: Vec<Symbol>,
    pub(crate) imports: Vec<Import>,
}

impl Program {
    /// Decodes one complete packed `.VM` image without performing host calls.
    ///
    /// # Errors
    ///
    /// Returns a located error on a malformed or truncated record.
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader { bytes, offset: 0 };
        if r.take(MAGIC.len())? != MAGIC {
            return Err(Error {
                offset: 0,
                reason: "wrong signature",
            });
        }
        let code_count = r.count()?;
        let global_count = r.count()?;
        let function_count = r.count()?;
        let import_count = r.count()?;
        let heap_size = r.u32()?;
        let stack_size = r.u32()?;
        let global_size = r.u32()?;
        r.require(code_count, QUAD_SIZE)?;
        let code = (0..code_count)
            .map(|_| r.quad(code_count))
            .collect::<Result<Vec<_>, _>>()?;
        let mut initialized = 0u32;
        let mut relocated = vec![[false; 2]; code.len()];
        r.require(global_count, 42)?;
        let globals = (0..global_count)
            .map(|_| {
                let global = r.global(&code, &mut relocated)?;
                initialized = initialized
                    .checked_add(global.size)
                    .filter(|sum| *sum <= global_size)
                    .ok_or_else(|| r.error("global storage exceeds header size"))?;
                Ok(global)
            })
            .collect::<Result<Vec<_>, _>>()?;
        if initialized != global_size {
            return Err(r.error("global sizes disagree with the header"));
        }
        r.require(function_count, 36)?;
        let functions = (0..function_count)
            .map(|_| {
                let name = r.symbol(false)?;
                let entry = r.site(&code, Op::Enter)?;
                Ok(Symbol { name, entry })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut called = vec![false; code.len()];
        r.require(import_count, 36)?;
        let imports = (0..import_count)
            .map(|_| {
                let name = r.symbol(false)?;
                let count = r.count()?;
                r.require(count, 4)?;
                let sites = (0..count)
                    .map(|_| {
                        let site = r.site(&code, Op::Call)?;
                        if std::mem::replace(&mut called[site], true) {
                            return Err(r.error("duplicate call fixup"));
                        }
                        Ok(site)
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(Import { name, sites })
            })
            .collect::<Result<Vec<_>, _>>()?;
        if code
            .iter()
            .zip(called)
            .any(|(quad, called)| quad.op == Op::Call && !called)
        {
            return Err(r.error("call without a name"));
        }
        if r.offset != bytes.len() {
            return Err(r.error("trailing bytes"));
        }
        Ok(Self {
            heap_size,
            stack_size,
            global_size,
            code,
            globals,
            functions,
            imports,
        })
    }

    /// Writes a symbolic listing suitable for offline inspection; strings remain byte literals.
    ///
    /// # Errors
    ///
    /// Returns the formatter's output error, if any.
    pub fn disassemble(&self, out: &mut impl fmt::Write) -> fmt::Result {
        self.list_quads(out, false)
    }

    /// Writes a listing with encoded operands instead of symbolic global fixups.
    ///
    /// # Errors
    ///
    /// Returns the formatter's output error, if any.
    pub fn disassemble_addresses(&self, out: &mut impl fmt::Write) -> fmt::Result {
        self.list_quads(out, true)
    }

    fn list_quads(&self, out: &mut impl fmt::Write, addresses: bool) -> fmt::Result {
        writeln!(
            out,
            "MEX {} quads, {} global bytes, {} stack bytes, {} heap bytes",
            self.code.len(),
            self.global_size,
            self.stack_size,
            self.heap_size
        )?;
        let mut symbols = HashMap::new();
        for (index, global) in self.globals.iter().enumerate() {
            let name = if global.name.is_empty() {
                format!("${index}")
            } else {
                global.name.clone()
            };
            write!(
                out,
                "global {name} [{}]{}",
                global.size,
                if global.exported { " export" } else { "" }
            )?;
            if let Some(bytes) = &global.data {
                write!(out, " = b\"{}\"", bytes.escape_ascii())?;
            }
            writeln!(out)?;
            for &patch in &global.patches {
                symbols.insert(patch, name.clone());
            }
        }
        let mut entries = HashMap::<_, Vec<_>>::new();
        for function in &self.functions {
            entries
                .entry(function.entry)
                .or_default()
                .push(&function.name);
        }
        let calls: HashMap<_, _> = self
            .imports
            .iter()
            .flat_map(|group| group.sites.iter().map(|&ip| (ip, &group.name)))
            .collect();
        for (ip, quad) in self.code.iter().enumerate() {
            if let Some(names) = entries.get(&ip) {
                for name in names {
                    writeln!(out, "\n{name}:")?;
                }
            }
            write!(
                out,
                "{ip:05} {:<10} {:?}",
                format!("{:?}", quad.op),
                quad.form
            )?;
            if let Some(name) = calls.get(&ip) {
                write!(out, " {name}")?;
            } else {
                for (arg, field) in quad.args.iter().enumerate() {
                    write!(out, " ")?;
                    if !addresses && let Some(name) = symbols.get(&(ip, arg)) {
                        write!(out, "{name}+{:#x}", field.offset())?;
                    } else {
                        write!(out, "{:02x?}", field.0)?;
                    }
                }
                if matches!(
                    quad.op,
                    Op::Jz | Op::Jnz | Op::Jump | Op::Enter | Op::Return
                ) {
                    write!(out, " -> {}", quad.result.number())?;
                } else {
                    write!(out, " -> {:02x?}", quad.result.0)?;
                }
                write!(out, " flags={:#04x}", quad.flags)?;
            }
            writeln!(out)?;
        }
        Ok(())
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    fn error(&self, reason: &'static str) -> Error {
        Error {
            offset: self.offset,
            reason,
        }
    }

    fn require(&self, count: usize, size: usize) -> Result<(), Error> {
        if count > (self.bytes.len() - self.offset) / size {
            return Err(self.error("record count exceeds remaining bytes"));
        }
        Ok(())
    }

    fn take(&mut self, size: usize) -> Result<&'a [u8], Error> {
        if size > self.bytes.len() - self.offset {
            return Err(self.error("truncated field"));
        }
        let start = self.offset;
        self.offset += size;
        Ok(&self.bytes[start..self.offset])
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        self.take(N)?
            .try_into()
            .map_err(|_| self.error("invalid field width"))
    }

    fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn count(&mut self) -> Result<usize, Error> {
        usize::try_from(self.u32()?).map_err(|_| self.error("count exceeds platform capacity"))
    }

    fn symbol(&mut self, anonymous: bool) -> Result<String, Error> {
        let field = self.take(32)?;
        let end = field
            .iter()
            .position(|&byte| byte == 0)
            .ok_or_else(|| self.error("unterminated symbol"))?;
        let name = &field[..end];
        if (!anonymous && name.is_empty()) || !name.iter().all(u8::is_ascii_graphic) {
            return Err(self.error("invalid symbol name"));
        }
        String::from_utf8(name.to_vec()).map_err(|_| self.error("invalid symbol encoding"))
    }

    fn quad(&mut self, code_count: usize) -> Result<Quad, Error> {
        let [op, form, flags, _] = self.array()?;
        let op = Op::decode(op).ok_or_else(|| self.error("unknown opcode"))?;
        let form = Form::decode(form).ok_or_else(|| self.error("unknown operand form"))?;
        let args = [Field(self.array()?), Field(self.array()?)];
        let result = Field(self.array()?);
        if matches!(op, Op::Jz | Op::Jnz | Op::Jump) && result.number() as usize >= code_count {
            return Err(self.error("jump target outside code"));
        }
        Ok(Quad {
            op,
            form,
            flags,
            args,
            result,
        })
    }

    fn site(&mut self, code: &[Quad], expected: Op) -> Result<usize, Error> {
        let ip = self.count()?;
        if code.get(ip).is_some_and(|quad| quad.op == expected) {
            Ok(ip)
        } else {
            Err(self.error("wrong or missing opcode at fixup target"))
        }
    }

    fn global(&mut self, code: &[Quad], relocated: &mut [[bool; 2]]) -> Result<Global, Error> {
        let name = self.symbol(true)?;
        let size = self.u32()?;
        let [export, init] = self.array()?;
        let count = self.count()?;
        let data = if init == 0 {
            None
        } else {
            Some(self.take(size as usize)?.to_vec())
        };
        self.require(count, 6)?;
        let patches = (0..count)
            .map(|_| {
                let arg = match u16::from_le_bytes(self.array()?) {
                    1 => 0,
                    2 => 1,
                    _ => return Err(self.error("invalid relocated operand")),
                };
                let ip = self.count()?;
                let Some(quad) = code.get(ip) else {
                    return Err(self.error("relocation outside code"));
                };
                if quad.args[arg].0[0] != 0 || std::mem::replace(&mut relocated[ip][arg], true) {
                    return Err(self.error("invalid or duplicate global relocation"));
                }
                Ok((ip, arg))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Global {
            name,
            size,
            exported: export != 0,
            data,
            patches,
        })
    }
}
