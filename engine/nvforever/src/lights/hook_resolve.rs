//! Resolves the `NVF_LIGHTS_*` defs of the vendored `pbr_functions.wesl` in its text, for
//! tests that read it (#6219; nvforever lights/hook_text.rs, and nvf-shader-tests, which
//! includes this file). Every `@if` whose condition names one of them is resolved: a
//! condition that comes out true loses its attribute (and a block under it its braces, as
//! wesl flattens it), one that comes out false loses the item it guards, and one that still
//! depends on another flag keeps its attribute with the run's defs taken out of it. Nothing
//! else changes, so a test can look for a hook's lines as they are written there. Plain text
//! and the standard library only.

/// The vendored file, read from the source tree.
pub fn vendored() -> String {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../vendor/bevy_pbr/src/render/pbr_functions.wesl");
    std::fs::read_to_string(path).expect("the vendored pbr_functions.wesl").replace("\r\n", "\n")
}

/// The `NVF_LIGHTS_*` defs `resolve` decides; any other is a flag it leaves alone.
pub const RUN_DEFS: [&str; 5] = ["NVF_LIGHTS_DISPLAY", "NVF_LIGHTS_PHYSICAL", "NVF_LIGHTS_SSS", "NVF_LIGHTS_RT_SHADOWS", "NVF_LIGHTS_PAIRING"];

/// `source` with every `@if` that names one of [`RUN_DEFS`] resolved, `on` being the ones
/// set. Panics on an `@elif`/`@else` after such an `@if` (the file has none: a chain would
/// need its siblings' conditions).
pub fn resolve(source: &str, on: &[&str]) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(at) = rest.find("@if(") {
        let (before, from) = rest.split_at(at);
        out.push_str(before);
        let close = matching(from, 3, b'(', b')');
        let cond = &from[4..close];
        let after = &from[close + 1..];
        if !RUN_DEFS.iter().any(|d| names(cond, d)) {
            out.push_str(&from[..close + 1]);
            rest = after;
            continue;
        }
        let expr = Expr::parse(cond);
        match expr.with(on) {
            Expr::Bool(true) if after.trim_start_matches(' ').starts_with('{') => {
                // A block under the attribute is flattened (wesl's rule): its braces go with
                // the attribute, and what it holds is resolved in its place.
                let open = after.find('{').expect("the block");
                let end = item_end(after);
                let inner = &after[open + 1..end - 1];
                let inner = inner.strip_prefix('\n').unwrap_or(inner);
                let inner = inner.trim_end_matches(' ');
                strip_attribute(&mut out, "\n");
                out.push_str(&resolve(inner, on));
                rest = after[end..].strip_prefix('\n').unwrap_or(&after[end..]);
            }
            Expr::Bool(true) => {
                // The attribute goes, with the line break after it when it stood alone.
                rest = strip_attribute(&mut out, after);
            }
            Expr::Bool(false) => {
                let mut end = item_end(after);
                // A comment closing the item's last line goes with it.
                let line = after[end..].find('\n').unwrap_or(after.len() - end);
                if after[end..end + line].trim_start().starts_with("//") {
                    end += line;
                }
                assert!(!next_is_chain(&after[end..]), "an @elif/@else after `@if({cond})`");
                rest = strip_attribute(&mut out, &after[end..]);
            }
            left => {
                out.push_str(&format!("@if({left})"));
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Whether `cond` names `def` as a whole word.
fn names(cond: &str, def: &str) -> bool {
    cond.match_indices(def).any(|(i, _)| {
        let end = i + def.len();
        cond[end..].chars().next().is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_'))
            && cond[..i].chars().next_back().is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_'))
    })
}

/// Drop the indentation `out` ends with and the line break `after` starts with when the
/// attribute (or the item it guarded) stood on lines of its own; else a single space.
fn strip_attribute<'a>(out: &mut String, after: &'a str) -> &'a str {
    let line_start = out.rfind('\n').map_or(0, |i| i + 1);
    let alone_before = out[line_start..].trim().is_empty();
    if alone_before {
        if let Some(rest) = after.strip_prefix('\n') {
            out.truncate(line_start);
            return rest;
        }
        if let Some(rest) = after.strip_prefix(' ') {
            return rest;
        }
    }
    after.strip_prefix(' ').unwrap_or(after)
}

/// The byte after the item that starts in `text` (blank lines and comments skipped): at the
/// first `;` outside brackets, or at the brace that closes its first `{`.
fn item_end(text: &str) -> usize {
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut depth = 0i32;
    let mut braced = false;
    while i < bytes.len() {
        if bytes[i..].starts_with(b"//") {
            i += text[i..].find('\n').unwrap_or(text.len() - i);
            continue;
        }
        match bytes[i] {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth -= 1,
            b'{' => {
                depth += 1;
                braced = true;
            }
            b'}' => {
                depth -= 1;
                if braced && depth == 0 {
                    // An `if` goes on through its `else` (comments may stand between).
                    let mut next = i + 1;
                    loop {
                        while next < bytes.len() && bytes[next].is_ascii_whitespace() {
                            next += 1;
                        }
                        if !bytes[next..].starts_with(b"//") {
                            break;
                        }
                        next += text[next..].find('\n').unwrap_or(text.len() - next);
                    }
                    if bytes[next..].starts_with(b"else") && !bytes.get(next + 4).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_') {
                        i = next + 4;
                        continue;
                    }
                    // An import's list (`import a::{b, c};`) ends at its `;`.
                    return i + 1 + usize::from(bytes.get(i + 1) == Some(&b';'));
                }
            }
            b';' if depth == 0 && !braced => return i + 1,
            _ => {}
        }
        i += 1;
    }
    panic!("an item that does not end: {:?}", &text[..text.len().min(120)]);
}

/// Whether the next item after a removed one is an `@elif` or `@else`.
fn next_is_chain(text: &str) -> bool {
    let t = text.trim_start();
    t.starts_with("@elif") || t.starts_with("@else")
}

/// The index of the bracket closing the one at `open` in `text`.
fn matching(text: &str, open: usize, l: u8, r: u8) -> usize {
    let mut depth = 0;
    for (i, &b) in text.as_bytes().iter().enumerate().skip(open) {
        if b == l {
            depth += 1;
        } else if b == r {
            depth -= 1;
            if depth == 0 {
                return i;
            }
        }
    }
    panic!("an unclosed bracket in {:?}", &text[..text.len().min(120)]);
}

/// A condition: flags, `!`, `&&`, `||` and brackets (what the file's `@if`s use).
#[derive(Debug, Clone, PartialEq)]
enum Expr {
    Bool(bool),
    Flag(String),
    Not(Box<Expr>),
    And(Vec<Expr>),
    Or(Vec<Expr>),
}

impl Expr {
    fn parse(text: &str) -> Expr {
        let tokens = tokens(text);
        let mut at = 0;
        let expr = Self::or(&tokens, &mut at);
        assert_eq!(at, tokens.len(), "a condition left over in {text:?}");
        expr
    }

    fn or(t: &[String], at: &mut usize) -> Expr {
        let mut terms = vec![Self::and(t, at)];
        while t.get(*at).is_some_and(|s| s == "||") {
            *at += 1;
            terms.push(Self::and(t, at));
        }
        if terms.len() == 1 { terms.pop().unwrap() } else { Expr::Or(terms) }
    }

    fn and(t: &[String], at: &mut usize) -> Expr {
        let mut terms = vec![Self::unary(t, at)];
        while t.get(*at).is_some_and(|s| s == "&&") {
            *at += 1;
            terms.push(Self::unary(t, at));
        }
        if terms.len() == 1 { terms.pop().unwrap() } else { Expr::And(terms) }
    }

    fn unary(t: &[String], at: &mut usize) -> Expr {
        let token = t[*at].clone();
        *at += 1;
        match token.as_str() {
            "!" => Expr::Not(Box::new(Self::unary(t, at))),
            "(" => {
                let inner = Self::or(t, at);
                assert_eq!(t[*at], ")");
                *at += 1;
                inner
            }
            "true" => Expr::Bool(true),
            "false" => Expr::Bool(false),
            _ => Expr::Flag(token),
        }
    }

    /// This condition with the run's defs decided (`on` set, the rest of [`RUN_DEFS`] not)
    /// and simplified.
    fn with(&self, on: &[&str]) -> Expr {
        match self {
            Expr::Bool(b) => Expr::Bool(*b),
            Expr::Flag(f) if RUN_DEFS.contains(&f.as_str()) => Expr::Bool(on.contains(&f.as_str())),
            Expr::Flag(f) => Expr::Flag(f.clone()),
            Expr::Not(e) => match e.with(on) {
                Expr::Bool(b) => Expr::Bool(!b),
                e => Expr::Not(Box::new(e)),
            },
            Expr::And(terms) => {
                let mut left = Vec::new();
                for term in terms.iter().map(|t| t.with(on)) {
                    match term {
                        Expr::Bool(false) => return Expr::Bool(false),
                        Expr::Bool(true) => {}
                        term => left.push(term),
                    }
                }
                match left.len() {
                    0 => Expr::Bool(true),
                    1 => left.pop().unwrap(),
                    _ => Expr::And(left),
                }
            }
            Expr::Or(terms) => {
                let mut left = Vec::new();
                for term in terms.iter().map(|t| t.with(on)) {
                    match term {
                        Expr::Bool(true) => return Expr::Bool(true),
                        Expr::Bool(false) => {}
                        term => left.push(term),
                    }
                }
                match left.len() {
                    0 => Expr::Bool(false),
                    1 => left.pop().unwrap(),
                    _ => Expr::Or(left),
                }
            }
        }
    }
}

impl std::fmt::Display for Expr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Expr::Bool(b) => write!(f, "{b}"),
            Expr::Flag(name) => write!(f, "{name}"),
            Expr::Not(e) => match **e {
                Expr::Flag(_) | Expr::Bool(_) => write!(f, "!{e}"),
                _ => write!(f, "!({e})"),
            },
            Expr::And(terms) => {
                for (i, t) in terms.iter().enumerate() {
                    if i > 0 {
                        write!(f, " && ")?;
                    }
                    match t {
                        Expr::Or(_) => write!(f, "({t})")?,
                        _ => write!(f, "{t}")?,
                    }
                }
                Ok(())
            }
            Expr::Or(terms) => {
                for (i, t) in terms.iter().enumerate() {
                    if i > 0 {
                        write!(f, " || ")?;
                    }
                    write!(f, "{t}")?;
                }
                Ok(())
            }
        }
    }
}

fn tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '&' || c == '|' {
            chars.next();
            assert_eq!(chars.next(), Some(c), "a single {c} in {text:?}");
            out.push(format!("{c}{c}"));
        } else if c == '!' || c == '(' || c == ')' {
            chars.next();
            out.push(c.to_string());
        } else {
            let mut word = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_ascii_alphanumeric() || c == '_' {
                    word.push(c);
                    chars.next();
                } else {
                    break;
                }
            }
            assert!(!word.is_empty(), "an unexpected {c:?} in {text:?}");
            out.push(word);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conditions_resolve_and_keep_the_other_flags() {
        let src = "a\n@if(NVF_LIGHTS_DISPLAY && X)\nlet b = 1;\n    @if(NVF_LIGHTS_PHYSICAL)\n    let c = f(\n        2);\n@if(NVF_LIGHTS_DISPLAY) import x::y;\n@if(!NVF_LIGHTS_DISPLAY || Y) {\n  z();\n}\n@if(Z)\nlet d = 3;\n";
        let out = resolve(src, &["NVF_LIGHTS_DISPLAY"]);
        assert_eq!(out, "a\n@if(X)\nlet b = 1;\nimport x::y;\n@if(Y) {\n  z();\n}\n@if(Z)\nlet d = 3;\n");
        let out = resolve(src, &["NVF_LIGHTS_PHYSICAL"]);
        assert_eq!(out, "a\n    let c = f(\n        2);\n  z();\n@if(Z)\nlet d = 3;\n");
    }
}
