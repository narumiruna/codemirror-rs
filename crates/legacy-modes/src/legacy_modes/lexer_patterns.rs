//! Factory regexp objects test original UTF-16 units. Clones share `last_index`.
use codemirror_stream_parser::{StringStream, utf16::RegExp};
use std::sync::{Arc, Mutex};

pub type LegacyPattern = Arc<Mutex<RegExp>>;

/// ECMAScript overrides for `mk_python`. An unset field keeps its native fallback.
#[derive(Clone, Default, Debug)]
pub struct LegacyPythonPatterns {
    pub identifiers: Option<LegacyPattern>,
    pub operators: Option<LegacyPattern>,
    pub single_operators: Option<LegacyPattern>,
    pub double_operators: Option<LegacyPattern>,
    pub double_delimiters: Option<LegacyPattern>,
    pub triple_delimiters: Option<LegacyPattern>,
    pub delimiters: Option<LegacyPattern>,
    pub single_delimiters: Option<LegacyPattern>,
}

/// ECMAScript overrides for `clike`. Only `number` uses `StringStream.match`.
/// The other expressions use `RegExp.test` and preserve global and sticky state.
#[derive(Clone, Default, Debug)]
pub struct LegacyClikePatterns {
    pub number_start: Option<LegacyPattern>,
    pub number: Option<LegacyPattern>,
    pub is_punctuation_char: Option<LegacyPattern>,
    pub is_operator_char: Option<LegacyPattern>,
    pub is_identifier_char: Option<LegacyPattern>,
    pub dont_indent_statements: Option<LegacyPattern>,
}

pub(super) fn suffix(
    stream: &mut StringStream<'_>,
    pattern: &LegacyPattern,
    consume: bool,
) -> bool {
    stream
        .with_unit_cursor(|raw| {
            raw.match_regex(&mut pattern.lock().unwrap(), consume)
                .is_some()
        })
        .expect("factory patterns require an encoded line")
}
