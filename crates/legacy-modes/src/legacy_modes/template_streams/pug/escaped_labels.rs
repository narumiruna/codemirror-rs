use std::{ops::Range, sync::LazyLock};

use codemirror_syntax::{ParseError, Parser, SyntaxNode, SyntaxTree};
use regex::Regex;

// The pinned editor grammar does not tokenize JavaScript identifier escapes.
// Retry only at parser errors on an escape, and verify that every substitution
// belongs to a label in the resulting tree. Never change the stream input.
const MAX_SOURCE_BYTES: usize = 4_096;
const MAX_ESCAPES: usize = 8;

pub(super) fn parse(
    parser: &Parser,
    source: &mut String,
) -> Option<(SyntaxTree, Vec<Range<usize>>)> {
    let mut escapes: Vec<Range<usize>> = Vec::new();
    loop {
        let result = match parser.parse(source) {
            Err(ParseError::Ambiguous { .. }) => parser.parse_glr(source),
            result => result,
        };
        match result {
            Ok(tree) => return Some((tree, escapes)),
            Err(ParseError::UnexpectedToken { offset, .. })
                if escapes.len() < MAX_ESCAPES
                    && source.len() <= MAX_SOURCE_BYTES
                    && escapes.last().is_none_or(|last| last.end <= offset) =>
            {
                let (len, scalar) = decode(source.get(offset..)?)?;
                let mut utf8 = [0; 4];
                let decoded = scalar.encode_utf8(&mut utf8);
                source.replace_range(offset..offset + len, decoded);
                escapes.push(offset..offset + decoded.len());
            }
            Err(_) => return None,
        }
    }
}

fn decode(tail: &str) -> Option<(usize, char)> {
    let tail = tail.strip_prefix("\\u")?;
    let (len, hex) = if let Some(braced) = tail.strip_prefix('{') {
        let (hex, _) = braced.split_once('}')?;
        (4 + hex.len(), hex)
    } else {
        (6, tail.get(..4)?)
    };
    if hex.is_empty() || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let scalar = char::from_u32(u32::from_str_radix(hex, 16).ok()?)?;
    Some((len, scalar))
}

pub(super) fn take_label_escapes(
    node: SyntaxNode<'_>,
    source: &str,
    remaining: &mut &[Range<usize>],
) -> Option<()> {
    if remaining.is_empty() || node.name() != "Label" {
        return Some(());
    }
    let range = node.range();
    let len = remaining.partition_point(|escape| escape.start < range.end);
    if len == 0 {
        return Some(());
    }
    if remaining[0].start < range.start || remaining[len - 1].end > range.end {
        return None;
    }
    let label = &source[range];
    static IDENTIFIER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\A[$_\p{ID_Start}][$_\p{ID_Continue}\u{200c}\u{200d}]*\z")
            .expect("valid ECMAScript identifier regex")
    });
    if label == "enum" || !IDENTIFIER.is_match(label) {
        return None;
    }
    *remaining = &remaining[len..];
    Some(())
}

#[cfg(test)]
mod tests {
    use super::super::valid_binding;
    use super::{MAX_ESCAPES, MAX_SOURCE_BYTES};

    #[test]
    fn label_retries_stop_before_the_escape_or_input_limit_is_exceeded() {
        let bindings = |count| format!("= function() {{ {}: {{}} }}", r"\u0061".repeat(count));
        assert!(valid_binding(&bindings(MAX_ESCAPES)));
        assert!(!valid_binding(&bindings(MAX_ESCAPES + 1)));

        let escaped = bindings(1);
        let padding = " ".repeat(MAX_SOURCE_BYTES - "var x ".len() - escaped.len());
        assert!(valid_binding(&format!("{padding}{escaped}")));
        assert!(!valid_binding(&format!(" {padding}{escaped}")));
    }
}
