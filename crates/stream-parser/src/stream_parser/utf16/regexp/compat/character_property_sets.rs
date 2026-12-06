//! Lower bounded `v` expressions that use Unicode properties.
//!
//! Keep separate projections for code points, long strings, and the empty
//! string. Leave large Unicode properties and ranges to the backend.

use std::collections::BTreeSet;

use super::composite_string_sets::{
    Members, Operation, STRING_OPERAND, character, longest_first, string_disjunction, write_code,
    write_string,
};
use super::{
    NON_WORD, WORD, after_braces, ascii, case_fold, is_string_property, property_is,
    string_property_code_points,
};

const MAX_CLASS_UNITS: usize = 1024;
const MAX_CLASS_DEPTH: usize = 16;
// Regress counts the outer disjunction and each group against a limit of 256.
pub(super) const MAX_SCOPE_DEPTH: usize = 255;

pub(super) fn rewrite(
    pattern: &[u16],
    start: usize,
    icase: bool,
    backwards: bool,
    scope_depth: usize,
    budget: usize,
) -> Option<(usize, Vec<u16>)> {
    let rest = pattern.get(start..)?;
    let basic = r"[\p{Basic_Emoji}]";
    if backwards
        && let Some(atom) = rest.get(..basic.len())
        && property_is(atom, basic)
    {
        return Some((
            start + atom.len(),
            basic_emoji_backward(scope_depth, budget)?,
        ));
    }
    let mut parser = Parser {
        source: &rest[..rest.len().min(MAX_CLASS_UNITS)],
        pos: 0,
        icase,
        backwards,
        has_property: false,
        has_disjunction: false,
        has_small_backward_property: false,
        needs_rewrite: false,
        composite: false,
        deepest_class: 0,
        budget,
    };
    let set = parser.class(1)?;
    if !parser.has_property
        || !(parser.has_disjunction
            || parser.has_small_backward_property
            || (icase && parser.needs_rewrite && parser.composite))
    {
        // Preserve the existing fast paths for ordinary classes.
        return None;
    }
    let first_unit_order =
        parser.has_small_backward_property && set.strings.backward_first_unit_order(icase)?;
    // Allow two assertions per class, a leaf assertion and flag group, and
    // the outer group. The long strings only need one additional flag group.
    if scope_depth + 2 * parser.deepest_class + 3 > MAX_SCOPE_DEPTH {
        return None;
    }
    Some((
        start + parser.pos,
        set.lower(icase, backwards, first_unit_order, budget)?,
    ))
}

pub(super) fn rewrite_backward_property(
    name: &[u16],
    scope_depth: usize,
    budget: usize,
) -> Option<Vec<u16>> {
    if property_is(name, "Basic_Emoji") {
        return basic_emoji_backward(scope_depth, budget);
    }
    if scope_depth + 1 > MAX_SCOPE_DEPTH {
        return None;
    }
    let strings = LongStrings::Finite(small_emoji_property(name)?);
    let mut output = String::from("(?:");
    strings.lower(&mut output, false, true, false, budget)?;
    output.pop(); // Replace the trailing alternative with the group end.
    output.push(')');
    Some(output.encode_utf16().collect())
}

fn basic_emoji_backward(scope_depth: usize, budget: usize) -> Option<Vec<u16>> {
    // Unicode 17's two-character members are non-presentation emoji
    // other than keycap bases, followed by the emoji variation selector.
    // The selector itself is not a singleton member.
    let output = r"(?:[[\p{Emoji}--\p{Emoji_Presentation}]--[\x23\x2a0-9]]\u{fe0f}|[\p{Emoji_Presentation}--\p{Regional_Indicator}])";
    (scope_depth < MAX_SCOPE_DEPTH && output.len() <= budget)
        .then(|| output.encode_utf16().collect())
}

#[derive(Default)]
struct Set {
    // A zero-width test at the start (or end, in lookbehind) of a code point.
    predicate: Vec<u16>,
    // Singletons are in `predicate`. The backend discards empty \q branches.
    strings: LongStrings,
    empty: bool,
    // Syntactic MayContainStrings, not the emptiness of the computed set.
    may_contain_strings: bool,
}

impl Set {
    fn characters(predicate: Vec<u16>) -> Self {
        Self {
            predicate,
            ..Self::default()
        }
    }

    fn apply(&mut self, operation: Operation, rhs: Self, budget: usize) -> Option<()> {
        match operation {
            Operation::Union => {
                self.predicate.push(u16::from(b'|'));
                self.predicate.extend(rhs.predicate);
                self.may_contain_strings |= rhs.may_contain_strings;
                self.empty |= rhs.empty;
            }
            Operation::Intersection => {
                self.predicate.extend(rhs.predicate);
                self.may_contain_strings &= rhs.may_contain_strings;
                self.empty &= rhs.empty;
            }
            Operation::Difference => {
                self.predicate.extend(assertion("(?!", rhs.predicate));
                self.empty &= !rhs.empty;
            }
        }
        self.strings = std::mem::take(&mut self.strings).apply(operation, rhs.strings, budget)?;
        (self.predicate.len() <= budget).then_some(())
    }

    fn lower(
        self,
        icase: bool,
        backwards: bool,
        first_unit_order: bool,
        budget: usize,
    ) -> Option<Vec<u16>> {
        // The predicate is atomic. Consume a code point exactly once even if
        // multiple operands admit it, to avoid duplicate backtracking choices.
        let consumer = "[^]";
        let close = if self.empty { "|)" } else { ")" };
        let prefix_limit =
            budget.checked_sub(self.predicate.len() + consumer.len() + close.len())?;
        // Long strings are tried before a code point, and the empty string last.
        let mut prefix = String::from("(?:");
        self.strings.lower(
            &mut prefix,
            icase,
            backwards,
            first_unit_order,
            prefix_limit,
        )?;
        if backwards {
            prefix.push_str(consumer);
        }
        let suffix = [if backwards { "" } else { consumer }, close];
        Some(
            prefix
                .encode_utf16()
                .chain(self.predicate)
                .chain(suffix.into_iter().flat_map(str::encode_utf16))
                .collect(),
        )
    }
}

enum LongStrings {
    Finite(Members),
    // Keep the backend's string property table in the class. This also lets
    // it order property and explicit strings together before trying a match.
    Symbolic(String),
}

impl Default for LongStrings {
    fn default() -> Self {
        Self::Finite(Members::new())
    }
}

impl LongStrings {
    fn backward_first_unit_order(&self, icase: bool) -> Option<bool> {
        let Self::Finite(members) = self else {
            return Some(false);
        };
        let mut overlap = false;
        for member in members {
            for skip in 1..member.len() {
                if members.contains(&member[skip..]) {
                    overlap = true;
                    if first_unit(member[0]) == first_unit(member[skip]) {
                        // V8 can factor and re-sort a run with the same lead.
                        return None;
                    }
                }
            }
        }
        if !overlap {
            return Some(false);
        }
        // V8 sorts consecutive atom alternatives by first UTF-16 unit
        // once there are at least three branches. Matching suffixes can
        // observe that order. Case folding, separately spelled halves and
        // shorter disjunctions need a different analysis.
        (!icase
            && members.len() > 2
            && members
                .iter()
                .flatten()
                .all(|&code| char::from_u32(code).is_some()))
        .then_some(true)
    }

    fn apply(self, operation: Operation, rhs: Self, limit: usize) -> Option<Self> {
        match (self, rhs) {
            (Self::Finite(left), Self::Finite(right)) => {
                Some(Self::Finite(operation.apply(left, right)))
            }
            (Self::Finite(left), right) if left.is_empty() => Some(match operation {
                Operation::Union => right,
                _ => Self::default(),
            }),
            (left, Self::Finite(right)) if right.is_empty() => Some(match operation {
                Operation::Intersection => Self::default(),
                _ => left,
            }),
            (left, right) => {
                let mut body = left.into_operand(limit)?;
                body.push_str(match operation {
                    Operation::Union => "",
                    Operation::Intersection => "&&",
                    Operation::Difference => "--",
                });
                body.push_str(&right.into_operand(limit.checked_sub(body.len())?)?);
                Some(Self::Symbolic(body))
            }
        }
    }

    fn into_operand(self, limit: usize) -> Option<String> {
        let output = match self {
            Self::Finite(members) => {
                let limit = limit.checked_sub(1)?; // Reserve the closing brace.
                let mut output = String::from(r"\q{");
                for (index, member) in members.into_iter().enumerate() {
                    if index > 0 {
                        output.push('|');
                    }
                    if member
                        .windows(2)
                        .any(|pair| matches!(pair, [0xd800..=0xdbff, 0xdc00..=0xdfff]))
                    {
                        // The backend cannot pair separately escaped halves
                        // at match time while keeping them separate in set operations.
                        return None;
                    }
                    // Serialize the canonical member for set comparison. The
                    // backend applies the active case flag at match time.
                    write_string(&mut output, &member, false, limit)?;
                }
                output.push('}');
                output
            }
            Self::Symbolic(body) => body,
        };
        (output.len() <= limit).then_some(output)
    }

    fn lower(
        self,
        output: &mut String,
        icase: bool,
        backwards: bool,
        first_unit_order: bool,
        limit: usize,
    ) -> Option<()> {
        match self {
            Self::Finite(members) if !members.is_empty() => {
                let end = if icase { ")|" } else { "|" };
                let limit = limit.checked_sub(end.len())?;
                if icase {
                    output.push_str("(?-i:");
                }
                if backwards && let Some((leads, trails)) = uniform_pairs(&members, icase) {
                    write_character_set(output, leads);
                    write_character_set(output, trails);
                    if output.len() > limit {
                        return None;
                    }
                } else {
                    let mut members = longest_first(members);
                    if first_unit_order {
                        members.sort_by_key(|member| first_unit(member[0]));
                    }
                    for (index, member) in members.into_iter().enumerate() {
                        if index > 0 {
                            output.push('|');
                        }
                        write_string(output, &member, icase, limit)?;
                    }
                }
                output.push_str(end);
            }
            Self::Symbolic(body) => {
                // Regress reads native string-set members forwards even in a
                // lookbehind. Only the finite projection can be lowered there.
                if backwards || output.len() + body.len() + 1 > limit {
                    return None;
                }
                output.push_str(&body);
                output.push('|');
            }
            Self::Finite(_) => {}
        }
        (output.len() <= limit).then_some(())
    }
}

fn first_unit(code: u32) -> u16 {
    if code <= 0xffff {
        code as u16
    } else {
        ((code - 0x10000) >> 10) as u16 + 0xd800
    }
}

// Fixed-length pairs with every lead/trail combination need only two
// character classes. Do not factor separately spelled surrogate halves or
// change how an ignore-case match compares alternatives.
fn uniform_pairs(members: &Members, icase: bool) -> Option<(BTreeSet<u32>, BTreeSet<u32>)> {
    let mut leads = BTreeSet::new();
    let mut trails = BTreeSet::new();
    for member in members {
        let &[lead, trail] = member.as_slice() else {
            return None;
        };
        if char::from_u32(lead).is_none() || char::from_u32(trail).is_none() {
            return None;
        }
        leads.insert(lead);
        trails.insert(trail);
    }
    if leads.len().checked_mul(trails.len())? != members.len()
        || icase
            && leads
                .iter()
                .chain(&trails)
                .any(|&code| case_fold::equivalents(code).nth(1).is_some())
    {
        return None;
    }
    Some((leads, trails))
}

fn write_character_set(output: &mut String, codes: BTreeSet<u32>) {
    let class = codes.len() > 1;
    if class {
        output.push('[');
    }
    let mut codes = codes.into_iter().peekable();
    while let Some(start) = codes.next() {
        let mut end = start;
        while codes.next_if_eq(&(end + 1)).is_some() {
            end += 1;
        }
        write_code(output, start);
        if end > start {
            if end > start + 1 {
                output.push('-');
            }
            write_code(output, end);
        }
    }
    if class {
        output.push(']');
    }
}

struct Parser<'a> {
    source: &'a [u16],
    pos: usize,
    icase: bool,
    backwards: bool,
    has_property: bool,
    has_disjunction: bool,
    has_small_backward_property: bool,
    needs_rewrite: bool,
    composite: bool,
    deepest_class: usize,
    budget: usize,
}

impl Parser<'_> {
    fn class(&mut self, depth: usize) -> Option<Set> {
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
            return Some(Set::characters(if negated {
                Vec::new()
            } else {
                "(?!)".encode_utf16().collect()
            }));
        }

        let (mut set, range) = self.operand(depth)?;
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
            if range && operation != Operation::Union {
                return None;
            }
            set.apply(operation, rhs, self.budget)?;
        }
        self.pos += 1;
        // Only union can contain alternatives. Make the choice atomic and keep
        // it local to this class. Negation can use the same assertion directly.
        if negated {
            if set.may_contain_strings {
                // Let the syntax pass report invalid negation.
                return None;
            }
            set.predicate = assertion("(?!", set.predicate);
        } else if operation == Operation::Union && multiple {
            set.predicate = assertion("(?=", set.predicate);
        }
        if let LongStrings::Symbolic(body) = &mut set.strings {
            body.insert(0, '[');
            body.push(']');
        }
        Some(set)
    }

    fn operand(&mut self, depth: usize) -> Option<(Set, bool)> {
        if self.peek() == Some(b'[') {
            return Some((self.class(depth + 1)?, false));
        }
        let start = self.pos;
        if self.source.get(start..)?.starts_with(&STRING_OPERAND) {
            self.has_disjunction = true;
            let mut strings = string_disjunction(self.source, &mut self.pos, self.icase)?;
            let mut singletons = String::new();
            strings.retain(|member| match member.as_slice() {
                &[code] => {
                    write_code(&mut singletons, code);
                    false
                }
                _ => true,
            });
            let predicate = self.test(false, self.icase, singletons.encode_utf16());
            let may_contain_strings = !strings.is_empty();
            let empty = strings.remove(&[][..]);
            return Some((
                Set {
                    predicate,
                    may_contain_strings,
                    empty,
                    strings: LongStrings::Finite(strings),
                },
                false,
            ));
        }
        if self.peek() == Some(b'\\') {
            match ascii(self.source, start + 1) {
                Some(b'p' | b'P') if ascii(self.source, start + 2) == Some(b'{') => {
                    let end = after_braces(self.source, start + 2);
                    let name = self.source.get(start + 3..end - 1)?;
                    if ascii(self.source, end - 1) != Some(b'}') {
                        return None;
                    }
                    let negated = ascii(self.source, start + 1) == Some(b'P');
                    self.has_property = true;
                    self.pos = end;
                    if is_string_property(name) {
                        if negated {
                            return None;
                        }
                        let predicate = self.test(
                            false,
                            false,
                            string_property_code_points(name).encode_utf16(),
                        );
                        let strings = if self.backwards
                            && let Some(members) = small_emoji_property(name)
                        {
                            self.has_small_backward_property = true;
                            LongStrings::Finite(members)
                        } else {
                            // Remove singletons before applying set operations.
                            let property = String::from_utf16(&self.source[start..end]).ok()?;
                            LongStrings::Symbolic(format!(r"[{property}--\p{{Any}}]"))
                        };
                        return Some((
                            Set {
                                predicate,
                                strings,
                                may_contain_strings: true,
                                empty: false,
                            },
                            false,
                        ));
                    }
                    // The pinned V8 treats ASCII as the exact range in `iv`,
                    // unlike a literal ASCII range under `i`.
                    let exact = self.icase && property_is(name, "ASCII");
                    self.needs_rewrite |= negated || exact;
                    return Some((
                        Set::characters(
                            self.test(
                                negated,
                                exact,
                                r"\p{"
                                    .encode_utf16()
                                    .chain(name.iter().copied())
                                    .chain([u16::from(b'}')]),
                            ),
                        ),
                        false,
                    ));
                }
                Some(escape @ (b'd' | b'D' | b's' | b'S' | b'w' | b'W')) => {
                    self.pos += 2;
                    let body = match (self.icase, escape) {
                        (true, b'w') => WORD.encode_utf16().collect(),
                        (true, b'W') => NON_WORD.encode_utf16().collect(),
                        _ => self.source[start..self.pos].to_vec(),
                    };
                    return Some((Set::characters(self.test(false, false, body)), false));
                }
                _ => {}
            }
        }

        let first = character(self.source, &mut self.pos)?;
        let range = self.peek() == Some(b'-') && self.operation() != Operation::Difference;
        let mut body = format!(r"\u{{{first:x}}}");
        if range {
            self.pos += 1;
            let last = character(self.source, &mut self.pos)?;
            if first > last {
                return None;
            }
            body.push('-');
            body.push_str(&format!(r"\u{{{last:x}}}"));
        }
        Some((
            Set::characters(self.test(false, false, body.encode_utf16())),
            range,
        ))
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
            (Some(b'-'), Some(b'-')) => Operation::Difference,
            _ => Operation::Union,
        }
    }

    fn peek(&self) -> Option<u8> {
        ascii(self.source, self.pos)
    }
}

// Unicode 17 regional-indicator flag pairs, grouped by first letter A–Z.
// For each row, the letters are the permitted second regional indicators.
const FLAG_TRAILS: [&[u8]; 26] = [
    b"CDEFGILMOQRSTUWXZ",
    b"ABDEFGHIJLMNOQRSTVWYZ",
    b"ACDFGHIKLMNOPQRUVWXYZ",
    b"EGJKMOZ",
    b"ACEGHRSTU",
    b"IJKMOR",
    b"ABDEFGHILMNPQRSTUWY",
    b"KMNRTU",
    b"CDELMNOQRST",
    b"EMOP",
    b"EGHIMNPRWYZ",
    b"ABCIKRSTUVY",
    b"ACDEFGHKLMNOPQRSTUVWXYZ",
    b"ACEFGILOPRUZ",
    b"M",
    b"AEFGHKLMNRSTWY",
    b"A",
    b"EOSUW",
    b"ABCDEGHIJKLMNORSTVXYZ",
    b"ACDFGHJKLMNORTVWZ",
    b"AGMNSYZ",
    b"ACEGINU",
    b"FS",
    b"K",
    b"ET",
    b"AMW",
];

// Unicode 17 bases in RGI_Emoji_Modifier_Sequence. Each base accepts all
// five tone modifiers. The family base U+1F46A is not in this string property.
const MODIFIER_BASES: &[(u32, u32)] = &[
    (0x261d, 0x261d),
    (0x26f9, 0x26f9),
    (0x270a, 0x270d),
    (0x1f385, 0x1f385),
    (0x1f3c2, 0x1f3c4),
    (0x1f3c7, 0x1f3c7),
    (0x1f3ca, 0x1f3cc),
    (0x1f442, 0x1f443),
    (0x1f446, 0x1f450),
    (0x1f466, 0x1f469),
    (0x1f46b, 0x1f478),
    (0x1f47c, 0x1f47c),
    (0x1f481, 0x1f483),
    (0x1f485, 0x1f487),
    (0x1f48f, 0x1f48f),
    (0x1f491, 0x1f491),
    (0x1f4aa, 0x1f4aa),
    (0x1f574, 0x1f575),
    (0x1f57a, 0x1f57a),
    (0x1f590, 0x1f590),
    (0x1f595, 0x1f596),
    (0x1f645, 0x1f647),
    (0x1f64b, 0x1f64f),
    (0x1f6a3, 0x1f6a3),
    (0x1f6b4, 0x1f6b6),
    (0x1f6c0, 0x1f6c0),
    (0x1f6cc, 0x1f6cc),
    (0x1f90c, 0x1f90c),
    (0x1f90f, 0x1f90f),
    (0x1f918, 0x1f91f),
    (0x1f926, 0x1f926),
    (0x1f930, 0x1f939),
    (0x1f93c, 0x1f93e),
    (0x1f977, 0x1f977),
    (0x1f9b5, 0x1f9b6),
    (0x1f9b8, 0x1f9b9),
    (0x1f9bb, 0x1f9bb),
    (0x1f9cd, 0x1f9cf),
    (0x1f9d1, 0x1f9dd),
    (0x1fac3, 0x1fac5),
    (0x1faf0, 0x1faf8),
];

// These case-invariant sequence tables fit the existing rewrite budget.
fn small_emoji_property(name: &[u16]) -> Option<Members> {
    if property_is(name, "RGI_Emoji_Modifier_Sequence") {
        return Some(
            MODIFIER_BASES
                .iter()
                .flat_map(|&(first, last)| first..=last)
                .flat_map(|base| (0x1f3fb..=0x1f3ff).map(move |tone| vec![base, tone]))
                .collect(),
        );
    }
    if property_is(name, "Emoji_Keycap_Sequence") {
        return Some(
            b"#*0123456789"
                .iter()
                .map(|&key| vec![u32::from(key), 0xfe0f, 0x20e3])
                .collect(),
        );
    }
    if property_is(name, "RGI_Emoji_Flag_Sequence") {
        let indicator = |letter| 0x1f1e6 + u32::from(letter - b'A');
        return Some(
            (b'A'..=b'Z')
                .zip(FLAG_TRAILS)
                .flat_map(|(lead, trails)| {
                    trails
                        .iter()
                        .map(move |&trail| vec![indicator(lead), indicator(trail)])
                })
                .collect(),
        );
    }
    if property_is(name, "RGI_Emoji_Tag_Sequence") {
        return Some(
            [b"gbeng", b"gbsct", b"gbwls"]
                .into_iter()
                .map(|tag| {
                    std::iter::once(0x1f3f4)
                        .chain(tag.iter().map(|&tag| 0xe0000 + u32::from(tag)))
                        .chain([0xe007f])
                        .collect()
                })
                .collect(),
        );
    }
    None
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
        let (end, replacement) = rewrite(&pattern, 0, true, false, depth, budget)?;
        assert_eq!(end, pattern.len());
        Some(replacement)
    }

    #[test]
    fn small_backward_properties_use_the_existing_budget_and_keep_ambiguous_suffixes_native() {
        let keycap = "Emoji_Keycap_Sequence".encode_utf16().collect::<Vec<_>>();
        let expanded = rewrite_backward_property(&keycap, 0, 1024).unwrap();
        assert_eq!(
            rewrite_backward_property(&keycap, 0, expanded.len()),
            Some(expanded.clone())
        );
        assert!(rewrite_backward_property(&keycap, 0, expanded.len() - 1).is_none());
        assert!(rewrite_backward_property(&keycap, MAX_SCOPE_DEPTH, expanded.len()).is_none());
        let overlapping = r"[\p{Emoji_Keycap_Sequence}\q{z1️⃣}]"
            .encode_utf16()
            .collect::<Vec<_>>();
        assert!(rewrite(&overlapping, 0, true, true, 0, 1024).is_none());
        assert!(rewrite(&overlapping, 0, false, true, 0, 1024).is_some());
        let same_lead = r"[\p{Emoji_Keycap_Sequence}\q{1z1️⃣}]"
            .encode_utf16()
            .collect::<Vec<_>>();
        assert!(rewrite(&same_lead, 0, false, true, 0, 1024).is_none());
    }

    #[test]
    fn basic_emoji_backward_lowering_uses_the_existing_budget() {
        let name = "Basic_Emoji".encode_utf16().collect::<Vec<_>>();
        let atom = r"[\p{Basic_Emoji}]".encode_utf16().collect::<Vec<_>>();
        let expected = rewrite_backward_property(&name, MAX_SCOPE_DEPTH - 1, 200).unwrap();
        for icase in [true, false] {
            let budget = expected.len();
            assert_eq!(
                rewrite(&atom, 0, icase, true, MAX_SCOPE_DEPTH - 1, budget),
                Some((atom.len(), expected.clone()))
            );
            assert!(rewrite(&atom, 0, icase, true, MAX_SCOPE_DEPTH - 1, budget - 1).is_none());
            assert!(rewrite(&atom, 0, icase, true, MAX_SCOPE_DEPTH, budget).is_none());
            assert!(rewrite(&atom, 0, icase, false, 0, budget).is_none());
        }
    }

    #[test]
    fn backward_modifier_pairs_fit_the_shared_budget() {
        use super::super::{composite_string_sets::MAX_FOLDED_OUTPUT_UNITS, unicode_pattern};

        let name = "RGI_Emoji_Modifier_Sequence"
            .encode_utf16()
            .collect::<Vec<_>>();
        let expanded = rewrite_backward_property(&name, 0, 1024).unwrap();
        assert_eq!(
            rewrite_backward_property(&name, MAX_SCOPE_DEPTH - 1, expanded.len()),
            Some(expanded.clone())
        );
        assert!(rewrite_backward_property(&name, 0, expanded.len() - 1).is_none());
        assert!(rewrite_backward_property(&name, MAX_SCOPE_DEPTH, expanded.len()).is_none());

        let repeats = MAX_FOLDED_OUTPUT_UNITS / expanded.len();
        let atom = r"\p{RGI_Emoji_Modifier_Sequence}"
            .encode_utf16()
            .collect::<Vec<_>>();
        let open = "(?<=".encode_utf16().collect::<Vec<_>>();
        let close = vec![u16::from(b')')];
        let pattern = [open.clone(), atom.repeat(repeats + 1), close.clone()].concat();
        let expected = [open, expanded.repeat(repeats), atom, close].concat();
        assert_eq!(unicode_pattern(&pattern, true, false).unwrap(), expected);

        let folded = Members::from([vec![u32::from(b'A'), u32::from(b'B')]]);
        assert!(uniform_pairs(&folded, true).is_none());
        assert!(uniform_pairs(&folded, false).is_some());
        assert!(uniform_pairs(&Members::from([vec![0xd83e, 0xdd80]]), false).is_none());
    }

    #[test]
    fn backward_flag_sequences_respect_scope_and_shared_output_limits() {
        use super::super::{
            MAX_NEGATED_PROPERTY_PATTERN_UNITS, composite_string_sets::MAX_FOLDED_OUTPUT_UNITS,
            unicode_pattern,
        };

        let name = "RGI_Emoji_Flag_Sequence".encode_utf16().collect::<Vec<_>>();
        let bare_units = 4_924;
        assert_eq!(
            rewrite_backward_property(&name, MAX_SCOPE_DEPTH - 1, bare_units)
                .unwrap()
                .len(),
            bare_units
        );
        assert!(rewrite_backward_property(&name, MAX_SCOPE_DEPTH, bare_units).is_none());
        assert!(rewrite_backward_property(&name, 0, bare_units - 1).is_none());

        let atom = r"[\p{RGI_Emoji_Flag_Sequence}]"
            .encode_utf16()
            .collect::<Vec<_>>();
        let scope = MAX_SCOPE_DEPTH - 5; // One class level, a leaf, and the outer group.
        for (icase, units) in [(false, 4_937), (true, 4_943)] {
            let (end, expanded) = rewrite(&atom, 0, icase, true, scope, units).unwrap();
            assert_eq!((end, expanded.len()), (atom.len(), units));
            assert!(rewrite(&atom, 0, icase, true, scope, units - 1).is_none());
            assert!(rewrite(&atom, 0, icase, true, scope + 1, units).is_none());
            assert!(rewrite(&atom, 0, icase, false, scope, units).is_none());
            assert!(units * 3 <= MAX_FOLDED_OUTPUT_UNITS && units * 4 > MAX_FOLDED_OUTPUT_UNITS);
            let open = "(?<=".encode_utf16().collect::<Vec<_>>();
            let close = vec![u16::from(b')')];
            let pattern = [open.clone(), atom.repeat(4), close.clone()].concat();
            let expected = [open, expanded.repeat(3), atom.clone(), close].concat();
            assert_eq!(unicode_pattern(&pattern, true, icase).unwrap(), expected);
        }

        let source = r"(?<=\p{RGI_Emoji_Flag_Sequence})";
        let mut pattern = format!(
            "{source}{}",
            "x".repeat(MAX_NEGATED_PROPERTY_PATTERN_UNITS - source.len())
        )
        .encode_utf16()
        .collect::<Vec<_>>();
        assert!(matches!(
            unicode_pattern(&pattern, true, true).unwrap(),
            std::borrow::Cow::Owned(_)
        ));
        pattern.push(u16::from(b'x'));
        assert!(matches!(
            unicode_pattern(&pattern, true, true).unwrap(),
            std::borrow::Cow::Borrowed(_)
        ));

        let overlapping = r"[\p{RGI_Emoji_Flag_Sequence}\q{z🇯🇵}]"
            .encode_utf16()
            .collect::<Vec<_>>();
        assert!(rewrite(&overlapping, 0, true, true, 0, MAX_FOLDED_OUTPUT_UNITS).is_none());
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
    fn mixed_property_sets_keep_the_existing_rewrite_caps() {
        use super::super::{MAX_NEGATED_PROPERTY_PATTERN_UNITS, unicode_pattern};
        let budget = super::super::composite_string_sets::MAX_FOLDED_OUTPUT_UNITS;
        let atom = |n| format!(r"[\p{{Ll}}\q{{{}|}}]", "a".repeat(n));
        let overhead = atom(0).len();
        assert!(lower(&atom(MAX_CLASS_UNITS - overhead), 0, budget).is_some());
        assert!(lower(&atom(MAX_CLASS_UNITS - overhead + 1), 0, budget).is_none());

        let nested = |depth| {
            format!(
                "{}{}{}",
                "[".repeat(depth - 1),
                atom(2),
                "]".repeat(depth - 1)
            )
        };
        assert!(lower(&nested(MAX_CLASS_DEPTH), 0, budget).is_some());
        assert!(lower(&nested(MAX_CLASS_DEPTH + 1), 0, budget).is_none());

        let source = atom(2);
        let replacement = lower(&source, 0, budget).unwrap();
        assert!(lower(&source, 0, replacement.len()).is_some());
        assert!(lower(&source, 0, replacement.len() - 1).is_none());
        let limit = MAX_SCOPE_DEPTH - 2 - 3;
        assert!(lower(&source, limit, budget).is_some());
        assert!(lower(&source, limit + 1, budget).is_none());
        for icase in [false, true] {
            let mut pattern: Vec<_> = format!(
                "{source}{}",
                "x".repeat(MAX_NEGATED_PROPERTY_PATTERN_UNITS - source.len())
            )
            .encode_utf16()
            .collect();
            assert!(matches!(
                unicode_pattern(&pattern, true, icase).unwrap(),
                std::borrow::Cow::Owned(_)
            ));
            pattern.push(u16::from(b'x'));
            assert!(matches!(
                unicode_pattern(&pattern, true, icase).unwrap(),
                std::borrow::Cow::Borrowed(_)
            ));
        }

        let long = format!(r"[\p{{Ll}}\q{{{}|}}]", "Σ".repeat(384));
        let first = lower(&long, 0, budget).unwrap();
        assert!(first.len() * 2 > budget);
        let pattern: Vec<_> = long.repeat(2).encode_utf16().collect();
        assert_eq!(
            unicode_pattern(&pattern, true, true).unwrap(),
            [first, long.encode_utf16().collect()].concat()
        );

        // Even the full Unicode range is emitted as one predicate, not expanded.
        let wide = r"[[\p{ASCII}[\u{0}-\u{10ffff}]\q{ab|}]--\p{Ll}]";
        assert!(lower(wide, 0, 256).is_some());
    }

    #[test]
    fn string_property_projection_uses_the_same_budget_without_expanding_the_table() {
        let budget = super::super::composite_string_sets::MAX_FOLDED_OUTPUT_UNITS;
        let source = r"[[\p{RGI_Emoji}\q{ab|}]--[\p{ASCII}\q{cd}]]";
        let replacement = lower(source, 0, 256).unwrap();
        assert!(lower(source, 0, replacement.len()).is_some());
        assert!(lower(source, 0, replacement.len() - 1).is_none());
        assert!(
            String::from_utf16(&replacement)
                .unwrap()
                .contains(r"\p{RGI_Emoji}--\p{Any}")
        );
        let long = format!(r"[\p{{RGI_Emoji}}\q{{{}|}}]", "§".repeat(1000));
        let first = lower(&long, 0, budget).unwrap();
        assert!(first.len() * 3 > budget);
        let pattern: Vec<_> = long.repeat(3).encode_utf16().collect();
        assert_eq!(
            super::super::unicode_pattern(&pattern, true, true).unwrap(),
            [first.clone(), first, long.encode_utf16().collect()].concat()
        );
    }

    #[test]
    fn property_sets_leave_invalid_or_unsupported_expressions_to_existing_paths() {
        for source in [
            r"[\p{RGI_Emoji}]",
            r"[\P{RGI_Emoji}\q{ab|}]",
            r"[\p{RGI_Emoji}\q{\u{d83e}\u{dd80}}]",
            r"[^\p{RGI_Emoji}--\p{Any}]",
            r"[^\p{RGI_Emoji}&&\q{ab}]",
            r"[^\P{Ll}\q{|ab}]",
            r"[^[\P{Ll}\q{ab}]&&\q{cd}]",
        ] {
            assert!(lower(source, 0, usize::MAX).is_none(), "{source}");
        }
    }
}
