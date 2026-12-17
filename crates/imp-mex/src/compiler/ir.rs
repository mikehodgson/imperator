//! Resolved, sized operands and linear control flow shared by checking and emission.

use super::Span;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ty {
    Int { bytes: u8, signed: bool },
    String,
    Aggregate(u32),
    Void,
}

impl Ty {
    pub(crate) const WORD: Self = Self::Int {
        bytes: 2,
        signed: true,
    };

    pub(crate) const fn size(self) -> u32 {
        match self {
            Self::Int { bytes, .. } => bytes as u32,
            Self::String => 6,
            Self::Aggregate(size) => size,
            Self::Void => 0,
        }
    }
}

pub(crate) struct Module {
    pub(crate) globals: Vec<Global>,
    pub(crate) functions: Vec<Function>,
    pub(crate) span: Span,
}

pub(crate) struct Global {
    pub(crate) name: String,
    pub(crate) size: u32,
    pub(crate) data: Option<Vec<u8>>,
}

pub(crate) struct Function {
    pub(crate) name: String,
    pub(crate) locals: u32,
    pub(crate) args: u32,
    pub(crate) result: Ty,
    pub(crate) body: Vec<Stmt>,
    pub(crate) span: Span,
}

pub(crate) enum Stmt {
    Label(u32),
    Jump(u32),
    Branch {
        test: Expr,
        when_true: bool,
        target: u32,
    },
    Store {
        place: Place,
        value: Expr,
    },
    Eval(Expr),
    Return(Option<Expr>),
}

pub(crate) struct Place {
    pub(crate) kind: PlaceKind,
    pub(crate) ty: Ty,
    pub(crate) span: Span,
}

pub(crate) enum PlaceKind {
    Global(usize),
    Frame {
        offset: i32,
        indirect: bool,
    },
    Field {
        base: Box<Place>,
        offset: u32,
    },
    Index {
        base: Box<Place>,
        index: Box<Expr>,
        lower: i32,
        stride: u32,
    },
    Character {
        string: Box<Place>,
        index: Box<Expr>,
    },
}

pub(crate) struct Expr {
    pub(crate) kind: ExprKind,
    pub(crate) ty: Ty,
    pub(crate) span: Span,
}

pub(crate) enum ExprKind {
    Number(u32),
    String(Vec<u8>),
    Load(Place),
    Assign {
        place: Box<Place>,
        value: Box<Expr>,
    },
    Convert(Box<Expr>),
    Cast(Box<Expr>),
    Negate(Box<Expr>),
    Binary {
        op: Binary,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Call {
        name: String,
        args: Vec<Arg>,
    },
    Variadic(Vec<(String, Arg)>),
}

pub(crate) enum Arg {
    Value(Expr),
    Ref(Place),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Binary {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Le,
    Lt,
    Eq,
    Ne,
    Ge,
    Gt,
    Or,
    And,
    Shr,
    Shl,
    BitAnd,
    BitOr,
    BitXor,
}
