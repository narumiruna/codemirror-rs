use std::{fmt::Write, sync::Arc};

mod validation;
mod wrappers;

use codemirror_stream_parser::utf16::{RegExp, RegExpError as VmError};
use regress::{Match, Regex};

use crate::{
    SearchError,
    search::regexp::{MAX_PATTERN_BYTES, compile_utf16},
};

use super::{
    RegExpError, RegExpExec, UnitMatch,
    thompson::{CopyProgram, Program, Window},
};

pub(in crate::search) fn uses_multiline_window(raw: &[u16]) -> bool {
    // Test the raw source, not the atoms. For example, `\n` switches windows
    // but `\x0A` does not, even though both match LF.
    raw.iter().any(|&unit| matches!(unit, 10 | 13))
        || raw.windows(2).any(|pair| {
            matches!(
                (u8::try_from(pair[0]), u8::try_from(pair[1])),
                (Ok(b'\\'), Ok(b's' | b'W' | b'D' | b'n' | b'r')) | (Ok(b'['), Ok(b'^'))
            )
        })
}

#[derive(Clone)]
pub(in crate::search) enum UnitRegex {
    /// Syntax is known to be valid, but no executable program fits the budget.
    ResourceLimited,
    Bounded {
        regex: Regex,
        pair_interior: Option<Match>,
        names: Arc<std::collections::HashMap<String, Vec<usize>>>,
    },
    Unbounded(Arc<Program>),
    Vm {
        regex: RegExp,
        may_fold: bool,
        ascii_rejection: Option<Arc<Program>>,
        copies: Option<Arc<CopyProgram>>,
    },
}

impl UnitRegex {
    pub(in crate::search) fn exec_data<'a>(
        &'a self,
        input: &'a [u16],
        hit: &UnitMatch,
    ) -> RegExpExec<'a> {
        let captures: Vec<_> = std::iter::once(Some(&input[hit.range.clone()]))
            .chain(
                hit.captures
                    .iter()
                    .map(|r| r.as_ref().map(|r| &input[r.clone()])),
            )
            .collect();
        let mut groups = Vec::new();
        let mut add = |(name, slots): (&'a str, &[usize])| {
            groups.push((slots[0], name, slots.iter().find_map(|&i| captures[i])));
        };
        match self {
            Self::Vm { regex, .. } => regex.named_slots().for_each(add),
            Self::Bounded { names, .. } => {
                names.iter().for_each(|(name, slots)| add((name, slots)))
            }
            Self::Unbounded(program) => program
                .names
                .iter()
                .for_each(|(name, slots)| add((name, slots))),
            Self::ResourceLimited => unreachable!("a limited program cannot match"),
        }
        groups.sort_unstable_by_key(|g| g.0);
        let groups = (!groups.is_empty())
            .then(|| super::RegExpGroups(groups.into_iter().map(|(_, k, v)| (k, v)).collect()));
        RegExpExec {
            index: hit.range.start,
            input,
            captures,
            groups,
        }
    }

    pub(in crate::search) fn needs_width(&self) -> bool {
        matches!(self, Self::Vm { may_fold: true, .. })
    }

    // Search 6.7.3 retries an empty match at the current multiline scan
    // position one *unit* later. Unicode exec rewinds a pair interior.
    pub(in crate::search) fn exec(
        &mut self,
        input: &[u16],
        offset: usize,
        window: &mut Window,
        wide: bool,
        multiline: bool,
    ) -> Result<Option<UnitMatch>, RegExpError> {
        let mut exec = |mut at: usize| {
            if at > input.len() {
                return Ok(None);
            }
            if at > 0
                && matches!(
                    input.get(at - 1..=at),
                    Some([0xd800..=0xdbff, 0xdc00..=0xdfff])
                )
            {
                at -= 1;
            }
            self.find_from(input, at, window, wide)
        };
        let hit = exec(offset)?;
        if multiline && hit.as_ref().is_some_and(|m| m.range == (offset..offset)) {
            exec(offset + 1)
        } else {
            Ok(hit)
        }
    }

    fn find_from(
        &mut self,
        input: &[u16],
        offset: usize,
        window: &mut Window,
        wide: bool,
    ) -> Result<Option<UnitMatch>, RegExpError> {
        let (regex, pair_interior) = match self {
            Self::ResourceLimited => return Err(RegExpError::ResourceLimit),
            Self::Bounded {
                regex,
                pair_interior,
                ..
            } => (regex, pair_interior),
            Self::Unbounded(program) => return Ok(program.find_in_window(input, offset, window)),
            Self::Vm {
                regex,
                may_fold,
                ascii_rejection,
                copies,
            } => {
                regex.last_index = offset as isize;
                let matched = if *may_fold {
                    regex.try_exec_with_width(input, wide)
                } else {
                    regex.try_exec(input)
                };
                if matches!(matched, Err(VmError::ResourceLimit))
                    && (ascii_rejection.is_some() || copies.is_some())
                {
                    // The regular superset can prove a miss, never a hit.
                    if let Some(proof) = ascii_rejection
                        && input.iter().all(|&u| u <= 127)
                        && proof.find_in_window(input, offset, window).is_none()
                    {
                        return Ok(None);
                    }
                    if let Some(exact) = copies {
                        let interior = regex
                            .pair_interior_groups()
                            .map(Iterator::collect::<Vec<_>>);
                        return exact.find_with_width(input, offset, wide, interior.as_deref());
                    }
                }
                return Ok(matched.map_err(vm_error)?.map(|matched| {
                    let mut spans = matched.indices().expect("compiled with d");
                    UnitMatch {
                        range: spans.next().flatten().expect("full match"),
                        captures: spans.collect(),
                    }
                }));
            }
        };
        let Some(mut hit) = regex.find_from_utf16(input, offset).next() else {
            return Ok(None);
        };
        if let Some(template) = pair_interior
            && hit
                .captures
                .pop()
                .expect("private pair lead slot")
                .is_some()
        {
            let middle = hit.start() + 1;
            hit.range = middle..middle;
            for (slot, empty) in hit.captures.iter_mut().zip(&template.captures) {
                *slot = empty.as_ref().map(|_| middle..middle);
            }
        }
        Ok(Some(UnitMatch {
            range: hit.range,
            captures: hit.captures,
        }))
    }
}

pub(in crate::search) fn compile(raw: &[u16], ignore_case: bool) -> Result<UnitRegex, RegExpError> {
    match executable(raw, ignore_case) {
        Err(RegExpError::ResourceLimit) => {
            if let Some(compact) = wrappers::compact(raw) {
                return executable(&compact, ignore_case);
            }
            if let Some(syntax) = validation::source(raw) {
                // Compile only to check syntax. Never execute the reduced source.
                RegExp::new_utf16(&syntax, flags(ignore_case)).map_err(vm_error)?;
                Ok(UnitRegex::ResourceLimited)
            } else {
                Err(RegExpError::ResourceLimit)
            }
        }
        result => result,
    }
}

fn flags(ignore_case: bool) -> &'static str {
    if ignore_case { "dgimu" } else { "dgmu" }
}

fn executable(raw: &[u16], ignore_case: bool) -> Result<UnitRegex, RegExpError> {
    if let Ok(regex) = compile_bounded(raw, ignore_case) {
        return Ok(regex);
    }
    if let Some(program) = Program::compile(raw, ignore_case) {
        return Ok(UnitRegex::Unbounded(Arc::new(program)));
    }
    RegExp::new_utf16(raw, flags(ignore_case))
        .map(|regex| UnitRegex::Vm {
            regex,
            ascii_rejection: Program::ascii_rejection(raw, ignore_case).map(Arc::new),
            copies: CopyProgram::compile(raw, ignore_case).map(Arc::new),
            // Without global i or a possible scoped i flag, width cannot
            // affect this match. Its multiline cursor can still warm the cache.
            may_fold: ignore_case || raw.contains(&u16::from(b'i')),
        })
        .map_err(vm_error)
}

fn vm_error(error: VmError) -> RegExpError {
    match error {
        VmError::ResourceLimit => RegExpError::ResourceLimit,
        VmError::Engine(message) => RegExpError::Engine(message),
        _ => RegExpError::Pattern(invalid(&error.to_string())),
    }
}

fn compile_bounded(raw: &[u16], ignore_case: bool) -> Result<UnitRegex, SearchError> {
    if raw.len() > MAX_PATTERN_BYTES {
        return Err(invalid("pattern exceeds the bounded search limit"));
    }

    let mut source = String::new();
    let mut escaped = false;
    for ch in char::decode_utf16(raw.iter().copied()) {
        match ch {
            Ok(ch) => {
                source.push(ch);
                escaped = !escaped && ch == '\\';
            }
            Err(error) if !escaped => write!(source, r"\u{{{:04x}}}", error.unpaired_surrogate())
                .expect("writing to a string succeeds"),
            Err(_) => return Err(invalid("invalid Unicode identity escape")),
        }
    }

    let source = fix_unicode_escapes(&source)?;
    let (regex, pair_interior, names) = compile_utf16(&source, ignore_case)?;
    Ok(UnitRegex::Bounded {
        regex,
        pair_interior,
        names: Arc::new(names),
    })
}

fn fix_unicode_escapes(source: &str) -> Result<String, SearchError> {
    let mut output = String::new();
    let mut last = 0;
    let mut escaped = false;
    for (at, ch) in source.char_indices() {
        if escaped || ch != '\\' {
            escaped = false;
            continue;
        }
        escaped = true;
        let rest = &source.as_bytes()[at..];
        if rest.starts_with(b"\\u+") || rest.starts_with(b"\\u{+") {
            return Err(invalid("invalid Unicode escape"));
        }
        if let Some(high @ 0xd800..=0xdbff) = escape_unit(rest)
            && rest[6..].starts_with(b"\\u")
            && !matches!(escape_unit(&rest[6..]), Some(0xdc00..=0xdfff))
        {
            // In regress, the high-surrogate escape can eat the next `\u`
            // even when it does not form a pair. Stop that lookahead without
            // changing the next atom. The bounded checker sees the rewrite.
            output.push_str(&source[last..at]);
            write!(output, r"\u{{{high:04x}}}").expect("writing to a string succeeds");
            last = at + 6;
        }
    }
    output.push_str(&source[last..]);
    Ok(output)
}

fn escape_unit(bytes: &[u8]) -> Option<u16> {
    let after = bytes.strip_prefix(b"\\u")?;
    let digits = std::str::from_utf8(after.get(..4)?).ok()?;
    digits
        .bytes()
        .all(|b| b.is_ascii_hexdigit())
        .then_some(())?;
    u16::from_str_radix(digits, 16).ok()
}

fn invalid(reason: &str) -> SearchError {
    SearchError::InvalidRegExp(reason.into())
}
