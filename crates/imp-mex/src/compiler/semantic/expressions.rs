use std::cmp::Ordering;

use super::{
    Checker, Location, Result, Signature, Symbol, Type, ast, error, integer, ir, storable,
};
use crate::compiler::Span;

impl Checker<'_> {
    pub(super) fn expression(&self, expr: &ast::Expr) -> Result<ir::Expr> {
        let span = &expr.span;
        let (kind, ty) = match &expr.kind {
            ast::ExprKind::Integer { width, value } => {
                let signed = match width {
                    ast::Width::Char => *value < 128,
                    ast::Width::Int => *value < 32768,
                    ast::Width::Long => true,
                };
                (ir::ExprKind::Number(*value), integer(*width, signed))
            }
            ast::ExprKind::String(bytes) => {
                let bytes = bytes.split(|byte| *byte == 0).next().unwrap_or_default();
                if u16::try_from(bytes.len()).is_err() {
                    return Err(error(
                        span,
                        "string literal exceeds the 65535-byte VM limit",
                    ));
                }
                (ir::ExprKind::String(bytes.to_vec()), ir::Ty::String)
            }
            ast::ExprKind::Name(_) | ast::ExprKind::Index { .. } | ast::ExprKind::Field { .. } => {
                let (place, _) = self.place(expr)?;
                let ty = place.ty;
                (ir::ExprKind::Load(place), ty)
            }
            ast::ExprKind::SizeOf(ty) => {
                let size = self
                    .ty(ty)?
                    .size()
                    .ok_or_else(|| error(&ty.span, "sizeof requires a statically sized type"))?;
                (
                    ir::ExprKind::Number(size & u32::from(u16::MAX)),
                    ir::Ty::WORD,
                )
            }
            ast::ExprKind::Cast {
                ty: written_ty,
                value,
            } => {
                let ty = self.ty(written_ty)?;
                let value = self.expression(value)?;
                if ty.ir() == ir::Ty::Void || ty.takes_address() {
                    return Err(error(&written_ty.span, "cast requires a scalar type"));
                }
                return conversion(value, ty.ir(), ir::ExprKind::Cast);
            }
            ast::ExprKind::Negate(value) => {
                let value = self.expression(value)?;
                let ir::Ty::Int { bytes, .. } = value.ty else {
                    return Err(error(span, "unary minus requires an integer"));
                };
                let kind = if let ir::ExprKind::Number(bits) = value.kind {
                    ir::ExprKind::Number(mask(bits.wrapping_neg(), bytes))
                } else {
                    ir::ExprKind::Negate(Box::new(value))
                };
                (
                    kind,
                    ir::Ty::Int {
                        bytes,
                        signed: true,
                    },
                )
            }
            ast::ExprKind::Binary { op, left, right } => {
                let left = self.expression(left)?;
                let right = self.expression(right)?;
                binary(*op, left, right, span)?
            }
            ast::ExprKind::Call { callee, args } => self.call(callee, args)?,
            ast::ExprKind::Assign { target, value } => {
                let (place, value) = self.assignment(target, value)?;
                let ty = place.ty;
                (
                    ir::ExprKind::Assign {
                        place: Box::new(place),
                        value: Box::new(value),
                    },
                    ty,
                )
            }
        };
        Ok(ir::Expr {
            kind,
            ty,
            span: span.clone(),
        })
    }

    pub(super) fn assignment(
        &self,
        target: &ast::Expr,
        value: &ast::Expr,
    ) -> Result<(ir::Place, ir::Expr)> {
        let (place, _) = self.place(target)?;
        if matches!(place.ty, ir::Ty::Aggregate(_) | ir::Ty::Void) {
            return Err(error(
                &target.span,
                "assignment requires a scalar or string destination",
            ));
        }
        let value = convert(self.expression(value)?, place.ty)?;
        Ok((place, value))
    }

    fn call(&self, callee: &ast::Name, args: &[ast::Expr]) -> Result<(ir::ExprKind, ir::Ty)> {
        let signature = self.signature(callee)?;
        let kind = if signature.variadic {
            ir::ExprKind::Variadic(
                args.iter()
                    .map(|arg| self.dispatch(callee, arg))
                    .collect::<Result<Vec<_>>>()?,
            )
        } else {
            ir::ExprKind::Call {
                name: callee.text.clone(),
                args: self.arguments(callee, args, signature)?,
            }
        };
        Ok((kind, signature.result))
    }

    fn dispatch(&self, callee: &ast::Name, arg: &ast::Expr) -> Result<(String, ir::Arg)> {
        let value = self.expression(arg)?;
        let ty = match value.ty {
            ir::Ty::Void => {
                return Err(error(
                    &arg.span,
                    "an ellipsis argument cannot have type void",
                ));
            }
            ir::Ty::Aggregate(_) => self.place(arg)?.1,
            ty => Type::Scalar(ty),
        };
        let suffix = self
            .type_suffix(&ty)
            .to_ascii_uppercase()
            .replace(['.', ' ', '[', ']'], "_");
        let name = format!("__{}{suffix}", callee.text);
        let incompatible = || {
            error(
                &arg.span,
                format!("ellipsis dispatch requires a compatible declaration of '{name}'"),
            )
        };
        let Some(Symbol::Function(handler)) = self.lookup(&name) else {
            return Err(incompatible());
        };
        let [param] = handler.signature.params.as_slice() else {
            return Err(incompatible());
        };
        let argument = if param.by_ref || param.ty.takes_address() {
            let (place, ty) = self.reference(arg)?;
            if param.ty.ir() != ir::Ty::Void && !param.ty.accepts(&ty) {
                return Err(incompatible());
            }
            ir::Arg::Ref(place)
        } else {
            let expected = param.ty.ir();
            if expected != value.ty
                && !(integral(expected) && integral(value.ty) && expected.size() == value.ty.size())
            {
                return Err(incompatible());
            }
            ir::Arg::Value(value)
        };
        Ok((name, argument))
    }

    fn type_suffix(&self, ty: &Type) -> String {
        match ty {
            Type::Struct(id, _) => format!("struct {}", self.layouts[*id].name),
            Type::Scalar(ir::Ty::Int {
                bytes: 1,
                signed: true,
            }) => "char".to_owned(),
            Type::Scalar(scalar) => type_name(*scalar).to_owned(),
            Type::Array {
                lower,
                upper: Some(upper),
                element,
                ..
            } => {
                format!("array[{lower}..{upper}] of {}", self.type_suffix(element))
            }
            Type::Array {
                lower,
                upper: None,
                element,
                ..
            } => {
                format!("array [{lower}..] of {}", self.type_suffix(element))
            }
        }
    }

    fn signature(&self, callee: &ast::Name) -> Result<&Signature> {
        match self.lookup(&callee.text) {
            Some(Symbol::Function(entry)) => Ok(&entry.signature),
            Some(_) => Err(error(
                &callee.span,
                format!("'{}' is not a function", callee.text),
            )),
            None => Err(error(
                &callee.span,
                format!("call to '{}' without a declaration", callee.text),
            )),
        }
    }

    fn arguments(
        &self,
        callee: &ast::Name,
        args: &[ast::Expr],
        signature: &Signature,
    ) -> Result<Vec<ir::Arg>> {
        if args.len() != signature.params.len() {
            return Err(error(
                &callee.span,
                format!(
                    "'{}' expects {} arguments, got {}",
                    callee.text,
                    signature.params.len(),
                    args.len()
                ),
            ));
        }
        let mut checked = Vec::new();
        for (i, (arg, param)) in args.iter().zip(&signature.params).enumerate() {
            if param.by_ref || param.ty.takes_address() {
                let (place, ty) = self.reference(arg)?;
                if param.ty.ir() != ir::Ty::Void && !param.ty.accepts(&ty) {
                    return Err(error(
                        &arg.span,
                        format!(
                            "argument {} of '{}' has the wrong reference type",
                            i + 1,
                            callee.text
                        ),
                    ));
                }
                checked.push(ir::Arg::Ref(place));
            } else {
                checked.push(ir::Arg::Value(convert(
                    self.expression(arg)?,
                    param.ty.ir(),
                )?));
            }
        }
        Ok(checked)
    }

    fn reference(&self, expr: &ast::Expr) -> Result<(ir::Place, Type)> {
        let (place, ty) = if let ast::ExprKind::Cast { ty, value } = &expr.kind {
            let ty = self.ty(ty)?;
            let (mut place, original_ty) = self.reference(value)?;
            if ty != original_ty
                && !(integral(ty.ir()) && integral(place.ty) && ty.ir().size() == place.ty.size())
            {
                return Err(error(
                    &expr.span,
                    "a reference argument cannot bind to a value-changing cast",
                ));
            }
            place.ty = ty.ir();
            (place, ty)
        } else {
            self.place(expr)?
        };
        if matches!(place.kind, ir::PlaceKind::Character { .. }) {
            return Err(error(
                &expr.span,
                "a string character is not an addressable reference argument",
            ));
        }
        Ok((place, ty))
    }

    fn place(&self, expr: &ast::Expr) -> Result<(ir::Place, Type)> {
        let span = &expr.span;
        let (kind, ty) = match &expr.kind {
            ast::ExprKind::Name(name) => {
                let var = match self.lookup(&name.text) {
                    Some(Symbol::Variable(var)) => var,
                    Some(_) => {
                        return Err(error(
                            &name.span,
                            format!("'{}' is not a variable", name.text),
                        ));
                    }
                    None => {
                        return Err(error(
                            &name.span,
                            format!("undefined variable '{}'", name.text),
                        ));
                    }
                };
                let kind = match var.location {
                    Location::Global(id) => ir::PlaceKind::Global(id),
                    Location::Frame { offset, indirect } => {
                        ir::PlaceKind::Frame { offset, indirect }
                    }
                };
                (kind, var.ty.clone())
            }
            ast::ExprKind::Field { base, field } => {
                let (base, Type::Struct(id, _)) = self.place(base)? else {
                    return Err(error(&field.span, "field selection requires a structure"));
                };
                let Some(member) = self.layouts[id].fields.get(&field.text) else {
                    return Err(error(
                        &field.span,
                        format!("structure has no field '{}'", field.text),
                    ));
                };
                (
                    ir::PlaceKind::Field {
                        base: Box::new(base),
                        offset: member.offset,
                    },
                    member.ty.clone(),
                )
            }
            ast::ExprKind::Index { base, index } => {
                let (base, ty) = self.place(base)?;
                let index = self.expression(index)?;
                if !integral(index.ty) {
                    return Err(error(&index.span, "a subscript must be an integer"));
                }
                match ty {
                    Type::Array { lower, element, .. } => {
                        let stride = storable(&element, span)?;
                        let lower = lower.cast_signed();
                        let index = Box::new(convert(index, ir::Ty::WORD)?);
                        (
                            ir::PlaceKind::Index {
                                base: Box::new(base),
                                index,
                                lower,
                                stride,
                            },
                            *element,
                        )
                    }
                    Type::Scalar(ir::Ty::String) => (
                        ir::PlaceKind::Character {
                            string: Box::new(base),
                            index: Box::new(convert(
                                index,
                                ir::Ty::Int {
                                    bytes: 2,
                                    signed: false,
                                },
                            )?),
                        },
                        Type::Scalar(ir::Ty::Int {
                            bytes: 1,
                            signed: true,
                        }),
                    ),
                    _ => return Err(error(span, "subscript requires an array or string")),
                }
            }
            _ => {
                return Err(error(
                    span,
                    "an assignable variable, field, or subscript is required",
                ));
            }
        };
        Ok((
            ir::Place {
                kind,
                ty: ty.ir(),
                span: span.clone(),
            },
            ty,
        ))
    }
}

fn binary(
    op: ast::BinaryOp,
    left: ir::Expr,
    right: ir::Expr,
    span: &Span,
) -> Result<(ir::ExprKind, ir::Ty)> {
    use ast::BinaryOp as Op;
    let comparison = matches!(op, Op::Le | Op::Lt | Op::Eq | Op::Ne | Op::Ge | Op::Gt);
    let logical = matches!(op, Op::And | Op::Or);
    let operand = match (left.ty, right.ty) {
        (ir::Ty::String, ir::Ty::String) if op == Op::Add || comparison => ir::Ty::String,
        (
            ir::Ty::Int {
                bytes: l,
                signed: ls,
            },
            ir::Ty::Int {
                bytes: r,
                signed: rs,
            },
        ) => match l.cmp(&r) {
            Ordering::Greater => left.ty,
            Ordering::Less => right.ty,
            Ordering::Equal => ir::Ty::Int {
                bytes: l,
                signed: ls || rs,
            },
        },
        _ => {
            return Err(error(
                span,
                "operator requires compatible integers or supported string operands",
            ));
        }
    };
    let ty = if comparison || logical {
        ir::Ty::WORD
    } else {
        operand
    };
    let op = match op {
        Op::Add => ir::Binary::Add,
        Op::Sub => ir::Binary::Sub,
        Op::Mul => ir::Binary::Mul,
        Op::Div => ir::Binary::Div,
        Op::Mod => ir::Binary::Rem,
        Op::Le => ir::Binary::Le,
        Op::Lt => ir::Binary::Lt,
        Op::Eq => ir::Binary::Eq,
        Op::Ne => ir::Binary::Ne,
        Op::Ge => ir::Binary::Ge,
        Op::Gt => ir::Binary::Gt,
        Op::And => ir::Binary::And,
        Op::Or => ir::Binary::Or,
        Op::Shr => ir::Binary::Shr,
        Op::Shl => ir::Binary::Shl,
        Op::BitAnd => ir::Binary::BitAnd,
        Op::BitOr => ir::Binary::BitOr,
    };
    Ok((
        ir::ExprKind::Binary {
            op,
            left: Box::new(convert(left, operand)?),
            right: Box::new(convert(right, operand)?),
        },
        ty,
    ))
}

pub(super) fn convert(value: ir::Expr, target: ir::Ty) -> Result<ir::Expr> {
    conversion(value, target, ir::ExprKind::Convert)
}

fn conversion(
    value: ir::Expr,
    target: ir::Ty,
    node: fn(Box<ir::Expr>) -> ir::ExprKind,
) -> Result<ir::Expr> {
    if value.ty == target && (integral(target) || target == ir::Ty::String) {
        return Ok(value);
    }
    let (
        ir::Ty::Int {
            bytes: source_bytes,
            signed,
        },
        ir::Ty::Int {
            bytes: target_bytes,
            ..
        },
    ) = (value.ty, target)
    else {
        return Err(error(
            &value.span,
            format!(
                "cannot convert {} to {}",
                type_name(value.ty),
                type_name(target)
            ),
        ));
    };
    let span = value.span.clone();
    let kind = if let ir::ExprKind::Number(bits) = value.kind {
        let bits = if signed && source_bytes < target_bytes {
            let sign = 1 << (u32::from(source_bytes) * 8 - 1);
            (bits ^ sign).wrapping_sub(sign)
        } else {
            bits
        };
        ir::ExprKind::Number(mask(bits, target_bytes))
    } else {
        node(Box::new(value))
    };
    Ok(ir::Expr {
        kind,
        ty: target,
        span,
    })
}

fn mask(bits: u32, bytes: u8) -> u32 {
    bits & (u32::MAX >> (32 - u32::from(bytes) * 8))
}

pub(super) fn integral(ty: ir::Ty) -> bool {
    matches!(ty, ir::Ty::Int { .. })
}

fn type_name(ty: ir::Ty) -> &'static str {
    match ty {
        ir::Ty::Int { bytes, signed } => match (bytes, signed) {
            (1, true) => "signed char",
            (1, false) => "unsigned char",
            (2, true) => "int",
            (2, false) => "unsigned int",
            (4, true) => "long",
            (4, false) => "unsigned long",
            _ => "integer",
        },
        ir::Ty::String => "string",
        ir::Ty::Void => "void",
        ir::Ty::Aggregate(_) => "aggregate",
    }
}
