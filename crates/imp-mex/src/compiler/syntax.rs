//! Located, source-level MEX syntax, before name and type resolution.

use super::Span;

/// A preprocessed source file with its includes spliced in.
#[derive(Debug)]
pub struct Unit {
    /// Top-level declarations in source order.
    pub items: Vec<Item>,
}

/// A declaration allowed at file scope.
#[derive(Debug)]
pub enum Item {
    /// Variables or a structure definition.
    Decl(Decl),
    /// Function definition or forward declaration.
    Function(Function),
}

/// A source identifier and its spelling's location.
#[derive(Debug)]
pub struct Name {
    /// Spelling, with original case.
    pub text: String,
    /// Start of the identifier.
    pub span: Span,
}

/// Declaration at file, block, or structure scope.
#[derive(Debug)]
pub struct Decl {
    /// Start of the declaration.
    pub span: Span,
    /// Declaration form.
    pub kind: DeclKind,
}

/// Forms of non-function declarations.
#[derive(Debug)]
pub enum DeclKind {
    /// One or more names sharing a type.
    Variables {
        /// Shared type.
        ty: Type,
        /// Names and optional initializers, in source order.
        variables: Vec<Variable>,
    },
    /// A named structure.
    Struct {
        /// Structure tag.
        name: Name,
        /// Declarations in the structure's body.
        fields: Vec<Decl>,
    },
}

/// One name within a variable group.
#[derive(Debug)]
pub struct Variable {
    /// Declared name.
    pub name: Name,
    /// Optional initial value.
    pub initializer: Option<Expr>,
}

/// A written type with its location.
#[derive(Debug)]
pub struct Type {
    /// Start of the type.
    pub span: Span,
    /// Type form.
    pub kind: TypeKind,
}

/// Source-level type forms.
#[derive(Debug)]
pub enum TypeKind {
    /// Fixed-width integer.
    Integer {
        /// Scalar width.
        width: Width,
        /// Whether the type is signed, including the default for this width.
        signed: bool,
    },
    /// Managed string.
    String,
    /// Empty return type.
    Void,
    /// Use of an existing structure tag.
    Struct(Name),
    /// An array, possibly with an open upper bound.
    Array {
        /// Inclusive lower bound.
        lower: u32,
        /// Inclusive upper bound, or no bound.
        upper: Option<u32>,
        /// Type of each element.
        element: Box<Type>,
    },
}

/// Integer storage widths.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Width {
    /// Eight bits (`char`).
    Char,
    /// Sixteen bits (`int`).
    Int,
    /// Thirty-two bits (`long`).
    Long,
}

/// A function prototype or definition.
#[derive(Debug)]
pub struct Function {
    /// Function name.
    pub name: Name,
    /// Written return type.
    pub return_type: Type,
    /// Fixed parameters in source order.
    pub params: Vec<Param>,
    /// Whether a trailing ellipsis was present.
    pub variadic: bool,
    /// Function body; absent for a prototype.
    pub body: Option<Block>,
}

/// A function parameter.
#[derive(Debug)]
pub struct Param {
    /// Start of the parameter, including a `ref` marker.
    pub span: Span,
    /// Parameter name.
    pub name: Name,
    /// Written type.
    pub ty: Type,
    /// Whether this parameter is passed by reference.
    pub by_ref: bool,
}

/// A braced block with a declaration prefix.
#[derive(Debug)]
pub struct Block {
    /// Position of its opening brace.
    pub span: Span,
    /// Local declarations in source order.
    pub declarations: Vec<Decl>,
    /// Statements in source order.
    pub statements: Vec<Stmt>,
}

/// A statement and its location.
#[derive(Debug)]
pub struct Stmt {
    /// Start of the statement.
    pub span: Span,
    /// Statement form.
    pub kind: StmtKind,
}

/// Statement forms.
#[derive(Debug)]
pub enum StmtKind {
    /// An empty statement.
    Empty,
    /// A nested lexical block.
    Block(Block),
    /// An expression evaluated as a statement.
    Expr(Expr),
    /// A conditional with an optional alternative.
    If {
        /// Predicate.
        condition: Expr,
        /// Branch taken when true.
        then_branch: Box<Stmt>,
        /// Optional branch taken when false.
        else_branch: Option<Box<Stmt>>,
    },
    /// A loop with a pre-test.
    While {
        /// Predicate.
        condition: Expr,
        /// Loop body.
        body: Box<Stmt>,
    },
    /// A loop with a post-test.
    DoWhile {
        /// Loop body.
        body: Box<Stmt>,
        /// Predicate.
        condition: Expr,
    },
    /// A three-clause loop.
    For {
        /// Optional initial expression.
        init: Option<Expr>,
        /// Optional predicate.
        condition: Option<Expr>,
        /// Optional iteration expression.
        step: Option<Expr>,
        /// Loop body.
        body: Box<Stmt>,
    },
    /// A transfer to a label in this function.
    Goto(Name),
    /// A named statement.
    Label(Name, Box<Stmt>),
    /// Return, with an optional result.
    Return(Option<Expr>),
}

/// An expression and its location.
#[derive(Debug)]
pub struct Expr {
    /// Start of the expression.
    pub span: Span,
    /// Expression form.
    pub kind: ExprKind,
}

/// Expression forms.
#[derive(Debug)]
pub enum ExprKind {
    /// Numeric or character literal, with its source width.
    Integer {
        /// Literal bits, before any negation or conversion.
        value: u32,
        /// Literal width (characters are byte literals).
        width: Width,
    },
    /// A string's decoded source bytes.
    String(Vec<u8>),
    /// A variable reference.
    Name(Name),
    /// Function call.
    Call {
        /// Called function.
        callee: Name,
        /// Arguments in source order.
        args: Vec<Expr>,
    },
    /// Variable subscript.
    Index {
        /// Indexed expression.
        base: Box<Expr>,
        /// Index to select.
        index: Box<Expr>,
    },
    /// Structure field access.
    Field {
        /// Structure-valued expression.
        base: Box<Expr>,
        /// Field to select.
        field: Name,
    },
    /// Sized type query.
    SizeOf(Type),
    /// Explicit conversion.
    Cast {
        /// Target type.
        ty: Type,
        /// Converted expression.
        value: Box<Expr>,
    },
    /// Arithmetic negation.
    Negate(Box<Expr>),
    /// A binary operation.
    Binary {
        /// Operator.
        op: BinaryOp,
        /// Left operand.
        left: Box<Expr>,
        /// Right operand.
        right: Box<Expr>,
    },
    /// Store the right operand into the left operand.
    Assign {
        /// Assignment destination.
        target: Box<Expr>,
        /// Assigned value.
        value: Box<Expr>,
    },
}

/// Non-assignment binary operators.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BinaryOp {
    /// Logical conjunction.
    And,
    /// Logical disjunction.
    Or,
    /// Equality.
    Eq,
    /// Inequality.
    Ne,
    /// Less than.
    Lt,
    /// Less than or equal.
    Le,
    /// Greater than.
    Gt,
    /// Greater than or equal.
    Ge,
    /// Left shift.
    Shl,
    /// Right shift.
    Shr,
    /// Bitwise conjunction.
    BitAnd,
    /// Bitwise disjunction.
    BitOr,
    /// Addition or string concatenation.
    Add,
    /// Subtraction.
    Sub,
    /// Multiplication.
    Mul,
    /// Division.
    Div,
    /// Remainder.
    Mod,
}
