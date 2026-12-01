use std::fmt::Write;

use regress::Regex;

use crate::{
    SearchError,
    search::regexp::{MAX_PATTERN_BYTES, compile_utf16},
};

pub(super) fn uses_multiline_window(raw: &[u16]) -> bool {
    // Test the raw source, not the atoms. For example, `\n` switches windows
    // but `\x0A` does not, even though both match LF.
    raw.iter().any(|&unit| matches!(unit, 10 | 13))
        || raw.windows(2).any(|pair| {
            matches!(
                (u8::try_from(pair[0]), u8::try_from(pair[1])),
                (Ok(b'\\'), Ok(b's' | b'W' | b'D' | b'n' | b'r')) | (Ok(b'['), Ok(b'^'))
            )
        })
}

pub(super) fn compile(raw: &[u16], ignore_case: bool) -> Result<Regex, SearchError> {
    if raw.len() > MAX_PATTERN_BYTES {
        return Err(invalid("pattern exceeds the bounded search limit"));
    }

    let mut source = String::new();
    let mut escaped = false;
    for ch in char::decode_utf16(raw.iter().copied()) {
        match ch {
            Ok(ch) => {
                source.push(ch);
                escaped = !escaped && ch == '\\';
            }
            Err(error) if !escaped => write!(source, r"\u{{{:04x}}}", error.unpaired_surrogate())
                .expect("writing to a string succeeds"),
            Err(_) => return Err(invalid("invalid Unicode identity escape")),
        }
    }

    compile_utf16(&fix_unicode_escapes(&source)?, ignore_case)
}

fn fix_unicode_escapes(source: &str) -> Result<String, SearchError> {
    let mut output = String::new();
    let mut last = 0;
    let mut escaped = false;
    for (at, ch) in source.char_indices() {
        if escaped || ch != '\\' {
            escaped = false;
            continue;
        }
        escaped = true;
        let rest = &source.as_bytes()[at..];
        if rest.starts_with(b"\\u+") || rest.starts_with(b"\\u{+") {
            return Err(invalid("invalid Unicode escape"));
        }
        if let Some(high @ 0xd800..=0xdbff) = escape_unit(rest)
            && rest[6..].starts_with(b"\\u")
            && !matches!(escape_unit(&rest[6..]), Some(0xdc00..=0xdfff))
        {
            // In regress, the high-surrogate escape can eat the next `\u`
            // even when it does not form a pair. Stop that lookahead without
            // changing the next atom. The bounded checker sees the rewrite.
            output.push_str(&source[last..at]);
            write!(output, r"\u{{{high:04x}}}").expect("writing to a string succeeds");
            last = at + 6;
        }
    }
    output.push_str(&source[last..]);
    Ok(output)
}

fn escape_unit(bytes: &[u8]) -> Option<u16> {
    let after = bytes.strip_prefix(b"\\u")?;
    let digits = std::str::from_utf8(after.get(..4)?).ok()?;
    digits
        .bytes()
        .all(|b| b.is_ascii_hexdigit())
        .then_some(())?;
    u16::from_str_radix(digits, 16).ok()
}

fn invalid(reason: &str) -> SearchError {
    SearchError::InvalidRegExp(reason.into())
}
