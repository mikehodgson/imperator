use std::{collections::VecDeque, path::Path};

use super::{
    Diagnostic, Span,
    source::{self, Kind, Symbol as S, Token},
    syntax::{
        BinaryOp, Block, Decl, DeclKind, Expr, ExprKind, Function, Item, Name, Param, Stmt,
        StmtKind, Type, TypeKind, Unit, Variable, Width,
    },
};

const NESTING_LIMIT: usize = 64;

/// Parse MEX source and its includes using the explicit system root.
///
/// The entry path is resolved from the working directory if it is relative.
/// The canonical entry path and all include paths must be within `root`.
///
/// # Errors
///
/// Returns a located diagnostic on unreadable input, an invalid directive or
/// syntax, an include outside the system tree, or an exceeded input limit.
pub fn parse(source: &Path, root: &Path) -> Result<Unit, Diagnostic> {
    let (tokens, eof) = source::tokens(source, root)?;
    let mut parser = Parser {
        input: tokens.into(),
        eof,
    };
    let mut items = Vec::new();
    while !parser.input.is_empty() {
        items.push(parser.item()?);
    }
    Ok(Unit { items })
}

struct Parser {
    input: VecDeque<Token>,
    eof: Span,
}

impl Parser {
    fn at(&self, symbol: S) -> bool {
        self.at_offset(symbol, 0)
    }

    fn at_offset(&self, symbol: S, offset: usize) -> bool {
        matches!(self.input.get(offset), Some(Token { kind: Kind::Symbol(found), .. }) if *found == symbol)
    }

    fn span(&self) -> Span {
        self.input
            .front()
            .map_or_else(|| self.eof.clone(), |token| token.span.clone())
    }

    fn error(&self, message: &str) -> Diagnostic {
        Diagnostic::new(self.span(), message)
    }

    fn eat(&mut self, symbol: S) -> bool {
        let matched = self.at(symbol);
        if matched {
            self.input.pop_front();
        }
        matched
    }

    fn expect(&mut self, symbol: S, message: &str) -> Result<(), Diagnostic> {
        if self.eat(symbol) {
            Ok(())
        } else {
            Err(self.error(message))
        }
    }

    fn nested(&self, depth: usize) -> Result<(), Diagnostic> {
        if depth < NESTING_LIMIT {
            Ok(())
        } else {
            Err(self.error("syntax nesting limit exceeded"))
        }
    }

    fn name(&mut self) -> Result<Name, Diagnostic> {
        if matches!(
            self.input.front(),
            Some(Token {
                kind: Kind::Name(_),
                ..
            })
        ) && let Some(Token {
            kind: Kind::Name(text),
            span,
        }) = self.input.pop_front()
        {
            return Ok(Name { text, span });
        }
        Err(self.error("expected a name"))
    }

    fn item(&mut self) -> Result<Item, Diagnostic> {
        let ty = self.ty(0)?;
        if self.at(S::Colon) || self.at(S::OpenBrace) {
            return self.decl_tail(ty, 0).map(Item::Decl);
        }
        let name = self.name()?;
        self.function(ty, name).map(Item::Function)
    }

    fn decl(&mut self, depth: usize) -> Result<Decl, Diagnostic> {
        let ty = self.ty(depth)?;
        self.decl_tail(ty, depth)
    }

    fn decl_tail(&mut self, ty: Type, depth: usize) -> Result<Decl, Diagnostic> {
        let span = ty.span.clone();
        let kind = if self.at(S::OpenBrace)
            && let TypeKind::Struct(name) = ty.kind
        {
            self.nested(depth)?;
            self.eat(S::OpenBrace);
            let mut fields = Vec::new();
            while self.starts_type(0) {
                fields.push(self.decl(depth + 1)?);
            }
            self.expect(S::CloseBrace, "expected '}' after structure declarations")?;
            DeclKind::Struct { name, fields }
        } else {
            self.expect(S::Colon, "expected ':' before variable names")?;
            let mut variables = Vec::new();
            loop {
                let name = self.name()?;
                let initializer = if self.eat(S::Assign) {
                    Some(self.expr(depth + 1)?)
                } else {
                    None
                };
                variables.push(Variable { name, initializer });
                if !self.eat(S::Comma) {
                    break;
                }
            }
            DeclKind::Variables { ty, variables }
        };
        self.expect(S::Semicolon, "expected ';' after declaration")?;
        Ok(Decl { span, kind })
    }

    fn function(&mut self, return_type: Type, name: Name) -> Result<Function, Diagnostic> {
        self.expect(S::OpenParen, "expected '(' after function name")?;
        let mut params = Vec::new();
        let mut variadic = false;
        while !self.at(S::CloseParen) {
            if self.eat(S::Ellipsis) {
                variadic = true;
                break;
            }
            let span = self.span();
            let by_ref = self.eat(S::Ref);
            let ty = self.ty(0)?;
            self.expect(S::Colon, "expected ':' before parameter name")?;
            params.push(Param {
                span,
                name: self.name()?,
                ty,
                by_ref,
            });
            if !self.eat(S::Comma) {
                break;
            }
        }
        self.expect(S::CloseParen, "expected ')' after parameters")?;
        let body = if self.eat(S::Semicolon) {
            None
        } else {
            Some(self.block(0)?)
        };
        Ok(Function {
            name,
            return_type,
            params,
            variadic,
            body,
        })
    }

    fn starts_type(&self, offset: usize) -> bool {
        matches!(
            self.input.get(offset),
            Some(Token {
                kind: Kind::Symbol(
                    S::Signed
                        | S::Unsigned
                        | S::Char
                        | S::Int
                        | S::Long
                        | S::String
                        | S::Void
                        | S::Struct
                        | S::Array
                ),
                ..
            })
        )
    }

    fn ty(&mut self, depth: usize) -> Result<Type, Diagnostic> {
        self.nested(depth)?;
        let span = self.span();
        let signed = if self.eat(S::Signed) {
            Some(true)
        } else if self.eat(S::Unsigned) {
            Some(false)
        } else {
            None
        };
        let kind = if self.eat(S::Char) {
            TypeKind::Integer {
                width: Width::Char,
                signed: signed.unwrap_or(false),
            }
        } else if self.eat(S::Int) {
            TypeKind::Integer {
                width: Width::Int,
                signed: signed.unwrap_or(true),
            }
        } else if self.eat(S::Long) {
            TypeKind::Integer {
                width: Width::Long,
                signed: signed.unwrap_or(true),
            }
        } else if signed.is_some() {
            return Err(self.error("expected an integer type after sign specifier"));
        } else if self.eat(S::String) {
            TypeKind::String
        } else if self.eat(S::Void) {
            TypeKind::Void
        } else if self.eat(S::Struct) {
            TypeKind::Struct(self.name()?)
        } else if self.eat(S::Array) {
            self.expect(S::OpenBracket, "expected '[' after array")?;
            let lower = self.bound()?;
            self.expect(S::Range, "expected '..' in array range")?;
            let upper = if self.at(S::CloseBracket) {
                None
            } else {
                Some(self.bound()?)
            };
            self.expect(S::CloseBracket, "expected ']' after array range")?;
            self.expect(S::Of, "expected 'of' after array range")?;
            TypeKind::Array {
                lower,
                upper,
                element: Box::new(self.ty(depth + 1)?),
            }
        } else {
            return Err(self.error("expected a type"));
        };
        Ok(Type { span, kind })
    }

    fn bound(&mut self) -> Result<u32, Diagnostic> {
        if let Some(Token {
            kind: Kind::Integer(value, Width::Int),
            ..
        }) = self.input.front()
        {
            let value = *value;
            self.input.pop_front();
            return Ok(value);
        }
        Err(self.error("expected an int literal for array bound"))
    }

    fn block(&mut self, depth: usize) -> Result<Block, Diagnostic> {
        self.nested(depth)?;
        let span = self.span();
        self.expect(S::OpenBrace, "expected '{' to open a block")?;
        let mut declarations = Vec::new();
        while self.starts_type(0) {
            declarations.push(self.decl(depth + 1)?);
        }
        let mut statements = Vec::new();
        while !self.eat(S::CloseBrace) {
            if self.input.is_empty() {
                return Err(self.error("expected '}' after block"));
            }
            statements.push(self.statement(depth + 1)?);
        }
        Ok(Block {
            span,
            declarations,
            statements,
        })
    }

    fn statement(&mut self, depth: usize) -> Result<Stmt, Diagnostic> {
        self.nested(depth)?;
        let span = self.span();
        let nested = depth + 1;
        let kind = if self.eat(S::Semicolon) {
            StmtKind::Empty
        } else if self.at(S::OpenBrace) {
            StmtKind::Block(self.block(nested)?)
        } else if self.eat(S::If) {
            let condition = self.condition(nested)?;
            let then_branch = Box::new(self.statement(nested)?);
            let else_branch = if self.eat(S::Else) {
                Some(Box::new(self.statement(nested)?))
            } else {
                None
            };
            StmtKind::If {
                condition,
                then_branch,
                else_branch,
            }
        } else if self.eat(S::While) {
            let condition = self.condition(nested)?;
            StmtKind::While {
                condition,
                body: Box::new(self.statement(nested)?),
            }
        } else if self.eat(S::Do) {
            let body = Box::new(self.statement(nested)?);
            self.expect(S::While, "expected 'while' after do body")?;
            let condition = self.condition(nested)?;
            self.expect(S::Semicolon, "expected ';' after do-while")?;
            StmtKind::DoWhile { body, condition }
        } else if self.eat(S::For) {
            self.for_loop(nested)?
        } else if self.eat(S::Goto) {
            let name = self.name()?;
            self.expect(S::Semicolon, "expected ';' after goto")?;
            StmtKind::Goto(name)
        } else if self.eat(S::Return) {
            StmtKind::Return(self.optional_expr(
                S::Semicolon,
                "expected ';' after return",
                nested,
            )?)
        } else if self.at_offset(S::Colon, 1)
            && matches!(
                self.input.front(),
                Some(Token {
                    kind: Kind::Name(_),
                    ..
                })
            )
        {
            let name = self.name()?;
            self.eat(S::Colon);
            StmtKind::Label(name, Box::new(self.statement(nested)?))
        } else {
            let expr = self.expr(nested)?;
            self.expect(S::Semicolon, "expected ';' after expression")?;
            StmtKind::Expr(expr)
        };
        Ok(Stmt { span, kind })
    }

    fn for_loop(&mut self, depth: usize) -> Result<StmtKind, Diagnostic> {
        self.expect(S::OpenParen, "expected '(' after for")?;
        let init = self.optional_expr(S::Semicolon, "expected ';' after for initializer", depth)?;
        let condition =
            self.optional_expr(S::Semicolon, "expected ';' after for condition", depth)?;
        let step = self.optional_expr(S::CloseParen, "expected ')' after for iteration", depth)?;
        Ok(StmtKind::For {
            init,
            condition,
            step,
            body: Box::new(self.statement(depth)?),
        })
    }

    fn condition(&mut self, depth: usize) -> Result<Expr, Diagnostic> {
        self.expect(S::OpenParen, "expected '(' before condition")?;
        let condition = self.expr(depth)?;
        self.expect(S::CloseParen, "expected ')' after condition")?;
        Ok(condition)
    }

    fn optional_expr(
        &mut self,
        end: S,
        message: &str,
        depth: usize,
    ) -> Result<Option<Expr>, Diagnostic> {
        if self.eat(end) {
            return Ok(None);
        }
        let value = self.expr(depth)?;
        self.expect(end, message)?;
        Ok(Some(value))
    }

    fn expr(&mut self, depth: usize) -> Result<Expr, Diagnostic> {
        Ok(self.binary(1, depth)?.expr)
    }

    fn binary(&mut self, min: u8, depth: usize) -> Result<ParsedExpr, Diagnostic> {
        self.nested(depth)?;
        let mut left = if self.at(S::Minus) {
            let span = self.span();
            self.eat(S::Minus);
            let value = self.primary(depth + 1)?;
            ParsedExpr::new(
                span,
                ExprKind::Negate(Box::new(value.expr)),
                value.height + 1,
                false,
            )?
        } else {
            self.primary(depth)?
        };
        while let Some((operator, level)) = self.infix() {
            if level < min {
                break;
            }
            if operator.is_none() && !left.assignable {
                return Err(self.error("assignment requires a variable, field or subscript"));
            }
            self.input.pop_front();
            let right = self.binary(level + u8::from(operator.is_some()), depth + 1)?;
            let span = left.expr.span.clone();
            let height = left.height.max(right.height) + 1;
            let (left_node, right_node) = (Box::new(left.expr), Box::new(right.expr));
            let kind = if let Some(op) = operator {
                ExprKind::Binary {
                    op,
                    left: left_node,
                    right: right_node,
                }
            } else {
                ExprKind::Assign {
                    target: left_node,
                    value: right_node,
                }
            };
            left = ParsedExpr::new(span, kind, height, false)?;
        }
        Ok(left)
    }

    fn infix(&self) -> Option<(Option<BinaryOp>, u8)> {
        let Kind::Symbol(symbol) = self.input.front()?.kind else {
            return None;
        };
        let (op, level) = match symbol {
            S::Assign => return Some((None, 1)),
            S::And => (BinaryOp::And, 2),
            S::Or => (BinaryOp::Or, 2),
            S::Eq => (BinaryOp::Eq, 3),
            S::Ne => (BinaryOp::Ne, 3),
            S::Lt => (BinaryOp::Lt, 4),
            S::Le => (BinaryOp::Le, 4),
            S::Gt => (BinaryOp::Gt, 4),
            S::Ge => (BinaryOp::Ge, 4),
            S::Shl => (BinaryOp::Shl, 5),
            S::Shr => (BinaryOp::Shr, 5),
            S::BitAnd => (BinaryOp::BitAnd, 5),
            S::BitOr => (BinaryOp::BitOr, 5),
            S::Plus => (BinaryOp::Add, 6),
            S::Minus => (BinaryOp::Sub, 6),
            S::Mul => (BinaryOp::Mul, 7),
            S::Div => (BinaryOp::Div, 7),
            S::Mod => (BinaryOp::Mod, 7),
            _ => return None,
        };
        Some((Some(op), level))
    }

    fn primary(&mut self, depth: usize) -> Result<ParsedExpr, Diagnostic> {
        self.nested(depth)?;
        let Some(Token { kind, span }) = self.input.pop_front() else {
            return Err(self.error("expected an expression"));
        };
        let kind = match kind {
            Kind::Integer(value, width) => ExprKind::Integer { value, width },
            Kind::String(mut bytes) => {
                while matches!(
                    self.input.front(),
                    Some(Token {
                        kind: Kind::String(_),
                        ..
                    })
                ) {
                    if let Some(Token {
                        kind: Kind::String(other),
                        ..
                    }) = self.input.pop_front()
                    {
                        bytes.extend(other);
                    }
                }
                ExprKind::String(bytes)
            }
            Kind::Symbol(S::SizeOf) => {
                self.expect(S::OpenParen, "expected '(' after sizeof")?;
                let ty = self.ty(depth + 1)?;
                self.expect(S::CloseParen, "expected ')' after sizeof type")?;
                ExprKind::SizeOf(ty)
            }
            Kind::Symbol(S::OpenParen) => return self.parenthesized(depth + 1, span),
            Kind::Name(text) => return self.named_expr(depth + 1, Name { text, span }),
            Kind::Symbol(_) => return Err(Diagnostic::new(span, "expected an expression")),
        };
        ParsedExpr::new(span, kind, 1, false)
    }

    fn parenthesized(&mut self, depth: usize, span: Span) -> Result<ParsedExpr, Diagnostic> {
        if self.starts_type(0) {
            let ty = self.ty(depth)?;
            self.expect(S::CloseParen, "expected ')' after cast type")?;
            let value = self.primary(depth)?;
            return ParsedExpr::new(
                span,
                ExprKind::Cast {
                    ty,
                    value: Box::new(value.expr),
                },
                value.height + 1,
                false,
            );
        }
        let mut inner = self.binary(1, depth)?;
        self.expect(S::CloseParen, "expected ')' after expression")?;
        inner.assignable = false;
        inner.expr.span = span;
        Ok(inner)
    }

    fn named_expr(&mut self, depth: usize, name: Name) -> Result<ParsedExpr, Diagnostic> {
        let span = name.span.clone();
        if self.eat(S::OpenParen) {
            let mut args = Vec::new();
            let mut height = 0;
            while !self.at(S::CloseParen) {
                let arg = self.binary(1, depth)?;
                height = height.max(arg.height);
                args.push(arg.expr);
                if !self.eat(S::Comma) {
                    break;
                }
            }
            self.expect(S::CloseParen, "expected ')' after arguments")?;
            return ParsedExpr::new(
                span,
                ExprKind::Call { callee: name, args },
                height + 1,
                false,
            );
        }
        let mut value = ParsedExpr::new(span.clone(), ExprKind::Name(name), 1, true)?;
        loop {
            let height = value.height;
            let (kind, height) = if self.eat(S::Dot) {
                let field = self.name()?;
                (
                    ExprKind::Field {
                        base: Box::new(value.expr),
                        field,
                    },
                    height,
                )
            } else if self.eat(S::OpenBracket) {
                let index = self.binary(1, depth)?;
                self.expect(S::CloseBracket, "expected ']' after subscript")?;
                (
                    ExprKind::Index {
                        base: Box::new(value.expr),
                        index: Box::new(index.expr),
                    },
                    height.max(index.height),
                )
            } else {
                return Ok(value);
            };
            value = ParsedExpr::new(span.clone(), kind, height + 1, true)?;
        }
    }
}

struct ParsedExpr {
    expr: Expr,
    height: usize,
    assignable: bool,
}

impl ParsedExpr {
    fn new(
        span: Span,
        kind: ExprKind,
        height: usize,
        assignable: bool,
    ) -> Result<Self, Diagnostic> {
        if height > NESTING_LIMIT {
            return Err(Diagnostic::new(span, "expression nesting limit exceeded"));
        }
        Ok(Self {
            expr: Expr { span, kind },
            height,
            assignable,
        })
    }
}
