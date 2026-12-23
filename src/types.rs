/// A type, as written and then as resolved. `Var` is one the checker has yet
/// to work out; none is left once a function is checked.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Ty {
    Num(&'static str),
    Bool,
    Str,
    Unit,
    Never,
    Array(Box<Ty>),
    Fixed(Box<Ty>, Size),
    /// Numbers side by side in a SIMD register: `f32[8]`.
    Lanes(&'static str, Size),
    /// One bool a lane, what comparing lanes gives.
    Mask(Size),
    /// The number of a lane known to be in range, from walking a mask.
    Lane(Size),
    /// `soa Box[8]` (or `soa Box[]`): each field in a column of its own.
    Soa(Box<Ty>, Option<Size>),
    /// A name, and once resolved the key of what it names: `Song@3`.
    Named(String, Vec<Ty>),
    Option(Box<Ty>),
    Result(Box<Ty>, Box<Ty>),
    Tuple(Vec<Ty>),
    /// A borrow to look through, and one to change through.
    View(Box<Ty>),
    MutRef(Box<Ty>),
    /// Only a parameter has this type, and each call fills in its `Closure`.
    Fn(Vec<Ty>, Box<Ty>),
    Closure(usize),
    Var(usize),
}

/// An array's length: a number, or a `const` that is one.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Size {
    Is(usize),
    Const(String),
}

pub const NUMBERS: &[&str] = &[
    "u8", "u16", "u32", "u64", "usize", "i8", "i16", "i32", "i64", "isize", "f32", "f64",
];

/// More lanes than this and `f32[N]` is only an array: a mask has to fit a `u64`.
pub const MOST_LANES: usize = 64;

pub fn is_float(num: &str) -> bool {
    num.starts_with('f')
}

pub fn is_signed(num: &str) -> bool {
    num.starts_with('i')
}

pub fn bits(num: &str) -> u32 {
    match num {
        "u8" | "i8" => 8,
        "u16" | "i16" => 16,
        "u32" | "i32" | "f32" => 32,
        _ => 64,
    }
}

impl Ty {
    pub fn number(name: &str) -> Option<&'static str> {
        if name == "number" {
            return Some("f64");
        }
        NUMBERS.iter().copied().find(|n| *n == name)
    }

    pub fn boxed(self) -> Box<Ty> {
        Box::new(self)
    }

    pub fn show(&self) -> String {
        let list = |of: &[Ty]| of.iter().map(Ty::show).collect::<Vec<_>>().join(", ");
        match self {
            Ty::Num(name) => name.to_string(),
            Ty::Bool => "bool".into(),
            Ty::Str => "string".into(),
            Ty::Unit => "void".into(),
            Ty::Never => "never".into(),
            Ty::Array(of) => format!("{}[]", of.show()),
            Ty::Fixed(of, n) => format!("{}[{}]", of.show(), n.show()),
            Ty::Lanes(of, n) => format!("{of}[{}]", n.show()),
            Ty::Mask(n) => format!("bool[{}]", n.show()),
            Ty::Lane(n) => format!("a lane of {}", n.show()),
            Ty::Soa(of, n) => {
                format!("soa {}[{}]", of.show(), n.as_ref().map(Size::show).unwrap_or_default())
            }
            Ty::Named(name, args) => {
                let name = name.split('@').next().unwrap_or(name);
                if args.is_empty() { name.into() } else { format!("{name}<{}>", list(args)) }
            }
            Ty::Option(of) => format!("{} | null", of.show()),
            Ty::Result(of, err) => format!("{} throws {}", of.show(), err.show()),
            Ty::Tuple(of) => format!("[{}]", list(of)),
            Ty::View(of) => format!("view {}", of.show()),
            Ty::MutRef(of) => format!("mut {}", of.show()),
            Ty::Fn(params, ret) => format!("({}) => {}", list(params), ret.show()),
            Ty::Closure(_) => "a function".into(),
            Ty::Var(_) => "a number".into(),
        }
    }
}

impl Size {
    pub fn show(&self) -> String {
        match self {
            Size::Is(n) => n.to_string(),
            Size::Const(name) => name.clone(),
        }
    }

    /// Only after the checker resolved it.
    pub fn get(&self) -> usize {
        match self {
            Size::Is(n) => *n,
            Size::Const(name) => unreachable!("`{name}` was not resolved"),
        }
    }
}
