use std::{collections::VecDeque, iter::Peekable};

use codemirror_state::utf16::Units;
use unicode_normalization::UnicodeNormalization;

use super::{SearchMatch, advance};

pub(super) type Normalizer<'a> = dyn FnMut(&[u16]) -> Vec<u16> + Send + Sync + 'a;

pub(super) fn normalize_query(query: &[u16], ignore_case: bool) -> Vec<u16> {
    let mut nfkd = String::new();
    let mut result = Vec::with_capacity(query.len());
    map_spans(query, &mut String::new(), &mut result, |span, result| {
        append_normalized(span, ignore_case, &mut nfkd, result);
    });
    result
}

fn map_spans(
    units: &[u16],
    span: &mut String,
    result: &mut Vec<u16>,
    mut map: impl FnMut(&str, &mut Vec<u16>),
) {
    span.clear();
    for ch in char::decode_utf16(units.iter().copied()) {
        match ch {
            Ok(ch) => span.push(ch),
            Err(lone) => {
                // A lone surrogate blocks both mark reordering and contextual
                // casing. Keep it verbatim between well-formed spans.
                map(span, result);
                span.clear();
                result.push(lone.unpaired_surrogate());
            }
        }
    }
    map(span, result);
}

fn append_normalized(source: &str, ignore_case: bool, nfkd: &mut String, result: &mut Vec<u16>) {
    nfkd.clear();
    nfkd.extend(source.nfkd());
    if ignore_case {
        // Lowercase the entire decomposition, not each of its characters.
        result.extend(nfkd.to_lowercase().encode_utf16());
    } else {
        result.extend(nfkd.encode_utf16());
    }
}

fn apply_transform(
    normalize: &mut Normalizer<'_>,
    ignore_case: bool,
    scratch: &mut String,
    units: &mut Vec<u16>,
) {
    let mapped = normalize(units);
    if ignore_case {
        units.clear();
        map_spans(&mapped, scratch, units, |span, result| {
            result.extend(span.to_lowercase().encode_utf16());
        });
    } else {
        *units = mapped;
    }
}

pub(super) enum ScanMode {
    First,
    FirstOverlapping,
    LastOverlapping,
}

pub(super) struct NormalizedScan<'a> {
    raw: bool,
    matched: usize,
    ignore_case: bool,
    normalize: Option<Box<Normalizer<'a>>>,
    nfkd: String,
    mapped: Vec<u16>,
    starts: VecDeque<(usize, bool)>,
}

impl<'a> NormalizedScan<'a> {
    pub(super) fn new(ignore_case: bool) -> Self {
        Self {
            raw: false,
            matched: 0,
            ignore_case,
            normalize: None,
            nfkd: String::new(),
            mapped: Vec::new(),
            starts: VecDeque::new(),
        }
    }

    pub(super) fn raw() -> Self {
        Self {
            raw: true,
            ..Self::new(false)
        }
    }

    pub(super) fn with_normalizer(ignore_case: bool, normalize: Box<Normalizer<'a>>) -> Self {
        Self {
            normalize: Some(normalize),
            ..Self::new(ignore_case)
        }
    }

    pub(super) fn map_query(&mut self, query: &[u16]) -> Vec<u16> {
        let mut query = normalize_query(query, self.ignore_case && self.normalize.is_none());
        if let Some(normalize) = &mut self.normalize {
            apply_transform(normalize, self.ignore_case, &mut self.nfkd, &mut query);
        }
        query
    }

    pub(super) fn scan(
        &mut self,
        units: &mut Peekable<Units>,
        pos: &mut usize,
        query: &[u16],
        fallback: &[usize],
        mode: ScanMode,
        mut accept: impl FnMut(&SearchMatch) -> bool,
    ) -> Option<SearchMatch> {
        if query.is_empty() && self.normalize.is_none() {
            return None;
        }
        if !matches!(mode, ScanMode::FirstOverlapping) {
            self.matched = 0;
            self.starts.clear();
        }
        let mut last = None;
        while let Some(first) = units.next() {
            let mut pair = [first, 0];
            let mut size = 1;
            if matches!(first, 0xd800..=0xdbff)
                && let Some(low) = units.next_if(|&next| matches!(next, 0xdc00..=0xdfff))
            {
                pair[1] = low;
                size = 2;
            }
            let original = &pair[..size];
            let mut start = *pos;
            *pos += size;
            self.map_source(original);
            // A custom callback still sees the source when the mapped query
            // is empty, but an empty query never produces a candidate.
            if query.is_empty() {
                continue;
            }

            let mut precise_start = true;
            for (index, &unit) in self.mapped.iter().enumerate() {
                // A full match starts at the oldest of the last query.len()
                // units, even when the matcher falls back to a shorter prefix.
                if self.starts.len() == query.len() {
                    self.starts.pop_front();
                }
                self.starts.push_back((start, precise_start));
                self.matched = advance(query, fallback, self.matched, unit);
                if self.matched == query.len() {
                    let &(from, precise) = self.starts.front().expect("matched query origin");
                    // A hit consumes the entire source code point, even if
                    // it ends early in the normalized units.
                    let hit = SearchMatch {
                        range: from..*pos,
                        precise: precise && index + 1 == self.mapped.len(),
                    };
                    self.matched = fallback[self.matched - 1];
                    if accept(&hit) {
                        if !matches!(mode, ScanMode::LastOverlapping) {
                            return Some(hit);
                        }
                        // nextOverlapping resumes at the next source code point,
                        // keeping the partial matches of the units it did scan.
                        last = Some(hit);
                        break;
                    }
                    // A rejected candidate keeps searching inside the same
                    // normalized code point, with any overlapping prefix.
                }
                // Only an unchanged prefix advances the original unit start.
                // This also allows a precise start at the low half of a pair.
                if precise_start && original.get(index) == Some(&unit) {
                    start += 1;
                } else {
                    precise_start = false;
                }
            }
        }
        last
    }

    fn map_source(&mut self, units: &[u16]) {
        self.mapped.clear();
        if self.raw {
            self.mapped.extend_from_slice(units);
            return;
        }
        let lower_now = self.ignore_case && self.normalize.is_none();
        match char::decode_utf16(units.iter().copied())
            .next()
            .expect("source code point")
        {
            Ok(ch) if ch.is_ascii() => {
                let ch = if lower_now {
                    ch.to_ascii_lowercase()
                } else {
                    ch
                };
                self.mapped.push(ch as u16);
            }
            Ok(ch) => append_normalized(
                ch.encode_utf8(&mut [0; 4]),
                lower_now,
                &mut self.nfkd,
                &mut self.mapped,
            ),
            Err(lone) => self.mapped.push(lone.unpaired_surrogate()),
        }
        if let Some(normalize) = &mut self.normalize {
            apply_transform(
                normalize,
                self.ignore_case,
                &mut self.nfkd,
                &mut self.mapped,
            );
        }
    }
}
