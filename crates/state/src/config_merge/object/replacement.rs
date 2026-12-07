//! String and RegExp replacement over the original UTF-16 units.
use super::{ConfigMergeError as Error, ConfigObject as Object, ConfigValue as V, method};
use std::{ops::Range, sync::Arc};

pub(super) struct Pattern {
    regex: regress::Regex,
    unicode: bool,
    global: bool,
    sticky: bool,
}

impl Object {
    /// Create a native RegExp search operand for `replace` or `replaceAll`.
    /// Offsets and captures use UTF-16 units, including in Unicode mode.
    pub fn regexp(source: &[u16], flags: &str) -> Result<Self, String> {
        let mut seen = Vec::new();
        for c in flags.chars() {
            if !"dgimsuvy".contains(c) || seen.contains(&c) {
                return Err("invalid RegExp flags".into());
            }
            seen.push(c);
        }
        if flags.contains('u') && flags.contains('v') {
            return Err("incompatible RegExp flags".into());
        }
        let unicode = flags.contains(['u', 'v']);
        let points: Vec<u32> = if unicode {
            char::decode_utf16(source.iter().copied())
                .map(|r| r.map_or_else(|e| e.unpaired_surrogate().into(), u32::from))
                .collect()
        } else {
            source.iter().copied().map(u32::from).collect()
        };
        let regex =
            regress::Regex::from_unicode(points.into_iter(), flags).map_err(|e| e.to_string())?;
        let mut o = Self::default();
        Arc::make_mut(&mut o.0).regexp = Some(Arc::new(Pattern {
            regex,
            unicode,
            global: flags.contains('g'),
            sticky: flags.contains('y'),
        }));
        Ok(o)
    }
}

pub(super) fn replace(receiver: &Object, args: &[&V], key: &[u16], all: bool) -> Result<V, Error> {
    let needle = args.first().copied().unwrap_or(&V::Undefined);
    let replacement = args.get(1).copied().unwrap_or(&V::Undefined);
    let pattern = match needle {
        V::Object(o) => o.0.regexp.as_deref(),
        _ => None,
    };
    if all && pattern.is_some_and(|p| !p.global) {
        return Err(Error::TypeError(key.into()));
    }
    let original = V::String(method::property_key(&V::Object(receiver.clone()), key)?);
    let V::String(input) = &original else {
        unreachable!()
    };
    let literal = if pattern.is_none() {
        method::property_key(needle, key)?
    } else {
        Vec::new()
    };
    let template = if method::callable(replacement) {
        None
    } else {
        Some(method::property_key(replacement, key)?)
    };
    let mut out = Vec::new();
    let mut last = 0;
    let mut emit = |range: Range<usize>, matched: Option<&regress::Match>| -> Result<(), Error> {
        out.extend_from_slice(&input[last..range.start]);
        if let Some(t) = &template {
            substitute(&mut out, input, &range, matched, t);
        } else {
            let capture = |r: Range<usize>| V::String(input[r].to_vec());
            let mut values = vec![capture(range.clone())];
            if let Some(m) = matched {
                values.extend(
                    m.captures
                        .iter()
                        .cloned()
                        .map(|r| r.map_or(V::Undefined, capture)),
                );
            }
            values.push(V::Number(range.start as f64));
            let groups = matched
                .filter(|m| m.named_groups().next().is_some())
                .map(|m| {
                    V::Object(
                        Object::from_entries(
                            m.named_groups()
                                .map(|(k, r)| (k, r.map_or(V::Undefined, capture))),
                        )
                        .with_prototype(None),
                    )
                });
            let mut args: Vec<_> = values.iter().collect();
            args.push(&original);
            args.extend(groups.as_ref());
            let v = method::call_unbound(replacement, key, &args)?;
            out.extend(method::property_key(&v, key)?);
        }
        last = range.end;
        Ok(())
    };
    if let Some(p) = pattern {
        let mut end = 0;
        let mut visit = |m: regress::Match| -> Result<bool, Error> {
            if p.sticky && m.start() != end {
                return Ok(false);
            }
            end = m.end();
            if m.range.is_empty() {
                end += if p.unicode
                    && matches!(input.get(end), Some(0xd800..=0xdbff))
                    && matches!(input.get(end + 1), Some(0xdc00..=0xdfff))
                {
                    2
                } else {
                    1
                };
            }
            emit(m.range.clone(), Some(&m))?;
            Ok(p.global)
        };
        if p.unicode {
            for m in p.regex.find_from_utf16(input, 0) {
                if !visit(m)? {
                    break;
                }
            }
        } else {
            for m in p.regex.find_from_ucs2(input, 0) {
                if !visit(m)? {
                    break;
                }
            }
        }
    } else if literal.is_empty() {
        for start in 0..=input.len() {
            emit(start..start, None)?;
            if !all {
                break;
            }
        }
    } else {
        let mut start = 0;
        while let Some(i) = input[start..]
            .windows(literal.len())
            .position(|s| s == literal)
        {
            let from = start + i;
            start = from + literal.len();
            emit(from..start, None)?;
            if !all {
                break;
            }
        }
    }
    out.extend_from_slice(&input[last..]);
    Ok(V::String(out))
}

fn substitute(
    out: &mut Vec<u16>,
    input: &[u16],
    range: &Range<usize>,
    m: Option<&regress::Match>,
    template: &[u16],
) {
    let mut i = 0;
    while i < template.len() {
        let c = template[i];
        i += 1;
        let next = template.get(i).copied();
        if c != 36 {
            out.push(c);
            continue;
        }
        match next {
            Some(36) => out.push(36),
            Some(38) => out.extend_from_slice(&input[range.clone()]),
            Some(96) => out.extend_from_slice(&input[..range.start]),
            Some(39) => out.extend_from_slice(&input[range.end..]),
            Some(60)
                if let Some(m) = m
                    && m.named_groups().next().is_some()
                    && let Some(end) = template[i + 1..].iter().position(|&c| c == 62) =>
            {
                let name = String::from_utf16_lossy(&template[i + 1..i + 1 + end]);
                if let Some((_, Some(r))) = m.named_groups().find(|(k, _)| *k == name) {
                    out.extend_from_slice(&input[r]);
                }
                i += end + 1;
            }
            Some(d @ 48..=57) if let Some(m) = m => {
                let mut index = usize::from(d - 48);
                if let Some(d @ 48..=57) = template.get(i + 1) {
                    let n = index * 10 + usize::from(*d - 48);
                    if n > 0 && n <= m.captures.len() {
                        index = n;
                        i += 1;
                    }
                }
                if index == 0 || index > m.captures.len() {
                    out.push(c);
                    continue;
                }
                if let Some(r) = &m.captures[index - 1] {
                    out.extend_from_slice(&input[r.clone()]);
                }
            }
            _ => {
                out.push(c);
                continue;
            }
        }
        i += 1;
    }
}
