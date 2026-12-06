use std::{borrow::Cow, fmt, ops::Range, sync::Arc};

use regress::{Flags, Match, Regex};

use self::captures::NamedCapture;

mod boundary;
mod captures;
mod compat;

/// A stateful ECMAScript-style regular expression for use with a UTF-16 stream.
///
/// `g` and `y` use [`Self::last_index`]. Unicode modes (`u` and `v`) match code
/// points, including lone surrogates; other modes match individual code units.
/// All indices and ranges are measured in code units.
///
/// Matching and most syntax rules come from `regress`. The wrapper
/// adapts surrogate escapes, Unicode ignore-case word escapes, and some
/// legacy (Annex B) escapes. In `v` classes, `\b` denotes backspace, including
/// at either end of a range. Outside classes it remains a word boundary.
/// Adjacent distinct reserved punctuators, such as `#$`, remain literal in
/// `v` classes and `\q` strings. Repeated reserved pairs are not literals.
/// The wrapper resolves named backreferences and permits
/// duplicate names only in disjoint alternatives. This is not a full JavaScript
/// engine. Backreferences honor the case flag at each reference site. Some
/// non-Unicode case-insensitive reference comparisons can still differ.
/// Negated Unicode sets reject expressions that may contain strings, including
/// through nested classes. In short patterns, valid negated intersections and
/// subtractions can use direct Unicode string property operands. A positive class consisting
/// only of `\q` retains empty alternatives and tries longer strings first.
/// Standalone singleton strings follow pinned V8 case folding. Small positive
/// case-sensitive expressions of literal sets and `\q` also use these rules.
/// Some mixed or nested case-folded sets can still differ, including sets
/// with both property and string operands. In `v` mode with ignore-case
/// active, bounded character-only property sets fold before applying set
/// operations. Bare and single-class `\P` atoms also fold before complement.
/// `\p{ASCII}` and `\P{ASCII}` keep their exact sets in these rewrites. The
/// bound is 4096 UTF-16 units in the normalized pattern.
/// Bounded lookbehind supports the keycap, tag-flag, regional-indicator
/// flag, and emoji modifier string properties as bare atoms and in selected
/// sets. Bare `Basic_Emoji` and `[\p{Basic_Emoji}]` also support lookbehind.
/// Selected case-sensitive sets with overlapping emoji suffixes preserve the
/// pin's first UTF-16 unit order. Other string sets can still differ.
/// In legacy patterns up to 256 UTF-16 units, standalone I, K, and S atoms
/// fold only to their other ASCII case. Dotless i, Kelvin sign, long s, and
/// Greek literals whose uppercase forms expand stay distinct from their
/// backend case peers. This includes literal escapes and scoped case flags.
/// With `i`, the same rule applies to a reference immediately after its
/// required capture of one such atom, for example `(s)\1` or
/// `(?<letter>s)\k<letter>`. The reference rule also covers a capture of `.`
/// or a character class in forward groups and lookahead, including a
/// quantified reference. It does not apply inside lookbehind. The 256-unit
/// limit applies after capture-name and decimal escape normalization. Other
/// backreferences keep backend folding.
/// Short legacy classes with ASCII literals, ASCII ranges, control escapes
/// (`\c`), ASCII decimal escapes (such as `\153` and `\8`), and standard
/// class escapes (`\d`, `\s`, `\w`, and their negations) fold only within
/// ASCII. This includes identity escapes for ASCII letters and punctuation.
/// In these classes, an incomplete `\x` or `\u` keeps the letter as a literal.
/// A range with a class escape as an endpoint includes both endpoints and
/// a literal hyphen. Other legacy classes and Unicode set operations can
/// differ under ignore-case matching.
/// A Unicode `\B` can match inside a surrogate pair, including in composed
/// expressions that use assertions, non-surrogate BMP literals, and simple
/// positive classes. Patterns up to 256 UTF-16 units after normalization can
/// also use dot, which still matches whole code points. Unsupported constructs
/// still start at code point boundaries.
/// Use trusted mode patterns: the engine backtracks.
#[derive(Clone, Debug)]
pub struct RegExp {
    regex: Regex,
    names: Arc<[NamedCapture]>,
    global: bool,
    sticky: bool,
    unicode: bool,
    scan_units: bool,
    has_indices: bool,
    pub last_index: isize,
}

#[derive(Debug)]
pub enum RegExpError {
    /// A flag is unknown or repeated, or `u` and `v` were both set.
    InvalidFlags,
    /// The pattern has invalid syntax or is not supported by the backend.
    Pattern(regress::Error),
}

impl fmt::Display for RegExpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidFlags => f.write_str("invalid ECMAScript regular expression flags"),
            Self::Pattern(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for RegExpError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InvalidFlags => None,
            Self::Pattern(error) => Some(error),
        }
    }
}

impl RegExp {
    /// Compile a UTF-8 pattern. Pass flags separately, without slash delimiters.
    pub fn new(pattern: &str, flags: &str) -> Result<Self, RegExpError> {
        Self::new_utf16(&pattern.encode_utf16().collect::<Vec<_>>(), flags)
    }

    /// Compile a pattern that can contain lone UTF-16 surrogates.
    pub fn new_utf16(pattern: &[u16], flags: &str) -> Result<Self, RegExpError> {
        let mut seen = 0;
        for flag in flags.bytes() {
            let bit = b"dgimsuvy"
                .iter()
                .position(|&valid| valid == flag)
                .map(|index| 1 << index)
                .ok_or(RegExpError::InvalidFlags)?;
            if seen & bit != 0 {
                return Err(RegExpError::InvalidFlags);
            }
            seen |= bit;
        }
        let mut engine = Flags::from(flags);
        if engine.unicode_sets {
            if engine.unicode {
                return Err(RegExpError::InvalidFlags);
            }
            engine.unicode = true;
        }
        let pattern = if engine.unicode {
            compat::unicode_escapes(pattern).map_err(RegExpError::Pattern)?
        } else {
            Cow::Borrowed(pattern)
        };
        let captures::CapturePattern { source, names } =
            captures::resolve(&pattern, engine).map_err(RegExpError::Pattern)?;
        let sticky = flags.contains('y');
        let (regex, scan_units) = if engine.unicode {
            let (source, validated) = match compile_unicode(&source, engine) {
                Ok(regex) => (source, regex),
                Err(error) if engine.unicode_sets && error.text == "Invalid character escape" => {
                    let Cow::Owned(nested) = compat::wrap_negated_string_properties(&source) else {
                        return Err(RegExpError::Pattern(error));
                    };
                    let regex = compile_unicode(&nested, engine).map_err(RegExpError::Pattern)?;
                    (Cow::Owned(nested), regex)
                }
                Err(error) => return Err(RegExpError::Pattern(error)),
            };
            let compatible = compat::unicode_pattern(&source, engine.unicode_sets, engine.icase)
                .map_err(RegExpError::Pattern)?;
            let search = boundary::compile(&source, &compatible, engine, sticky);
            let scan_units = search.is_some();
            let regex = match (search, compatible) {
                (Some(boundary::UnitSearch::Recompiled(regex)), _) => regex,
                (_, Cow::Owned(source)) => {
                    compile_unicode(&source, engine).map_err(RegExpError::Pattern)?
                }
                _ => validated,
            };
            (regex, scan_units)
        } else {
            let source =
                compat::legacy_pattern(&source, engine.icase).map_err(RegExpError::Pattern)?;
            let regex = Regex::from_unicode(source.iter().copied().map(u32::from), engine)
                .map_err(RegExpError::Pattern)?;
            (regex, false)
        };
        Ok(Self {
            regex,
            names: names.into(),
            global: flags.contains('g'),
            sticky,
            unicode: engine.unicode,
            scan_units,
            has_indices: flags.contains('d'),
            last_index: 0,
        })
    }

    /// Run `RegExp.test` on the given input and update `last_index` if stateful.
    pub fn test(&mut self, input: &[u16]) -> bool {
        self.exec(input).is_some()
    }

    fn exec(&mut self, input: &[u16]) -> Option<Match> {
        let stateful = self.global || self.sticky;
        let requested = if stateful {
            self.last_index.max(0) as usize
        } else {
            0
        };
        let mut start = requested;
        if self.unicode
            && start > 0
            && start < input.len()
            && is_surrogate_pair(&input[start - 1..])
        {
            // The UTF-16 offset points inside a code point. Start on its lead unit.
            start -= 1;
        }
        let matched = if start > input.len() {
            None
        } else if self.sticky && self.scan_units {
            boundary::find_sticky(&self.regex, input, start, requested)
        } else {
            let matched = if self.unicode && !self.scan_units {
                self.regex.find_from_utf16(input, start).next()
            } else {
                self.regex.find_from_ucs2(input, start).next()
            };
            matched.filter(|matched| !self.sticky || matched.start() == start)
        };
        if stateful {
            self.last_index = matched.as_ref().map_or(0, |matched| matched.end() as isize);
        }
        matched
    }

    pub(super) fn match_string<'line>(
        &mut self,
        input: &'line [u16],
    ) -> Option<RegExpMatch<'line>> {
        if !self.global {
            return Some(RegExpMatch::Single(RegExpCaptures {
                input,
                matched: self.exec(input)?,
                names: Arc::clone(&self.names),
                has_indices: self.has_indices,
            }));
        }

        self.last_index = 0;
        let mut matches = Vec::new();
        while let Some(matched) = self.exec(input) {
            let range = matched.range();
            let text = &input[range.clone()];
            matches.push(text);
            if text.is_empty() {
                if range.end == input.len() {
                    self.last_index = 0;
                    break;
                }
                // Empty global matches step by one code point in Unicode modes.
                self.last_index += if self.unicode && is_surrogate_pair(&input[range.end..]) {
                    2
                } else {
                    1
                };
            }
        }
        (!matches.is_empty()).then_some(RegExpMatch::Global(matches))
    }
}

fn compile_unicode(pattern: &[u16], flags: Flags) -> Result<Regex, regress::Error> {
    // Rewrite only the backend input, not the source used for compatibility limits.
    let pattern = if flags.unicode_sets {
        compat::unicode_set_backend_pattern(pattern)?
    } else {
        Cow::Borrowed(pattern)
    };
    let codepoints = char::decode_utf16(pattern.iter().copied()).map(|result| match result {
        Ok(ch) => u32::from(ch),
        Err(error) => u32::from(error.unpaired_surrogate()),
    });
    Regex::from_unicode(codepoints, flags)
}

fn is_surrogate_pair(units: &[u16]) -> bool {
    matches!(units, [0xd800..=0xdbff, 0xdc00..=0xdfff, ..])
}

/// The two result shapes of JavaScript's `String.match`.
#[derive(Debug)]
pub enum RegExpMatch<'line> {
    Single(RegExpCaptures<'line>),
    /// With `g`, only the full text of each match is returned. There is no
    /// match index, input property, or capture data, even with the `d` flag.
    Global(Vec<&'line [u16]>),
}

impl<'line> RegExpMatch<'line> {
    pub(super) fn first(&self) -> &'line [u16] {
        match self {
            Self::Single(captures) => &captures.input[captures.matched.range()],
            Self::Global(matches) => matches[0],
        }
    }
}

/// A non-global match, including its input suffix and captures.
#[derive(Debug)]
pub struct RegExpCaptures<'line> {
    input: &'line [u16],
    matched: Match,
    names: Arc<[NamedCapture]>,
    has_indices: bool,
}

impl<'line> RegExpCaptures<'line> {
    /// The start of the match, relative to the input suffix.
    pub fn index(&self) -> usize {
        self.matched.start()
    }

    pub fn input(&self) -> &'line [u16] {
        self.input
    }

    /// Index zero is the full match. Unmatched groups have no value.
    pub fn get(&self, index: usize) -> Option<&'line [u16]> {
        self.matched.group(index).map(|range| &self.input[range])
    }

    /// Iterate over the full match (index zero) and all numbered captures.
    pub fn captures(&self) -> impl ExactSizeIterator<Item = Option<&'line [u16]>> + '_ {
        self.matched
            .groups()
            .map(|range| range.map(|range| &self.input[range]))
    }

    /// Iterate over named captures, including unmatched ones.
    pub fn named_captures(
        &self,
    ) -> impl ExactSizeIterator<Item = (&str, Option<&'line [u16]>)> + '_ {
        self.named_ranges()
            .map(|(name, range)| (name, range.map(|range| &self.input[range])))
    }

    /// With `d`, return a range for the match and each participating capture.
    pub fn indices(&self) -> Option<impl ExactSizeIterator<Item = Option<Range<usize>>> + '_> {
        self.has_indices.then(|| self.matched.groups())
    }

    /// With `d`, return the named capture ranges relative to the input suffix.
    pub fn named_indices(
        &self,
    ) -> Option<impl ExactSizeIterator<Item = (&str, Option<Range<usize>>)> + '_> {
        (self.has_indices && !self.names.is_empty()).then(|| self.named_ranges())
    }

    fn named_ranges(&self) -> impl ExactSizeIterator<Item = (&str, Option<Range<usize>>)> + '_ {
        self.names.iter().map(|capture| {
            let range = capture
                .numbers
                .iter()
                .find_map(|&number| self.matched.group(number));
            (capture.name.as_str(), range)
        })
    }
}
