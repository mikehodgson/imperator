use super::{Checker, Result, Scope, Symbol, ast, error, expressions, ir};

impl<'a> Checker<'a> {
    pub(super) fn statement(&mut self, stmt: &'a ast::Stmt) -> Result<()> {
        match &stmt.kind {
            ast::StmtKind::Empty => {}
            ast::StmtKind::Block(block) => {
                let bytes = self.frame.bytes;
                self.scopes.push(Scope::default());
                self.block(block)?;
                self.close_scope(false)?;
                self.frame.bytes = bytes;
            }
            ast::StmtKind::Expr(expr) => self.eval(expr)?,
            ast::StmtKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let alternative = self.frame.label();
                self.branch(condition, false, alternative)?;
                self.statement(then_branch)?;
                if let Some(else_branch) = else_branch {
                    let end = self.frame.label();
                    self.emit(ir::Stmt::Jump(end));
                    self.emit(ir::Stmt::Label(alternative));
                    self.statement(else_branch)?;
                    self.emit(ir::Stmt::Label(end));
                } else {
                    self.emit(ir::Stmt::Label(alternative));
                }
            }
            ast::StmtKind::While { condition, body } => {
                let start = self.frame.label();
                let end = self.frame.label();
                self.emit(ir::Stmt::Label(start));
                self.branch(condition, false, end)?;
                self.statement(body)?;
                self.emit(ir::Stmt::Jump(start));
                self.emit(ir::Stmt::Label(end));
            }
            ast::StmtKind::DoWhile { body, condition } => {
                let start = self.frame.label();
                self.emit(ir::Stmt::Label(start));
                self.statement(body)?;
                self.branch(condition, true, start)?;
            }
            ast::StmtKind::For {
                init,
                condition,
                step,
                body,
            } => {
                if let Some(init) = init {
                    self.eval(init)?;
                }
                let start = self.frame.label();
                let end = self.frame.label();
                self.emit(ir::Stmt::Label(start));
                if let Some(condition) = condition {
                    self.branch(condition, false, end)?;
                }
                let before_step = self.frame.body.len();
                if let Some(step) = step {
                    self.eval(step)?;
                }
                // Check the header first, but evaluate the increment after the body.
                let step = self.frame.body.split_off(before_step);
                self.statement(body)?;
                self.frame.body.extend(step);
                self.emit(ir::Stmt::Jump(start));
                self.emit(ir::Stmt::Label(end));
            }
            ast::StmtKind::Goto(name) => {
                let at = self.frame.body.len();
                self.scope().pending.push((at, name));
                self.emit(ir::Stmt::Jump(0));
            }
            ast::StmtKind::Label(name, statement) => {
                let label = self.frame.label();
                self.define(name, Symbol::Label(label))?;
                self.emit(ir::Stmt::Label(label));
                self.statement(statement)?;
            }
            ast::StmtKind::Return(value) => {
                let value = match (self.frame.result, value) {
                    (ir::Ty::Void, None) => None,
                    (ir::Ty::Void, Some(value)) => {
                        return Err(error(&value.span, "a void function cannot return a value"));
                    }
                    (_, None) => {
                        return Err(error(&stmt.span, "this function must return a value"));
                    }
                    (result, Some(value)) => {
                        Some(expressions::convert(self.expression(value)?, result)?)
                    }
                };
                self.emit(ir::Stmt::Return(value));
            }
        }
        Ok(())
    }

    fn eval(&mut self, expr: &ast::Expr) -> Result<()> {
        let stmt = match &expr.kind {
            ast::ExprKind::Assign { target, value } => {
                let (place, value) = self.assignment(target, value)?;
                ir::Stmt::Store { place, value }
            }
            ast::ExprKind::Call { .. } => ir::Stmt::Eval(self.expression(expr)?),
            _ => {
                let value = self.expression(expr)?;
                if matches!(value.ty, ir::Ty::Aggregate(_) | ir::Ty::Void) {
                    return Err(error(
                        &expr.span,
                        "this expression has no scalar or string value",
                    ));
                }
                ir::Stmt::Eval(value)
            }
        };
        self.emit(stmt);
        Ok(())
    }

    fn branch(&mut self, condition: &ast::Expr, when_true: bool, target: u32) -> Result<()> {
        let test = self.expression(condition)?;
        if !expressions::integral(test.ty) {
            return Err(error(
                &condition.span,
                "control condition must be an integer",
            ));
        }
        self.emit(ir::Stmt::Branch {
            test,
            when_true,
            target,
        });
        Ok(())
    }

    fn emit(&mut self, stmt: ir::Stmt) {
        self.frame.body.push(stmt);
    }
}
