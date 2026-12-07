//! A bounded syntax witness for a pattern the executable compiler could not
//! fit. A nonempty run of literal PatternCharacters in atom position has the
//! syntax of one atom, including before a quantifier. Its *language* differs:
//! this source is only for validation, never execution.

use super::MAX_PATTERN_BYTES;

pub(super) fn source(mut rest: &[u16]) -> Option<Vec<u16>> {
    let original_len = rest.len();
    let syntax_char = |u: u16| u8::try_from(u).is_ok_and(|b| br"^$\.*+?()[]{}|".contains(&b));
    let mut out = Vec::new();
    while let Some(&unit) = rest.first() {
        if !syntax_char(unit) {
            if out.len() == MAX_PATTERN_BYTES {
                return None;
            }
            out.push(u16::from(b'a'));
            let end = rest
                .iter()
                .position(|&u| syntax_char(u))
                .unwrap_or(rest.len());
            rest = &rest[end..];
        } else {
            // Preserve all syntax tokens verbatim, even malformed ones. For
            // an unknown header or missing delimiter keep the remaining tail.
            let n = token_len(rest);
            if n > MAX_PATTERN_BYTES - out.len() {
                return None;
            }
            out.extend_from_slice(&rest[..n]);
            rest = &rest[n..];
        }
    }
    (out.len() < original_len).then_some(out)
}

// Search uses Unicode mode, not v mode: bracket classes do not nest.
fn token_len(s: &[u16]) -> usize {
    let ascii = |i: usize| s.get(i).and_then(|&u| u8::try_from(u).ok());
    let through = |end: u8| {
        s.iter()
            .position(|&u| u == u16::from(end))
            .map_or(s.len(), |i| i + 1)
    };
    match ascii(0) {
        Some(b'[') => {
            let mut escaped = false;
            for (i, &u) in s.iter().enumerate().skip(1) {
                if !escaped && u == u16::from(b']') {
                    return i + 1;
                }
                escaped = !escaped && u == u16::from(b'\\');
            }
            s.len()
        }
        Some(b'{') => through(b'}'),
        Some(b'(') if ascii(1) == Some(b'?') => match ascii(2) {
            Some(b':' | b'=' | b'!') => 3,
            Some(b'<') if matches!(ascii(3), Some(b'=' | b'!')) => 4,
            Some(b'<') => through(b'>'),
            Some(b'i' | b'm' | b's' | b'-') => through(b':'),
            _ => s.len(),
        },
        Some(b'\\') => match ascii(1) {
            Some(b'u' | b'p' | b'P') if ascii(2) == Some(b'{') => through(b'}'),
            Some(b'k') if ascii(2) == Some(b'<') => through(b'>'),
            Some(b'u') => 6.min(s.len()),
            Some(b'x') => 4.min(s.len()),
            Some(b'c') => 3.min(s.len()),
            Some(b'0'..=b'9') => {
                1 + s[1..]
                    .iter()
                    .take_while(|&&u| (48..=57).contains(&u))
                    .count()
            }
            _ => 2.min(s.len()),
        },
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codemirror_stream_parser::utf16::RegExp;

    #[test]
    fn reduction_preserves_syntax_at_token_boundaries() {
        for atom in [
            r"\u0041",
            r"\u{41}",
            r"\cA",
            r"\x41",
            r"\0",
            r"\01",
            r"\uZ000",
            r"\c1",
            r"\p{ASCII}",
            r"\p{Bad}",
            r"[\]a]",
            r"[z-a]",
            "{3,2}",
            "{1,3}",
            "(?<x>abc)",
            "(?<1>bad)",
            "(?<x>a)(?<x>b)",
            "(?<=a)",
            "(?<!a)",
            "(?ii:a)",
            r"(?<x>a)\k<x>",
            r"(a)\12",
            "\\",
        ] {
            for suffix in ["", "123", "(b)", "ABC+"] {
                let pattern: Vec<_> = format!("prefix{atom}{suffix}").encode_utf16().collect();
                let reduced = source(&pattern).unwrap();
                assert_eq!(
                    RegExp::new_utf16(&pattern, "mu").is_ok(),
                    RegExp::new_utf16(&reduced, "mu").is_ok(),
                    "{atom}{suffix}"
                );
            }
        }
        assert!(source(&vec![u16::from(b'|'); MAX_PATTERN_BYTES + 1]).is_none());
    }
}
