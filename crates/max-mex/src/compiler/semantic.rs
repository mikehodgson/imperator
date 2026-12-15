//! Resolve a MEX unit and lower it to sized operands and explicit control flow.

use std::{collections::HashMap, path::Path, sync::Arc};

use super::{Diagnostic, Span, ir, syntax as ast};

mod expressions;
mod statements;
#[cfg(test)]
mod tests;

type Result<T> = std::result::Result<T, Diagnostic>;

#[derive(Clone, PartialEq, Eq)]
enum Type {
    Scalar(ir::Ty),
    Struct(usize, u32),
    Array {
        lower: u32,
        upper: Option<u32>,
        element: Box<Self>,
        size: Option<u32>,
    },
}

impl Type {
    fn ir(&self) -> ir::Ty {
        match self {
            Self::Scalar(ty) => *ty,
            Self::Struct(_, size) => ir::Ty::Aggregate(*size),
            Self::Array { size, .. } => ir::Ty::Aggregate(size.unwrap_or_default()),
        }
    }

    fn size(&self) -> Option<u32> {
        match self {
            Self::Array { size, .. } => *size,
            _ => Some(self.ir().size()),
        }
    }

    fn takes_address(&self) -> bool {
        matches!(self, Self::Struct(..) | Self::Array { .. })
    }

    fn accepts(&self, source: &Self) -> bool {
        if self == source {
            return true;
        }
        match (self, source) {
            (
                Self::Array {
                    lower,
                    upper: None,
                    element,
                    ..
                },
                Self::Array {
                    lower: given_lower,
                    element: given_element,
                    ..
                },
            ) => lower == given_lower && element == given_element,
            _ => false,
        }
    }
}

struct Variable {
    ty: Type,
    location: Location,
}

#[derive(Clone, Copy)]
enum Location {
    Global(usize),
    Frame { offset: i32, indirect: bool },
}

struct Field {
    ty: Type,
    offset: u32,
}

#[derive(Default)]
struct Layout {
    name: String,
    size: Option<u32>,
    fields: HashMap<String, Field>,
}

#[derive(Clone, PartialEq, Eq)]
struct Parameter {
    ty: Type,
    by_ref: bool,
}

#[derive(Clone, PartialEq, Eq)]
struct Signature {
    params: Vec<Parameter>,
    result: ir::Ty,
    variadic: bool,
}

struct FunctionEntry {
    signature: Signature,
    defined: bool,
}

enum Symbol {
    Variable(Variable),
    Field(Field),
    Struct(usize),
    Function(FunctionEntry),
    Label(u32),
}

#[derive(Default)]
struct Scope<'a> {
    names: HashMap<String, Symbol>,
    pending: Vec<(usize, &'a ast::Name)>,
}

struct Checker<'a> {
    scopes: Vec<Scope<'a>>,
    layouts: Vec<Layout>,
    module: ir::Module,
    frame: Frame,
}

struct Frame {
    bytes: i32,
    peak: i32,
    next_label: u32,
    body: Vec<ir::Stmt>,
    result: ir::Ty,
}

impl Frame {
    fn new(result: ir::Ty) -> Self {
        Self {
            bytes: 0,
            peak: 0,
            next_label: 0,
            body: Vec::new(),
            result,
        }
    }

    fn label(&mut self) -> u32 {
        let label = self.next_label;
        self.next_label += 1;
        label
    }

    fn reserve(&mut self, size: u32, span: &Span) -> Result<Location> {
        self.bytes = i32::try_from(size)
            .ok()
            .and_then(|size| self.bytes.checked_add(size))
            .ok_or_else(|| error(span, "function frame is too large"))?;
        self.peak = self.peak.max(self.bytes);
        Ok(Location::Frame {
            offset: -self.bytes,
            indirect: false,
        })
    }
}

enum Storage<'a> {
    Global,
    Local,
    Field(&'a mut u32),
}

pub(crate) fn check(unit: &ast::Unit) -> Result<ir::Module> {
    let span = match unit.items.first() {
        Some(ast::Item::Decl(decl)) => decl.span.clone(),
        Some(ast::Item::Function(function)) => function.name.span.clone(),
        None => Span {
            path: Arc::from(Path::new("<input>")),
            line: 1,
            column: 1,
        },
    };
    let mut checker = Checker {
        scopes: vec![Scope::default()],
        layouts: Vec::new(),
        module: ir::Module {
            globals: Vec::new(),
            functions: Vec::new(),
            span,
        },
        frame: Frame::new(ir::Ty::Void),
    };
    for item in &unit.items {
        match item {
            ast::Item::Decl(decl) => {
                checker.declaration(decl, Storage::Global)?;
            }
            ast::Item::Function(function) => checker.function(function)?,
        }
    }
    Ok(checker.module)
}

impl<'a> Checker<'a> {
    fn lookup(&self, name: &str) -> Option<&Symbol> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.names.get(name))
    }

    fn scope(&mut self) -> &mut Scope<'a> {
        let last = self.scopes.len() - 1;
        &mut self.scopes[last]
    }

    fn define(&mut self, name: &ast::Name, symbol: Symbol) -> Result<()> {
        use std::collections::hash_map::Entry;
        match self.scope().names.entry(name.text.clone()) {
            Entry::Vacant(slot) => {
                slot.insert(symbol);
                Ok(())
            }
            Entry::Occupied(_) => Err(error(
                &name.span,
                format!("duplicate declaration of '{}'", name.text),
            )),
        }
    }

    fn ty(&self, ty: &ast::Type) -> Result<Type> {
        let result = match &ty.kind {
            ast::TypeKind::Integer { width, signed } => Type::Scalar(integer(*width, *signed)),
            ast::TypeKind::String => Type::Scalar(ir::Ty::String),
            ast::TypeKind::Void => Type::Scalar(ir::Ty::Void),
            ast::TypeKind::Struct(name) => {
                let Some(Symbol::Struct(id)) = self.lookup(&name.text) else {
                    return Err(error(
                        &name.span,
                        format!("unknown structure type '{}'", name.text),
                    ));
                };
                let size = self.layouts[*id]
                    .size
                    .ok_or_else(|| error(&name.span, "recursive structure has no finite layout"))?;
                Type::Struct(*id, size)
            }
            ast::TypeKind::Array {
                lower,
                upper,
                element,
            } => {
                if *lower > 32767 || upper.is_some_and(|upper| upper < *lower || upper > 32767) {
                    return Err(error(
                        &ty.span,
                        "invalid array range (expected ordered bounds in 0..32767)",
                    ));
                }
                let element = self.ty(element)?;
                let stride = storable(&element, &ty.span)?;
                let size = upper
                    .map(|upper| {
                        (upper - lower + 1).checked_mul(stride).ok_or_else(|| {
                            error(&ty.span, "array layout exceeds the address space")
                        })
                    })
                    .transpose()?;
                Type::Array {
                    lower: *lower,
                    upper: *upper,
                    element: Box::new(element),
                    size,
                }
            }
        };
        Ok(result)
    }

    fn declaration(&mut self, decl: &ast::Decl, mut storage: Storage<'_>) -> Result<()> {
        match &decl.kind {
            ast::DeclKind::Variables {
                ty: written_ty,
                variables,
            } => {
                let ty = self.ty(written_ty)?;
                let size = storable(&ty, &written_ty.span)?;
                for variable in variables {
                    let name = &variable.name;
                    if let Some(init) = &variable.initializer {
                        return Err(error(
                            &init.span,
                            "MEX declarations do not take initializers",
                        ));
                    }
                    if let Storage::Field(field_size) = &mut storage {
                        let offset = **field_size;
                        **field_size = offset.checked_add(size).ok_or_else(|| {
                            error(&name.span, "structure layout exceeds the address space")
                        })?;
                        self.define(
                            name,
                            Symbol::Field(Field {
                                ty: ty.clone(),
                                offset,
                            }),
                        )?;
                        continue;
                    }
                    let location = if matches!(storage, Storage::Global) {
                        let location = Location::Global(self.module.globals.len());
                        self.module.globals.push(ir::Global {
                            name: name.text.clone(),
                            size,
                            data: None,
                        });
                        location
                    } else {
                        self.frame.reserve(size, &name.span)?
                    };
                    self.define(
                        name,
                        Symbol::Variable(Variable {
                            ty: ty.clone(),
                            location,
                        }),
                    )?;
                }
            }
            ast::DeclKind::Struct { name, fields } => {
                let id = self.layouts.len();
                self.define(name, Symbol::Struct(id))?;
                self.layouts.push(Layout::default());
                self.scopes.push(Scope::default());
                let mut size = 0;
                for field in fields {
                    self.declaration(field, Storage::Field(&mut size))?;
                }
                let names = std::mem::take(&mut self.scope().names);
                self.scopes.pop();
                self.layouts[id] = Layout {
                    name: name.text.clone(),
                    size: Some(size),
                    fields: names
                        .into_iter()
                        .filter_map(|(name, symbol)| match symbol {
                            Symbol::Field(field) => Some((name, field)),
                            _ => None,
                        })
                        .collect(),
                };
            }
        }
        Ok(())
    }

    fn function(&mut self, function: &'a ast::Function) -> Result<()> {
        let name = &function.name;
        let result = self.ty(&function.return_type)?;
        if result.takes_address() {
            return Err(error(
                &function.return_type.span,
                "aggregate return types are not supported",
            ));
        }
        let result = result.ir();
        let mut params = Vec::new();
        for param in &function.params {
            let ty = self.ty(&param.ty)?;
            if ty.ir() == ir::Ty::Void && !param.by_ref {
                return Err(error(&param.ty.span, "a void parameter requires 'ref'"));
            }
            params.push(Parameter {
                ty,
                by_ref: param.by_ref,
            });
        }
        if function.variadic && (!params.is_empty() || function.body.is_some()) {
            return Err(error(
                &name.span,
                "ellipsis dispatch must be declared in a prototype without fixed parameters",
            ));
        }
        let signature = Signature {
            params,
            result,
            variadic: function.variadic,
        };
        let defined = function.body.is_some();
        match self.scope().names.get_mut(&name.text) {
            Some(Symbol::Function(previous)) => {
                if previous.signature != signature {
                    return Err(error(
                        &name.span,
                        format!("signature of '{}' does not match its prototype", name.text),
                    ));
                }
                if previous.defined && defined {
                    return Err(error(
                        &name.span,
                        format!("duplicate body for '{}'", name.text),
                    ));
                }
                previous.defined |= defined;
            }
            _ => self.define(
                name,
                Symbol::Function(FunctionEntry {
                    signature: signature.clone(),
                    defined,
                }),
            )?,
        }
        self.scopes.push(Scope::default());
        let mut offset = 8_i32;
        for (written, argument) in function.params.iter().zip(signature.params) {
            let indirect = argument.by_ref || argument.ty.takes_address();
            let location = Location::Frame { offset, indirect };
            let width = if indirect { 6 } else { argument.ty.ir().size() };
            offset = offset.checked_add_unsigned(width).ok_or_else(|| {
                error(&written.span, "function arguments exceed the address space")
            })?;
            self.define(
                &written.name,
                Symbol::Variable(Variable {
                    ty: argument.ty,
                    location,
                }),
            )?;
        }
        if let Some(block) = &function.body {
            self.frame = Frame::new(result);
            self.block(block)?;
            self.close_scope(true)?;
            self.module.functions.push(ir::Function {
                name: name.text.clone(),
                locals: self.frame.peak.unsigned_abs(),
                args: (offset - 8).unsigned_abs(),
                result,
                body: std::mem::take(&mut self.frame.body),
                span: name.span.clone(),
            });
        } else {
            self.scopes.pop();
        }
        Ok(())
    }

    fn block(&mut self, block: &'a ast::Block) -> Result<()> {
        for decl in &block.declarations {
            self.declaration(decl, Storage::Local)?;
        }
        for stmt in &block.statements {
            self.statement(stmt)?;
        }
        Ok(())
    }

    fn close_scope(&mut self, function_end: bool) -> Result<()> {
        let pending = std::mem::take(&mut self.scope().pending);
        let mut unresolved = Vec::new();
        for (at, name) in pending {
            match self.lookup(&name.text) {
                Some(Symbol::Label(target)) => self.frame.body[at] = ir::Stmt::Jump(*target),
                Some(_) => {
                    return Err(error(&name.span, format!("'{}' is not a label", name.text)));
                }
                None if function_end => {
                    return Err(error(
                        &name.span,
                        format!("undefined label '{}'", name.text),
                    ));
                }
                None => unresolved.push((at, name)),
            }
        }
        self.scopes.pop();
        self.scope().pending.extend(unresolved);
        Ok(())
    }
}

fn storable(ty: &Type, span: &Span) -> Result<u32> {
    if ty.ir() == ir::Ty::Void {
        return Err(error(
            span,
            "a variable or aggregate element cannot have type void",
        ));
    }
    ty.size()
        .ok_or_else(|| error(span, "an array in storage must have an upper bound"))
}

fn integer(width: ast::Width, signed: bool) -> ir::Ty {
    let bytes = match width {
        ast::Width::Char => 1,
        ast::Width::Int => 2,
        ast::Width::Long => 4,
    };
    ir::Ty::Int { bytes, signed }
}

fn error(span: &Span, message: impl Into<String>) -> Diagnostic {
    Diagnostic::new(span.clone(), message)
}
