use std::{collections::VecDeque, iter::Peekable};

use codemirror_state::utf16::Units;
use unicode_normalization::UnicodeNormalization;

use super::{SearchMatch, advance};

pub(super) fn normalize_query(query: &[u16], ignore_case: bool) -> Vec<u16> {
    let mut span = String::new();
    let mut nfkd = String::new();
    let mut result = Vec::with_capacity(query.len());
    for ch in char::decode_utf16(query.iter().copied()) {
        match ch {
            Ok(ch) => span.push(ch),
            Err(lone) => {
                // A lone surrogate blocks both mark reordering and contextual
                // casing. Keep it verbatim between well-formed spans.
                append_normalized(&span, ignore_case, &mut nfkd, &mut result);
                span.clear();
                result.push(lone.unpaired_surrogate());
            }
        }
    }
    append_normalized(&span, ignore_case, &mut nfkd, &mut result);
    result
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

pub(super) struct NormalizedScan {
    ignore_case: bool,
    nfkd: String,
    mapped: Vec<u16>,
    starts: VecDeque<(usize, bool)>,
}

impl NormalizedScan {
    pub(super) fn new(ignore_case: bool) -> Self {
        Self {
            ignore_case,
            nfkd: String::new(),
            mapped: Vec::new(),
            starts: VecDeque::new(),
        }
    }

    pub(super) fn next_match(
        &mut self,
        units: &mut Peekable<Units>,
        pos: &mut usize,
        query: &[u16],
        fallback: &[usize],
    ) -> Option<SearchMatch> {
        let mut matched = 0;
        self.starts.clear();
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

            let mut precise_start = true;
            for (index, &unit) in self.mapped.iter().enumerate() {
                // A full match starts at the oldest of the last query.len()
                // units, even when the matcher falls back to a shorter prefix.
                if self.starts.len() == query.len() {
                    self.starts.pop_front();
                }
                self.starts.push_back((start, precise_start));
                matched = advance(query, fallback, matched, unit);
                if matched == query.len() {
                    let &(from, precise) = self.starts.front().expect("matched query origin");
                    // A hit consumes the entire source code point, even if
                    // it ends early in the normalized units.
                    return Some(SearchMatch {
                        range: from..*pos,
                        precise: precise && index + 1 == self.mapped.len(),
                    });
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
        None
    }

    fn map_source(&mut self, units: &[u16]) {
        self.mapped.clear();
        match char::decode_utf16(units.iter().copied())
            .next()
            .expect("source code point")
        {
            Ok(ch) if ch.is_ascii() => {
                let ch = if self.ignore_case {
                    ch.to_ascii_lowercase()
                } else {
                    ch
                };
                self.mapped.push(ch as u16);
            }
            Ok(ch) => append_normalized(
                ch.encode_utf8(&mut [0; 4]),
                self.ignore_case,
                &mut self.nfkd,
                &mut self.mapped,
            ),
            Err(lone) => self.mapped.push(lone.unpaired_surrogate()),
        }
    }
}
