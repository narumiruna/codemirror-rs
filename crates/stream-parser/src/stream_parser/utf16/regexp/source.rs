//! Isolate the pin's class-set and identifier rules. All other grammar,
//! including reference resolution and scoped flags, goes to the native VM.

use super::{RegExpError, engine::WORK, sets::Parser};

pub(super) const MAX_SOURCE: usize = 1 << 20;

pub(super) fn prepare(source: &[u16], flags: &str) -> Result<Vec<u16>, RegExpError> {
    if source.len() > MAX_SOURCE {
        return Err(RegExpError::ResourceLimit);
    }
    let sets = flags.contains('v');
    let unicode = sets || flags.contains('u');
    let named = unicode || has_named_group(source);
    let mut out = Vec::new();
    let mut scopes = vec![];
    let mut ordinary_class = false;
    let mut parser = Parser {
        source,
        pos: 0,
        icase: flags.contains('i'),
        work: WORK,
    };
    while parser.pos < source.len() {
        if out.len() >= MAX_SOURCE {
            return Err(RegExpError::ResourceLimit);
        }
        let i = parser.pos;
        let rest = &source[i..];
        let start = |s: &[u8]| {
            rest.iter()
                .copied()
                .take(s.len())
                .eq(s.iter().copied().map(u16::from))
        };
        if sets && (start(b"[") || start(b"\\p") || start(b"\\P")) {
            let atom = parser.atom(MAX_SOURCE.saturating_sub(out.len()))?;
            out.extend(atom.encode_utf16());
            continue;
        }
        if unicode && !sets && (start(b"\\p") || start(b"\\P")) {
            let end = rest
                .get(3..)
                .and_then(|s| s.iter().position(|&u| u == 125))
                .ok_or(RegExpError::Pattern(i))?
                + 3;
            if rest[2] != 123
                || String::from_utf16(&rest[3..end])
                    .ok()
                    .and_then(|s| super::super::unicode::property(&s))
                    .is_none()
            {
                return Err(RegExpError::Pattern(i));
            }
            parser.pos = i + end + 1;
            out.extend_from_slice(&source[i..parser.pos]);
            continue;
        }
        if !ordinary_class
            && (start(b"(?<") && !start(b"(?<=") && !start(b"(?<!") || named && start(b"\\k<"))
        {
            if start(b"(") {
                scopes.push(parser.icase);
            }
            let mut p = i + 3;
            while p < source.len() {
                if source[p] == b'>' as u16 {
                    p += 1;
                    break;
                }
                if source[p] == b'\\' as u16 {
                    if let Some(end) = escaped_gt(&source[p..]) {
                        out.extend_from_slice(&source[i..p]);
                        out.push(b'>' as u16);
                        p += end;
                        parser.pos = p;
                        break;
                    }
                    p += 1;
                }
                p += 1;
            }
            if parser.pos != i {
                continue;
            }
            parser.pos = p.min(source.len());
            out.extend_from_slice(&source[i..parser.pos]);
            continue;
        }
        if start(b"\\") {
            parser.pos = (i + 2).min(source.len());
        } else {
            if ordinary_class {
                ordinary_class = !start(b"]");
            } else if start(b"[") {
                ordinary_class = true;
            } else if start(b"(") {
                scopes.push(parser.icase);
                if start(b"(?") {
                    let mut active = true;
                    for &unit in &rest[2..] {
                        match u8::try_from(unit) {
                            Ok(b'-') => active = false,
                            Ok(b'i') => parser.icase = active,
                            Ok(b'm' | b's') => {}
                            _ => break,
                        }
                    }
                }
            } else if start(b")")
                && let Some(scope) = scopes.pop()
            {
                parser.icase = scope;
            }
            parser.pos += 1;
        }
        out.extend_from_slice(&source[i..parser.pos]);
    }
    if out.len() > MAX_SOURCE {
        return Err(RegExpError::ResourceLimit);
    }
    Ok(out)
}

fn has_named_group(source: &[u16]) -> bool {
    let mut class = false;
    let mut i = 0;
    while i < source.len() {
        match source[i] {
            92 => i += 1,
            91 => class = true,
            93 => class = false,
            40 if !class && matches!(source[i+1..], [63,60,c,..] if !matches!(c,61|33)) => {
                return true;
            }
            _ => {}
        }
        i += 1;
    }
    false
}

fn escaped_gt(source: &[u16]) -> Option<usize> {
    if source.get(1) != Some(&(b'u' as u16)) {
        return None;
    }
    let braces = source.get(2) == Some(&(b'{' as u16));
    let start = if braces { 3 } else { 2 };
    let mut cp = 0u32;
    let mut end = start;
    while braces || end < 6 {
        let u = *source.get(end)?;
        if braces && u == 125 {
            break;
        }
        cp = cp
            .checked_mul(16)?
            .checked_add(char::from_u32(u.into())?.to_digit(16)?)?;
        end += 1;
    }
    (cp == 62).then_some(end + usize::from(braces))
}

// Names in this pass have already been checked by the VM compiler.
fn decoded_identifier(units: &[u16]) -> Option<String> {
    let mut decoded = Vec::new();
    let mut i = 0;
    while let Some(&u) = units.get(i) {
        if u != 92 {
            decoded.push(u);
            i += 1;
            continue;
        }
        i += 2;
        let braced = units.get(i) == Some(&123);
        if braced {
            i += 1;
        }
        let end = if braced {
            i + units[i..].iter().position(|&u| u == 125)?
        } else {
            i + 4
        };
        let cp = u32::from_str_radix(&String::from_utf16(units.get(i..end)?).ok()?, 16).ok()?;
        if cp <= 0xffff {
            decoded.push(cp as u16);
        } else {
            decoded.extend_from_slice(char::from_u32(cp)?.encode_utf16(&mut [0; 2]));
        }
        i = end + usize::from(braced);
    }
    String::from_utf16(&decoded).ok()
}

/// At a pair interior V8 cannot consume a Unicode character in either
/// direction. Assertions see two non-word, non-newline units; neither line
/// anchor holds. Run once on empty input with those anchor values, retaining
/// capture participation for any interior the search reaches.
pub(super) fn interior_source(source: &[u16], names: &[super::NamedCapture]) -> Option<Vec<u16>> {
    if ![b"\\B".as_slice(), b"(?!", b"(?<!"].iter().any(|s| {
        source
            .windows(s.len())
            .any(|w| w.iter().copied().eq(s.iter().copied().map(u16::from)))
    }) {
        return None;
    }
    let mut out = Vec::new();
    let mut class = false;
    let mut i = 0;
    let capture_names: std::collections::HashMap<usize, &str> = names
        .iter()
        .flat_map(|g| g.numbers.iter().map(|&n| (n, g.name.as_str())))
        .collect();
    let mut number = 0;
    let mut open = Vec::new();
    while i < source.len() {
        let unit = source[i];
        if !class && unit == 40 {
            let capture = source.get(i + 1) != Some(&63)
                || matches!(source[i+1..], [63,60,c,..] if !matches!(c,61|33));
            if capture {
                number += 1;
            }
            open.push(if capture { number } else { 0 });
        } else if !class && unit == 41 {
            open.pop();
        }
        if !class && matches!(source[i..], [92, 49..=57, ..]) {
            i += 1;
            let mut n = 0usize;
            while let Some(&u @ 48..=57) = source.get(i) {
                n = n.saturating_mul(10).saturating_add(usize::from(u - 48));
                i += 1;
            }
            out.extend(if open.contains(&n) { "(?:)" } else { "[]" }.encode_utf16());
            continue;
        }
        if !class
            && (matches!(source[i..], [40,63,60,c,..] if !matches!(c,61|33))
                || matches!(source[i..], [92, 107, 60, ..]))
        {
            let end = i + 3 + source[i + 3..].iter().position(|&c| c == 62)? + 1;
            if unit == 92 {
                let name = decoded_identifier(&source[i + 3..end - 1])?;
                out.extend(
                    if open
                        .iter()
                        .any(|n| capture_names.get(n) == Some(&name.as_str()))
                    {
                        "(?:)"
                    } else {
                        "[]"
                    }
                    .encode_utf16(),
                );
            } else {
                out.extend_from_slice(&source[i..end]);
            }
            i = end;
            continue;
        }
        if unit == b'\\' as u16 && i + 1 < source.len() {
            out.extend_from_slice(&source[i..i + 2]);
            i += 2;
            continue;
        }
        if unit == b'[' as u16 {
            class = true;
        } else if unit == b']' as u16 {
            class = false;
        }
        if !class && matches!(unit, 36 | 94) {
            out.extend("(?!)".encode_utf16());
        } else {
            out.push(unit);
        }
        i += 1;
    }
    Some(out)
}
