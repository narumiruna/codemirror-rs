//! Select code-unit search for Unicode patterns that are safe at pair interiors.

use std::borrow::Cow;

use regress::{Flags, Match, Regex};

use super::{
    compat::{self, Rewrite, ascii, hex},
    compile_unicode,
};

const MAX_DOT_PATTERN_UNITS: usize = 256;

// In code-unit mode this assertion fails only between the two units of a
// surrogate pair. Test on both sides of a single-unit dot so it also works in
// lookbehind. The pair arm is disjoint from the single-unit arm. Leave the
// original dot in place so it still observes the enclosing `s` flag.
const DOT: &str = concat!(
    r"(?:[\uD800-\uDBFF][\uDC00-\uDFFF]|",
    r"(?!(?<=[\uD800-\uDBFF])[\uDC00-\uDFFF]).(?!(?<=[\uD800-\uDBFF])[\uDC00-\uDFFF]))",
);

pub(super) enum UnitSearch {
    Original,
    Recompiled(Regex),
}

pub(super) fn compile(
    source: &[u16],
    compatible: &[u16],
    flags: Flags,
    sticky: bool,
) -> Option<UnitSearch> {
    let mut pattern = match unit_pattern(source)? {
        Cow::Borrowed(_) if !sticky => return Some(UnitSearch::Original),
        Cow::Borrowed(_) => Cow::Borrowed(compatible),
        Cow::Owned(dots) => Cow::Owned(
            compat::unicode_pattern(&dots, flags.unicode_sets, flags.icase)
                .ok()?
                .into_owned(),
        ),
    };
    if sticky {
        // regress otherwise searches the whole suffix on failure. An empty
        // fallback with a marker capture makes each attempt exact-position.
        pattern.to_mut().extend("|()".encode_utf16());
    }
    compile_unicode(&pattern, flags)
        .ok()
        .map(UnitSearch::Recompiled)
}

pub(super) fn find_sticky(
    regex: &Regex,
    input: &[u16],
    start: usize,
    requested: usize,
) -> Option<Match> {
    // Try at most two positions: the adjusted pair lead, then the requested
    // interior. Strip the marker before returning the user's captures.
    let try_at = |pos| {
        let mut matched = regex.find_from_ucs2(input, pos).next()?;
        let fallback = matched.captures.pop()?;
        fallback.is_none().then_some(matched)
    };
    match try_at(start) {
        None if requested != start => try_at(requested),
        matched => matched,
    }
}

/// Inspect validated syntax. None keeps code-point search; a borrowed result
/// needs no rewrite. A pair and either of its units have the same non-word
/// and non-line-terminator status. Thus assertions work unchanged, as do
/// consuming atoms that can only match non-surrogate BMP characters.
fn unit_pattern(pattern: &[u16]) -> Option<Cow<'_, [u16]>> {
    if !pattern
        .windows(2)
        .any(|units| units == b"\\B".map(u16::from))
    {
        return None;
    }
    let mut result = Rewrite::new(pattern);
    let mut found_boundary = false;
    let mut class = false;
    let mut i = 0;
    while let Some(&unit) = pattern.get(i) {
        match ascii(pattern, i) {
            Some(b'\\') => {
                let escape = ascii(pattern, i + 1)?;
                found_boundary |= escape == b'B' && !class;
                let digits = match escape {
                    b'x' => 2,
                    b'u' => 4,
                    b'B' if !class => 0,
                    b'b' | b'd' | b's' | b'w' | b'f' | b'n' | b'r' | b't' | b'v' | b'0' => 0,
                    byte if byte.is_ascii_punctuation() => 0,
                    _ => return None,
                };
                if digits != 0 && !safe_literal(hex(pattern, i + 2, digits)?, class) {
                    return None;
                }
                i += 2 + digits;
                continue;
            }
            Some(b'[') if !class && ascii(pattern, i + 1) != Some(b'^') => class = true,
            Some(b'[') => return None,
            Some(b']') => class = false,
            Some(op @ (b'&' | b'-')) if class && ascii(pattern, i + 1) == Some(op) => return None,
            Some(b'.') if !class => {
                if pattern.len() > MAX_DOT_PATTERN_UNITS {
                    return None;
                }
                result.replace(i, i + 1, DOT.encode_utf16());
            }
            _ if !safe_literal(unit, class) => return None,
            _ => {}
        }
        i += 1;
    }
    found_boundary.then(|| result.finish())
}

fn safe_literal(unit: u16, class: bool) -> bool {
    // Keep both range endpoints below the surrogate block. Even non-surrogate
    // endpoints could otherwise describe a range that includes it.
    unit < 0xd800 || (!class && unit > 0xdfff)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream_parser::utf16::{RegExp, RegExpMatch};

    #[test]
    fn sticky_interior_keeps_empty_and_unmatched_capture_ranges_distinct() {
        // StringStream rejects nonzero match indices, so check the capture
        // data before its index filter (see the Node fixture generator).
        let input = "x🦀a".encode_utf16().collect::<Vec<_>>();
        for flags in ["dyu", "dyv"] {
            let source = r"(?<=(?<left>\B))(?<right>.)?(?=(?<end>\B))";
            let mut regex = RegExp::new(source, flags).unwrap();
            regex.last_index = 2;
            let Some(RegExpMatch::Single(matched)) = regex.match_string(&input) else {
                panic!("/{source}/{flags} did not match inside the pair");
            };
            assert!(
                matched
                    .indices()
                    .unwrap()
                    .eq([Some(2..2), Some(2..2), None, Some(2..2)])
            );
            assert!(matched.named_indices().unwrap().eq([
                ("left", Some(2..2)),
                ("right", None),
                ("end", Some(2..2)),
            ]));
            assert_eq!(regex.last_index, 2);
        }
    }

    #[test]
    fn only_dot_expansion_has_a_length_cap() {
        let mut pattern = vec![u16::from(b'a'); MAX_DOT_PATTERN_UNITS - 3];
        pattern.extend(r"\B.".encode_utf16());
        assert!(matches!(unit_pattern(&pattern), Some(Cow::Owned(_))));
        pattern.push(u16::from(b'a'));
        assert!(unit_pattern(&pattern).is_none());
        pattern[MAX_DOT_PATTERN_UNITS - 1] = u16::from(b'a');
        assert!(matches!(unit_pattern(&pattern), Some(Cow::Borrowed(_))));
    }

    #[test]
    fn unhandled_atoms_keep_code_point_search() {
        for source in [
            r"\\B.?",
            r"\B[\uD7FF-\uE000]",
            r"\B[^a]",
            r"\B[\w&&[a-z]]",
            r"\B\p{L}",
            r"\B(.)\1",
            r"\B\u{1f980}",
            r"\B🦀",
        ] {
            let pattern = source.encode_utf16().collect::<Vec<_>>();
            assert!(unit_pattern(&pattern).is_none(), "{source}");
        }
    }
}
