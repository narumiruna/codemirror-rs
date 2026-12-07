use std::{fmt, ops::Range, sync::Arc};

use perex::{Budget, input::Input, span::Span};

mod engine;
mod sets;
mod source;
use engine::{Engine, ReferenceSubject, WORK};

/// A stateful native regular expression for the pinned UTF-16 stream. The
/// Unicode tables are 17.0.0. Compilation bounds the source, nesting, set
/// algebra and program size. Execution bounds scratch and VM work (shared
/// across a global match or `eat_while_regex`). Use the `try_` methods to
/// distinguish a resource limit from a miss. An error does not move the
/// stream or change `last_index`.
#[derive(Clone, Debug)]
pub struct RegExp {
    engine: Arc<Engine>,
    interior: Option<Arc<[Option<Span>]>>,
    names: Arc<[NamedCapture]>,
    global: bool,
    sticky: bool,
    unicode: bool,
    has_indices: bool,
    pub last_index: isize,
}

#[derive(Debug)]
struct NamedCapture {
    name: String,
    numbers: Vec<usize>,
}

#[derive(Debug)]
pub enum RegExpError {
    InvalidFlags,
    /// Syntax error at a parser offset (in lowered source for a VM error).
    Pattern(usize),
    ResourceLimit,
    Engine(String),
}

impl fmt::Display for RegExpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidFlags => f.write_str("invalid ECMAScript regular expression flags"),
            Self::Pattern(offset) => {
                write!(f, "invalid regular expression at UTF-16 offset {offset}")
            }
            Self::ResourceLimit => f.write_str("regular expression resource limit exceeded"),
            Self::Engine(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for RegExpError {}

impl RegExp {
    pub fn new(pattern: &str, flags: &str) -> Result<Self, RegExpError> {
        if pattern.len() > source::MAX_SOURCE * 3 {
            return Err(RegExpError::ResourceLimit);
        }
        Self::new_utf16(&pattern.encode_utf16().collect::<Vec<_>>(), flags)
    }

    pub fn new_utf16(pattern: &[u16], flags: &str) -> Result<Self, RegExpError> {
        let mut seen = 0;
        for flag in flags.bytes() {
            let bit = b"dgimsuvy"
                .iter()
                .position(|&valid| valid == flag)
                .map(|i| 1 << i)
                .ok_or(RegExpError::InvalidFlags)?;
            if seen & bit != 0 {
                return Err(RegExpError::InvalidFlags);
            }
            seen |= bit;
        }
        if flags.contains('u') && flags.contains('v') {
            return Err(RegExpError::InvalidFlags);
        }
        let source = source::prepare(pattern, flags)?;
        let backend_flags = flags.replace('v', "u");
        let (engine, names) = Engine::compile(Input::utf16(&source), &backend_flags)?;
        let interior = if backend_flags.contains('u')
            && let Some(empty) = source::interior_source(&source, &names)
        {
            let mut budget = Budget::new(WORK);
            let subject = ReferenceSubject::new(&[]);
            let result = if empty == source {
                engine.search(&[], &subject, 0, &mut budget)?
            } else {
                Engine::compile(Input::utf16(&empty), &backend_flags)?
                    .0
                    .search(&[], &subject, 0, &mut budget)?
            };
            result.map(Arc::from)
        } else {
            None
        };
        Ok(Self {
            engine: Arc::new(engine),
            interior,
            names: names.into(),
            global: flags.contains('g'),
            sticky: flags.contains('y'),
            unicode: flags.contains(['u', 'v']),
            has_indices: flags.contains('d'),
            last_index: 0,
        })
    }

    /// Decoded group names and their one-based capture numbers. Disjoint
    /// alternatives can use different numbers for the same name.
    pub fn named_slots(&self) -> impl Iterator<Item = (&str, &[usize])> {
        self.names
            .iter()
            .map(|group| (group.name.as_str(), group.numbers.as_slice()))
    }

    /// Like `RegExp.test`. Use `try_test` to distinguish exhaustion from a miss.
    pub fn test(&mut self, input: &[u16]) -> bool {
        self.try_test(input).unwrap_or(false)
    }

    pub fn try_test(&mut self, input: &[u16]) -> Result<bool, RegExpError> {
        Ok(self.exec(input, &mut Budget::new(WORK))?.is_some())
    }

    /// Execute once, including for a global expression. On error, keep `last_index`.
    pub fn try_exec<'a>(
        &mut self,
        input: &'a [u16],
    ) -> Result<Option<RegExpCaptures<'a>>, RegExpError> {
        self.single(input, &ReferenceSubject::new(input))
    }

    /// Execute on a subject with known V8 backing width. This distinguishes a
    /// two-byte string containing only Latin-1 units from a compact string.
    pub fn try_exec_with_width<'a>(
        &mut self,
        input: &'a [u16],
        wide: bool,
    ) -> Result<Option<RegExpCaptures<'a>>, RegExpError> {
        self.single(input, &ReferenceSubject::with_width(input, wide))
    }

    /// Captures of a zero-width match at a Unicode pair interior, excluding
    /// the full match. A set group is empty; an unset group did not take part.
    /// A cursor must try all paths from earlier code-point starts first.
    pub fn pair_interior_groups(&self) -> Option<impl Iterator<Item = bool> + '_> {
        self.interior
            .as_ref()
            .map(|slots| slots.iter().skip(1).map(Option::is_some))
    }

    /// Compare the equal-length UTF-16 spans of an ignore-case backreference.
    /// `wide` describes the exec window's backing string.
    pub fn folded_copy_eq(a: &[u16], b: &[u16], wide: bool) -> bool {
        ReferenceSubject::folded_copy(a, b).unwrap_or(wide)
    }

    fn single<'a>(
        &mut self,
        input: &'a [u16],
        subject: &ReferenceSubject<'_>,
    ) -> Result<Option<RegExpCaptures<'a>>, RegExpError> {
        Ok(self
            .exec_subject(input, subject, &mut Budget::new(WORK))?
            .map(|matched| RegExpCaptures {
                input,
                matched,
                names: Arc::clone(&self.names),
                has_indices: self.has_indices,
            }))
    }

    // A failed operation must not publish the state of a partially matched prefix.
    fn with_budget<T>(
        &mut self,
        f: impl FnOnce(&mut Self, &mut Budget) -> Result<T, RegExpError>,
    ) -> Result<T, RegExpError> {
        let saved = self.last_index;
        let result = f(self, &mut Budget::new(WORK));
        if result.is_err() {
            self.last_index = saved;
        }
        result
    }

    pub(super) fn match_units(&mut self, units: &[u16]) -> Result<usize, RegExpError> {
        self.with_budget(|re, budget| {
            for (i, unit) in units.iter().enumerate() {
                if re.exec(std::slice::from_ref(unit), budget)?.is_none() {
                    return Ok(i);
                }
            }
            Ok(units.len())
        })
    }

    fn exec(
        &mut self,
        input: &[u16],
        budget: &mut Budget,
    ) -> Result<Option<Vec<Option<Span>>>, RegExpError> {
        self.exec_subject(input, &ReferenceSubject::new(input), budget)
    }

    fn exec_subject(
        &mut self,
        input: &[u16],
        subject: &ReferenceSubject<'_>,
        budget: &mut Budget,
    ) -> Result<Option<Vec<Option<Span>>>, RegExpError> {
        let stateful = self.global || self.sticky;
        let requested = if stateful {
            self.last_index.max(0) as usize
        } else {
            0
        };
        let mut matched = if requested > input.len() {
            None
        } else {
            self.engine.search(input, subject, requested, budget)?
        };
        if let Some(template) = &self.interior
            && requested <= input.len()
        {
            let from = requested.saturating_sub(1);
            let end = matched
                .as_ref()
                .map_or(input.len(), |m| m[0].unwrap().start())
                .min(if self.sticky {
                    requested.saturating_add(1)
                } else {
                    input.len()
                });
            if let Some(units) = input.get(from..end) {
                let windows = units.windows(2);
                let count = windows.len();
                let work = budget.remaining();
                let first = windows
                    .take(work)
                    .position(|w| matches!(w, [0xd800..=0xdbff, 0xdc00..=0xdfff]));
                let used = first.map_or(count, |i| i + 1);
                *budget = Budget::new(work.checked_sub(used).ok_or(RegExpError::ResourceLimit)?);
                if let Some(i) = first {
                    let pos = from + i + 1;
                    matched = Some(
                        template
                            .iter()
                            .map(|s| s.and_then(|_| Span::new(pos, pos)))
                            .collect(),
                    );
                }
            }
        }
        if stateful {
            self.last_index = matched.as_ref().map_or(0, |m| m[0].unwrap().end() as isize);
        }
        Ok(matched)
    }

    pub(super) fn match_string<'a>(
        &mut self,
        input: &'a [u16],
        line: &[u16],
        wide: Option<bool>,
    ) -> Result<Option<RegExpMatch<'a>>, RegExpError> {
        let subject = if input.len() == line.len() || input.len() >= 13 {
            wide.map_or_else(
                || ReferenceSubject::new(line),
                |w| ReferenceSubject::with_width(line, w),
            )
        } else {
            ReferenceSubject::new(input)
        };
        self.with_budget(|re, budget| re.collect_matches(input, &subject, budget))
    }

    fn collect_matches<'a>(
        &mut self,
        input: &'a [u16],
        subject: &ReferenceSubject<'_>,
        budget: &mut Budget,
    ) -> Result<Option<RegExpMatch<'a>>, RegExpError> {
        if !self.global {
            return Ok(self.exec_subject(input, subject, budget)?.map(|matched| {
                RegExpMatch::Single(RegExpCaptures {
                    input,
                    matched,
                    names: Arc::clone(&self.names),
                    has_indices: self.has_indices,
                })
            }));
        }
        self.last_index = 0;
        let mut matches = Vec::new();
        while let Some(matched) = self.exec_subject(input, subject, budget)? {
            if matches.len() == 1 << 20 {
                return Err(RegExpError::ResourceLimit);
            }
            let range = range(matched[0].unwrap());
            matches.push(&input[range.clone()]);
            if range.is_empty() {
                let width = if self.unicode
                    && matches!(input[range.end..], [0xd800..=0xdbff, 0xdc00..=0xdfff, ..])
                {
                    2
                } else {
                    1
                };
                self.last_index += width;
            }
        }
        Ok((!matches.is_empty()).then_some(RegExpMatch::Global(matches)))
    }
}

fn range(span: Span) -> Range<usize> {
    span.start()..span.end()
}

/// The two result shapes of JavaScript's `String.match`.
#[derive(Debug)]
pub enum RegExpMatch<'line> {
    Single(RegExpCaptures<'line>),
    Global(Vec<&'line [u16]>),
}

impl<'line> RegExpMatch<'line> {
    pub(super) fn first(&self) -> &'line [u16] {
        match self {
            Self::Single(captures) => captures.get(0).unwrap(),
            Self::Global(matches) => matches[0],
        }
    }
}

#[derive(Debug)]
pub struct RegExpCaptures<'line> {
    input: &'line [u16],
    matched: Vec<Option<Span>>,
    names: Arc<[NamedCapture]>,
    has_indices: bool,
}

impl<'line> RegExpCaptures<'line> {
    pub fn index(&self) -> usize {
        self.matched[0].unwrap().start()
    }
    pub fn input(&self) -> &'line [u16] {
        self.input
    }
    pub fn get(&self, index: usize) -> Option<&'line [u16]> {
        self.matched.get(index)?.map(|s| &self.input[range(s)])
    }
    pub fn captures(&self) -> impl ExactSizeIterator<Item = Option<&'line [u16]>> + '_ {
        self.matched
            .iter()
            .map(|s| s.map(|s| &self.input[range(s)]))
    }
    pub fn named_captures(
        &self,
    ) -> impl ExactSizeIterator<Item = (&str, Option<&'line [u16]>)> + '_ {
        self.named_ranges()
            .map(|(name, r)| (name, r.map(|r| &self.input[r])))
    }
    pub fn indices(&self) -> Option<impl ExactSizeIterator<Item = Option<Range<usize>>> + '_> {
        self.has_indices
            .then(|| self.matched.iter().map(|s| s.map(range)))
    }
    pub fn named_indices(
        &self,
    ) -> Option<impl ExactSizeIterator<Item = (&str, Option<Range<usize>>)> + '_> {
        (self.has_indices && !self.names.is_empty()).then(|| self.named_ranges())
    }
    fn named_ranges(&self) -> impl ExactSizeIterator<Item = (&str, Option<Range<usize>>)> + '_ {
        self.names.iter().map(|c| {
            (
                c.name.as_str(),
                c.numbers.iter().find_map(|&i| self.matched[i].map(range)),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interior_captures_and_state_precede_the_streams_prefix_filter() {
        let input: Vec<_> = "x🦀a".encode_utf16().collect();
        for flags in ["dyu", "dyv"] {
            let mut re = RegExp::new(r"(?<=(?<left>\B))(?<right>.)?(?=(?<end>\B))", flags).unwrap();
            re.last_index = 2;
            let Some(RegExpMatch::Single(m)) = re.match_string(&input, &input, None).unwrap()
            else {
                panic!("{flags}")
            };
            assert!(
                m.indices()
                    .unwrap()
                    .eq([Some(2..2), Some(2..2), None, Some(2..2)])
            );
            assert!(m.named_indices().unwrap().eq([
                ("left", Some(2..2)),
                ("right", None),
                ("end", Some(2..2))
            ]));
            assert_eq!(re.last_index, 2);
        }
    }
}
