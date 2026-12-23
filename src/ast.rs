use crate::types::Ty;

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// Each name, and what this file calls it.
    Import {
        names: Vec<(String, String)>,
        from: String,
        line: u32,
    },
    Const {
        name: String,
        ty: Option<Ty>,
        value: Expr,
        export: bool,
        line: u32,
    },
    Function(Function),
    Struct(Struct),
    /// `type Kind = 'quad' | 'path'`, or variants that carry fields.
    Union {
        name: String,
        variants: Vec<Variant>,
        export: bool,
    },
    Alias {
        name: String,
        ty: Ty,
        export: bool,
    },
    Test {
        name: String,
        body: Vec<Stmt>,
        line: u32,
    },
    /// `extend<T> T[] { ... }`: methods for a type that has no class.
    Extend {
        generics: Vec<Generic>,
        ty: Ty,
        methods: Vec<Function>,
    },
    /// A C function, called by its own name.
    Extern(Function),
}

/// `T`, or `T extends Ord`.
pub type Generic = (String, Option<String>);

#[derive(Debug, Clone, PartialEq)]
pub struct Function {
    pub name: String,
    pub generics: Vec<Generic>,
    pub params: Vec<Param>,
    pub ret: Ty,
    pub throws: Option<Ty>,
    pub body: Vec<Stmt>,
    pub export: bool,
    pub is_static: bool,
    pub line: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    Borrow,
    Mut,
    Move,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub name: String,
    pub ty: Ty,
    pub mode: Mode,
    pub default: Option<Expr>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub name: String,
    pub ty: Ty,
    pub default: Option<Expr>,
}

/// A `type` with fields, or a `class`: one that also has methods.
#[derive(Debug, Clone, PartialEq)]
pub struct Struct {
    pub name: String,
    pub generics: Vec<Generic>,
    pub fields: Vec<Field>,
    pub methods: Vec<Function>,
    pub export: bool,
    pub line: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Variant {
    pub name: String,
    pub fields: Vec<Field>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stmt {
    pub kind: StmtKind,
    pub line: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StmtKind {
    Let { pattern: Pattern, ty: Option<Ty>, value: Expr, mutable: bool },
    Assign { target: Expr, op: &'static str, value: Expr },
    If { cond: Cond, then: Vec<Stmt>, other: Option<Vec<Stmt>> },
    While { cond: Cond, body: Vec<Stmt> },
    For { pattern: Pattern, mutable: bool, over: Expr, body: Vec<Stmt> },
    Return(Option<Expr>),
    Throw(Expr),
    Break,
    Continue,
    Assert(Expr),
    Expr(Expr),
}

/// `if (ready)`, or `if (const x = maybe())`, which runs when it is not null.
#[derive(Debug, Clone, PartialEq)]
pub enum Cond {
    Test(Expr),
    Bind(Pattern, Expr),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Pattern {
    Name(String),
    Tuple(Vec<Pattern>),
    /// Each field, and what it is called from here on.
    Object(Vec<(String, String)>),
    /// `xs.map((mut x) => <view/>)`: only there, where it becomes a loop.
    Mut(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    pub kind: ExprKind,
    pub line: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExprKind {
    Int(String),
    Float(String),
    Str(String),
    Template(Vec<TemplatePart>),
    Bool(bool),
    Null,
    Name(String),
    This,
    Array(Vec<Expr>),
    /// `[f(x) for x of xs if ok(x)]`, or the same bare inside `sum(...)`.
    Comp {
        value: Box<Expr>,
        pattern: Pattern,
        over: Box<Expr>,
        cond: Option<Box<Expr>>,
    },
    Object {
        fields: Vec<(String, Expr)>,
        rest: Option<Box<Expr>>,
    },
    Field(Box<Expr>, String),
    OptField(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
    Slice(Box<Expr>, Option<Box<Expr>>, Option<Box<Expr>>),
    Call(Box<Expr>, Vec<Arg>),
    New(Ty),
    Not(Box<Expr>),
    Neg(Box<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    /// `0 <= i < n`: two or more comparisons that share their operands.
    Chain(Box<Expr>, Vec<(&'static str, Expr)>),
    In(Box<Expr>, Box<Expr>),
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>),
    Range(Box<Expr>, Box<Expr>, bool),
    Arrow(Vec<Pattern>, ArrowBody),
    Match(Box<Expr>, Vec<Arm>),
    Mut(Box<Expr>),
    Move(Box<Expr>),
    Try(Box<Expr>),
    Unwrap(Box<Expr>),
    /// Rewritten before anything is checked, where a function gives an
    /// `Element`. Anywhere else it is a mistake.
    Element(Box<Element>),
}

/// `<view gap={2}>…</view>`. A fragment, `<>…</>`, has no name.
#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    pub name: String,
    pub props: Vec<(String, Expr)>,
    pub inside: Vec<Inside>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Inside {
    Text(String),
    Code(Expr),
}

#[derive(Debug, Clone, PartialEq)]
pub enum TemplatePart {
    Text(String),
    Code(Expr),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Arg {
    pub name: Option<String>,
    pub value: Expr,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ArrowBody {
    Expr(Box<Expr>),
    Block(Vec<Stmt>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Arm {
    pub patterns: Vec<MatchPattern>,
    pub guard: Option<Expr>,
    pub body: ArrowBody,
}

#[derive(Debug, Clone, PartialEq)]
pub enum MatchPattern {
    Any,
    Null,
    Literal(Expr),
    Name(String),
    Variant(String, Vec<String>),
}
