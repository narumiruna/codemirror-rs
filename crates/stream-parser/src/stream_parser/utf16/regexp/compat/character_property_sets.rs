//! Lower bounded, character-only `v` property sets when `i` is active.
//!
//! After backend syntax checking, keep each ordinary property, literal, range,
//! or shorthand in its own character test. This lets the engine fold each
//! operand before union, intersection, subtraction, or complement. String
//! operands, including `\q` singletons, stay on the existing path.

use super::{
    NON_WORD, WORD, after_braces, ascii, class_code_point, class_set_character_end,
    is_string_property, property_is,
};

const MAX_CLASS_UNITS: usize = 1024;
const MAX_CLASS_DEPTH: usize = 16;
// Regress counts the outer disjunction and each group against a limit of 256.
pub(super) const MAX_SCOPE_DEPTH: usize = 255;

pub(super) fn rewrite(
    pattern: &[u16],
    start: usize,
    backwards: bool,
    scope_depth: usize,
    budget: usize,
) -> Option<(usize, Vec<u16>)> {
    let rest = pattern.get(start..)?;
    let mut parser = Parser {
        source: &rest[..rest.len().min(MAX_CLASS_UNITS)],
        pos: 0,
        backwards,
        has_property: false,
        needs_rewrite: false,
        composite: false,
        deepest_class: 0,
        budget,
    };
    let predicate = parser.class(1)?;
    if !parser.has_property || !parser.needs_rewrite || !parser.composite {
        // A lone property keeps the existing fast path.
        return None;
    }
    // Allow two assertions per class, a leaf assertion and flag group, and
    // the outer group.
    if scope_depth + 2 * parser.deepest_class + 3 > MAX_SCOPE_DEPTH {
        return None;
    }
    // All predicates are zero-width and all alternatives are inside assertions.
    // Consume exactly one code point, without leaving overlapping alternatives
    // for the engine to retry when a later term (or iteration) fails.
    let (prefix, suffix) = if backwards {
        ("(?:[^]", ")")
    } else {
        ("(?:", "[^])")
    };
    let replacement: Vec<_> = prefix
        .encode_utf16()
        .chain(predicate)
        .chain(suffix.encode_utf16())
        .collect();
    (replacement.len() <= budget).then_some((start + parser.pos, replacement))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Union,
    Intersection,
    Subtraction,
}

struct Parser<'a> {
    source: &'a [u16],
    pos: usize,
    backwards: bool,
    has_property: bool,
    needs_rewrite: bool,
    composite: bool,
    deepest_class: usize,
    budget: usize,
}

impl Parser<'_> {
    fn class(&mut self, depth: usize) -> Option<Vec<u16>> {
        if self.peek() != Some(b'[') || depth > MAX_CLASS_DEPTH {
            return None;
        }
        self.pos += 1;
        self.deepest_class = self.deepest_class.max(depth);
        self.composite |= depth > 1;
        let negated = self.peek() == Some(b'^');
        self.pos += usize::from(negated);
        self.needs_rewrite |= negated && depth > 1;
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Some(if negated {
                Vec::new()
            } else {
                "(?!)".encode_utf16().collect()
            });
        }

        let (mut body, range) = self.operand(depth)?;
        let operation = self.operation();
        if operation != Operation::Union {
            if range {
                return None;
            }
            self.needs_rewrite = true;
        }
        let multiple = self.peek() != Some(b']');
        while self.peek() != Some(b']') {
            if self.operation() != operation {
                return None;
            }
            self.composite = true;
            self.pos += if operation == Operation::Union { 0 } else { 2 };
            if operation == Operation::Intersection && self.peek() == Some(b'&') {
                return None;
            }
            let (rhs, range) = self.operand(depth)?;
            match operation {
                Operation::Union => {
                    body.push(u16::from(b'|'));
                    body.extend(rhs);
                }
                Operation::Intersection if !range => body.extend(rhs),
                Operation::Subtraction if !range => body.extend(assertion("(?!", rhs)),
                _ => return None,
            }
            if body.len() > self.budget {
                return None;
            }
        }
        self.pos += 1;
        // Only union can contain alternatives. Make the choice atomic and keep
        // it local to this class. Negation can use the same assertion directly.
        Some(if negated {
            assertion("(?!", body)
        } else if operation == Operation::Union && multiple {
            assertion("(?=", body)
        } else {
            body
        })
    }

    fn operand(&mut self, depth: usize) -> Option<(Vec<u16>, bool)> {
        if self.peek() == Some(b'[') {
            return Some((self.class(depth + 1)?, false));
        }
        let start = self.pos;
        if self.peek() == Some(b'\\') {
            match ascii(self.source, start + 1) {
                Some(b'p' | b'P') if ascii(self.source, start + 2) == Some(b'{') => {
                    let end = after_braces(self.source, start + 2);
                    let name = self.source.get(start + 3..end - 1)?;
                    if ascii(self.source, end - 1) != Some(b'}') || is_string_property(name) {
                        return None;
                    }
                    let negated = ascii(self.source, start + 1) == Some(b'P');
                    // The pinned V8 treats ASCII as the exact range in `iv`,
                    // unlike a literal ASCII range under `i`.
                    let exact = property_is(name, "ASCII");
                    self.has_property = true;
                    self.needs_rewrite |= negated || exact;
                    self.pos = end;
                    return Some((
                        self.test(
                            negated,
                            exact,
                            r"\p{"
                                .encode_utf16()
                                .chain(name.iter().copied())
                                .chain([u16::from(b'}')]),
                        ),
                        false,
                    ));
                }
                Some(escape @ (b'd' | b'D' | b's' | b'S' | b'w' | b'W')) => {
                    self.pos += 2;
                    let body = match escape {
                        b'w' => WORD.encode_utf16().collect(),
                        b'W' => NON_WORD.encode_utf16().collect(),
                        _ => self.source[start..self.pos].to_vec(),
                    };
                    return Some((self.test(false, false, body), false));
                }
                _ => {}
            }
        }

        let first = self.character()?;
        let range = self.peek() == Some(b'-') && self.operation() != Operation::Subtraction;
        let mut body = format!(r"\u{{{first:x}}}");
        if range {
            self.pos += 1;
            let last = self.character()?;
            if first > last {
                return None;
            }
            body.push('-');
            body.push_str(&format!(r"\u{{{last:x}}}"));
        }
        Some((self.test(false, false, body.encode_utf16()), range))
    }

    fn character(&mut self) -> Option<u32> {
        if matches!(self.peek(), Some(b'[' | b']' | b'-')) {
            return None;
        }
        let end = class_set_character_end(self.source, self.pos);
        let code = class_code_point(self.source.get(self.pos..end)?)?;
        self.pos = end;
        Some(code)
    }

    // A property test is a positive class under `i`; negate the assertion,
    // not the property data, to complement the already folded set.
    fn test(&self, negate: bool, exact: bool, body: impl IntoIterator<Item = u16>) -> Vec<u16> {
        let prefix = match (self.backwards, negate) {
            (false, false) => "(?=",
            (false, true) => "(?!",
            (true, false) => "(?<=",
            (true, true) => "(?<!",
        };
        let (open, close) = if exact { ("(?-i:[", "])") } else { ("[", "]") };
        prefix
            .encode_utf16()
            .chain(open.encode_utf16())
            .chain(body)
            .chain(close.encode_utf16())
            .chain([u16::from(b')')])
            .collect()
    }

    fn operation(&self) -> Operation {
        match (self.peek(), ascii(self.source, self.pos + 1)) {
            (Some(b'&'), Some(b'&')) => Operation::Intersection,
            (Some(b'-'), Some(b'-')) => Operation::Subtraction,
            _ => Operation::Union,
        }
    }

    fn peek(&self) -> Option<u8> {
        ascii(self.source, self.pos)
    }
}

fn assertion(prefix: &str, body: Vec<u16>) -> Vec<u16> {
    prefix
        .encode_utf16()
        .chain(body)
        .chain([u16::from(b')')])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream_parser::utf16::RegExp;

    fn lower(source: &str, depth: usize, budget: usize) -> Option<Vec<u16>> {
        let pattern: Vec<_> = source.encode_utf16().collect();
        let (end, replacement) = rewrite(&pattern, 0, false, depth, budget)?;
        assert_eq!(end, pattern.len());
        Some(replacement)
    }

    #[test]
    fn character_property_sets_bound_the_span_depth_and_output() {
        let budget = super::super::composite_string_sets::MAX_FOLDED_OUTPUT_UNITS;
        let body = r"\P{Ll}1";
        let atom = |width| format!("[{body}{}]", "x".repeat(width - body.len() - 2));
        assert!(lower(&atom(MAX_CLASS_UNITS), 0, budget).is_some());
        assert!(lower(&atom(MAX_CLASS_UNITS + 1), 0, budget).is_none());

        let nested = |depth| format!("{}{body}{}", "[".repeat(depth), "]".repeat(depth));
        assert!(lower(&nested(MAX_CLASS_DEPTH), 0, budget).is_some());
        assert!(lower(&nested(MAX_CLASS_DEPTH + 1), 0, budget).is_none());

        let source = r"[\P{Ll}&&[\p{ASCII}1]]";
        let replacement = lower(source, 0, budget).unwrap();
        assert!(lower(source, 0, replacement.len()).is_some());
        assert!(lower(source, 0, replacement.len() - 1).is_none());
        let depth = MAX_SCOPE_DEPTH - 2 * 2 - 3;
        assert!(lower(source, depth, budget).is_some());
        assert!(lower(source, depth + 1, budget).is_none());
        for level in [depth, depth + 1] {
            let grouped = format!("{}{source}{}", "(?:".repeat(level), ")".repeat(level));
            assert!(RegExp::new(&grouped, "iv").is_ok());
        }
    }

    #[test]
    fn character_property_sets_share_the_pattern_and_output_caps() {
        use super::super::{MAX_NEGATED_PROPERTY_PATTERN_UNITS, unicode_pattern};

        let source = r"[\P{Ll}1]";
        let mut pattern: Vec<_> = [
            source,
            &"x".repeat(MAX_NEGATED_PROPERTY_PATTERN_UNITS - source.len()),
        ]
        .concat()
        .encode_utf16()
        .collect();
        assert!(matches!(
            unicode_pattern(&pattern, true, true).unwrap(),
            std::borrow::Cow::Owned(_)
        ));
        pattern.push(u16::from(b'x'));
        assert!(matches!(
            unicode_pattern(&pattern, true, true).unwrap(),
            std::borrow::Cow::Borrowed(_)
        ));

        let atom = format!(r"[\P{{Ll}}{}]", "1".repeat(1000));
        let first = lower(&atom, 0, usize::MAX).unwrap();
        let pattern: Vec<_> = atom.repeat(2).encode_utf16().collect();
        let rewritten = unicode_pattern(&pattern, true, true).unwrap();
        assert_eq!(rewritten, [first, atom.encode_utf16().collect()].concat());

        // New property rewrites must not starve an existing folded rewrite.
        let folded: Vec<_> = format!(r"[[\q{{{}}}]]", "Σ".repeat(384))
            .encode_utf16()
            .collect();
        let pattern = [atom.encode_utf16().collect(), folded.clone()].concat();
        let rewritten = unicode_pattern(&pattern, true, true).unwrap();
        let folded = unicode_pattern(&folded, true, true).unwrap();
        assert_eq!(
            rewritten,
            [atom.encode_utf16().collect(), folded.into_owned()].concat()
        );
    }

    #[test]
    fn character_property_sets_leave_strings_to_the_existing_path() {
        for source in [
            r"[\P{Ll}\q{a}]",
            r"[\P{Ll}\q{|ab}]",
            r"[\P{Ll}&&\p{RGI_Emoji}]",
        ] {
            assert!(lower(source, 0, usize::MAX).is_none(), "{source}");
        }
    }
}
