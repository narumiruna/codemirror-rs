use std::{collections::HashMap, fmt::Write, iter::Peekable, ops::Range, str::Chars};

use crate::search::SearchError;

use super::translate::{
    CaptureNames, canonicalize_property_aliases, capture_name, hex, scoped_modifiers,
};

pub(in crate::search) const MAX_PATTERN_BYTES: usize = 384;
const MAX_DEPTH: usize = 12;
const MAX_REPEAT: u32 = 16;
const MAX_WORK: u32 = 768;
const MAX_CAPTURE_WORK: u32 = 96;
const EMPTY_GROUP: &str = "(?:)";
// UTF-16 exact backreferences in regress compare raw units. At a pair
// interior, the backend can read the two surrogate halves separately.
const NOT_PAIR_INTERIOR: &str = r"(?!(?<=[\uD800-\uDBFF])[\uDC00-\uDFFF])";
// Mark a pair lead only if the user's alternatives all miss there. The
// private capture distinguishes this from an ordinary zero-width match.
const PAIR_LEAD: &str = "|(?=([\u{10000}-\u{10ffff}]))";

// regress 0.12.0 computes complements, unions and case folds at compile time.
// At match time a class reads one code point and searches a CodePointSet of
// disjoint, non-adjacent intervals. There are at most (0x110000 / 2) intervals,
// so slice::binary_search_by needs at most 21 probes (20 halvings and one
// final probe). Charge one more step for reading the code point and inversion.
const PROPERTY_WORK: u32 = 22;

type Input<'a> = Peekable<Chars<'a>>;

pub(super) enum Purpose {
    Fallback,
    Linear { line_anchor: bool },
    SplitEdge,
}

pub(super) struct CheckedRegex {
    pub(super) regex: regress::Regex,
    pub(super) anchors_only: bool,
}

/// Admit only patterns with bounded work per starting position. This backend
/// has no fuel counter, so unbounded quantifiers are not admissible, even in
/// a successful assertion. Bound both the number of paths and the work to
/// try all of them. The pattern length also bounds capture storage and the
/// size of class tests. There is no limit on the length of the editor text.
pub(super) fn compile(
    pattern: &str,
    ignore_case: bool,
    purpose: Purpose,
) -> Result<CheckedRegex, SearchError> {
    let syntax = check(pattern, &[], false)?;
    let anchors_only = match purpose {
        Purpose::Fallback if syntax.advanced || syntax.modifiers && syntax.word_boundary => false,
        Purpose::Linear { .. } if syntax.needs_repeat_compatibility => false,
        Purpose::Linear { line_anchor: true } if syntax.anchor => true,
        Purpose::SplitEdge => false,
        _ => return Err(invalid()),
    };
    let lowered = syntax.lower_references(pattern);
    if let Some(source) = &lowered {
        // Check both the user's pattern and the actual program. In the latter,
        // each numbered reference can use the bound for its specific capture.
        check(source, &syntax.capture_work, false)?;
    }
    let regex = compile_source(lowered.as_deref().unwrap_or(pattern), ignore_case)?;
    Ok(CheckedRegex {
        regex,
        anchors_only,
    })
}

// Return a capture template if a match can occur inside a surrogate pair.
pub(in crate::search) fn compile_utf16(
    pattern: &str,
    ignore_case: bool,
) -> Result<(regress::Regex, Option<regress::Match>), SearchError> {
    let syntax = check(pattern, &[], true)?;
    let lowered = syntax.lower_references(pattern);
    if let Some(source) = &lowered {
        // The generated assertions also count toward the static limits.
        check(source, &syntax.capture_work, true)?;
    }
    let source = lowered.as_deref().unwrap_or(pattern);
    let mut regex = compile_source(source, ignore_case)?;
    let mut pair_interior = None;
    if syntax.pair_interior && syntax.can_match_empty {
        // At a pair interior, V8 cannot consume either surrogate and sees
        // neither side as a word character. Empty input models this position
        // after making anchors and capture copies fail.
        let probe = syntax.lower_pair_interior(pattern).map(|probe| {
            check(&probe, &[], true)?;
            compile_source(&probe, ignore_case)
        });
        pair_interior = probe
            .transpose()?
            .as_ref()
            .unwrap_or(&regex)
            .find_from_utf16(&[], 0)
            .next();
        if pair_interior.is_some() {
            let marked = format!("{source}{PAIR_LEAD}");
            check(&marked, &syntax.capture_work, true)?;
            regex = compile_source(&marked, ignore_case)?;
        }
    }
    Ok((regex, pair_interior))
}

fn compile_source(pattern: &str, ignore_case: bool) -> Result<regress::Regex, SearchError> {
    let source = canonicalize_property_aliases(pattern);
    regress::Regex::with_flags(&source, if ignore_case { "miu" } else { "mu" })
        .map_err(|error| SearchError::InvalidRegExp(error.to_string()))
}

fn check<'a>(
    pattern: &str,
    reference_work: &'a [u32],
    unit_mode: bool,
) -> Result<Syntax<'a>, SearchError> {
    if pattern.len() > MAX_PATTERN_BYTES {
        return Err(too_complex());
    }
    let mut rest = pattern.chars().peekable();
    let mut syntax = Syntax {
        source_len: pattern.len(),
        reference_work,
        unit_mode,
        ..Syntax::default()
    };
    syntax.can_match_empty = branch(&mut rest, 0, false, &mut syntax)?.0.can_match_empty;
    if syntax.max_numbered_ref > syntax.capture_work.len() || rest.next().is_some() {
        return Err(invalid());
    }
    Ok(syntax)
}

#[derive(Default)]
struct Syntax<'a> {
    advanced: bool,
    modifiers: bool,
    word_boundary: bool,
    pair_interior: bool,
    can_match_empty: bool,
    unit_mode: bool,
    anchor: bool,
    anchor_offsets: Vec<usize>,
    capture_work: Vec<u32>,
    needs_repeat_compatibility: bool,
    max_numbered_ref: usize,
    source_len: usize,
    named_slots: HashMap<String, Vec<usize>>,
    references: Vec<(Range<usize>, Reference)>,
    reference_work: &'a [u32],
}

enum Reference {
    Open,
    Numbered,
    Named(String),
}

impl Syntax<'_> {
    fn is_open_utf16_capture(&self, slot: usize) -> bool {
        self.unit_mode && self.capture_work.get(slot - 1) == Some(&0)
    }

    fn closed_capture_work(&self, slot: usize) -> Result<u32, SearchError> {
        // A copy adds to the enclosing capture's bound. Use only completed
        // slots, so dependencies cannot form a cycle.
        self.capture_work
            .get(slot - 1)
            .copied()
            .filter(|work| *work != 0)
            .ok_or_else(too_complex)
    }

    fn lower_pair_interior(&self, pattern: &str) -> Option<String> {
        let mut edits: Vec<_> = self
            .anchor_offsets
            .iter()
            .map(|&at| (at..at + 1, r"\b"))
            .chain(self.references.iter().map(|(span, kind)| {
                // An open reference is always empty. Other copies fail here,
                // even with an empty or unset capture. Preserve quantifiers.
                let replacement = match kind {
                    Reference::Open => EMPTY_GROUP,
                    _ => r"(?:\b)",
                };
                (span.clone(), replacement)
            }))
            .collect();
        if edits.is_empty() {
            return None;
        }
        edits.sort_unstable_by_key(|(span, _)| span.start);
        let mut output = String::with_capacity(pattern.len());
        let mut last = 0;
        for (span, replacement) in edits {
            output.push_str(&pattern[last..span.start]);
            output.push_str(replacement);
            last = span.end;
        }
        output.push_str(&pattern[last..]);
        Some(output)
    }

    fn lower_references(&self, pattern: &str) -> Option<String> {
        let mut lowered = None;
        let mut last = 0;
        for (span, kind) in &self.references {
            let slots = match kind {
                Reference::Named(name) => {
                    self.named_slots.get(name).filter(|slots| slots.len() > 1)
                }
                _ => None,
            };
            if slots.is_none() && !self.unit_mode {
                continue;
            }
            let output = lowered.get_or_insert_with(|| String::with_capacity(pattern.len()));
            output.push_str(&pattern[last..span.start]);
            last = span.end;
            if matches!(kind, Reference::Open) {
                output.push_str(EMPTY_GROUP);
                continue;
            }
            output.push_str("(?:");
            // Check the endpoint inside the regex so alternation and repeat
            // backtracking still work. Guard both sides because lookbehind
            // can run the reference backward.
            if self.unit_mode {
                output.push_str(NOT_PAIR_INTERIOR);
            }
            if let Some(slots) = slots {
                // Only one slot can participate. Unset slots match empty
                // text. Native alternation would let an unset slot bypass
                // the active one.
                for slot in slots {
                    write!(output, "\\{slot}").expect("writing to a string succeeds");
                }
            } else {
                output.push_str(&pattern[span.clone()]);
            }
            if self.unit_mode {
                output.push_str(NOT_PAIR_INTERIOR);
            }
            output.push(')');
        }
        if let Some(output) = &mut lowered {
            output.push_str(&pattern[last..]);
        }
        lowered
    }
}

fn source_offset(source_len: usize, rest: &Input<'_>) -> usize {
    source_len - rest.clone().map(char::len_utf8).sum::<usize>()
}

#[derive(Clone, Copy)]
struct Work {
    steps: u32,
    paths: u32,
    can_match_empty: bool,
}

impl Work {
    const EMPTY: Self = Self {
        steps: 0,
        paths: 1,
        can_match_empty: true,
    };

    fn atom(steps: u32) -> Result<Self, SearchError> {
        Self::checked(steps, 1, false)
    }

    fn zero_width(steps: u32) -> Result<Self, SearchError> {
        Self::checked(steps, 1, true)
    }

    fn checked(steps: u32, paths: u32, can_match_empty: bool) -> Result<Self, SearchError> {
        if steps > MAX_WORK || paths > MAX_WORK {
            return Err(too_complex());
        }
        Ok(Self {
            steps,
            paths,
            can_match_empty,
        })
    }

    fn then(self, next: Self) -> Result<Self, SearchError> {
        Self::checked(
            self.steps + self.paths * next.steps,
            self.paths * next.paths,
            self.can_match_empty && next.can_match_empty,
        )
    }

    fn or(self, next: Self) -> Result<Self, SearchError> {
        Self::checked(
            self.steps + next.steps + 2,
            self.paths + next.paths,
            self.can_match_empty || next.can_match_empty,
        )
    }

    fn repeat(self, min: u32, max: u32) -> Result<Self, SearchError> {
        let mut powers = Self::EMPTY;
        let mut total = Self {
            steps: 0,
            paths: 0,
            can_match_empty: false,
        };
        for count in 0..=max {
            if count >= min {
                total = total.or(powers)?;
            }
            if count < max {
                powers = powers.then(self)?.then(Self::zero_width(2)?)?;
            }
        }
        Ok(total)
    }
}

fn branch(
    rest: &mut Input<'_>,
    depth: usize,
    in_capture: bool,
    syntax: &mut Syntax<'_>,
) -> Result<(Work, CaptureNames), SearchError> {
    if depth > MAX_DEPTH {
        return Err(too_complex());
    }
    let mut alternatives = None::<Work>;
    let mut current = Work::EMPTY;
    let mut names = CaptureNames::default();
    while let Some(ch) = rest.next_if(|ch| *ch != ')') {
        if ch == '|' {
            names.end_alternative();
            alternatives = Some(match alternatives {
                Some(branch) => branch.or(current)?,
                None => current,
            });
            current = Work::EMPTY;
            continue;
        }
        let mut assertion = false;
        let captures_before = syntax.capture_work.len();
        let atom = match ch {
            '(' => {
                let capture = if rest.next_if_eq(&'?').is_none() {
                    true
                } else {
                    match rest.next() {
                        Some(':') => false,
                        Some(first @ ('i' | 'm' | 's' | '-')) => {
                            scoped_modifiers(first, rest)?;
                            syntax.modifiers = true;
                            false
                        }
                        Some(kind @ ('=' | '!')) => {
                            syntax.advanced = true;
                            syntax.pair_interior |= kind == '!';
                            assertion = true;
                            false
                        }
                        Some('<') => {
                            if let Some(kind) = rest.next_if(|ch| matches!(ch, '=' | '!')) {
                                syntax.advanced = true;
                                syntax.pair_interior |= kind == '!';
                                assertion = true;
                                false
                            } else {
                                let name = capture_name(rest)?;
                                names.insert(name.clone())?;
                                syntax
                                    .named_slots
                                    .entry(name)
                                    .or_default()
                                    .push(captures_before + 1);
                                true
                            }
                        }
                        _ => return Err(invalid()),
                    }
                };
                if capture {
                    syntax.capture_work.push(0);
                }
                let (body, group_names) = branch(rest, depth + 1, in_capture || capture, syntax)?;
                names.append_group(group_names)?;
                if capture {
                    if body.steps > MAX_CAPTURE_WORK {
                        return Err(too_complex());
                    }
                    syntax.capture_work[captures_before] = body.steps + 1;
                }
                rest.next_if_eq(&')').ok_or_else(invalid)?;
                Work::zero_width(4)?
                    .then(body)?
                    .then(Work::zero_width(4)?)?
            }
            '[' => {
                let mut size = 1;
                while let Some(ch) = rest.next() {
                    if ch == ']' {
                        break;
                    }
                    size += if ch == '\\' {
                        match rest.next() {
                            Some('p' | 'P') => property_work(rest)?,
                            Some('1'..='9') => return Err(invalid()),
                            Some('0') if rest.peek().is_some_and(char::is_ascii_digit) => {
                                return Err(invalid());
                            }
                            Some(_) => 1,
                            None => return Err(invalid()),
                        }
                    } else {
                        1
                    };
                }
                Work::atom(size)?
            }
            '\\' => match rest.next().ok_or_else(invalid)? {
                ch @ ('k' | '1'..='9') => {
                    let start = (syntax.unit_mode || ch == 'k')
                        .then(|| source_offset(syntax.source_len, rest) - 2); // Include the escape.
                    let (steps, kind) = if ch == 'k' {
                        rest.next_if_eq(&'<').ok_or_else(invalid)?;
                        let name = capture_name(rest)?;
                        let slots = syntax.named_slots.get(&name);
                        if slots.is_some_and(|slots| {
                            slots.iter().any(|&slot| syntax.is_open_utf16_capture(slot))
                        }) {
                            // Other slots with this name are in disjoint
                            // alternatives, so none can supply a copy here.
                            (1, Reference::Open)
                        } else {
                            let work = if in_capture {
                                // Count every possible copy. The lowered program is
                                // also checked for slots declared later in the pattern.
                                slots
                                    .ok_or_else(too_complex)?
                                    .iter()
                                    .try_fold(0, |sum, &slot| {
                                        Ok(sum + syntax.closed_capture_work(slot)?)
                                    })?
                            } else {
                                MAX_CAPTURE_WORK + 1
                            };
                            (work, Reference::Named(name))
                        }
                    } else {
                        let mut index = ch.to_digit(10).unwrap() as usize;
                        while let Some(digit) = rest.next_if(char::is_ascii_digit) {
                            index = index * 10 + digit.to_digit(10).unwrap() as usize;
                            if index > MAX_PATTERN_BYTES {
                                return Err(invalid());
                            }
                        }
                        syntax.max_numbered_ref = syntax.max_numbered_ref.max(index);
                        if syntax.is_open_utf16_capture(index) {
                            (1, Reference::Open)
                        } else {
                            let work = if in_capture {
                                syntax.closed_capture_work(index)?
                            } else {
                                syntax
                                    .reference_work
                                    .get(index - 1)
                                    .copied()
                                    .unwrap_or(MAX_CAPTURE_WORK + 1)
                            };
                            (work, Reference::Numbered)
                        }
                    };
                    if let Some(start) = start {
                        let end = source_offset(syntax.source_len, rest);
                        syntax.references.push((start..end, kind));
                    }
                    syntax.advanced = true;
                    // An unset reference can match empty text. Each point
                    // in a UTF-16 capture can occupy up to two units.
                    Work::zero_width(if syntax.unit_mode { steps * 2 } else { steps })?
                }
                'u' if rest.next_if_eq(&'{').is_some() => {
                    while rest.next_if(char::is_ascii_hexdigit).is_some() {}
                    rest.next_if_eq(&'}').ok_or_else(invalid)?;
                    Work::atom(1)?
                }
                'u' => unicode_atom(rest)?,
                'x' => {
                    hex(rest, 2)?;
                    Work::atom(3)?
                }
                'c' => {
                    rest.next_if(char::is_ascii_alphabetic)
                        .ok_or_else(invalid)?;
                    Work::atom(2)?
                }
                'p' | 'P' => Work::atom(property_work(rest)?)?,
                '0' if rest.peek().is_some_and(char::is_ascii_digit) => return Err(invalid()),
                boundary @ ('b' | 'B') => {
                    syntax.word_boundary = true;
                    syntax.pair_interior |= boundary == 'B';
                    assertion = true;
                    Work::zero_width(1)?
                }
                _ => Work::atom(1)?,
            },
            '^' | '$' => {
                syntax.anchor = true;
                if syntax.unit_mode {
                    syntax
                        .anchor_offsets
                        .push(source_offset(syntax.source_len, rest) - 1);
                }
                assertion = true;
                Work::zero_width(1)?
            }
            '*' | '+' | '?' | '{' | '}' => return Err(invalid()),
            _ => Work::atom(1)?,
        };
        let atom = match rest.next_if(|ch| matches!(ch, '*' | '+' | '?' | '{')) {
            None => atom,
            Some(_) if assertion => return Err(invalid()),
            Some('*' | '+') => return Err(too_complex()),
            Some(ch) => {
                let (min, max) = if ch == '?' {
                    (0, 1)
                } else {
                    let min = count(rest)?;
                    let max = if rest.next_if_eq(&',').is_some() {
                        count(rest)?
                    } else {
                        min
                    };
                    if max < min || rest.next_if_eq(&'}').is_none() {
                        return Err(invalid());
                    }
                    (min, max)
                };
                rest.next_if_eq(&'?');
                // The linear matcher can retain stale captures after multiple
                // iterations. ECMAScript also skips empty iterations after
                // the minimum is reached.
                if (max > 1 && syntax.capture_work.len() > captures_before)
                    || (max > min && atom.can_match_empty)
                {
                    syntax.needs_repeat_compatibility = true;
                }
                atom.repeat(min, max)?
            }
        };
        // A successful assertion always consumes no input, even when its
        // body needs to check for a consuming match.
        current = current.then(Work {
            can_match_empty: assertion || atom.can_match_empty,
            ..atom
        })?;
    }
    let work = if let Some(branch) = alternatives {
        branch.or(current)?
    } else {
        current
    };
    Ok((work, names))
}

fn property_work(rest: &mut Input<'_>) -> Result<u32, SearchError> {
    rest.next_if_eq(&'{').ok_or_else(invalid)?;
    let mut name = String::new();
    while let Some(ch) = rest.next_if(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '=')) {
        name.push(ch);
    }
    rest.next_if_eq(&'}').ok_or_else(invalid)?;
    // Keep the existing charge for the tiny ASCII sets. In all other cases
    // this charge covers even the whole enclosing class after folding. The
    // backend validates names and accepts only code point sets in `u` mode.
    Ok(match name.as_str() {
        "ASCII" | "ASCII_Hex_Digit" | "AHex" => 8,
        _ => PROPERTY_WORK,
    })
}

fn unicode_atom(rest: &mut Input<'_>) -> Result<Work, SearchError> {
    // An adjacent surrogate pair is a single quantified atom in Unicode
    // mode. Keep conservative work estimates for all escape units.
    let high = hex(rest, 4)?;
    if (0xD800..=0xDBFF).contains(&high) {
        let mut pair = rest.clone();
        if pair.next_if_eq(&'\\').is_some()
            && pair.next_if_eq(&'u').is_some()
            && hex(&mut pair, 4).is_ok_and(|low| (0xDC00..=0xDFFF).contains(&low))
        {
            *rest = pair;
            return Work::atom(10);
        }
    }
    Work::atom(5)
}

fn count(rest: &mut Input<'_>) -> Result<u32, SearchError> {
    let mut number = rest
        .next_if(char::is_ascii_digit)
        .ok_or_else(too_complex)?
        .to_digit(10)
        .unwrap();
    while let Some(digit) = rest.next_if(char::is_ascii_digit) {
        number = number * 10 + digit.to_digit(10).unwrap();
        if number > MAX_REPEAT {
            return Err(too_complex());
        }
    }
    Ok(number)
}

fn invalid() -> SearchError {
    SearchError::InvalidRegExp("unsupported or invalid ECMAScript pattern".into())
}

fn too_complex() -> SearchError {
    SearchError::InvalidRegExp(
        "lookaround or backreference pattern has no small static work bound".into(),
    )
}
