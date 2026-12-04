//! Allowlist of ECMAScript `mu` and `miu` syntax for the repeat tier.

use std::{mem, ops::Range};

use codemirror_stream_parser::unicode_case_fold::{fold, mappings};

use crate::search::regexp::{CaptureNames, ScopedModifiers, capture_name, scoped_modifiers};

use super::{MAX_INSTRUCTIONS, MAX_SOURCE_UNITS, pair, property_tables};

const MAX_DEPTH: usize = 12;

pub(super) struct Pattern {
    pub body: Expr,
    pub groups: usize,
    pub atoms: Vec<Atom>,
    pub uses_fold: bool,
}

pub(super) enum Expr {
    Sequence(Vec<Self>),
    Alternatives(Vec<Self>),
    Capture(usize, Box<Self>),
    Consume(usize),
    Assert(Assertion),
    Repeat {
        body: Box<Self>,
        clear: Range<usize>,
        min: usize,
        max: Option<usize>,
        greedy: bool,
    },
}

impl Expr {
    pub(super) fn nullable(&self) -> bool {
        match self {
            Self::Sequence(parts) => parts.iter().all(Self::nullable),
            Self::Alternatives(parts) => parts.iter().any(Self::nullable),
            Self::Capture(_, body) => body.nullable(),
            Self::Consume(_) => false,
            Self::Assert(_) => true,
            Self::Repeat { body, min, .. } => *min == 0 || body.nullable(),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Assertion {
    Begin { multiline: bool },
    End { multiline: bool },
    Boundary { inverted: bool, ignore_case: bool },
}

pub(super) struct Atom(AtomKind);

enum AtomKind {
    Dot { dot_all: bool },
    Term(Term),
    Class { negated: bool, terms: Vec<Term> },
}

impl AtomKind {
    fn prepare_fold(&mut self) {
        match self {
            Self::Dot { .. } => {}
            Self::Term(term) => term.prepare_fold(),
            Self::Class { terms, .. } => terms.iter_mut().for_each(Term::prepare_fold),
        }
    }

    fn matches(&self, point: u32, folded: u32) -> bool {
        match self {
            Self::Dot { dot_all } => *dot_all || !line_end(point),
            Self::Term(term) => term.matches(point, folded),
            Self::Class { negated, terms } => {
                *negated != terms.iter().any(|term| term.matches(point, folded))
            }
        }
    }
}

impl Atom {
    pub(super) fn matches(&self, point: u32, folded: u32) -> bool {
        self.0.matches(point, folded)
    }
}

enum Term {
    Range(u32, u32),
    FoldedLiteral(u32),
    FoldedRange(u32, u32, Box<[u32]>),
    Property {
        ranges: Box<[(u32, u32)]>,
        folded: Box<[u32]>,
    },
    Word {
        fold: WordFold,
        negated: bool,
    },
    Shorthand {
        kind: u8,
        negated: bool,
    },
}

#[derive(Clone, Copy)]
enum WordFold {
    Exact,
    Expanded,
    ComplementExpanded,
}

fn contains_point(ranges: &[(u32, u32)], point: u32) -> bool {
    let index = ranges.partition_point(|&(_, end)| end < point);
    ranges.get(index).is_some_and(|&(start, _)| start <= point)
}

impl Term {
    fn prepare_fold(&mut self) {
        if let Self::Property { ranges, folded } = self {
            let mut targets: Vec<_> = mappings()
                .filter_map(|(source, target)| {
                    (contains_point(ranges, source) || contains_point(ranges, target))
                        .then_some(target)
                })
                .collect();
            targets.sort_unstable();
            targets.dedup();
            *folded = targets.into_boxed_slice();
            return;
        }
        let Self::Range(from, to) = *self else {
            return;
        };
        if from == to {
            *self = Self::FoldedLiteral(fold(from));
            return;
        }
        // Keep the original endpoints. A point outside the range matches
        // when its fold group contains any point inside the range.
        let range = from..=to;
        let mut extra: Vec<_> = mappings()
            .filter_map(|(source, target)| {
                (range.contains(&source) || range.contains(&target)).then_some(target)
            })
            .collect();
        if !extra.is_empty() {
            extra.sort_unstable();
            extra.dedup();
            *self = Self::FoldedRange(from, to, extra.into_boxed_slice());
        }
    }

    fn matches(&self, point: u32, folded: u32) -> bool {
        match *self {
            Self::Range(from, to) => (from..=to).contains(&point),
            Self::FoldedLiteral(value) => folded == value,
            Self::FoldedRange(from, to, ref extra) => {
                (from..=to).contains(&point) || extra.binary_search(&folded).is_ok()
            }
            Self::Property {
                ref ranges,
                folded: ref targets,
            } => contains_point(ranges, point) || targets.binary_search(&folded).is_ok(),
            Self::Word { fold, negated } => {
                let included = match fold {
                    WordFold::Exact => word(point),
                    WordFold::Expanded => word(folded),
                    // The raw complement contains the non-ASCII members of
                    // the Kelvin sign and long s groups. Folding it adds
                    // the ASCII members of those two groups.
                    WordFold::ComplementExpanded => word(folded) && !matches!(folded, 0x6b | 0x73),
                };
                negated != included
            }
            Self::Shorthand { kind, negated } => {
                let included = match kind {
                    b'd' => (0x30..=0x39).contains(&point),
                    b's' => matches!(point, 0x09..=0x0d | 0x20 | 0xa0 | 0x1680 | 0x2000..=0x200a
                        | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff),
                    _ => unreachable!("known shorthand"),
                };
                negated != included
            }
        }
    }
}

pub(super) fn word(point: u32) -> bool {
    matches!(point, 0x30..=0x39 | 0x41..=0x5a | 0x5f | 0x61..=0x7a)
}

pub(super) fn line_end(point: u32) -> bool {
    matches!(point, 10 | 13 | 0x2028 | 0x2029)
}

#[derive(Clone, Copy)]
struct Flags {
    ignore_case: bool,
    multiline: bool,
    dot_all: bool,
}

impl Flags {
    fn update(&mut self, modifiers: ScopedModifiers) {
        self.ignore_case = modifiers.ignore_case.unwrap_or(self.ignore_case);
        self.multiline = modifiers.multiline.unwrap_or(self.multiline);
        self.dot_all = modifiers.dot_all.unwrap_or(self.dot_all);
    }
}

pub(super) fn parse(source: &[u16], ignore_case: bool) -> Option<Pattern> {
    if source.len() > MAX_SOURCE_UNITS {
        return None;
    }
    let mut parser = Parser {
        rest: source,
        groups: 1,
        names: CaptureNames::default(),
        atoms: Vec::new(),
        flags: Flags {
            ignore_case,
            multiline: true,
            dot_all: false,
        },
        class_ignore_case: ignore_case,
        uses_fold: false,
        unbounded: false,
    };
    let body = parser.alternatives(0)?;
    (parser.rest.is_empty() && parser.unbounded).then_some(Pattern {
        body,
        groups: parser.groups,
        atoms: parser.atoms,
        uses_fold: parser.uses_fold,
    })
}

struct Parser<'a> {
    rest: &'a [u16],
    groups: usize,
    names: CaptureNames,
    atoms: Vec<Atom>,
    flags: Flags,
    // V8's Unicode class parser uses the case flag from the last opened
    // group. Closing a group restores the semantic flags but not this flag.
    class_ignore_case: bool,
    uses_fold: bool,
    unbounded: bool,
}

impl Parser<'_> {
    fn ascii(&self) -> Option<u8> {
        u8::try_from(*self.rest.first()?).ok()
    }

    fn take(&mut self, ch: u8) -> bool {
        if self.ascii() == Some(ch) {
            self.rest = &self.rest[1..];
            true
        } else {
            false
        }
    }

    fn unit(&mut self) -> Option<u16> {
        let (&first, rest) = self.rest.split_first()?;
        self.rest = rest;
        Some(first)
    }

    fn raw_point(&mut self) -> Option<u32> {
        let first = self.unit()?;
        if let Some(point) = self.rest.first().and_then(|&second| pair(first, second)) {
            self.rest = &self.rest[1..];
            Some(point)
        } else {
            Some(u32::from(first))
        }
    }

    fn alternatives(&mut self, depth: usize) -> Option<Expr> {
        if depth > MAX_DEPTH {
            return None;
        }
        let first = self.sequence(depth)?;
        if !self.take(b'|') {
            return Some(first);
        }
        let mut branches = vec![first];
        loop {
            self.names.end_alternative();
            branches.push(self.sequence(depth)?);
            if !self.take(b'|') {
                return Some(Expr::Alternatives(branches));
            }
        }
    }

    fn sequence(&mut self, depth: usize) -> Option<Expr> {
        let mut parts = Vec::new();
        while !self.rest.is_empty() && !matches!(self.ascii(), Some(b')' | b'|')) {
            let first_slot = 2 * self.groups;
            let atom = self.atom(depth)?;
            parts.push(self.quantify(atom, first_slot)?);
        }
        Some(Expr::Sequence(parts))
    }

    fn atom(&mut self, depth: usize) -> Option<Expr> {
        if self.take(b'(') {
            let flags = self.flags;
            let group = if self.take(b'?') {
                if self.take(b':') {
                    None
                } else if self.take(b'<') {
                    // The name reader rejects lookbehind.
                    let name = self.group_name()?;
                    self.names.insert(name).ok()?;
                    Some(self.alloc_group())
                } else {
                    let modifiers = self.modifiers()?;
                    self.flags.update(modifiers);
                    None
                }
            } else {
                Some(self.alloc_group())
            };
            self.class_ignore_case = self.flags.ignore_case;
            let outer = mem::take(&mut self.names);
            let body = self.alternatives(depth + 1)?;
            self.take(b')').then_some(())?;
            self.flags = flags;
            let inner = mem::replace(&mut self.names, outer);
            self.names.append_group(inner).ok()?;
            return Some(match group {
                Some(group) => Expr::Capture(group, Box::new(body)),
                None => body,
            });
        }
        let Flags {
            ignore_case,
            multiline,
            dot_all,
        } = self.flags;
        let bracket = self.take(b'[');
        let mut kind = if bracket {
            self.class()?
        } else if self.take(b'.') {
            AtomKind::Dot { dot_all }
        } else if self.take(b'^') {
            return Some(Expr::Assert(Assertion::Begin { multiline }));
        } else if self.take(b'$') {
            return Some(Expr::Assert(Assertion::End { multiline }));
        } else if self.take(b'\\') {
            if let Some(boundary @ (b'b' | b'B')) = self.ascii() {
                self.unit()?;
                self.uses_fold |= ignore_case;
                return Some(Expr::Assert(Assertion::Boundary {
                    inverted: boundary == b'B',
                    ignore_case,
                }));
            }
            AtomKind::Term(self.escape(false)?)
        } else {
            if matches!(self.ascii(), Some(b'{' | b'}' | b']' | b'*' | b'+' | b'?')) {
                return None;
            }
            let point = self.raw_point()?;
            AtomKind::Term(Term::Range(point, point))
        };
        if ignore_case && (!bracket || self.class_ignore_case) {
            self.uses_fold = true;
            kind.prepare_fold();
        }
        let index = self.atoms.len();
        self.atoms.push(Atom(kind));
        Some(Expr::Consume(index))
    }

    fn alloc_group(&mut self) -> usize {
        let group = self.groups;
        self.groups += 1;
        group
    }

    fn modifiers(&mut self) -> Option<ScopedModifiers> {
        let end = self.rest.iter().position(|&unit| unit == u16::from(b':'))? + 1;
        let prefix = String::from_utf16(&self.rest[..end]).ok()?;
        let mut chars = prefix.chars().peekable();
        let modifiers = scoped_modifiers(chars.next()?, &mut chars).ok()?;
        self.rest = &self.rest[end..];
        Some(modifiers)
    }

    fn group_name(&mut self) -> Option<String> {
        let end = self.rest.iter().position(|&unit| unit == u16::from(b'>'))? + 1;
        let name = String::from_utf16(&self.rest[..end]).ok()?;
        let mut chars = name.chars().peekable();
        let decoded = capture_name(&mut chars).ok()?;
        if chars.next().is_some() {
            return None;
        }
        self.rest = &self.rest[end..];
        Some(decoded)
    }

    fn quantify(&mut self, body: Expr, first_slot: usize) -> Option<Expr> {
        let (min, max) = if self.take(b'*') {
            (0, None)
        } else if self.take(b'+') {
            (1, None)
        } else if self.take(b'?') {
            (0, Some(1))
        } else if self.take(b'{') {
            let min = self.count()?;
            let max = if !self.take(b',') {
                Some(min)
            } else if self.ascii() == Some(b'}') {
                None
            } else {
                Some(self.count()?)
            };
            if !self.take(b'}') || max.is_some_and(|max| max < min) {
                return None;
            }
            (min, max)
        } else {
            return Some(body);
        };
        // An assertion cannot be quantified directly. Group bodies are
        // sequences or alternatives, even when they contain only an assertion.
        if matches!(body, Expr::Assert(_)) {
            return None;
        }
        self.unbounded |= max.is_none();
        Some(Expr::Repeat {
            body: Box::new(body),
            clear: first_slot..2 * self.groups,
            min,
            max,
            greedy: !self.take(b'?'),
        })
    }

    fn count(&mut self) -> Option<usize> {
        let mut count = usize::from(self.ascii()?.checked_sub(b'0').filter(|&d| d <= 9)?);
        self.rest = &self.rest[1..];
        while let Some(digit @ b'0'..=b'9') = self.ascii() {
            self.rest = &self.rest[1..];
            count = count * 10 + usize::from(digit - b'0');
            if count > MAX_INSTRUCTIONS {
                return None;
            }
        }
        Some(count)
    }

    fn class(&mut self) -> Option<AtomKind> {
        let negated = self.take(b'^');
        let mut terms = Vec::new();
        while !self.take(b']') {
            let mut term = self.class_term()?;
            if self.rest.starts_with(&[u16::from(b'-')])
                && self.rest.get(1) != Some(&u16::from(b']'))
            {
                self.rest = &self.rest[1..];
                let Term::Range(lo, _) = term else {
                    return None;
                };
                let Term::Range(hi, _) = self.class_term()? else {
                    return None;
                };
                if lo > hi {
                    return None;
                }
                term = Term::Range(lo, hi);
            }
            terms.push(term);
        }
        Some(AtomKind::Class { negated, terms })
    }

    fn class_term(&mut self) -> Option<Term> {
        if self.take(b'\\') {
            self.escape(true)
        } else {
            let point = self.raw_point()?;
            Some(Term::Range(point, point))
        }
    }

    fn escape(&mut self, in_class: bool) -> Option<Term> {
        let ch = u8::try_from(self.unit()?).ok()?;
        let point = match ch {
            b'w' | b'W' => {
                let negated = ch == b'W';
                let fold = if self.class_ignore_case {
                    WordFold::Expanded
                } else if in_class || !self.flags.ignore_case {
                    WordFold::Exact
                } else if negated {
                    WordFold::ComplementExpanded
                } else {
                    WordFold::Expanded
                };
                self.uses_fold |= !matches!(fold, WordFold::Exact);
                return Some(Term::Word { fold, negated });
            }
            b'd' | b'D' | b's' | b'S' => {
                return Some(Term::Shorthand {
                    kind: ch.to_ascii_lowercase(),
                    negated: ch.is_ascii_uppercase(),
                });
            }
            b'p' | b'P' => return self.property(ch == b'P'),
            b'b' if in_class => 8,
            b'0' if !self.ascii().is_some_and(|b| b.is_ascii_digit()) => 0,
            b't' => 9,
            b'n' => 10,
            b'v' => 11,
            b'f' => 12,
            b'r' => 13,
            b'c' => u32::from(
                u8::try_from(self.unit()?)
                    .ok()
                    .filter(u8::is_ascii_alphabetic)?
                    % 32,
            ),
            b'x' => self.hex(2)?,
            b'u' => self.unicode()?,
            b'^' | b'$' | b'\\' | b'.' | b'*' | b'+' | b'?' | b'(' | b')' | b'[' | b']' | b'{'
            | b'}' | b'|' | b'/' => u32::from(ch),
            b'-' if in_class => u32::from(ch),
            _ => return None,
        };
        Some(Term::Range(point, point))
    }

    fn property(&mut self, inverted: bool) -> Option<Term> {
        self.take(b'{').then_some(())?;
        let end = self.rest.iter().position(|&unit| unit == u16::from(b'}'))?;
        let name = String::from_utf16(&self.rest[..end]).ok()?;
        self.rest = &self.rest[end + 1..];
        let category = name
            .strip_prefix("gc=")
            .or_else(|| name.strip_prefix("General_Category="))
            .unwrap_or(&name);
        let ranges: &[(u32, u32)] = match name.as_str() {
            "ASCII" => &[(0, 0x7f)],
            "ASCII_Hex_Digit" | "AHex" => &[(0x30, 0x39), (0x41, 0x46), (0x61, 0x66)],
            "Any" => &[(0, 0x10ffff)],
            "Emoji" => property_tables::EMOJI,
            "Script=Greek" | "sc=Greek" | "Script=Grek" | "sc=Grek" => {
                property_tables::GREEK_SCRIPT
            }
            "Script_Extensions=Greek" | "scx=Greek" | "Script_Extensions=Grek" | "scx=Grek" => {
                property_tables::GREEK_SCRIPT_EXTENSIONS
            }
            _ if matches!(category, "Surrogate" | "Cs") => &[(0xd800, 0xdfff)],
            _ if matches!(category, "Decimal_Number" | "Nd" | "digit") => {
                property_tables::DECIMAL_NUMBER
            }
            "White_Space" | "WSpace" | "space" => &[
                (0x09, 0x0d),
                (0x20, 0x20),
                (0x85, 0x85),
                (0xa0, 0xa0),
                (0x1680, 0x1680),
                (0x2000, 0x200a),
                (0x2028, 0x2029),
                (0x202f, 0x202f),
                (0x205f, 0x205f),
                (0x3000, 0x3000),
            ],
            _ => return None,
        };
        // In Unicode mode a negated property is complemented before case
        // expansion. An enclosing negated bracket applies after expansion.
        let ranges = if inverted {
            let mut complement = Vec::with_capacity(ranges.len() + 1);
            let mut start = 0;
            for &(lo, hi) in ranges {
                if start < lo {
                    complement.push((start, lo - 1));
                }
                start = hi + 1;
            }
            if start <= 0x10ffff {
                complement.push((start, 0x10ffff));
            }
            complement.into_boxed_slice()
        } else {
            ranges.into()
        };
        Some(Term::Property {
            ranges,
            folded: Box::default(),
        })
    }

    fn hex(&mut self, count: usize) -> Option<u32> {
        (0..count).try_fold(0, |value, _| {
            let digit = char::from(self.ascii()?).to_digit(16)?;
            self.rest = &self.rest[1..];
            Some(value * 16 + digit)
        })
    }

    fn unicode(&mut self) -> Option<u32> {
        if self.take(b'{') {
            let mut point = self.hex(1)?;
            while !self.take(b'}') {
                point = point * 16 + self.hex(1)?;
                if point > 0x10ffff {
                    return None;
                }
            }
            return Some(point);
        }
        let first = u16::try_from(self.hex(4)?).ok()?;
        if matches!(first, 0xd800..=0xdbff) {
            let rest = self.rest;
            // Only two adjacent fixed-width Unicode escapes join here.
            if self.take(b'\\')
                && self.take(b'u')
                && let Some(low) = self.hex(4).and_then(|n| u16::try_from(n).ok())
                && let Some(point) = pair(first, low)
            {
                return Some(point);
            }
            self.rest = rest;
        }
        Some(u32::from(first))
    }
}
