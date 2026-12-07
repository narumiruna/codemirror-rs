//! Compile a `v` class as algebra over code-point intervals and whole strings.
//! The pin compares string members by folded code points, then matches the
//! surviving members as UTF-16. A one-point `\q` member is an exact singleton.

use std::{cmp::Reverse, collections::BTreeSet, fmt::Write};

use super::{
    super::unicode::{Op, Points, emoji, property},
    RegExpError,
};
use crate::unicode_case_fold::fold;

#[derive(Default)]
struct Set {
    points: Points,
    strings: BTreeSet<Vec<u32>>,
    may_strings: bool,
}

impl From<Points> for Set {
    fn from(points: Points) -> Self {
        Self {
            points,
            ..Self::default()
        }
    }
}

impl Set {
    fn combine(&mut self, op: Op, rhs: Self) {
        self.points = self.points.combine(op, &rhs.points);
        self.may_strings = match op {
            Op::Subtract => self.may_strings,
            _ => op.apply(self.may_strings, rhs.may_strings),
        };
        match op {
            Op::Union => self.strings.extend(rhs.strings),
            Op::Intersect => self.strings.retain(|s| rhs.strings.contains(s)),
            Op::Subtract => self.strings.retain(|s| !rhs.strings.contains(s)),
        }
    }

    fn render(mut self, limit: usize) -> Result<String, RegExpError> {
        let empty = self.strings.remove(&[][..]);
        let mut longs: Vec<_> = self.strings.into_iter().collect();
        longs.sort_by_key(|s| Reverse(s.len()));
        let mut out = String::from("(?:");
        for s in longs {
            for cp in char::decode_utf16(to_units(&s)) {
                escape(
                    &mut out,
                    cp.map(u32::from)
                        .unwrap_or_else(|e| u32::from(e.unpaired_surrogate())),
                );
            }
            out.push('|');
            if out.len() > limit {
                return Err(RegExpError::ResourceLimit);
            }
        }
        if !self.points.0.is_empty() || (!empty && out.len() == 3) {
            out.push_str("(?-i:[");
            for pair in self.points.0.as_chunks::<2>().0 {
                escape(&mut out, pair[0]);
                if pair[1] != pair[0] + 1 {
                    out.push('-');
                    escape(&mut out, pair[1] - 1);
                }
            }
            out.push_str("])|");
        }
        if !empty {
            out.pop();
        }
        out.push(')');
        if out.len() > limit {
            return Err(RegExpError::ResourceLimit);
        }
        Ok(out)
    }
}

fn to_units(cps: &[u32]) -> Vec<u16> {
    let mut units = Vec::new();
    for &cp in cps {
        if cp <= 0xffff {
            units.push(cp as u16);
        } else {
            units.extend_from_slice(char::from_u32(cp).unwrap().encode_utf16(&mut [0; 2]));
        }
    }
    units
}

fn escape(s: &mut String, cp: u32) {
    write!(s, "\\u{{{cp:x}}}").unwrap();
}

pub(super) struct Parser<'a> {
    pub source: &'a [u16],
    pub pos: usize,
    pub icase: bool,
    pub work: usize,
}

impl Parser<'_> {
    fn syntax(&self) -> RegExpError {
        RegExpError::Pattern(self.pos)
    }
    fn charge(&mut self, n: usize) -> Result<(), RegExpError> {
        self.work = self.work.checked_sub(n).ok_or(RegExpError::ResourceLimit)?;
        Ok(())
    }
    fn byte(&self) -> Option<u8> {
        self.source
            .get(self.pos)
            .and_then(|&u| u8::try_from(u).ok())
    }
    fn at(&self, text: &[u8]) -> bool {
        self.source[self.pos..]
            .iter()
            .take(text.len())
            .copied()
            .eq(text.iter().copied().map(u16::from))
    }
    fn eat(&mut self, c: u8) -> bool {
        if self.byte() == Some(c) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    pub fn atom(&mut self, limit: usize) -> Result<String, RegExpError> {
        let set = if self.eat(b'[') {
            self.class(1)?
        } else {
            self.property()?
        };
        self.charge(set.points.0.len() + set.strings.iter().map(Vec::len).sum::<usize>())?;
        set.render(limit)
    }
    fn folded(&mut self, set: Points) -> Result<Points, RegExpError> {
        if self.icase {
            if let [a, b] = set.0[..]
                && b == a + 1
            {
                self.charge(1)?;
                return Ok(Points::folded_singleton(a));
            }
            // close_case visits the 1,512 Unicode 17 mappings twice.
            self.charge(2 * 1512 + set.0.len())?;
            Ok(set.close_case())
        } else {
            Ok(set)
        }
    }
    fn property(&mut self) -> Result<Set, RegExpError> {
        self.pos += 1; // backslash
        let negate = self.eat(b'P');
        if !negate && !self.eat(b'p') || !self.eat(b'{') {
            return Err(self.syntax());
        }
        let start = self.pos;
        while matches!(
            self.byte(),
            Some(b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'=')
        ) {
            self.pos += 1;
        }
        let name = String::from_utf16(&self.source[start..self.pos]).unwrap();
        if !self.eat(b'}') {
            return Err(self.syntax());
        }
        if let Some(set) = property(&name) {
            let points = if name == "ASCII" {
                set.clone()
            } else {
                self.folded(set.clone())?
            };
            return Ok(if negate { points.complement() } else { points }.into());
        }
        let e = emoji(&name)
            .filter(|_| !negate)
            .ok_or_else(|| self.syntax())?;
        self.charge(e.strings.iter().map(Vec::len).sum())?;
        Ok(Set {
            points: e.points.clone(),
            strings: e.strings.clone(),
            may_strings: true,
        })
    }
    fn op(&self) -> Op {
        if self.at(b"&&") {
            Op::Intersect
        } else if self.at(b"--") {
            Op::Subtract
        } else {
            Op::Union
        }
    }
    fn class(&mut self, depth: usize) -> Result<Set, RegExpError> {
        if depth > 64 {
            return Err(RegExpError::ResourceLimit);
        }
        let negated = self.eat(b'^');
        let mut value = Set::default();
        if !self.eat(b']') {
            let (first, range) = self.operand(depth)?;
            value = first;
            let op = self.op();
            if range && !matches!(op, Op::Union) {
                return Err(self.syntax());
            }
            while !self.eat(b']') {
                if op != self.op() {
                    return Err(self.syntax());
                }
                if !matches!(op, Op::Union) {
                    self.pos += 2;
                }
                if matches!(op, Op::Intersect) && self.byte() == Some(b'&') {
                    return Err(self.syntax());
                }
                let (rhs, range) = self.operand(depth)?;
                if range && !matches!(op, Op::Union) {
                    return Err(self.syntax());
                }
                self.charge(
                    value.points.0.len()
                        + rhs.points.0.len()
                        + value.strings.len()
                        + rhs.strings.len(),
                )?;
                value.combine(op, rhs);
            }
        }
        if negated {
            if value.may_strings {
                return Err(self.syntax());
            }
            value.points = value.points.complement();
        }
        Ok(value)
    }
    fn operand(&mut self, depth: usize) -> Result<(Set, bool), RegExpError> {
        if self.eat(b'[') {
            return Ok((self.class(depth + 1)?, false));
        }
        if self.at(b"\\q{") {
            self.pos += 3;
            let mut s = Set::default();
            loop {
                let mut chars = Vec::new();
                while !matches!(self.byte(), Some(b'}' | b'|')) {
                    let cp = self.character()?;
                    chars.push(if self.icase { fold(cp) } else { cp });
                }
                if let [cp] = chars[..] {
                    self.charge(s.points.0.len())?;
                    s.points = s.points.combine(Op::Union, &Points::range(cp, cp));
                } else {
                    s.strings.insert(chars);
                    s.may_strings = true;
                }
                if self.eat(b'}') {
                    break;
                }
                self.pos += 1;
            }
            return Ok((s, false));
        }
        if self.at(b"\\p") || self.at(b"\\P") {
            return Ok((self.property()?, false));
        }
        if self.byte() == Some(b'\\')
            && let Some(c @ (b'd' | b'D' | b'w' | b'W' | b's' | b'S')) = self
                .source
                .get(self.pos + 1)
                .and_then(|&c| u8::try_from(c).ok())
        {
            self.pos += 2;
            let points = match c.to_ascii_lowercase() {
                b'd' => Points::range(48, 57),
                b'w' => self.folded(Points(vec![48, 58, 65, 91, 95, 96, 97, 123]))?,
                _ => Points(vec![
                    9, 14, 32, 33, 160, 161, 0x1680, 0x1681, 0x2000, 0x200b, 0x2028, 0x202a,
                    0x202f, 0x2030, 0x205f, 0x2060, 0x3000, 0x3001, 0xfeff, 0xff00,
                ]),
            };
            return Ok((
                if c.is_ascii_uppercase() {
                    points.complement()
                } else {
                    points
                }
                .into(),
                false,
            ));
        }
        let first = self.character()?;
        let range = !self.at(b"--") && self.eat(b'-');
        let last = if range { self.character()? } else { first };
        if first > last {
            return Err(self.syntax());
        }
        Ok((self.folded(Points::range(first, last))?.into(), range))
    }
    fn digits(&mut self, count: usize) -> Result<u32, RegExpError> {
        let mut n = 0;
        for _ in 0..count {
            let digit = self
                .byte()
                .and_then(|b| (b as char).to_digit(16))
                .ok_or_else(|| self.syntax())?;
            self.pos += 1;
            n = n * 16 + digit;
        }
        Ok(n)
    }
    fn character(&mut self) -> Result<u32, RegExpError> {
        if self.eat(b'\\') {
            let c = self.byte().ok_or_else(|| self.syntax())?;
            self.pos += 1;
            return Ok(match c {
                b'b' => 8,
                b'f' => 12,
                b'n' => 10,
                b'r' => 13,
                b't' => 9,
                b'v' => 11,
                b'0' if !self.byte().is_some_and(|v| v.is_ascii_digit()) => 0,
                b'c' => {
                    let v = self
                        .byte()
                        .filter(u8::is_ascii_alphabetic)
                        .ok_or_else(|| self.syntax())?;
                    self.pos += 1;
                    u32::from(v % 32)
                }
                b'x' => self.digits(2)?,
                b'u' if self.eat(b'{') => {
                    let start = self.pos;
                    let mut cp = 0;
                    while !self.eat(b'}') {
                        cp = cp * 16 + self.digits(1)?;
                        if cp > 0x10ffff {
                            return Err(self.syntax());
                        }
                    }
                    if self.pos == start + 1 {
                        return Err(self.syntax());
                    }
                    cp
                }
                b'u' => {
                    let lead = self.digits(4)?;
                    let save = self.pos;
                    if (0xd800..=0xdbff).contains(&lead) && self.at(b"\\u") {
                        self.pos += 2;
                        if let Ok(low @ 0xdc00..=0xdfff) = self.digits(4) {
                            return Ok(0x10000 + ((lead - 0xd800) << 10) + low - 0xdc00);
                        }
                        self.pos = save;
                    }
                    lead
                }
                c if br"^$\.*+?()[]{}|/&-!#%,:;<=>@`~".contains(&c) => u32::from(c),
                _ => return Err(self.syntax()),
            });
        }
        if let Some(c) = self.byte()
            && (br"()[]{}/-\|".contains(&c)
                || b"!#$%&*+,.:;<=>?@^`~".contains(&c) && self.at(&[c, c]))
        {
            return Err(self.syntax());
        }
        let cp = char::decode_utf16(self.source[self.pos..].iter().copied())
            .next()
            .ok_or_else(|| self.syntax())?;
        let cp = cp
            .map(u32::from)
            .unwrap_or_else(|e| u32::from(e.unpaired_surrogate()));
        self.pos += if cp > 0xffff { 2 } else { 1 };
        Ok(cp)
    }
}
