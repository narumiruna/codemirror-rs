//! Bracket queries in the original Number coordinate space. A negative scan
//! origin and an empty start slice are observable; neither is an index zero.
use super::{BracketConfig, BracketMatch, DEFAULT_DISTANCE, SYNTAX};
use codemirror_state::{
    Assoc, EditError,
    utf16::numeric::{EditorState, StateSnapshot},
};
use std::ops::Range;
#[derive(Clone, Debug)]
pub struct NumberBracketMatch {
    pub start: Range<f64>,
    pub end: Option<Range<f64>>,
    pub matched: bool,
}
impl From<BracketMatch> for NumberBracketMatch {
    fn from(b: BracketMatch) -> Self {
        let r = |r: Range<usize>| r.start as f64..r.end as f64;
        Self {
            start: r(b.start),
            end: b.end.map(r),
            matched: b.matched,
        }
    }
}
pub trait NumberBracketSyntax: Send + Sync {
    fn match_number(
        &self,
        s: &StateSnapshot,
        pos: f64,
        dir: Assoc,
    ) -> Result<Option<NumberBracketMatch>, EditError>;
}
pub fn match_number_brackets(
    s: &EditorState,
    pos: f64,
    dir: Assoc,
) -> Result<Option<NumberBracketMatch>, EditError> {
    for provider in s.facet(&SYNTAX)?.iter() {
        let get = provider
            .number
            .as_ref()
            .ok_or(EditError::InvalidSelection)?;
        if let Some(syntax) = get(s) {
            return syntax.match_number(s.snapshot(), pos, dir);
        }
    }
    Ok(match_number_brackets_with(s.snapshot(), pos, dir, |_| true))
}
pub fn match_number_brackets_with(
    s: &StateSnapshot,
    pos: f64,
    dir: Assoc,
    mut accept: impl FnMut(f64) -> bool,
) -> Option<NumberBracketMatch> {
    let end = s.text().length();
    let forward = dir == Assoc::After;
    if forward && pos == end || !forward && pos == 0. {
        return None;
    }
    let start = if forward { pos } else { pos - 1. };
    let token = s.slice_doc(start, Some(start + 1.));
    let pairs = BracketConfig::default().brackets;
    let index = if token.is_empty() {
        0
    } else {
        pairs.windows(token.len()).position(|w| w == token)?
    };
    if index.is_multiple_of(2) != forward {
        return None;
    }
    let mut cursor = s
        .text()
        .iter_range(pos, Some(if forward { end } else { 0. }));
    let mut distance = 0.;
    let mut depth = 0i64;
    loop {
        let chunk = cursor.advance(0.);
        if chunk.done {
            return Some(NumberBracketMatch {
                start: start..start + 1.,
                end: None,
                matched: false,
            });
        }
        if distance > DEFAULT_DISTANCE as f64 {
            return None;
        }
        let len = chunk.value.len();
        if !forward {
            distance += len as f64;
        }
        let base = if forward {
            pos + distance
        } else {
            pos - distance
        };
        for i in 0..len {
            let at = if forward { i } else { len - i - 1 };
            let Some(found) = pairs.iter().position(|&c| c == chunk.value[at]) else {
                continue;
            };
            let at = base + at as f64;
            if !accept(at) {
                continue;
            }
            if found.is_multiple_of(2) == forward {
                depth += 1;
            } else if depth == 1 {
                return Some(NumberBracketMatch {
                    start: start..start + 1.,
                    end: Some(at..at + 1.),
                    matched: found / 2 == index / 2,
                });
            } else {
                depth -= 1;
            }
        }
        if forward {
            distance += len as f64;
        }
    }
}
