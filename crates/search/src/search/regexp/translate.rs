use std::{borrow::Cow, collections::HashSet, iter::Peekable, mem, str::Chars};

use crate::search::SearchError;

type PatternChars<'a> = Peekable<Chars<'a>>;

// regress 0.12.0 accepts `space` and `White_Space` but omits the `WSpace`
// alias. Both matchers use its ECMAScript property-name validation.
pub(super) fn canonicalize_property_aliases(pattern: &str) -> Cow<'_, str> {
    if !pattern.contains("{WSpace}") {
        return Cow::Borrowed(pattern);
    }
    let mut output = None;
    let mut end = 0;
    let mut chars = pattern.char_indices();
    while let Some((_, ch)) = chars.next() {
        if ch == '\\'
            && let Some((at, 'p' | 'P')) = chars.next()
            && pattern[at + 1..].starts_with("{WSpace}")
        {
            let out = output.get_or_insert_with(|| String::with_capacity(pattern.len()));
            out.push_str(&pattern[end..at + 1]);
            out.push_str("{space}");
            end = at + 1 + "{WSpace}".len();
        }
    }
    match output {
        Some(mut out) => {
            out.push_str(&pattern[end..]);
            Cow::Owned(out)
        }
        None => Cow::Borrowed(pattern),
    }
}

fn invalid(reason: &str) -> SearchError {
    SearchError::InvalidRegExp(reason.into())
}

#[derive(Default)]
pub(in crate::search) struct CaptureNames {
    current: HashSet<String>,
    previous: HashSet<String>,
}

impl CaptureNames {
    pub(in crate::search) fn insert(&mut self, name: String) -> Result<(), SearchError> {
        if !self.current.insert(name) {
            return Err(invalid("duplicate named capture in the same alternative"));
        }
        Ok(())
    }

    pub(in crate::search) fn end_alternative(&mut self) {
        // Disjoint alternatives can share a name. Keep their union for the
        // enclosing branch, where any of these captures can be active.
        if self.previous.len() < self.current.len() {
            mem::swap(&mut self.previous, &mut self.current);
        }
        self.previous.extend(self.current.drain());
    }

    pub(in crate::search) fn append_group(&mut self, mut group: Self) -> Result<(), SearchError> {
        group.end_alternative();
        // Move the smaller set to avoid repeatedly moving every name in a
        // deeply nested group. A shared name here could match twice.
        if self.current.len() < group.previous.len() {
            mem::swap(&mut self.current, &mut group.previous);
        }
        for name in group.previous {
            self.insert(name)?;
        }
        Ok(())
    }
}

#[derive(Default)]
pub(in crate::search) struct ScopedModifiers {
    pub(in crate::search) ignore_case: Option<bool>,
    pub(in crate::search) multiline: Option<bool>,
    pub(in crate::search) dot_all: Option<bool>,
}

pub(in crate::search) fn scoped_modifiers(
    first: char,
    rest: &mut PatternChars<'_>,
) -> Result<ScopedModifiers, SearchError> {
    let mut modifiers = ScopedModifiers::default();
    let mut enable = true;
    for ch in std::iter::once(first).chain(rest) {
        let flag = match ch {
            'i' => &mut modifiers.ignore_case,
            'm' => &mut modifiers.multiline,
            's' => &mut modifiers.dot_all,
            '-' if enable => {
                enable = false;
                continue;
            }
            ':' if modifiers.ignore_case.is_some()
                || modifiers.multiline.is_some()
                || modifiers.dot_all.is_some() =>
            {
                return Ok(modifiers);
            }
            _ => break,
        };
        if flag.replace(enable).is_some() {
            break;
        }
    }
    Err(invalid("invalid or unsupported scoped modifiers"))
}

pub(super) fn hex(rest: &mut PatternChars<'_>, count: usize) -> Result<u32, SearchError> {
    let mut value = 0;
    for _ in 0..count {
        let digit = rest
            .next()
            .and_then(|ch| ch.to_digit(16))
            .ok_or_else(|| invalid("invalid hexadecimal escape"))?;
        value = value * 16 + digit;
    }
    Ok(value)
}

pub(in crate::search) fn capture_name(rest: &mut PatternChars<'_>) -> Result<String, SearchError> {
    let mut name = String::new();
    loop {
        let ch = match rest.next() {
            Some('\\') if rest.next_if_eq(&'u').is_some() => unicode_escape(rest)?,
            Some(ch) => ch,
            None => return Err(invalid("unclosed capture name")),
        };
        // The pinned engine also accepts an escaped closing angle as the delimiter.
        if ch == '>' && !name.is_empty() {
            break;
        }
        if ch.is_ascii() && !matches!(ch, '$' | '_') && !ch.is_ascii_alphanumeric()
            || name.is_empty() && ch.is_ascii_digit()
        {
            return Err(invalid("invalid capture name"));
        }
        name.push(ch);
    }
    if !name.is_ascii() {
        // Check Unicode IdentifierStart/IdentifierPart using one empty named
        // group. ASCII syntax characters cannot occur in the decoded name.
        regress::Regex::with_flags(&format!("(?<{name}>)"), "u")
            .map_err(|_| invalid("invalid capture name"))?;
    }
    Ok(name)
}

fn unicode_escape(rest: &mut PatternChars<'_>) -> Result<char, SearchError> {
    let value = if rest.next_if_eq(&'{').is_some() {
        if !rest.peek().is_some_and(char::is_ascii_hexdigit) {
            return Err(invalid("empty Unicode code point escape"));
        }
        let mut value = 0;
        while rest.peek().is_some_and(char::is_ascii_hexdigit) {
            value = value * 16 + hex(rest, 1)?;
            if value > 0x10FFFF {
                return Err(invalid("invalid Unicode code point"));
            }
        }
        if rest.next_if_eq(&'}').is_none() {
            return Err(invalid("unclosed Unicode code point escape"));
        }
        value
    } else {
        let high = hex(rest, 4)?;
        if (0xD800..=0xDBFF).contains(&high) {
            if rest.next() != Some('\\') || rest.next() != Some('u') {
                return Err(invalid("lone surrogate escape"));
            }
            let low = hex(rest, 4)?;
            if !(0xDC00..=0xDFFF).contains(&low) {
                return Err(invalid("invalid surrogate pair"));
            }
            0x10000 + (high - 0xD800) * 0x400 + low - 0xDC00
        } else {
            high
        }
    };
    char::from_u32(value).ok_or_else(|| invalid("lone surrogate escape"))
}
