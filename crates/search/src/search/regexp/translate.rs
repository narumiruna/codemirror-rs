use std::{borrow::Cow, collections::HashSet, fmt::Write, iter::Peekable, mem, str::Chars};

use regex_syntax::hir::{Class, ClassUnicode, ClassUnicodeRange, HirKind};

use crate::search::SearchError;

const SPACE: &str = r" \t\n\r\x0B\x0C\x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";

type PatternChars<'a> = Peekable<Chars<'a>>;

pub(super) struct Translation {
    pub(super) source: String,
    pub(super) capture_slots: usize,
    pub(super) word_boundary: bool,
    pub(super) line_anchor: bool,
}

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

// Rewrite ECMAScript atoms for the linear Rust matcher. Do not let Rust-only
// escape or quantifier syntax through just because that matcher accepts it.
pub(super) fn translate(pattern: &str, ignore_case: bool) -> Result<Translation, SearchError> {
    let pattern = canonicalize_property_aliases(pattern);
    let mut rest = pattern.chars().peekable();
    let mut output = String::with_capacity(pattern.len());
    let mut in_class = false;
    let mut range_end = false;
    let mut word_boundary = false;
    let mut changes_case = false;
    let mut line_anchor = false;
    let mut multiline = true;
    let mut dot_all = false;
    let mut fold_properties = ignore_case;
    let mut group_scopes = Vec::new();
    let mut capture_names = CaptureNames::default();
    let mut capture_slots = 1; // The full match is slot zero.
    while let Some(ch) = rest.next() {
        let class_atom = in_class && ch != ']';
        let class_escape = class_atom
            && ch == '\\'
            && matches!(
                rest.peek(),
                Some('d' | 'D' | 'w' | 'W' | 's' | 'S' | 'p' | 'P')
            );
        match ch {
            '[' if in_class => output.push_str(r"\["),
            '[' => {
                if rest.next_if_eq(&']').is_some() {
                    output.push_str("[a&&b]"); // The empty class never matches.
                    continue;
                }
                if rest.next_if_eq(&'^').is_some() {
                    if rest.next_if_eq(&']').is_some() {
                        output.push_str("(?s:.)");
                        continue;
                    }
                    output.push_str("[^");
                } else {
                    output.push('[');
                }
                in_class = true;
            }
            ']' if in_class => {
                in_class = false;
                output.push(']');
            }
            ']' | '}' if !in_class => return Err(invalid("unescaped closing bracket")),
            '(' if !in_class => {
                let flags = (multiline, dot_all, fold_properties);
                if rest.next_if_eq(&'?').is_none() {
                    capture_slots += 1;
                    output.push('(');
                } else {
                    match rest.next() {
                        Some(':') => output.push_str("(?:"),
                        Some('<') if !matches!(rest.peek(), Some('=' | '!')) => {
                            // The group's own name belongs to the enclosing branch.
                            capture_names.insert(capture_name(&mut rest)?)?;
                            // Search exposes numbered captures only. Keep this slot,
                            // without passing the ECMAScript name to the Rust parser.
                            capture_slots += 1;
                            output.push('(');
                        }
                        Some(first @ ('i' | 'm' | 's' | '-')) => {
                            let modifiers = scoped_modifiers(first, &mut rest)?;
                            multiline = modifiers.multiline.unwrap_or(multiline);
                            dot_all = modifiers.dot_all.unwrap_or(dot_all);
                            fold_properties = modifiers.ignore_case.unwrap_or(fold_properties);
                            changes_case |= modifiers
                                .ignore_case
                                .is_some_and(|local| local != ignore_case);
                            modifiers.write_group_start(&mut output);
                        }
                        _ => return Err(invalid("unsupported group syntax")),
                    }
                }
                group_scopes.push((flags, mem::take(&mut capture_names)));
            }
            ')' if !in_class => {
                let (flags, outer) = group_scopes.pop().ok_or_else(|| invalid("unmatched )"))?;
                (multiline, dot_all, fold_properties) = flags;
                let inner = mem::replace(&mut capture_names, outer);
                capture_names.append_group(inner)?;
                output.push(')');
            }
            '|' if !in_class => {
                capture_names.end_alternative();
                output.push('|');
            }
            '.' if !in_class => output.push_str(if dot_all {
                "(?s:.)"
            } else {
                r"[^\n\r\x{2028}\x{2029}]"
            }),
            '^' | '$' if !in_class => {
                check_assertion(&mut rest)?;
                line_anchor |= multiline;
                output.push(ch);
            }
            '*' | '+' | '?' | '{' if !in_class => quantifier(ch, &mut rest, &mut output)?,
            '-' | '&' | '~' if in_class => {
                output.push('\\');
                output.push(ch);
            }
            '\\' => match rest.next() {
                Some('d') => output.push_str("[0-9]"),
                Some('D') => output.push_str("[^0-9]"),
                Some('w') => output.push_str("[A-Za-z0-9_]"),
                Some('W') => output.push_str("[^A-Za-z0-9_]"),
                Some(ch @ ('s' | 'S')) => {
                    output.push('[');
                    if ch == 'S' {
                        output.push('^');
                    }
                    output.push_str(SPACE);
                    output.push(']');
                }
                Some('b') if in_class => output.push_str(r"\x08"),
                Some(ch @ ('b' | 'B')) if !in_class => {
                    word_boundary = true;
                    check_assertion(&mut rest)?;
                    write!(output, "(?-u:\\{ch})").expect("writing to a string succeeds");
                }
                Some('0') if !rest.peek().is_some_and(char::is_ascii_digit) => {
                    output.push_str(r"\x00");
                }
                Some('/') => output.push('/'),
                Some('c') => {
                    let ch = rest
                        .next()
                        .filter(char::is_ascii_alphabetic)
                        .ok_or_else(|| invalid("invalid control escape"))?;
                    write!(output, "\\x{:02X}", ch as u32 & 31)
                        .expect("writing to a string succeeds");
                }
                Some('x') => {
                    let value = hex(&mut rest, 2)?;
                    write!(output, "\\x{value:02X}").expect("writing to a string succeeds");
                }
                Some('u') => {
                    let value = unicode_escape(&mut rest)? as u32;
                    write!(output, "\\x{{{value:X}}}").expect("writing to a string succeeds");
                }
                Some(ch @ ('p' | 'P')) => property(ch, &mut rest, &mut output, fold_properties)?,
                Some(ch @ ('f' | 'n' | 'r' | 't' | 'v')) => {
                    output.push('\\');
                    output.push(ch);
                }
                Some(ch) if r"^$\.*+?()[]{}|".contains(ch) || (in_class && ch == '-') => {
                    output.push('\\');
                    output.push(ch);
                }
                _ => return Err(invalid("unsupported or invalid escape")),
            },
            _ => output.push(ch),
        }
        if class_atom {
            // Consume a range separator only after a first atom and before a
            // second one. Escape all other hyphens: Rust treats leading
            // hyphens as literals and `--` elsewhere as set difference.
            let range_start = !range_end
                && rest.peek() == Some(&'-')
                && rest.clone().nth(1).is_some_and(|next| next != ']');
            if class_escape && (range_start || range_end) {
                return Err(invalid("character class escape used as range endpoint"));
            }
            if range_start {
                rest.next();
                output.push('-');
            }
            range_end = range_start;
        }
    }
    if changes_case && word_boundary {
        // The input projection used by case-folded boundaries is global.
        // Applying it to a case-sensitive scope changes what its atoms match.
        return Err(invalid("word boundary with mixed case scopes"));
    }
    Ok(Translation {
        source: output,
        capture_slots,
        word_boundary,
        line_anchor,
    })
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

impl ScopedModifiers {
    fn write_group_start(&self, out: &mut String) {
        let flags = [('i', self.ignore_case), ('m', self.multiline)];
        out.push_str("(?");
        out.extend(
            flags
                .iter()
                .filter_map(|(flag, value)| (*value == Some(true)).then_some(flag)),
        );
        if flags.iter().any(|(_, value)| *value == Some(false)) {
            out.push('-');
            out.extend(
                flags
                    .iter()
                    .filter_map(|(flag, value)| (*value == Some(false)).then_some(flag)),
            );
        }
        out.push(':');
    }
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

fn starts_quantifier(rest: &mut PatternChars<'_>) -> bool {
    matches!(rest.peek(), Some('*' | '+' | '?' | '{'))
}

fn check_assertion(rest: &mut PatternChars<'_>) -> Result<(), SearchError> {
    if starts_quantifier(rest) {
        return Err(invalid("quantified assertion"));
    }
    Ok(())
}

fn quantifier(
    ch: char,
    rest: &mut PatternChars<'_>,
    output: &mut String,
) -> Result<(), SearchError> {
    output.push(ch);
    if ch == '{' {
        let start = output.len();
        while let Some(digit) = rest.next_if(char::is_ascii_digit) {
            output.push(digit);
        }
        if output.len() == start {
            return Err(invalid("missing quantifier count"));
        }
        if rest.next_if_eq(&',').is_some() {
            output.push(',');
            while let Some(digit) = rest.next_if(char::is_ascii_digit) {
                output.push(digit);
            }
        }
        if rest.next_if_eq(&'}').is_none() {
            return Err(invalid("invalid quantifier count"));
        }
        output.push('}');
    }
    if rest.next_if_eq(&'?').is_some() {
        output.push('?');
    }
    if starts_quantifier(rest) {
        return Err(invalid("consecutive quantifiers"));
    }
    Ok(())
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

fn property(
    ch: char,
    rest: &mut PatternChars<'_>,
    output: &mut String,
    ignore_case: bool,
) -> Result<(), SearchError> {
    let start = output.len();
    if rest.next_if_eq(&'{').is_none() {
        return Err(invalid("missing Unicode property name"));
    }
    output.push_str(r"\p{");
    let name_start = output.len();
    while let Some(ch) = rest.next_if(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '=')) {
        output.push(ch);
    }
    if rest.next_if_eq(&'}').is_none() {
        return Err(invalid("invalid Unicode property name"));
    }
    output.push('}');
    // Rust accepts loose aliases that JavaScript rejects. Use the ECMAScript
    // parser on one positive property atom only. Never run its matcher.
    regress::Regex::with_flags(&output[start..], "u")
        .map_err(|_| invalid("invalid Unicode property name"))?;
    let name = &output[name_start..output.len() - 1];
    let value = name
        .strip_prefix("General_Category=")
        .or_else(|| name.strip_prefix("gc="))
        .unwrap_or(name);
    if matches!(value, "Surrogate" | "Cs") {
        // Rust strings contain only scalar values. The positive property is
        // empty; its complement includes every scalar, even line terminators.
        output.truncate(start);
        output.push_str(if ch == 'p' { r"\P{Any}" } else { r"\p{Any}" });
        return Ok(());
    }
    if ch == 'P' {
        let complement = if ignore_case {
            folded_property_complement(&output[start..])?
        } else {
            None
        };
        if let Some(complement) = complement {
            output.truncate(start);
            write_class(output, &complement)?;
        } else {
            output.replace_range(start + 1..start + 2, "P");
        }
    }
    Ok(())
}

fn folded_property_complement(source: &str) -> Result<Option<ClassUnicode>, SearchError> {
    let hir = regex_syntax::parse(source).map_err(|err| invalid(&err.to_string()))?;
    let mut class = match hir.into_kind() {
        HirKind::Class(Class::Unicode(class)) => class,
        // The parser simplifies a one-scalar property to a literal.
        HirKind::Literal(literal) => {
            let mut scalars = std::str::from_utf8(&literal.0)
                .map_err(|_| invalid("invalid Unicode property scalar"))?
                .chars();
            let scalar = scalars
                .next()
                .ok_or_else(|| invalid("empty property scalar"))?;
            debug_assert!(scalars.next().is_none());
            ClassUnicode::new([ClassUnicodeRange::new(scalar, scalar)])
        }
        _ => return Err(invalid("invalid Unicode property class")),
    };
    // ECMAScript u mode folds the complement. Rust's `\P` complements the
    // folded property instead. If the property is already closed under case
    // folding, both orders give the same result and no rewrite is needed.
    let mut folded = class.clone();
    folded.case_fold_simple();
    if folded == class {
        return Ok(None);
    }
    // Emit a positive class that composes with unions and negations in a
    // surrounding bracket class.
    class.negate();
    class.case_fold_simple();
    Ok(Some(class))
}

fn write_class(output: &mut String, class: &ClassUnicode) -> Result<(), SearchError> {
    output.push('[');
    for range in class.ranges() {
        // Limit the expansion from repeated property escapes.
        if output.len() >= 1 << 20 {
            return Err(invalid("expanded Unicode property pattern is too large"));
        }
        write!(output, r"\x{{{:X}}}", range.start() as u32).expect("writing to a string succeeds");
        if range.end() != range.start() {
            write!(output, r"-\x{{{:X}}}", range.end() as u32)
                .expect("writing to a string succeeds");
        }
    }
    output.push(']');
    Ok(())
}
