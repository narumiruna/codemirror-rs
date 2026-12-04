//! Element contexts and tag delimiters from @lezer/html 1.3.13.

use std::sync::Arc;

use super::{
    super::lezer::{ContextTracker, ExternalToken, ParseError, StackView, TokenInput},
    lexer,
};

pub(super) type Token = Result<Option<ExternalToken>, ParseError>;

#[derive(Clone, Default)]
struct Elements(Option<Arc<Frame>>);

struct Frame {
    name: Name,
    foreign: bool,
    parent: Option<Arc<Frame>>,
}

impl Drop for Frame {
    fn drop(&mut self) {
        // A rejected parse can drop a deep context in one operation.
        let mut parent = self.parent.take();
        while let Some(frame) = parent {
            let Some(mut frame) = Arc::into_inner(frame) else {
                break;
            };
            parent = frame.parent.take();
        }
    }
}

impl PartialEq for Elements {
    fn eq(&self, other: &Self) -> bool {
        let (mut left, mut right) = (self.0.as_ref(), other.0.as_ref());
        while let (Some(a), Some(b)) = (left, right) {
            if Arc::ptr_eq(a, b) {
                return true;
            }
            if a.name != b.name {
                return false;
            }
            left = a.parent.as_ref();
            right = b.parent.as_ref();
        }
        left.is_none() && right.is_none()
    }
}

impl Eq for Elements {}

impl Elements {
    fn push(&self, name: Name) -> Self {
        let foreign = lexer::is_foreign(name.rule_key())
            || self.0.as_ref().is_some_and(|frame| frame.foreign);
        Self(Some(Arc::new(Frame {
            name,
            foreign,
            parent: self.0.clone(),
        })))
    }
}

pub(super) fn install(
    parser: super::super::lezer::Parser,
    raw_units: bool,
) -> super::super::lezer::Parser {
    // Shift and reduce create immutable frames from metered input and prior context.
    let tracker = ContextTracker::new(Elements::default())
        .with_shift(|context, term, _, input| {
            if (6..=10).contains(&term) {
                let (name, _) = tag_name(input, 1)?;
                Ok(Some(context.push(name)))
            } else {
                Ok(None)
            }
        })
        .with_reduce_term(|context, term| {
            (term == 21)
                .then(|| Elements(context.0.as_ref().and_then(|frame| frame.parent.clone())))
        });
    parser.with_deterministic_context_tracker(if raw_units {
        // Upstream caches endTag across recovery branches even when only
        // one branch is inside SVG or MathML. tagStart still rescans.
        tracker.with_non_strict_token_cache()
    } else {
        tracker
    })
}

#[derive(PartialEq, Eq)]
enum Name {
    Text(String),
    Unpaired(Vec<u16>),
}

impl Name {
    fn from_units(units: &[u16]) -> Self {
        if let Ok(text) = String::from_utf16(units) {
            return Self::Text(text.to_lowercase());
        }
        // An unpaired surrogate is neither cased nor case-ignorable. It
        // separates the runs for contextual lowercasing (such as final sigma).
        let mut lowered = Vec::with_capacity(units.len());
        let mut run = String::new();
        for scalar in char::decode_utf16(units.iter().copied()) {
            match scalar {
                Ok(ch) => run.push(ch),
                Err(unpaired) => {
                    lowered.extend(run.to_lowercase().encode_utf16());
                    run.clear();
                    lowered.push(unpaired.unpaired_surrogate());
                }
            }
        }
        lowered.extend(run.to_lowercase().encode_utf16());
        Self::Unpaired(lowered)
    }

    fn rule_key(&self) -> &str {
        // No built-in or inherited tag key contains an unpaired surrogate.
        // Use full Name equality for tag matching, not this lookup key.
        match self {
            Self::Text(text) => text,
            Self::Unpaired(_) => "",
        }
    }

    fn is_empty(&self) -> bool {
        matches!(self, Self::Text(text) if text.is_empty())
    }
}

fn tag_name(input: &TokenInput<'_>, mut offset: isize) -> Result<(Name, Option<u16>), ParseError> {
    let mut units = Vec::new();
    let mut next = input.peek(offset)?;
    while let Some(ch @ (45 | 46 | 58 | 65..=90 | 95 | 97..=122 | 161..=u16::MAX)) = next {
        units.push(ch);
        offset += 1;
        next = input.peek(offset)?;
    }
    Ok((Name::from_units(&units), next))
}

pub(super) fn start(
    input: &mut TokenInput<'_>,
    stack: &StackView<'_>,
    match_closing: bool,
    raw_units: bool,
) -> Token {
    let current = stack
        .context::<Elements>()
        .and_then(|elements| elements.0.as_deref());
    let Some(unit) = input.peek(0)? else {
        return Ok(current.is_some().then(|| input.token(58)));
    };
    if unit != 60 {
        return Ok(None);
    }
    let offset = input.position();
    let closed = input.advance(1)? == Some(47);
    if closed {
        input.advance(1)?;
    }
    let (name, next) = tag_name(input, 0)?;
    let missing = || {
        Ok(Some(ExternalToken {
            term: 58,
            end: offset,
        }))
    };
    let term = if name.is_empty() {
        if matches!(next, Some(33 | 63)) {
            return Ok(None);
        }
        if closed { 15 } else { 14 }
    } else if closed {
        if current.is_some_and(|frame| frame.name == name) {
            11
        } else if current.is_some_and(|frame| {
            let parent = frame.name.rule_key();
            lexer::implicitly_closed(parent) || raw_units && inherited_key(parent)
        }) {
            return missing();
        } else if !match_closing {
            12
        } else {
            for frame in std::iter::successors(current, |frame| frame.parent.as_deref()) {
                if raw_units {
                    // Charge each ancestor visit. This unit was already read by tag_name.
                    input.peek(0)?;
                }
                if frame.name == name {
                    // The current element has not closed, but this tag closes an ancestor.
                    return Ok(None);
                }
            }
            13
        }
    } else {
        match name.rule_key() {
            "script" => 7,
            "style" => 8,
            "textarea" => 9,
            name if lexer::is_void(name) => 10,
            name if current
                .is_some_and(|frame| closes_on_open(frame.name.rule_key(), name, raw_units)) =>
            {
                return missing();
            }
            _ => 6,
        }
    };
    Ok(Some(input.token(term)))
}

// The pinned JS tables are ordinary objects. Keep inherited lookups on the
// raw path only, so the existing byte parser retains its explicit tag rules.
fn inherited_key(name: &str) -> bool {
    matches!(name, "constructor" | "__proto__")
}

fn closes_on_open(parent: &str, next: &str, raw_units: bool) -> bool {
    if !raw_units {
        return lexer::close_on_open(parent, next);
    }
    if let Some(closes) = lexer::optional_end_on_open(parent, next) {
        return closes || inherited_key(next);
    }
    (parent == "__proto__" && next == "constructor")
        || (parent == "constructor"
            && (inherited_key(next)
                || matches!(
                    next,
                    "length"
                        | "name"
                        | "prototype"
                        | "assign"
                        | "is"
                        | "seal"
                        | "create"
                        | "freeze"
                        | "keys"
                        | "entries"
                        | "values"
                        | "apply"
                        | "bind"
                        | "call"
                )))
}

pub(super) fn end(input: &mut TokenInput<'_>, stack: &StackView<'_>, self_closing: bool) -> Token {
    let (term, len) = match input.peek(0)? {
        Some(62) => (4, 1),
        Some(47) if input.peek(1)? == Some(62) => {
            let foreign = stack
                .context::<Elements>()
                .and_then(|elements| elements.0.as_deref())
                .is_some_and(|frame| frame.foreign);
            (if self_closing || foreign { 5 } else { 4 }, 2)
        }
        _ => return Ok(None),
    };
    let token = input.token_at_offset(term, len)?;
    // Keep the direct parser's lookahead without peeking past a ranged end.
    if !input.is_ranged() {
        input.advance(len as usize)?;
    }
    Ok(Some(token))
}
