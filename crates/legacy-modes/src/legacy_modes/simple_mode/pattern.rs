use std::{borrow::Cow, cell::OnceCell, ops::Range};

use codemirror_stream_parser::utf16::{RegExp, RegExpCaptures, RegExpError};

pub(super) struct Pattern {
    regex: RegExp,
}

impl Pattern {
    pub(super) fn new(source: &str, ignore_case: bool, unicode: bool) -> Result<Self, RegExpError> {
        let mut flags = String::from("d");
        if ignore_case {
            flags.push('i');
        }
        if unicode {
            flags.push('u');
        }
        let regex = RegExp::new(&format!("^(?:{source})"), &flags)?;
        Ok(Self { regex })
    }

    pub(super) fn find<'a>(
        &self,
        units: &'a [u16],
    ) -> Result<Option<RegExpCaptures<'a>>, RegExpError> {
        Ok(self
            .regex
            .clone()
            .try_exec(units)?
            .filter(|m| m.index() == 0))
    }
}

use super::Input;

impl Input<'_> {
    pub(super) fn units(&self, range: Range<usize>) -> Cow<'_, [u16]> {
        match self {
            Self::Ascii(s) => Cow::Owned(s[range].encode_utf16().collect()),
            Self::Units(s) => Cow::Borrowed(&s[range]),
        }
    }

    fn string(&self, range: Range<usize>) -> Option<Cow<'_, str>> {
        match self {
            Self::Ascii(s) => Some(Cow::Borrowed(&s[range])),
            Self::Units(s) => String::from_utf16(&s[range]).ok().map(Cow::Owned),
        }
    }
}

// The callback borrows the scalar views for the duration of one invocation.
// A valid capture still has a scalar view if the rest of the suffix does not.
pub(super) struct Found<'a> {
    input: Input<'a>,
    matched: &'a RegExpCaptures<'a>,
    suffix: OnceCell<Option<String>>,
    strings: Vec<Option<Cow<'a, str>>>,
}

impl<'a> Found<'a> {
    pub(super) fn new(input: &'a Input<'a>, matched: &'a RegExpCaptures<'a>) -> Self {
        Self {
            input: *input,
            matched,
            suffix: OnceCell::new(),
            strings: matched
                .indices()
                .unwrap()
                .map(|range| range.and_then(|r| input.string(r)))
                .collect(),
        }
    }
    pub(super) fn as_match(&self) -> SimpleMatch<'_> {
        SimpleMatch(self)
    }
}

/// Captures passed to a stock simpleMode token callback. Group zero is the match.
#[derive(Clone, Copy)]
pub struct SimpleMatch<'a>(&'a Found<'a>);

impl<'a> SimpleMatch<'a> {
    /// Scalar suffix. Use `input_utf16` or `try_input` for rules that can start
    /// between surrogates. Panics if the suffix is not a Unicode string.
    pub fn input(&self) -> &'a str {
        self.try_input()
            .expect("non-scalar match input; use input_utf16")
    }

    pub fn try_input(&self) -> Option<&'a str> {
        match self.0.input {
            Input::Ascii(s) => Some(s),
            Input::Units(s) => self
                .0
                .suffix
                .get_or_init(|| String::from_utf16(s).ok())
                .as_deref(),
        }
    }

    pub fn input_utf16(&self) -> Cow<'a, [u16]> {
        self.0.input.units(0..self.0.input.len())
    }

    pub fn get(&self, index: usize) -> Option<&'a str> {
        self.0.strings.get(index)?.as_deref()
    }

    pub fn get_utf16(&self, index: usize) -> Option<Cow<'a, [u16]>> {
        self.0.matched.get(index).map(Cow::Borrowed)
    }

    pub fn named_utf16(&self, name: &str) -> Option<Cow<'a, [u16]>> {
        self.0
            .matched
            .named_captures()
            .find(|(n, _)| *n == name)?
            .1
            .map(Cow::Borrowed)
    }

    pub fn named(&self, name: &str) -> Option<&'a str> {
        let range = self
            .0
            .matched
            .named_indices()?
            .find(|(n, _)| *n == name)?
            .1?;
        self.get(
            self.0
                .matched
                .indices()
                .unwrap()
                .position(|r| r.as_ref() == Some(&range))?,
        )
    }

    pub fn captures(&self) -> impl ExactSizeIterator<Item = Option<&'a str>> + '_ {
        self.0.strings.iter().map(Option::as_deref)
    }
}
