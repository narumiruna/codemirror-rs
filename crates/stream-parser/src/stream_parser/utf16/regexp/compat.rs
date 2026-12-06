//! Pattern substitutions for specific `regress` differences.

use std::{borrow::Cow, cmp::Reverse};

mod case_fold;
mod character_property_sets;
mod class_set_punctuation;
mod composite_string_sets;

pub(super) use class_set_punctuation::backend_pattern as unicode_set_backend_pattern;

const MAX_LEGACY_FOLD_PATTERN_UNITS: usize = 256;

/// Adapt legacy escapes, short letter atoms, simple classes, and some adjacent references.
pub(super) fn legacy_pattern(
    pattern: &[u16],
    mut icase: bool,
) -> Result<Cow<'_, [u16]>, regress::Error> {
    let mut result = Rewrite::new(pattern);
    // Valid patterns this short have room for an extra group at any nesting
    // level. Length also bounds the work and output of the range rewrite.
    let small_pattern = pattern.len() <= MAX_LEGACY_FOLD_PATTERN_UNITS;
    let mut scopes = Vec::new();
    let mut in_lookbehind = false;
    let mut backwards = false;
    let mut capture_count = 0;
    let mut pending_reference = None;
    let mut class = false;
    let mut i = 0;
    while i < pattern.len() {
        if let Some((start, end, capture)) = pending_reference
            && i == start
        {
            result.replace(i, end, legacy_unit_backref(capture).encode_utf16());
            pending_reference = None;
            i = end;
            continue;
        }
        if small_pattern
            && icase
            && backwards
            && !class
            && let Some((capture, close, atom)) =
                legacy_backward_case_backref(pattern, i, capture_count + 1)
        {
            result.replace(i, capture, atom.encode_utf16());
            result.replace(capture + 1, close, atom.encode_utf16());
            capture_count += 1;
            i = close + 1;
            continue;
        }
        if small_pattern
            && icase
            && !class
            && let Some((end, atom)) = legacy_case_atom(pattern, i)
        {
            result.replace(i, end, atom.encode_utf16());
            i = end;
            continue;
        }
        match ascii(pattern, i) {
            Some(b'\\') => {
                let end = (i + 2).min(pattern.len());
                match ascii(pattern, i + 1) {
                    Some(b'b' | b'B') if !class => check_boundary_quantifier(pattern, end)?,
                    Some(word @ (b'w' | b'W')) if !class => {
                        result.replace(i, end, legacy_word_atom(word).encode_utf16());
                    }
                    Some(b'c')
                        if ascii(pattern, i + 2).is_some_and(|byte| byte.is_ascii_alphabetic()) =>
                    {
                        i += 3;
                        continue;
                    }
                    Some(b'x') if hex(pattern, i + 2, 2).is_none() => {
                        // A failed hex escape does not consume trailing characters.
                        result.replace(i, end, r"\x78".encode_utf16());
                    }
                    Some(b'u') => match hex(pattern, i + 2, 4) {
                        // Leave the braces in \u{...} as a quantifier or literals.
                        None => result.replace(i, end, r"\x75".encode_utf16()),
                        // A raw lead surrogate cannot fuse with the next escape.
                        Some(unit @ 0xd800..=0xdbff) => {
                            result.replace(i, i + 6, [unit]);
                            i += 6;
                            continue;
                        }
                        Some(_) => {}
                    },
                    _ => {}
                }
                i = end;
                continue;
            }
            Some(b'[') if !class => {
                // Rewrite a class that consists of one word escape without
                // affecting the grammar of mixed classes.
                if let Some((escape, end)) = simple_word_class(pattern, i + 1) {
                    result.replace(i, end, legacy_word_atom(escape).encode_utf16());
                    i = end;
                    continue;
                }
                if small_pattern
                    && icase
                    && let Some((end, atom)) = legacy_ascii_class(pattern, i + 1)
                {
                    result.replace(i, end, atom.encode_utf16());
                    i = end;
                    continue;
                }
                class = true;
            }
            Some(b']') => class = false,
            Some(b'(') if small_pattern && !class => {
                if ascii(pattern, i + 1) != Some(b'?') {
                    capture_count += 1;
                    if icase && !in_lookbehind {
                        if let Some((atom_end, ref_end, atom)) =
                            legacy_case_backref(pattern, i + 1, capture_count)
                        {
                            result.replace(i + 1, atom_end, atom.encode_utf16());
                            result.replace(atom_end + 1, ref_end, atom.encode_utf16());
                            i = ref_end;
                            continue;
                        }
                        if let Some(close) = legacy_single_unit_end(pattern, i + 1)
                            && ascii(pattern, close) == Some(b')')
                            && let Some(end) =
                                adjacent_backref_end(pattern, close + 1, capture_count)
                        {
                            pending_reference = Some((close + 1, end, capture_count));
                        }
                    }
                }
                scopes.push((icase, in_lookbehind, backwards));
                // A lookahead executes forward even when nested inside a lookbehind.
                match (
                    ascii(pattern, i + 1),
                    ascii(pattern, i + 2),
                    ascii(pattern, i + 3),
                ) {
                    (Some(b'?'), Some(b'<'), Some(b'=' | b'!')) => {
                        in_lookbehind = true;
                        backwards = true;
                    }
                    (Some(b'?'), Some(b'=' | b'!'), _) => backwards = false,
                    _ => (),
                }
                if let Some((body, value)) = modifier_group(pattern, i + 1) {
                    icase = value.unwrap_or(icase);
                    i = body;
                    continue;
                }
            }
            Some(b')') if small_pattern && !class => {
                if let Some((case, behind, reverse)) = scopes.pop() {
                    icase = case;
                    in_lookbehind = behind;
                    backwards = reverse;
                }
            }
            _ => {}
        }
        i += 1;
    }
    Ok(result.finish())
}

fn legacy_case_backref(
    pattern: &[u16],
    body: usize,
    capture: usize,
) -> Option<(usize, usize, Cow<'static, str>)> {
    let (atom_end, atom) = legacy_case_atom(pattern, body)?;
    if ascii(pattern, atom_end) != Some(b')') {
        return None;
    }
    let ref_end = adjacent_backref_end(pattern, atom_end + 1, capture)?;
    // The required capture is immediately to the left and matched this same
    // legacy case class. Its reference matches the class regardless of which
    // member was captured. Leave both atoms separate so quantifiers bind as before.
    Some((atom_end, ref_end, atom))
}

fn legacy_backward_case_backref(
    pattern: &[u16],
    reference: usize,
    capture: usize,
) -> Option<(usize, usize, Cow<'static, str>)> {
    let open = adjacent_backref_end(pattern, reference, capture)?;
    if ascii(pattern, open) != Some(b'(') {
        return None;
    }
    let (close, atom) = legacy_case_atom(pattern, open + 1)?;
    // In a backwards branch this capture runs before its reference. Require
    // the capture to run exactly once, so no match can use an unset capture.
    if ascii(pattern, close) != Some(b')')
        || matches!(ascii(pattern, close + 1), Some(b'?' | b'+' | b'*' | b'{'))
    {
        return None;
    }
    Some((open, close, atom))
}

fn adjacent_backref_end(pattern: &[u16], reference: usize, capture: usize) -> Option<usize> {
    // Named references have already become a noncapturing group of numbered
    // references. Accept the group only if it contains this single reference.
    let grouped = pattern[reference..].starts_with(&b"(?:".map(u16::from));
    let slash = reference + if grouped { 3 } else { 0 };
    let digits = slash + 1;
    if ascii(pattern, slash) != Some(b'\\') || !matches!(ascii(pattern, digits), Some(b'1'..=b'9'))
    {
        return None;
    }
    let end = after_digits(pattern, digits);
    if decimal_value(&pattern[digits..end]) != capture
        || (grouped && ascii(pattern, end) != Some(b')'))
    {
        return None;
    }
    Some(end + usize::from(grouped))
}

fn legacy_single_unit_end(pattern: &[u16], body: usize) -> Option<usize> {
    match ascii(pattern, body) {
        Some(b'.') => Some(body + 1),
        Some(b'[') => {
            let mut at = body + 1;
            while at < pattern.len() {
                match ascii(pattern, at) {
                    Some(b']') => return Some(at + 1),
                    Some(b'\\') => at += 2,
                    _ => at += 1,
                }
            }
            None
        }
        _ => None,
    }
}

fn legacy_unit_backref(capture: usize) -> String {
    // regress 0.12 uses simple uppercase mappings for legacy references.
    // ECMAScript excludes non-ASCII to ASCII mappings and uppercase expansions.
    // Only reject crosses between these two sets; the reference still checks
    // that the units belong to the same backend case class.
    let left = r"[IiSs\u1f80-\u1f87\u1f90-\u1f97\u1fa0-\u1fa7\u1fb3\u1fc3\u1ff3]";
    let right = r"[\u0131\u017f\u1f88-\u1f8f\u1f98-\u1f9f\u1fa8-\u1faf\u1fbc\u1fcc\u1ffc]";
    // The previous unit is the captured unit on the first iteration. On
    // each repeat it already passed the same legacy case check.
    // Keep the guard and reference in one atom so quantifiers apply to both.
    format!(r"(?:(?-i:(?!(?<={left}){right}|(?<={right}){left}))\{capture})")
}

fn legacy_case_atom(pattern: &[u16], start: usize) -> Option<(usize, Cow<'static, str>)> {
    let unit = *pattern.get(start)?;
    let (unit, end) = if unit == u16::from(b'\\') {
        match ascii(pattern, start + 1)? {
            b'x' => (hex(pattern, start + 2, 2)?, start + 4),
            b'u' => (hex(pattern, start + 2, 4)?, start + 6),
            letter @ (b'i' | b'I' | b'k' | b'K') => (u16::from(letter), start + 2),
            _ => return None,
        }
    } else {
        (unit, start + 1)
    };
    // Keep only the two ASCII cases. Long s, dotless i, and Kelvin sign
    // remain distinct in legacy canonicalization; Unicode modes differ.
    let replacement = match unit {
        0x49 | 0x69 => "(?-i:[Ii])",
        0x4b | 0x6b => "(?-i:[Kk])",
        0x53 | 0x73 => "(?-i:[Ss])",
        0x131 => r"(?-i:\u0131)",
        0x17f => r"(?-i:\u017f)",
        0x212a => r"(?-i:\u212a)",
        // Legacy canonicalization keeps a unit if its uppercase form expands.
        // These Greek letters otherwise fold in regress's simple case table.
        0x1f80..=0x1faf | 0x1fb3 | 0x1fbc | 0x1fc3 | 0x1fcc | 0x1ff3 | 0x1ffc => {
            return Some((end, Cow::Owned(format!(r"(?-i:\u{unit:04x})"))));
        }
        _ => return None,
    };
    Some((end, Cow::Borrowed(replacement)))
}

fn legacy_word_atom(escape: u8) -> &'static str {
    // Without a Unicode flag, WordCharacters contains only ASCII. Ignore
    // the effective case flag for this atom; both cases are already present.
    if escape == b'w' {
        "(?-i:[0-9A-Z_a-z])"
    } else {
        "(?-i:[^0-9A-Z_a-z])"
    }
}

fn simple_word_class(pattern: &[u16], start: usize) -> Option<(u8, usize)> {
    let invert = ascii(pattern, start) == Some(b'^');
    let start = start + usize::from(invert);
    if ascii(pattern, start) != Some(b'\\') || ascii(pattern, start + 2) != Some(b']') {
        return None;
    }
    let escape = match (ascii(pattern, start + 1)?, invert) {
        (b'w', false) | (b'W', true) => b'w',
        (b'W', false) | (b'w', true) => b'W',
        _ => return None,
    };
    Some((escape, start + 3))
}

fn legacy_ascii_class(pattern: &[u16], start: usize) -> Option<(usize, String)> {
    use LegacyClassAtom::{Escape, Literal};

    let negated = ascii(pattern, start) == Some(b'^');
    let mut at = start + usize::from(negated);
    let mut members = [false; 128];
    let mut class_escapes = String::new();
    let mut has_word_escape = false;
    while ascii(pattern, at)? != b']' {
        let (first, end) = ascii_class_atom(pattern, at)?;
        let (last, end) = if ascii_range_separator(pattern, end) {
            let (last, end) = ascii_class_atom(pattern, end + 1)?;
            (Some(last), end)
        } else {
            (None, end)
        };
        if let (Literal(first), Some(Literal(last))) = (&first, &last) {
            if first > last {
                return None;
            }
            for value in *first..=*last {
                include_ascii_case_pair(&mut members, value);
            }
        } else {
            // Annex B: if either endpoint is a class escape, the hyphen is
            // literal. Consume both endpoints, including a second hyphen.
            if last.is_some() {
                members[usize::from(b'-')] = true;
            }
            for atom in std::iter::once(first).chain(last) {
                match atom {
                    Literal(value) => include_ascii_case_pair(&mut members, value),
                    Escape(escape) => {
                        // Class escapes need no folding with the case flag off.
                        class_escapes.push('\\');
                        class_escapes.push(char::from(escape));
                        has_word_escape |= matches!(escape, b'w' | b'W');
                    }
                }
            }
        }
        at = end;
    }
    if !has_word_escape && !members[usize::from(b'A')..=usize::from(b'Z')].contains(&true) {
        return None;
    }
    // Legacy canonicalization cannot fold non-ASCII units to ASCII. Apply
    // only ASCII case pairs, then disable backend folding for this class.
    let mut atom = if negated { "(?-i:[^" } else { "(?-i:[" }.to_owned();
    atom.push_str(&class_escapes);
    let mut code = 0;
    while code < members.len() {
        if !members[code] {
            code += 1;
            continue;
        }
        let first = code;
        while members.get(code + 1) == Some(&true) {
            code += 1;
        }
        atom.push_str(&format!(r"\x{first:02x}"));
        if code > first {
            atom.push_str(&format!(r"-\x{code:02x}"));
        }
        code += 1;
    }
    atom.push_str("])");
    Some((at + 1, atom))
}

fn include_ascii_case_pair(members: &mut [bool; 128], value: u8) {
    members[usize::from(value.to_ascii_lowercase())] = true;
    members[usize::from(value.to_ascii_uppercase())] = true;
}

fn ascii_range_separator(pattern: &[u16], at: usize) -> bool {
    ascii(pattern, at) == Some(b'-') && ascii(pattern, at + 1) != Some(b']')
}

enum LegacyClassAtom {
    Literal(u8),
    Escape(u8),
}

fn ascii_class_atom(pattern: &[u16], at: usize) -> Option<(LegacyClassAtom, usize)> {
    if ascii(pattern, at) == Some(b'\\')
        && let Some(escape @ (b'd' | b'D' | b's' | b'S' | b'w' | b'W')) = ascii(pattern, at + 1)
    {
        return Some((LegacyClassAtom::Escape(escape), at + 2));
    }
    let (value, end) = ascii_class_literal(pattern, at)?;
    Some((LegacyClassAtom::Literal(value), end))
}

fn ascii_class_literal(pattern: &[u16], at: usize) -> Option<(u8, usize)> {
    let byte = ascii(pattern, at).filter(u8::is_ascii)?;
    match byte {
        b']' => None,
        b'\\' => match ascii(pattern, at + 1)? {
            escape @ (b'x' | b'u') => {
                let digits = if escape == b'x' { 2 } else { 4 };
                let Some(code) = hex(pattern, at + 2, digits) else {
                    // A malformed hex escape is an identity escape in legacy mode.
                    return Some((escape, at + 2));
                };
                let code = u8::try_from(code).ok()?;
                code.is_ascii().then_some((code, at + 2 + digits))
            }
            b'0'..=b'9' => {
                // Inside a legacy class, decimal escapes are never backreferences.
                let (code, end) = legacy_decimal_escape(pattern, at + 1);
                code.is_ascii().then_some((code, end))
            }
            b'b' => Some((0x08, at + 2)),
            b'c' => match ascii(pattern, at + 2) {
                // Annex B permits digits and underscore in a legacy class only.
                Some(byte @ (b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_')) => {
                    Some((byte % 32, at + 3))
                }
                // A malformed escape is a literal backslash. The c remains a
                // separate member and can start a range such as [\c-z].
                _ => Some((b'\\', at + 1)),
            },
            b't' => Some((b'\t', at + 2)),
            b'n' => Some((b'\n', at + 2)),
            b'v' => Some((0x0b, at + 2)),
            b'f' => Some((0x0c, at + 2)),
            b'r' => Some((b'\r', at + 2)),
            // Remaining ASCII letters and punctuation are identity escapes.
            // Capture resolution already rejects \k in a class if a named
            // capture exists anywhere in the pattern.
            escaped if escaped.is_ascii_alphabetic() || escaped.is_ascii_punctuation() => {
                Some((escaped, at + 2))
            }
            _ => None,
        },
        _ => Some((byte, at + 1)),
    }
}

/// Decode a legacy decimal escape after ruling out a backreference.
/// `start` points to the first digit, after the backslash.
pub(super) fn legacy_decimal_escape(pattern: &[u16], start: usize) -> (u8, usize) {
    let first = ascii(pattern, start).unwrap();
    let max_digits = match first {
        b'8' | b'9' => return (first, start + 1),
        b'4'..=b'7' => 2,
        _ => 3,
    };
    let mut value = first - b'0';
    let mut end = start + 1;
    while end < start + max_digits {
        let Some(digit @ b'0'..=b'7') = ascii(pattern, end) else {
            break;
        };
        value = value * 8 + (digit - b'0');
        end += 1;
    }
    (value, end)
}

pub(super) fn hex(pattern: &[u16], start: usize, digits: usize) -> Option<u16> {
    pattern
        .get(start..start + digits)?
        .iter()
        .try_fold(0, |value, &unit| {
            let digit = char::from_u32(u32::from(unit))?.to_digit(16)?;
            Some(value * 16 + digit as u16)
        })
}

/// Make escape boundaries explicit before the backend checks the pattern.
pub(super) fn unicode_escapes(pattern: &[u16]) -> Result<Cow<'_, [u16]>, regress::Error> {
    let mut result = Rewrite::new(pattern);
    for i in escape_offsets(pattern) {
        if ascii(pattern, i + 1) != Some(b'u') {
            continue;
        }
        let digits = i + 2;
        if ascii(pattern, digits) == Some(b'+')
            || (ascii(pattern, digits) == Some(b'{') && ascii(pattern, digits + 1) == Some(b'+'))
        {
            // The backend's integer parser accepts signs, but HexDigits does not.
            return Err(regress::Error {
                text: "Invalid unicode escape".into(),
            });
        }
        let end = digits + 4;
        if let Some(lead @ 0xd800..=0xdbff) = hex(pattern, digits, 4)
            && ascii(pattern, end) == Some(b'\\')
            && ascii(pattern, end + 1) == Some(b'u')
            && !matches!(hex(pattern, end + 2, 4), Some(0xdc00..=0xdfff))
        {
            // The backend consumes the next `\u` even when it is not a trail
            // surrogate escape. A braced escape stops that lookahead without
            // changing the code point or the grammar of the following atom.
            result.replace(i, end, format!(r"\u{{{lead:04x}}}").encode_utf16());
        }
    }
    Ok(result.finish())
}

// ECMAScript WordCharacters in Unicode mode with IgnoreCase. Both sets are
// closed under simple case folding. The explicit complement can be inserted
// into a class without relying on how the backend folds a negated class.
const WORD: &str = r"0-9A-Z_a-z\u017f\u212a";
const NON_WORD: &str =
    r"\u0000-\x2f\x3a-\x40\x5b-\x5e\x60\x7b-\u017e\u0180-\u2129\u212b-\u{10ffff}";

#[derive(Default)]
enum SetOperation {
    #[default]
    Union,
    Intersection,
    Subtraction,
}

#[derive(Default)]
struct ClassSet {
    negated: bool,
    may_contain_strings: Option<bool>,
    operation: SetOperation,
}

impl ClassSet {
    fn add(&mut self, rhs: bool) {
        // ECMA-262 MayContainStrings is a property of the expression, not
        // its actual computed set. Two string operands can still be disjoint.
        self.may_contain_strings =
            Some(
                self.may_contain_strings
                    .map_or(rhs, |lhs| match self.operation {
                        SetOperation::Union => lhs || rhs,
                        SetOperation::Intersection => lhs && rhs,
                        SetOperation::Subtraction => lhs,
                    }),
            );
    }

    fn close(self) -> Result<bool, regress::Error> {
        let strings = self.may_contain_strings.unwrap_or(false);
        if self.negated && strings {
            return Err(regress::Error {
                text: "Negated Unicode set may contain strings".into(),
            });
        }
        Ok(strings)
    }
}

const MAX_NEGATED_PROPERTY_PATTERN_UNITS: usize = 4096;

fn property_is(name: &[u16], property: &str) -> bool {
    name.iter().copied().eq(property.encode_utf16())
}

fn is_string_property(name: &[u16]) -> bool {
    [
        "Basic_Emoji",
        "Emoji_Keycap_Sequence",
        "RGI_Emoji_Modifier_Sequence",
        "RGI_Emoji_Flag_Sequence",
        "RGI_Emoji_Tag_Sequence",
        "RGI_Emoji_ZWJ_Sequence",
        "RGI_Emoji",
    ]
    .iter()
    .any(|property| property_is(name, property))
}

fn string_property_code_points(name: &[u16]) -> &'static str {
    if property_is(name, "Basic_Emoji") || property_is(name, "RGI_Emoji") {
        // Their singleton members are emoji-presentation characters other
        // than the regional indicators. All other string properties contain
        // sequences only. See the pinned Unicode-property replay.
        r"[\p{Emoji_Presentation}--\p{Regional_Indicator}]"
    } else {
        "[]"
    }
}

/// Nest direct string property operands that the backend refuses in a
/// negated class. The outer operation still receives exactly the same set.
/// This pass does not validate syntax or allow string-containing results:
/// validate the nested pattern in the backend, then run `unicode_pattern`
/// to check the outer class's MayContainStrings rule.
pub(super) fn wrap_negated_string_properties(pattern: &[u16]) -> Cow<'_, [u16]> {
    if pattern.len() > MAX_NEGATED_PROPERTY_PATTERN_UNITS {
        return Cow::Borrowed(pattern);
    }
    let mut result = Rewrite::new(pattern);
    let mut negated = Vec::new();
    let mut i = 0;
    while i < pattern.len() {
        match ascii(pattern, i) {
            Some(b'[') => negated.push(ascii(pattern, i + 1) == Some(b'^')),
            Some(b']') => {
                negated.pop();
            }
            Some(b'\\') => {
                let escape = ascii(pattern, i + 1);
                let open = (i + 2).min(pattern.len());
                if matches!(escape, Some(b'p' | b'P' | b'q' | b'u'))
                    && ascii(pattern, open) == Some(b'{')
                {
                    let end = after_braces(pattern, open);
                    if escape == Some(b'p')
                        && negated.last() == Some(&true)
                        && ascii(pattern, end - 1) == Some(b'}')
                        && is_string_property(&pattern[open + 1..end - 1])
                    {
                        result.replace(
                            i,
                            end,
                            std::iter::once(u16::from(b'['))
                                .chain(pattern[i..end].iter().copied())
                                .chain(std::iter::once(u16::from(b']'))),
                        );
                    }
                    i = end;
                } else {
                    i = open;
                }
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    let wrapped = result.finish();
    if wrapped.len() <= MAX_NEGATED_PROPERTY_PATTERN_UNITS {
        wrapped
    } else {
        Cow::Borrowed(pattern)
    }
}

/// Adapt Unicode ignore-case word escapes and some `v` class characters.
/// The caller checks syntax before class expansion, so an invalid range such
/// as `[a-\w]` cannot become valid.
pub(super) fn unicode_pattern(
    pattern: &[u16],
    sets: bool,
    icase: bool,
) -> Result<Cow<'_, [u16]>, regress::Error> {
    let property_sets = sets
        && pattern.len() <= MAX_NEGATED_PROPERTY_PATTERN_UNITS
        && pattern.windows(3).any(|window| {
            window[0] == u16::from(b'\\')
                && matches!(ascii(window, 1), Some(b'p' | b'P'))
                && window[2] == u16::from(b'{')
        });
    rewrite_unicode_pattern(pattern, sets, icase, property_sets)
}

fn rewrite_unicode_pattern(
    pattern: &[u16],
    sets: bool,
    initial_icase: bool,
    property_sets: bool,
) -> Result<Cow<'_, [u16]>, regress::Error> {
    let mut result = Rewrite::new(pattern);
    let mut saved_flags = Vec::new();
    let mut classes = Vec::<ClassSet>::new();
    let composite_sets = sets && composite_string_sets::may_rewrite_pattern(pattern);
    let mut folded_budget = composite_string_sets::MAX_FOLDED_OUTPUT_UNITS;
    let mut property_units = 0;
    let mut icase = initial_icase;
    let mut backwards = false;
    let mut i = 0;
    while i < pattern.len() {
        match ascii(pattern, i) {
            Some(b'\\') => {
                let end = (i + 2).min(pattern.len());
                let escape = ascii(pattern, i + 1);
                match escape {
                    Some(b'q')
                        if sets && !classes.is_empty() && ascii(pattern, end) == Some(b'{') =>
                    {
                        let start = i;
                        i = after_braces(pattern, end);
                        let body = &pattern[end..i];
                        let members = &body[1..body.len() - 1];
                        let strings = class_string_may_contain_strings(members);
                        let class = classes.last().expect("open class set");
                        let standalone = classes.len() == 1
                            && class.may_contain_strings.is_none()
                            && ascii(pattern, i) == Some(b']');
                        if standalone {
                            let negated = class.negated;
                            let replacement = if strings && !negated {
                                ordered_string_alternatives(members, icase)
                            } else if !strings && icase {
                                folded_singletons(members, negated)
                            } else {
                                None
                            };
                            if let Some(replacement) = replacement {
                                classes.pop();
                                i += 1;
                                result.replace(start - 1 - usize::from(negated), i, replacement);
                                continue;
                            }
                        }
                        classes.last_mut().expect("open class set").add(strings);
                        if !strings && !icase {
                            result.replace(start, i, singleton_set(members));
                            continue;
                        }
                        continue;
                    }
                    Some(b'p' | b'P') if sets && ascii(pattern, end) == Some(b'{') => {
                        let start = i;
                        i = after_braces(pattern, end);
                        let name = &pattern[end + 1..i - 1];
                        if icase
                            && saved_flags.len() < character_property_sets::MAX_SCOPE_DEPTH
                            && pattern.len() <= MAX_NEGATED_PROPERTY_PATTERN_UNITS
                            && property_is(name, "ASCII")
                        {
                            // The pin keeps ASCII exact in `iv`, even when
                            // a Kelvin sign or long s folds to an ASCII letter.
                            let negated = escape == Some(b'P');
                            let atom = match classes.as_slice() {
                                [] => Some((start, i, negated)),
                                [class]
                                    if class.may_contain_strings.is_none()
                                        && ascii(pattern, i) == Some(b']') =>
                                {
                                    Some((
                                        start - 1 - usize::from(class.negated),
                                        i + 1,
                                        negated ^ class.negated,
                                    ))
                                }
                                _ => None,
                            };
                            if let Some((from, to, negated)) = atom {
                                let replacement = if negated {
                                    r"(?-i:[^\x00-\x7f])"
                                } else {
                                    r"(?-i:[\x00-\x7f])"
                                };
                                result.replace(from, to, replacement.encode_utf16());
                                classes.pop();
                                i = to;
                                continue;
                            }
                        }
                        if escape == Some(b'P')
                            && icase
                            && pattern.len() <= MAX_NEGATED_PROPERTY_PATTERN_UNITS
                        {
                            // The backend folds a top-level class before applying its `^`,
                            // but inverts a property escape before folding. Move the
                            // complement to the class, or cancel it if the class has `^`.
                            let replacement = match classes.as_slice() {
                                [] => Some((start, i, r"[^\p")),
                                [class]
                                    if class.may_contain_strings.is_none()
                                        && ascii(pattern, i) == Some(b']') =>
                                {
                                    let from = start - 1 - usize::from(class.negated);
                                    let prefix = if class.negated { r"[\p" } else { r"[^\p" };
                                    Some((from, i + 1, prefix))
                                }
                                _ => None,
                            };
                            if let Some((from, to, prefix)) = replacement {
                                result.replace(
                                    from,
                                    to,
                                    prefix
                                        .encode_utf16()
                                        .chain(pattern[end..i].iter().copied())
                                        .chain([u16::from(b']')]),
                                );
                                classes.pop();
                                i = to;
                                continue;
                            }
                        }
                        let strings = escape == Some(b'p') && is_string_property(name);
                        if strings
                            && property_sets
                            && backwards
                            && classes.is_empty()
                            && ascii(pattern, i - 1) == Some(b'}')
                            && let Some(replacement) =
                                character_property_sets::rewrite_backward_property(
                                    name,
                                    saved_flags.len(),
                                    folded_budget,
                                )
                        {
                            folded_budget -= replacement.len();
                            property_units += replacement.len();
                            result.replace(start, i, replacement);
                            continue;
                        }
                        if let Some(class) = classes.last_mut() {
                            class.add(strings);
                        }
                        if strings
                            && pattern.len() <= MAX_NEGATED_PROPERTY_PATTERN_UNITS
                            && classes.iter().any(|class| class.negated)
                        {
                            // A valid negation's result contains only code
                            // points. The backend can leave singleton strings
                            // in a separate, non-inverted alternative. Use
                            // the code-point subset without changing the
                            // syntactic check that rejects string results.
                            result.replace(
                                start,
                                i,
                                string_property_code_points(name).encode_utf16(),
                            );
                        }
                        continue;
                    }
                    Some(b'w' | b'W') if icase => {
                        let body = if escape == Some(b'w') { WORD } else { NON_WORD };
                        let brackets = sets || classes.is_empty();
                        let prefix = if brackets { "[" } else { "" };
                        let suffix = if brackets { "]" } else { "" };
                        result.replace(
                            i,
                            end,
                            [prefix, body, suffix]
                                .into_iter()
                                .flat_map(str::encode_utf16),
                        );
                    }
                    Some(b'b' | b'B') if classes.is_empty() => {
                        check_boundary_quantifier(pattern, end)?;
                        if !icase {
                            i = end;
                            continue;
                        }
                        // A boundary has a word character on exactly one side.
                        // Keep this an assertion, not a quantifiable empty atom.
                        let prefix = if escape == Some(b'b') { "(?=" } else { "(?!" };
                        let assertion =
                            format!("{prefix}(?<=[{WORD}])(?![{WORD}])|(?<![{WORD}])(?=[{WORD}]))");
                        result.replace(i, end, assertion.encode_utf16());
                    }
                    _ => {}
                }
                if let Some(class) = classes.last_mut() {
                    class.add(false);
                }
                i = end;
                continue;
            }
            Some(b'&') if sets && !classes.is_empty() => {
                if ascii(pattern, i + 1) == Some(b'&') {
                    if matches!(ascii(pattern, i + 2), Some(b'&' | b']')) {
                        return Err(regress::Error {
                            text: "Invalid Unicode set intersection".into(),
                        });
                    }
                    classes.last_mut().expect("open class set").operation =
                        SetOperation::Intersection;
                    i += 2;
                    continue;
                }
                classes.last_mut().expect("open class set").add(false);
                // The backend can drop the preceding union operand if it sees
                // a raw `&` instead of an intersection after that operand.
                result.replace(i, i + 1, r"\x26".encode_utf16());
            }
            Some(b'-') if sets && !classes.is_empty() => {
                let subtraction = ascii(pattern, i + 1) == Some(b'-');
                if ascii(pattern, i + 1 + usize::from(subtraction)) == Some(b']') {
                    return Err(regress::Error {
                        text: "Missing Unicode set operand".into(),
                    });
                }
                if subtraction {
                    classes.last_mut().expect("open class set").operation =
                        SetOperation::Subtraction;
                    i += 2;
                    continue;
                }
                classes.last_mut().expect("open class set").add(false);
            }
            Some(b'[') if sets || classes.is_empty() => {
                if property_sets
                    && (icase || composite_sets || backwards)
                    && classes.is_empty()
                    && let Some((end, replacement)) = character_property_sets::rewrite(
                        pattern,
                        i,
                        icase,
                        backwards,
                        saved_flags.len(),
                        folded_budget,
                    )
                {
                    folded_budget -= replacement.len();
                    property_units += replacement.len();
                    result.replace(i, end, replacement);
                    i = end;
                    continue;
                }
                if composite_sets
                    && classes.is_empty()
                    && (!icase
                        || saved_flags.len() <= composite_string_sets::MAX_FOLDED_SCOPE_DEPTH)
                {
                    if let Some((end, replacement)) =
                        composite_string_sets::rewrite(pattern, i, icase.then_some(folded_budget))
                    {
                        if icase {
                            folded_budget -= replacement.len();
                        }
                        result.replace(i, end, replacement);
                        i = end;
                        continue;
                    }
                    if icase
                        && property_units != 0
                        && composite_string_sets::rewrite(
                            pattern,
                            i,
                            Some(folded_budget + property_units),
                        )
                        .is_some()
                    {
                        // Keep the older rewrites if the two paths compete for
                        // the budget. This retry cannot make another retry.
                        return rewrite_unicode_pattern(pattern, sets, initial_icase, false);
                    }
                }
                let negated = sets && ascii(pattern, i + 1) == Some(b'^');
                classes.push(ClassSet {
                    negated,
                    ..Default::default()
                });
                i += usize::from(negated);
            }
            Some(b']') if !classes.is_empty() => {
                let strings = classes.pop().expect("open class").close()?;
                if let Some(outer) = classes.last_mut() {
                    outer.add(strings);
                }
            }
            Some(b'(') if classes.is_empty() => {
                saved_flags.push((icase, backwards));
                if let Some(value) = modified_icase(pattern, i + 1) {
                    icase = value;
                }
                if ascii(pattern, i + 1) == Some(b'?') {
                    match (ascii(pattern, i + 2), ascii(pattern, i + 3)) {
                        (Some(b'<'), Some(b'=' | b'!')) => backwards = true,
                        (Some(b'=' | b'!'), _) => backwards = false,
                        _ => {}
                    }
                }
            }
            Some(b')') if classes.is_empty() => {
                if let Some(flags) = saved_flags.pop() {
                    (icase, backwards) = flags;
                }
            }
            _ => {
                if let Some(class) = classes.last_mut() {
                    class.add(false);
                }
            }
        }
        i += 1;
    }
    Ok(result.finish())
}

// MayContainStrings (ECMA-262): an empty alternative or an alternative
// with more than one ClassSetCharacter makes a string disjunction ineligible
// for negation. The backend has already checked the escape syntax.
fn class_string_may_contain_strings(body: &[u16]) -> bool {
    let mut start = 0;
    loop {
        if start == body.len() || ascii(body, start) == Some(b'|') {
            return true;
        }
        let end = class_set_character_end(body, start);
        if end == body.len() {
            return false;
        }
        if ascii(body, end) != Some(b'|') {
            return true;
        }
        start = end + 1;
    }
}

// Keep case-sensitive singleton strings in one character-set operand so
// an intersection, subtraction, or complement applies to the whole set.
fn singleton_set(body: &[u16]) -> Vec<u16> {
    let mut result = vec![u16::from(b'[')];
    let mut start = 0;
    while start < body.len() {
        let end = class_set_character_end(body, start);
        write_class_character(&mut result, &body[start..end]);
        start = end + 1;
    }
    result.push(u16::from(b']'));
    result
}

// A complete positive class with just one string operand is an alternation.
// Put longer strings first and retain empty alternatives. Keep each literal
// in a singleton class so ClassSetCharacter escapes retain their meaning.
fn ordered_string_alternatives(body: &[u16], icase: bool) -> Option<Vec<u16>> {
    let mut alternatives = Vec::new();
    let mut literal = Vec::new();
    let mut length = 0;
    let mut start = 0;
    while start < body.len() {
        if ascii(body, start) == Some(b'|') {
            alternatives.push((length, std::mem::take(&mut literal)));
            length = 0;
            start += 1;
        } else {
            let end = class_set_character_end(body, start);
            let atom = body.get(start..end)?;
            let singleton = length == 0 && (end == body.len() || ascii(body, end) == Some(b'|'));
            if icase && singleton {
                literal.extend(folded_singletons(atom, false)?);
            } else {
                literal.push(u16::from(b'['));
                write_class_character(&mut literal, atom);
                literal.push(u16::from(b']'));
            }
            length += 1;
            start = end;
        }
    }
    alternatives.push((length, literal));
    alternatives.sort_by_key(|(length, _)| Reverse(*length));
    let mut result: Vec<_> = "(?:".encode_utf16().collect();
    for (index, (_, literal)) in alternatives.into_iter().enumerate() {
        if index > 0 {
            result.push(u16::from(b'|'));
        }
        result.extend(literal);
    }
    result.push(u16::from(b')'));
    Some(result)
}

// The pinned V8 folds singleton string operands themselves but then compares
// the input code point exactly. Disable `i` only for this generated class.
fn folded_singletons(body: &[u16], negated: bool) -> Option<Vec<u16>> {
    let mut result: Vec<_> = (if negated { "(?-i:[^" } else { "(?-i:[" })
        .encode_utf16()
        .collect();
    let mut start = 0;
    while start < body.len() {
        let end = class_set_character_end(body, start);
        let code = class_code_point(body.get(start..end)?)?;
        let folded = case_fold::fold(code);
        result.extend(format!(r"\u{{{folded:x}}}").encode_utf16());
        start = end + 1;
    }
    result.extend("])".encode_utf16());
    Some(result)
}

fn class_code_point(atom: &[u16]) -> Option<u32> {
    let pair =
        |lead, trail| 0x10000 + ((u32::from(lead) - 0xd800) << 10) + u32::from(trail) - 0xdc00;
    if super::is_surrogate_pair(atom) {
        return Some(pair(atom[0], atom[1]));
    }
    if ascii(atom, 0) != Some(b'\\') {
        return atom.first().copied().map(u32::from);
    }
    Some(match ascii(atom, 1)? {
        b'u' if ascii(atom, 2) == Some(b'{') => atom
            .get(3..atom.len().checked_sub(1)?)?
            .iter()
            .try_fold(0_u32, |value, &digit| {
                let digit = char::from_u32(u32::from(digit))?.to_digit(16)?;
                value.checked_mul(16)?.checked_add(digit)
            })?,
        b'u' if atom.len() == 12 => pair(hex(atom, 2, 4)?, hex(atom, 8, 4)?),
        b'u' => u32::from(hex(atom, 2, 4)?),
        b'x' => u32::from(hex(atom, 2, 2)?),
        b'c' => u32::from(ascii(atom, 2)?.to_ascii_uppercase() & 31),
        b'0' => 0,
        b'b' => 8,
        b't' => 9,
        b'n' => 10,
        b'v' => 11,
        b'f' => 12,
        b'r' => 13,
        punctuation if punctuation.is_ascii_punctuation() => u32::from(punctuation),
        _ => return None,
    })
}

fn write_class_character(result: &mut Vec<u16>, atom: &[u16]) {
    if let Some(scalar) = class_code_point(atom) {
        result.extend(format!(r"\u{{{scalar:x}}}").encode_utf16());
    } else {
        result.extend_from_slice(atom);
    }
}

fn class_set_character_end(body: &[u16], start: usize) -> usize {
    if ascii(body, start) != Some(b'\\') {
        return start + 1 + usize::from(super::is_surrogate_pair(&body[start..]));
    }
    let digits = start + 2;
    match ascii(body, start + 1) {
        Some(b'u') if ascii(body, digits) == Some(b'{') => after_braces(body, digits),
        Some(b'u') => {
            let end = digits + 4;
            // Only adjacent fixed-width escapes can form a surrogate pair.
            if matches!(hex(body, digits, 4), Some(0xd800..=0xdbff))
                && ascii(body, end) == Some(b'\\')
                && ascii(body, end + 1) == Some(b'u')
                && matches!(hex(body, end + 2, 4), Some(0xdc00..=0xdfff))
            {
                end + 6
            } else {
                end
            }
        }
        Some(b'x') => digits + 2,
        Some(b'c') => digits + 1,
        _ => digits,
    }
}

fn check_boundary_quantifier(pattern: &[u16], start: usize) -> Result<(), regress::Error> {
    // The backend can quantify a word boundary even though it is an assertion.
    // A malformed braced quantifier can still be literal text in legacy mode.
    let quantified = match ascii(pattern, start) {
        Some(b'*' | b'+' | b'?') => true,
        Some(b'{') => {
            let first = start + 1;
            let mut end = after_digits(pattern, first);
            if end == first {
                return Ok(());
            }
            if ascii(pattern, end) == Some(b',') {
                end = after_digits(pattern, end + 1);
            }
            ascii(pattern, end) == Some(b'}')
        }
        _ => false,
    };
    if quantified {
        return Err(regress::Error {
            text: "Quantifier not allowed here".into(),
        });
    }
    Ok(())
}

pub(super) fn decimal_value(digits: &[u16]) -> usize {
    digits.iter().fold(0usize, |n, digit| {
        n.saturating_mul(10)
            .saturating_add(usize::from(*digit - u16::from(b'0')))
    })
}

pub(super) fn after_digits(pattern: &[u16], mut i: usize) -> usize {
    while matches!(ascii(pattern, i), Some(b'0'..=b'9')) {
        i += 1;
    }
    i
}

// Find the end of a \q string. It can contain braced Unicode escapes.
pub(super) fn after_braces(pattern: &[u16], mut i: usize) -> usize {
    let mut depth = 0;
    while i < pattern.len() {
        match ascii(pattern, i) {
            Some(b'\\') if ascii(pattern, i + 1) != Some(b'u') => i += 1,
            Some(b'{') => depth += 1,
            Some(b'}') => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    pattern.len()
}

fn modified_icase(pattern: &[u16], start: usize) -> Option<bool> {
    modifier_group(pattern, start).and_then(|(_, value)| value)
}

pub(super) fn modifier_group(pattern: &[u16], start: usize) -> Option<(usize, Option<bool>)> {
    if ascii(pattern, start) != Some(b'?') {
        return None;
    }
    let mut enabled = true;
    let mut icase = None;
    for i in start + 1..pattern.len() {
        match ascii(pattern, i) {
            Some(b'i') => icase = Some(enabled),
            Some(b'-') => enabled = false,
            Some(b'm' | b's') => {}
            Some(b':') => return Some((i + 1, icase)),
            _ => break,
        }
    }
    None
}

fn escape_offsets(pattern: &[u16]) -> impl Iterator<Item = usize> + '_ {
    let mut start = 0;
    std::iter::from_fn(move || {
        let offset = start
            + pattern
                .get(start..)?
                .iter()
                .position(|&u| u == u16::from(b'\\'))?;
        start = offset + 2; // Do not process an escaped backslash again.
        Some(offset)
    })
}

pub(super) fn ascii(pattern: &[u16], i: usize) -> Option<u8> {
    u8::try_from(*pattern.get(i)?).ok()
}

pub(super) struct Rewrite<'a> {
    pattern: &'a [u16],
    written: usize,
    output: Vec<u16>,
}

impl<'a> Rewrite<'a> {
    pub(super) fn new(pattern: &'a [u16]) -> Self {
        Self {
            pattern,
            written: 0,
            output: Vec::new(),
        }
    }

    pub(super) fn replace(
        &mut self,
        start: usize,
        end: usize,
        replacement: impl IntoIterator<Item = u16>,
    ) {
        self.output
            .extend_from_slice(&self.pattern[self.written..start]);
        self.output.extend(replacement);
        self.written = end;
    }

    pub(super) fn finish(mut self) -> Cow<'a, [u16]> {
        if self.written == 0 {
            return Cow::Borrowed(self.pattern);
        }
        self.output.extend_from_slice(&self.pattern[self.written..]);
        Cow::Owned(self.output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_class_identity_escapes_keep_the_pattern_length_cap() {
        let source = r"[\kZ]";
        let pad = "x".repeat(MAX_LEGACY_FOLD_PATTERN_UNITS - source.len());
        let mut pattern: Vec<_> = [source, &pad].concat().encode_utf16().collect();
        assert!(matches!(legacy_pattern(&pattern, true), Ok(Cow::Owned(_))));
        pattern.push(u16::from(b'!'));
        assert!(matches!(
            legacy_pattern(&pattern, true),
            Ok(Cow::Borrowed(_))
        ));
    }

    #[test]
    fn legacy_letter_backreferences_keep_the_pattern_length_cap() {
        let source = r"(s)\1";
        let pad = "x".repeat(MAX_LEGACY_FOLD_PATTERN_UNITS - source.len());
        let mut pattern: Vec<_> = [source, &pad].concat().encode_utf16().collect();
        let rewritten = legacy_pattern(&pattern, true).unwrap();
        assert_eq!(
            String::from_utf16(&rewritten).unwrap(),
            [r"((?-i:[Ss]))(?-i:[Ss])", &pad].concat()
        );
        pattern.push(u16::from(b'!'));
        assert!(matches!(
            legacy_pattern(&pattern, true),
            Ok(Cow::Borrowed(_))
        ));
    }

    #[test]
    fn legacy_dot_backreferences_keep_the_pattern_length_cap() {
        let source = r"(.)\1";
        let pad = "x".repeat(MAX_LEGACY_FOLD_PATTERN_UNITS - source.len());
        let mut pattern: Vec<_> = [source, &pad].concat().encode_utf16().collect();
        let rewritten = legacy_pattern(&pattern, true).unwrap();
        assert_eq!(
            String::from_utf16(&rewritten).unwrap(),
            format!("(.){}{pad}", legacy_unit_backref(1))
        );
        pattern.push(u16::from(b'!'));
        assert!(matches!(
            legacy_pattern(&pattern, true),
            Ok(Cow::Borrowed(_))
        ));
    }

    #[test]
    fn legacy_unit_backreferences_require_their_adjacent_forward_capture() {
        for source in [
            r"(?<=(.)\1)",
            r"(?<!(.)\1)",
            r"(.)?\1",
            r"(.)a\1",
            r"(.)\2(.)",
            r"(.)(?:\1\2)(.)",
        ] {
            let pattern: Vec<_> = source.encode_utf16().collect();
            assert!(
                matches!(legacy_pattern(&pattern, true), Ok(Cow::Borrowed(_))),
                "{source}"
            );
        }
    }

    #[test]
    fn v_property_atom_rewrites_keep_the_pattern_length_cap() {
        for (source, replacement) in [
            (r"\P{Ll}", r"[^\p{Ll}]"),
            (r"[\P{Ll}]", r"[^\p{Ll}]"),
            (r"[^\P{Ll}]", r"[\p{Ll}]"),
            (r"\p{ASCII}", r"(?-i:[\x00-\x7f])"),
            (r"[\P{ASCII}]", r"(?-i:[^\x00-\x7f])"),
            (r"[^\P{ASCII}]", r"(?-i:[\x00-\x7f])"),
        ] {
            let tail = "x".repeat(MAX_NEGATED_PROPERTY_PATTERN_UNITS - source.len());
            let mut pattern: Vec<_> = [source, &tail].concat().encode_utf16().collect();
            let rewritten = unicode_pattern(&pattern, true, true).unwrap();
            assert_eq!(
                String::from_utf16(&rewritten).unwrap(),
                [replacement, &tail].concat()
            );
            pattern.push(u16::from(b'x'));
            assert!(matches!(
                unicode_pattern(&pattern, true, true),
                Ok(Cow::Borrowed(_))
            ));
        }
    }
}
