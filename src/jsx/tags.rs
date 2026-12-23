//! What each tag takes: `std/tags.koji`, read as it stands.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::ast::{Expr, ExprKind, Item};
use crate::parser::parse;
use crate::types::Ty;

pub const SOURCE: &str = include_str!("../../std/tags.koji");

struct Vocabulary {
    tags: HashMap<String, Vec<(String, Ty)>>,
    events: HashMap<String, Vec<(String, Ty)>>,
    /// `Direction`, and that it is `'row'` or `'column'`.
    kinds: HashMap<String, Vec<String>>,
}

fn vocabulary() -> &'static Vocabulary {
    static READ: OnceLock<Vocabulary> = OnceLock::new();
    READ.get_or_init(|| {
        let (tags, events, kinds) = (HashMap::new(), HashMap::new(), HashMap::new());
        let mut read = Vocabulary { tags, events, kinds };
        for item in parse(SOURCE).expect("std/tags is written in Koji") {
            match item {
                Item::Struct(tag) => {
                    let fields = tag.fields.into_iter().map(|field| (field.name, field.ty));
                    let is_event = tag.name.starts_with(|c: char| c.is_ascii_uppercase());
                    let of = if is_event { &mut read.events } else { &mut read.tags };
                    of.insert(tag.name, fields.collect());
                }
                Item::Union { name, variants, .. } => {
                    read.kinds.insert(name, variants.into_iter().map(|v| v.name).collect());
                }
                Item::Alias { name, .. } => {
                    read.kinds.insert(name, Vec::new());
                }
                _ => {}
            }
        }
        read
    })
}

pub fn kinds() -> impl Iterator<Item = &'static str> {
    vocabulary().kinds.keys().map(String::as_str)
}

pub fn tag(name: &str) -> Option<&'static [(String, Ty)]> {
    vocabulary().tags.get(name).map(Vec::as_slice)
}

/// What the handler of an event is given: the fields of its type.
pub fn hands_over(event: &Ty) -> &'static [(String, Ty)] {
    let Ty::Named(name, _) = event else { return &[] };
    vocabulary().events.get(name).map_or(&[], Vec::as_slice)
}

/// What a screen reader is told, which goes in an object of its own.
pub fn access() -> &'static [(String, Ty)] {
    vocabulary().events.get("Access").map_or(&[], Vec::as_slice)
}

pub fn names() -> String {
    let mut names: Vec<_> = vocabulary().tags.keys().map(|name| format!("`<{name}>`")).collect();
    names.sort();
    names.join(", ")
}

/// The one somebody who wrote `name` most likely meant.
pub fn nearest<'a>(name: &str, of: impl Iterator<Item = &'a (String, Ty)>) -> Option<&'a str> {
    let near = of.map(|(other, _)| (apart(name, other), other.as_str())).min()?;
    (near.0 <= 1 + name.len() / 4).then_some(near.1)
}

fn apart(a: &str, b: &str) -> usize {
    let b = b.to_lowercase().into_bytes();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.to_lowercase().bytes().enumerate() {
        let mut corner = std::mem::replace(&mut row[0], i + 1);
        for (j, y) in b.iter().enumerate() {
            let swapped = corner + usize::from(x != *y);
            corner = row[j + 1];
            row[j + 1] = swapped.min(corner + 1).min(row[j] + 1);
        }
    }
    row[b.len()]
}

/// A value the compiler can write into the tree itself. One that does not fit
/// is not: the checker says why, as it does of any value.
pub fn literal(ty: &Ty, value: &Expr) -> Option<String> {
    match (ty, &value.kind) {
        (Ty::Num(_), ExprKind::Int(digits)) => {
            digits.replace('_', "").parse::<u32>().ok().map(|n| n.to_string())
        }
        (Ty::Num("f32"), ExprKind::Float(digits)) => {
            digits.replace('_', "").parse::<f32>().ok().map(|n| n.to_string())
        }
        (Ty::Num("f32"), ExprKind::Neg(of)) => Some(format!("-{}", literal(ty, of)?)),
        (Ty::Bool, ExprKind::Bool(value)) => Some(value.to_string()),
        (Ty::Str, ExprKind::Str(text)) => Some(json(text)),
        (Ty::Named(kind, _), ExprKind::Str(text)) => {
            let allowed = vocabulary().kinds.get(kind)?;
            let fits = if allowed.is_empty() { is_color(text) } else { allowed.contains(text) };
            fits.then(|| json(text))
        }
        _ => None,
    }
}

/// `#rgb`, `#rrggbb` or `#rrggbbaa`, all that the host reads.
pub fn is_color(text: &str) -> bool {
    text.strip_prefix('#').is_some_and(|hex| {
        matches!(hex.len(), 3 | 6 | 8) && hex.bytes().all(|c| c.is_ascii_hexdigit())
    })
}

pub fn json(text: &str) -> String {
    let mut out = String::from("\"");
    out.push_str(&escaped(text));
    out.push('"');
    out
}

pub fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}
