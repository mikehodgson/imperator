use std::collections::{BTreeMap, HashMap};

use crate::image::{Field, Form, Global, Import, Op, Program, Quad, Symbol};

use super::{
    Diagnostic, Options, Span,
    ir::{Arg, Binary, Expr, ExprKind, Function, Module, Place, PlaceKind, Stmt, Ty},
};

mod wire;

const MAX_QUADS: usize = 500_000;
const MAX_MEMORY: u32 = 16 * 1024 * 1024;
const ZERO: Field = Field([0; 6]);

#[derive(Clone, Copy)]
struct Operand {
    field: Field,
    global: Option<usize>,
    flags: u8,
}

impl Operand {
    const fn location(segment: u8, offset: u32) -> Self {
        let [a, b, c, d] = offset.to_le_bytes();
        Self {
            field: Field([segment, 0, a, b, c, d]),
            global: None,
            flags: 0,
        }
    }

    const fn global(index: usize) -> Self {
        Self {
            global: Some(index),
            ..Self::location(0, 0)
        }
    }

    const fn literal(bits: u32) -> Self {
        Self {
            field: immediate(bits),
            global: None,
            flags: 1,
        }
    }

    fn add_offset(mut self, bytes: u32) -> Self {
        let offset = self.field.offset().wrapping_add(bytes);
        self.field.0[2..].copy_from_slice(&offset.to_le_bytes());
        self
    }

    const fn signed(mut self, ty: Ty) -> Self {
        if matches!(ty, Ty::Int { signed: true, .. }) {
            self.flags |= 0x10;
        }
        self
    }

    const fn indirect(mut self) -> Self {
        self.field.0[1] = 1;
        self
    }

    const fn address(mut self) -> Self {
        self.flags |= 2;
        self
    }
}

const IGNORE: Operand = Operand::location(0, 0);

const fn immediate(value: u32) -> Field {
    let [a, b, c, d] = value.to_le_bytes();
    Field([a, b, c, d, 0, 0])
}

fn form(ty: Ty, span: &Span) -> Result<Form, Diagnostic> {
    Ok(match ty {
        Ty::Int { bytes: 1, .. } => Form::Byte,
        Ty::Int { bytes: 2, .. } => Form::Word,
        Ty::Int { bytes: 4, .. } => Form::Dword,
        Ty::String => Form::String,
        Ty::Void => Form::Void,
        _ => {
            return Err(Diagnostic::new(
                span.clone(),
                "expected a scalar or string operand",
            ));
        }
    })
}

pub(super) fn generate(module: Module, options: Options) -> Result<Vec<u8>, Diagnostic> {
    let Module {
        globals,
        functions,
        span,
    } = module;
    let mut emitter = Emitter {
        code: Vec::new(),
        globals: globals
            .into_iter()
            .map(|g| Global {
                name: g.name,
                size: g.size,
                exported: true,
                data: g.data,
                patches: Vec::new(),
            })
            .collect(),
        strings: HashMap::new(),
        entries: Vec::new(),
        calls: BTreeMap::new(),
        span,
        stack_size: options.stack_size,
    };
    for function in functions {
        emitter.function(function)?;
    }
    emitter.finish(options.heap_size)
}

struct Emitter {
    code: Vec<Quad>,
    globals: Vec<Global>,
    strings: HashMap<Vec<u8>, usize>,
    entries: Vec<Symbol>,
    calls: BTreeMap<String, Vec<usize>>,
    span: Span,
    stack_size: u32,
}

impl Emitter {
    fn quad(
        &mut self,
        op: Op,
        form: Form,
        left: Operand,
        right: Operand,
        result: Field,
    ) -> Result<usize, Diagnostic> {
        let ip = self.code.len();
        if ip == MAX_QUADS {
            return Err(Diagnostic::new(
                self.span.clone(),
                "MEX quad limit exceeded",
            ));
        }
        for (index, operand) in [left, right].into_iter().enumerate() {
            if let Some(global) = operand.global {
                self.globals[global].patches.push((ip, index));
            }
        }
        self.code.push(Quad {
            op,
            form,
            flags: left.flags | ((right.flags & 3) << 2) | ((right.flags & 0x10) << 1),
            args: [left.field, right.field],
            result,
        });
        Ok(ip)
    }

    fn literal_string(&mut self, bytes: &[u8], span: &Span) -> Result<Operand, Diagnostic> {
        if bytes.is_empty() {
            return Ok(Operand { flags: 1, ..IGNORE });
        }
        if let Some(&index) = self.strings.get(bytes) {
            return Ok(Operand {
                flags: 1,
                ..Operand::global(index)
            });
        }
        let length = u16::try_from(bytes.len())
            .map_err(|_| Diagnostic::new(span.clone(), "MEX string literal exceeds 65535 bytes"))?;
        let mut data = length.to_le_bytes().to_vec();
        data.extend_from_slice(bytes);
        let index = self.globals.len();
        self.globals.push(Global {
            name: String::new(),
            size: u32::from(length) + 2,
            exported: false,
            data: Some(data),
            patches: Vec::new(),
        });
        self.strings.insert(bytes.to_vec(), index);
        Ok(Operand {
            flags: 1,
            ..Operand::global(index)
        })
    }

    fn function(&mut self, function: Function) -> Result<(), Diagnostic> {
        let entry = self.quad(Op::Enter, Form::Byte, IGNORE, IGNORE, ZERO)?;
        let is_entry = function.name == "main";
        self.entries.push(Symbol {
            name: function.name,
            entry,
        });
        let mut body = Body {
            emitter: self,
            span: function.span,
            used: function.locals,
            frame: function.locals,
            strings: Vec::new(),
            labels: HashMap::new(),
            jumps: Vec::new(),
            returns: Vec::new(),
        };
        for statement in &function.body {
            body.statement(statement, function.result)?;
            body.used = function.locals;
        }
        body.finish(entry, function.args, is_entry)
    }

    fn finish(self, heap_size: u32) -> Result<Vec<u8>, Diagnostic> {
        let global_size = self
            .globals
            .iter()
            .try_fold(0_u32, |sum, global| sum.checked_add(global.size));
        let Some(global_size) = global_size.filter(|size| {
            size.checked_add(self.stack_size)
                .and_then(|total| total.checked_add(heap_size))
                .is_some_and(|total| total <= MAX_MEMORY - 2)
        }) else {
            return Err(Diagnostic::new(
                self.span,
                "MEX memory exceeds the 16 MiB VM limit",
            ));
        };
        let program = Program {
            heap_size,
            stack_size: self.stack_size,
            global_size,
            code: self.code,
            globals: self.globals,
            functions: self.entries,
            imports: self
                .calls
                .into_iter()
                .map(|(name, sites)| Import { name, sites })
                .collect(),
        };
        wire::encode(&program, &self.span)
    }
}

struct Body<'a> {
    emitter: &'a mut Emitter,
    span: Span,
    used: u32,
    frame: u32,
    strings: Vec<Operand>,
    labels: HashMap<u32, usize>,
    jumps: Vec<(usize, u32)>,
    returns: Vec<usize>,
}

impl Body<'_> {
    fn temp(&mut self, bytes: u32) -> Result<Operand, Diagnostic> {
        self.used = self
            .used
            .checked_add(bytes)
            .filter(|&used| used <= self.emitter.stack_size)
            .ok_or_else(|| {
                Diagnostic::new(self.span.clone(), "MEX function frame exceeds stack size")
            })?;
        self.frame = self.frame.max(self.used);
        Ok(Operand::location(1, self.used.wrapping_neg()))
    }

    fn value_temp(&mut self, ty: Ty) -> Result<Operand, Diagnostic> {
        let result = self.temp(ty.size())?;
        if ty == Ty::String {
            self.strings.push(result);
        }
        Ok(result)
    }

    fn release_strings(&mut self) -> Result<(), Diagnostic> {
        for string in self.strings.drain(..) {
            self.emitter
                .quad(Op::Release, Form::String, string, IGNORE, ZERO)?;
        }
        Ok(())
    }

    fn statement(&mut self, stmt: &Stmt, result: Ty) -> Result<(), Diagnostic> {
        match stmt {
            Stmt::Label(label) => {
                self.labels.insert(*label, self.emitter.code.len());
            }
            Stmt::Jump(label) => self.jump(Op::Jump, Form::Byte, IGNORE, *label)?,
            Stmt::Branch {
                test,
                when_true,
                target,
            } => {
                let operand = self.expression(test)?;
                self.release_strings()?;
                let op = if *when_true { Op::Jnz } else { Op::Jz };
                self.jump(op, form(test.ty, &test.span)?, operand, *target)?;
            }
            Stmt::Store { place, value } => {
                self.store(place, value)?;
            }
            Stmt::Eval(value) => {
                self.expression(value)?;
            }
            Stmt::Return(value) => {
                if let Some(value) = value {
                    let operand = self.expression(value)?;
                    self.assign(form(result, &value.span)?, operand, return_register(result))?;
                }
                self.release_strings()?;
                self.returns.push(
                    self.emitter
                        .quad(Op::Jump, Form::Byte, IGNORE, IGNORE, ZERO)?,
                );
            }
        }
        self.release_strings()
    }

    fn jump(&mut self, op: Op, form: Form, value: Operand, target: u32) -> Result<(), Diagnostic> {
        let ip = self.emitter.quad(op, form, value, IGNORE, ZERO)?;
        self.jumps.push((ip, target));
        Ok(())
    }

    fn finish(self, entry: usize, args: u32, is_entry: bool) -> Result<(), Diagnostic> {
        let error = |message| Diagnostic::new(self.span.clone(), message);
        let stack_args = if is_entry { args.max(6) } else { args };
        if self
            .frame
            .checked_add(8)
            .and_then(|size| size.checked_add(stack_args))
            .is_none_or(|size| size > self.emitter.stack_size)
        {
            return Err(error("MEX function and arguments exceed stack size"));
        }
        let frame = immediate(self.frame);
        let end = self.emitter.quad(
            Op::Return,
            Form::Byte,
            Operand {
                field: immediate(args),
                ..IGNORE
            },
            IGNORE,
            frame,
        )?;
        self.emitter.code[entry].result = frame;
        for (site, label) in self.jumps {
            let &target = self
                .labels
                .get(&label)
                .ok_or_else(|| error("unresolved MEX label"))?;
            self.emitter.code[site].result = immediate(wire::count(target, &self.span)?);
        }
        for site in self.returns {
            self.emitter.code[site].result = immediate(wire::count(end, &self.span)?);
        }
        Ok(())
    }

    fn assign(
        &mut self,
        form: Form,
        source: Operand,
        destination: Operand,
    ) -> Result<(), Diagnostic> {
        let op = if form == Form::String {
            Op::Copy
        } else {
            Op::Assign
        };
        self.emitter.quad(op, form, source, destination, ZERO)?;
        Ok(())
    }

    fn store(&mut self, place: &Place, value: &Expr) -> Result<Operand, Diagnostic> {
        // Calculate normal destination addresses in source order. Character
        // places detach the string, so defer that step until after the RHS.
        let (source, destination) = if let PlaceKind::Character { string, index } = &place.kind {
            let string = self.place(string)?;
            let subscript = self.word_index(index)?;
            let source = self.expression(value)?;
            let destination = self.char_place(string, subscript)?;
            (source, destination)
        } else {
            let destination = self.place(place)?;
            (self.expression(value)?, destination)
        };
        self.assign(form(place.ty, &place.span)?, source, destination)?;
        Ok(destination)
    }

    fn place(&mut self, place: &Place) -> Result<Operand, Diagnostic> {
        Ok(match &place.kind {
            PlaceKind::Global(index) => Operand::global(*index),
            PlaceKind::Frame { offset, indirect } => {
                let slot = Operand::location(1, offset.cast_unsigned());
                if *indirect { slot.indirect() } else { slot }
            }
            PlaceKind::Field { base, offset } => {
                let base = self.place(base)?;
                if base.field.0[1] == 0 {
                    base.add_offset(*offset)
                } else {
                    if *offset > u32::from(u16::MAX) {
                        return Err(Diagnostic::new(
                            place.span.clone(),
                            "MEX field offset exceeds 16 bits",
                        ));
                    }
                    self.displace(base, Operand::literal(*offset))?
                }
            }
            PlaceKind::Index {
                base,
                index,
                lower,
                stride,
            } => {
                let base = self.place(base)?;
                let mut index = self.word_index(index)?;
                if *lower != 0 {
                    let target = self.temp(2)?;
                    self.emitter.quad(
                        Op::Sub,
                        Form::Word,
                        index,
                        Operand::literal(lower.cast_unsigned()),
                        target.field,
                    )?;
                    index = target;
                }
                if *stride != 1 {
                    let target = self.temp(2)?;
                    self.emitter.quad(
                        Op::Mul,
                        Form::Word,
                        index,
                        Operand::literal(*stride),
                        target.field,
                    )?;
                    index = target;
                }
                self.displace(base, index)?
            }
            PlaceKind::Character { string, index } => {
                let string = self.place(string)?;
                let index = self.word_index(index)?;
                self.char_place(string, index)?
            }
        })
    }

    fn displace(&mut self, base: Operand, delta: Operand) -> Result<Operand, Diagnostic> {
        let target = self.temp(6)?;
        self.emitter
            .quad(Op::Add, Form::Word, base.address(), delta, target.field)?;
        Ok(target.indirect())
    }

    fn char_place(&mut self, string: Operand, index: Operand) -> Result<Operand, Diagnostic> {
        let target = self.temp(6)?;
        self.emitter
            .quad(Op::CharPlace, Form::String, string, index, target.field)?;
        Ok(target.indirect())
    }

    fn word_index(&mut self, index: &Expr) -> Result<Operand, Diagnostic> {
        let value = self.expression(index)?;
        self.convert(value, index.ty, Ty::WORD, &index.span)
    }

    fn convert(
        &mut self,
        source: Operand,
        from: Ty,
        to: Ty,
        span: &Span,
    ) -> Result<Operand, Diagnostic> {
        if from.size() == to.size() {
            return Ok(source);
        }
        let op = match (from.size(), to.size()) {
            (1, 2) => Op::B2W,
            (1, 4) => Op::B2D,
            (2, 1) => Op::W2B,
            (2, 4) => Op::W2D,
            (4, 1) => Op::D2B,
            (4, 2) => Op::D2W,
            _ => return Err(Diagnostic::new(span.clone(), "invalid MEX conversion")),
        };
        let target = self.temp(to.size())?;
        self.emitter.quad(
            op,
            form(from, span)?,
            source.signed(from),
            IGNORE,
            target.field,
        )?;
        Ok(target)
    }

    fn read_place(&mut self, place: &Place) -> Result<Operand, Diagnostic> {
        if let PlaceKind::Character { string, index } = &place.kind {
            let string = self.place(string)?;
            let index = self.word_index(index)?;
            let target = self.temp(1)?;
            self.emitter
                .quad(Op::CharRead, Form::String, string, index, target.field)?;
            Ok(target)
        } else {
            self.place(place)
        }
    }

    fn expression(&mut self, expr: &Expr) -> Result<Operand, Diagnostic> {
        Ok(match &expr.kind {
            ExprKind::Number(bits) => Operand::literal(*bits),
            ExprKind::String(bytes) => self.emitter.literal_string(bytes, &expr.span)?,
            ExprKind::Load(place) => self.read_place(place)?,
            ExprKind::Assign { place, value } => self.store(place, value)?,
            ExprKind::Convert(value) | ExprKind::Cast(value) => {
                let operand = self.expression(value)?;
                self.convert(operand, value.ty, expr.ty, &expr.span)?
            }
            ExprKind::Negate(value) => {
                let operand = self.expression(value)?;
                let target = self.temp(expr.ty.size())?;
                self.emitter.quad(
                    Op::Sub,
                    form(value.ty, &value.span)?,
                    Operand::literal(0),
                    operand,
                    target.field,
                )?;
                target
            }
            ExprKind::Binary { op, left, right } => self.binary(expr, *op, left, right)?,
            ExprKind::Call { name, args } => self.call(name, args, expr.ty, &expr.span)?,
            ExprKind::Variadic(invocations) => self.variadic(invocations, expr.ty, &expr.span)?,
        })
    }

    fn binary(
        &mut self,
        expr: &Expr,
        op: Binary,
        left: &Expr,
        right: &Expr,
    ) -> Result<Operand, Diagnostic> {
        let a = self.prepare_operand(left)?;
        let b = self.prepare_operand(right)?;
        let a = self.coerce_operand(left, a)?.signed(left.ty);
        let b = self.coerce_operand(right, b)?.signed(right.ty);
        let form = form(left.ty, &left.span)?;
        let target = self.value_temp(expr.ty)?;
        if op == Binary::BitXor {
            let both = self.temp(expr.ty.size())?;
            let either = self.temp(expr.ty.size())?;
            self.emitter.quad(Op::Band, form, a, b, both.field)?;
            self.emitter.quad(Op::Bor, form, a, b, either.field)?;
            self.emitter
                .quad(Op::Sub, form, either, both, target.field)?;
        } else {
            let op = binary_op(op, form)
                .ok_or_else(|| Diagnostic::new(expr.span.clone(), "invalid MEX binary operator"))?;
            self.emitter.quad(op, form, a, b, target.field)?;
        }
        Ok(target)
    }

    fn call(
        &mut self,
        name: &str,
        args: &[Arg],
        result: Ty,
        span: &Span,
    ) -> Result<Operand, Diagnostic> {
        let evaluated = args
            .iter()
            .map(|arg| self.prepare_argument(arg))
            .collect::<Result<Vec<_>, _>>()?;
        for (arg, value) in args.iter().zip(evaluated).rev() {
            self.push_argument(arg, value)?;
        }
        self.invoke(name)?;
        self.capture_return(result, span)
    }

    fn prepare_argument(&mut self, arg: &Arg) -> Result<Operand, Diagnostic> {
        match arg {
            Arg::Value(value) => self.prepare_operand(value),
            Arg::Ref(place) => Ok(self.place(place)?.address()),
        }
    }

    fn push_argument(&mut self, arg: &Arg, operand: Operand) -> Result<(), Diagnostic> {
        let (op, form, value) = match arg {
            Arg::Value(value) => (
                Op::Arg,
                form(value.ty, &value.span)?,
                self.coerce_operand(value, operand)?,
            ),
            Arg::Ref(_) => (Op::Ref, Form::Address, operand),
        };
        self.emitter.quad(op, form, value, IGNORE, ZERO)?;
        Ok(())
    }

    fn prepare_operand(&mut self, expr: &Expr) -> Result<Operand, Diagnostic> {
        // Implicit widening follows operand evaluation; an explicit cast is
        // part of evaluation and cannot be moved across a side effect.
        if let ExprKind::Convert(value) = &expr.kind {
            self.expression(value)
        } else {
            self.expression(expr)
        }
    }

    fn coerce_operand(&mut self, expr: &Expr, operand: Operand) -> Result<Operand, Diagnostic> {
        Ok(match &expr.kind {
            ExprKind::Convert(value) => self.convert(operand, value.ty, expr.ty, &expr.span)?,
            _ => operand,
        })
    }

    fn variadic(
        &mut self,
        invocations: &[(String, Arg)],
        result: Ty,
        span: &Span,
    ) -> Result<Operand, Diagnostic> {
        let evaluated = invocations
            .iter()
            .map(|(_, arg)| self.prepare_argument(arg))
            .collect::<Result<Vec<_>, _>>()?;
        for ((name, arg), value) in invocations.iter().zip(evaluated) {
            self.push_argument(arg, value)?;
            self.invoke(name)?;
        }
        self.capture_return(result, span)
    }

    fn capture_return(&mut self, result: Ty, span: &Span) -> Result<Operand, Diagnostic> {
        if result == Ty::Void {
            return Ok(IGNORE);
        }
        let target = self.value_temp(result)?;
        self.assign(form(result, span)?, return_register(result), target)?;
        Ok(target)
    }

    fn invoke(&mut self, name: &str) -> Result<(), Diagnostic> {
        let ip = self
            .emitter
            .quad(Op::Call, Form::Byte, IGNORE, IGNORE, ZERO)?;
        self.emitter
            .calls
            .entry(name.to_owned())
            .or_default()
            .push(ip);
        Ok(())
    }
}

const fn return_register(ty: Ty) -> Operand {
    Operand::location(2, 1000 * ty.size())
}

const fn binary_op(op: Binary, form: Form) -> Option<Op> {
    Some(match (op, form) {
        (Binary::Add, Form::String) => Op::Concat,
        (Binary::Le, Form::String) => Op::Sle,
        (Binary::Lt, Form::String) => Op::Slt,
        (Binary::Eq, Form::String) => Op::Seq,
        (Binary::Ne, Form::String) => Op::Sne,
        (Binary::Ge, Form::String) => Op::Sge,
        (Binary::Gt, Form::String) => Op::Sgt,
        (_, Form::String) | (Binary::BitXor, _) => return None,
        (Binary::Add, _) => Op::Add,
        (Binary::Sub, _) => Op::Sub,
        (Binary::Mul, _) => Op::Mul,
        (Binary::Div, _) => Op::Div,
        (Binary::Rem, _) => Op::Rem,
        (Binary::Le, _) => Op::Le,
        (Binary::Lt, _) => Op::Lt,
        (Binary::Eq, _) => Op::Eq,
        (Binary::Ne, _) => Op::Ne,
        (Binary::Ge, _) => Op::Ge,
        (Binary::Gt, _) => Op::Gt,
        (Binary::Or, _) => Op::Or,
        (Binary::And, _) => Op::And,
        (Binary::Shr, _) => Op::Shr,
        (Binary::Shl, _) => Op::Shl,
        (Binary::BitAnd, _) => Op::Band,
        (Binary::BitOr, _) => Op::Bor,
    })
}
