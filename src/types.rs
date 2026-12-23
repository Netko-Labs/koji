/// What the compiler knows of a type. `Unknown` is anything that comes from
/// Rust: it is passed through, and rustc has the last word on it.
#[derive(Debug, Clone, PartialEq)]
pub enum Ty {
    Num(&'static str),
    /// A whole-number literal nothing has pinned to a size yet.
    IntLit,
    Bool,
    Str,
    Unit,
    Array(Box<Ty>),
    Fixed(Box<Ty>, Size),
    /// Numbers side by side in a SIMD register: `f32[8]`.
    Lanes(&'static str, Size),
    /// One bool a lane, what comparing lanes gives.
    Mask(Size),
    /// The number of a lane known to be in range, from walking a mask.
    Lane(Size),
    /// `soa Box[8]` (or `soa Box[]`): each field in a column of its own.
    Soa(String, Option<Size>),
    Named(String, Vec<Ty>),
    Option(Box<Ty>),
    Result(Box<Ty>, Box<Ty>),
    Tuple(Vec<Ty>),
    Map(Box<Ty>, Box<Ty>),
    Set(Box<Ty>),
    Range(Box<Ty>),
    View(Box<Ty>),
    Unknown,
}

/// An array's length: a number, or a `const` that is one.
#[derive(Debug, Clone, PartialEq)]
pub enum Size {
    Is(usize),
    Const(String),
}

pub const NUMBERS: &[&str] = &[
    "u8", "u16", "u32", "u64", "usize", "i8", "i16", "i32", "i64", "isize", "f32", "f64",
];

impl Ty {
    pub fn number(name: &str) -> Option<&'static str> {
        if name == "number" {
            return Some("f64");
        }
        NUMBERS.iter().copied().find(|n| *n == name)
    }

    pub fn is_float(&self) -> bool {
        matches!(self, Ty::Num("f32" | "f64") | Ty::Lanes("f32" | "f64", _))
    }

    /// Passed in registers: always copied, never borrowed.
    pub fn is_scalar(&self) -> bool {
        matches!(
            self,
            Ty::Num(_) | Ty::IntLit | Ty::Bool | Ty::Unit | Ty::Lanes(..) | Ty::Mask(_) | Ty::Lane(_)
        )
    }

    pub fn show(&self) -> String {
        match self {
            Ty::Num(name) => name.to_string(),
            Ty::IntLit => "a whole number".into(),
            Ty::Bool => "bool".into(),
            Ty::Str => "string".into(),
            Ty::Unit => "void".into(),
            Ty::Array(of) => format!("{}[]", of.show()),
            Ty::Fixed(of, n) => format!("{}[{}]", of.show(), n.show()),
            Ty::Lanes(of, n) => format!("{of}[{}]", n.show()),
            Ty::Mask(n) => format!("bool[{}]", n.show()),
            Ty::Lane(n) => format!("a lane of {}", n.show()),
            Ty::Soa(of, n) => format!("soa {of}[{}]", n.as_ref().map(Size::show).unwrap_or_default()),
            Ty::Named(name, _) => name.clone(),
            Ty::Option(of) => format!("{} | null", of.show()),
            Ty::Result(of, err) => format!("{} throws {}", of.show(), err.show()),
            Ty::Tuple(of) => format!("[{}]", of.iter().map(Ty::show).collect::<Vec<_>>().join(", ")),
            Ty::Map(k, v) => format!("Map<{}, {}>", k.show(), v.show()),
            Ty::Set(of) => format!("Set<{}>", of.show()),
            Ty::Range(of) => format!("a range of {}", of.show()),
            Ty::View(of) => format!("view {}", of.show()),
            Ty::Unknown => "a Rust type".into(),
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
}
