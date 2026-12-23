use crate::types::Ty;

const RUST_KEYWORDS: &[&str] = &[
    "as", "async", "await", "box", "crate", "dyn", "enum", "extern", "fn", "impl", "loop", "mod",
    "move", "pub", "ref", "struct", "trait", "type", "unsafe", "use", "where", "gen", "priv", "try",
];

/// `minX` to `min_x`, so Rust callers see Rust names.
pub fn snake(name: &str) -> String {
    let mut out = String::new();
    let mut previous = '_';
    for c in name.chars() {
        if c.is_uppercase() && previous != '_' && !previous.is_uppercase() {
            out.push('_');
        }
        out.extend(c.to_lowercase());
        previous = c;
    }
    if RUST_KEYWORDS.contains(&out.as_str()) { format!("r#{out}") } else { out }
}

/// `'mono-sprite'` to `MonoSprite`.
pub fn pascal(name: &str) -> String {
    let mut out = String::new();
    let mut up = true;
    for c in name.chars() {
        if !c.is_alphanumeric() {
            up = true;
        } else if up {
            out.extend(c.to_uppercase());
            up = false;
        } else {
            out.push(c);
        }
    }
    out
}

pub fn columns(name: &str, fixed: bool) -> String {
    if fixed { format!("{name}Lanes") } else { format!("{name}Columns") }
}

/// The type as a field or a local holds it.
pub fn rust_ty(ty: &Ty) -> String {
    let list = |types: &[Ty]| types.iter().map(rust_ty).collect::<Vec<_>>().join(", ");
    match ty {
        Ty::Num(name) => name.to_string(),
        Ty::IntLit => "i32".into(),
        Ty::Bool => "bool".into(),
        Ty::Str => "String".into(),
        Ty::Unit => "()".into(),
        Ty::Array(of) => format!("Vec<{}>", rust_ty(of)),
        Ty::Fixed(of, n) => format!("[{}; {}]", rust_ty(of), n.show()),
        Ty::Lanes(of, n) => format!("Lanes<{of}, {{ {} }}>", n.show()),
        Ty::Mask(n) => format!("Mask<{{ {} }}>", n.show()),
        Ty::Lane(n) => format!("Lane<{{ {} }}>", n.show()),
        Ty::Soa(name, Some(n)) => format!("{}<{{ {} }}>", columns(name, true), n.show()),
        Ty::Soa(name, None) => columns(name, false),
        Ty::Named(name, args) if args.is_empty() => name.clone(),
        Ty::Named(name, args) => format!("{name}<{}>", list(args)),
        Ty::Option(of) => format!("Option<{}>", rust_ty(of)),
        Ty::Result(of, err) => format!("Result<{}, {}>", rust_ty(of), rust_ty(err)),
        Ty::Tuple(of) => format!("({},)", list(of)),
        Ty::Map(k, v) => format!("Map<{}, {}>", rust_ty(k), rust_ty(v)),
        Ty::Set(of) => format!("Set<{}>", rust_ty(of)),
        Ty::Range(of) => format!("std::ops::Range<{}>", rust_ty(of)),
        Ty::View(of) => rust_view(of),
        Ty::Unknown => "_".into(),
    }
}

/// The type borrowed: what a parameter without a mode takes.
pub fn rust_view(ty: &Ty) -> String {
    match ty {
        Ty::Str => "&str".into(),
        Ty::Array(of) => format!("&[{}]", rust_ty(of)),
        _ => format!("&{}", rust_ty(ty)),
    }
}
