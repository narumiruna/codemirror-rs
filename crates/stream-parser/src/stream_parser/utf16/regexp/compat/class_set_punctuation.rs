//! Adapt the input to regress's `v` class parser before it checks syntax.

use std::borrow::Cow;

use super::{Rewrite, after_braces, ascii, class_set_character_end};

/// Escape adjacent, distinct reserved punctuators without changing an operand
/// or range endpoint. This scan adds at most one unit per source unit, adds no
/// nesting, and leaves the source for subsequent compatibility limits intact.
pub(in super::super) fn backend_pattern(pattern: &[u16]) -> Result<Cow<'_, [u16]>, regress::Error> {
    let mut result = Rewrite::new(pattern);
    let mut depth = 0_usize;
    let mut in_string = false;
    let mut previous_punctuator = false;
    let mut at = 0;
    while at < pattern.len() {
        let after_punctuator = std::mem::take(&mut previous_punctuator);
        match ascii(pattern, at) {
            Some(b'[' | b']') if in_string => return Err(invalid_character()),
            Some(b'[') => {
                depth += 1;
                // The first caret is the negation marker, not a class character.
                at += usize::from(ascii(pattern, at + 1) == Some(b'^'));
            }
            Some(b']') => depth = depth.saturating_sub(1),
            Some(b'}') if in_string => in_string = false,
            Some(b'\\') => {
                let body = at + 2;
                match ascii(pattern, at + 1) {
                    Some(b'q')
                        if depth != 0 && !in_string && ascii(pattern, body) == Some(b'{') =>
                    {
                        in_string = true;
                        at = body + 1;
                    }
                    Some(b'p' | b'P') if !in_string && ascii(pattern, body) == Some(b'{') => {
                        at = after_braces(pattern, body);
                    }
                    Some(b'b') if depth != 0 => {
                        // Give the backend backspace before it checks range ordering.
                        result.replace(at, body, [0x08]);
                        at = body;
                    }
                    _ => at = class_set_character_end(pattern, at),
                }
                continue;
            }
            Some(byte) if depth != 0 && reserved_double_punctuator(byte) => {
                let next = ascii(pattern, at + 1);
                if next == Some(byte) {
                    if byte != b'&' || in_string || ascii(pattern, at + 2) == Some(b'&') {
                        return Err(invalid_character());
                    }
                    // Keep the intersection operator intact. The backend checks
                    // its placement; inside a string it is not an operator.
                    at += 2;
                    continue;
                }
                if after_punctuator || next.is_some_and(reserved_double_punctuator) {
                    // regress checks that both symbols are in the reserved list,
                    // not that they are equal. Escape literals on either side,
                    // including a lone `&` that the backend can misread as syntax.
                    result.replace(at, at + 1, [u16::from(b'\\'), u16::from(byte)]);
                }
                previous_punctuator = true;
            }
            _ => {}
        }
        at += 1;
    }
    Ok(result.finish())
}

fn reserved_double_punctuator(byte: u8) -> bool {
    b"!#$%&*+,.:;<=>?@^`~".contains(&byte)
}

fn invalid_character() -> regress::Error {
    regress::Error {
        text: "Invalid class set character".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_input_grows_by_at_most_one_unit_per_literal() {
        let source: Vec<_> = format!("[{}]", "#$".repeat(4096)).encode_utf16().collect();
        let adapted = backend_pattern(&source).unwrap();
        assert_eq!(adapted.len(), 2 * source.len() - 2);

        let untouched: Vec<_> = r"\b[^\p{ASCII}&&[#]]".encode_utf16().collect();
        assert!(matches!(backend_pattern(&untouched), Ok(Cow::Borrowed(_))));
    }
}
