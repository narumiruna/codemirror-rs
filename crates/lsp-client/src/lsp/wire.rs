//! Borrow JSON fields without decoding their lossless text as scalar strings.

use std::collections::BTreeMap;

use codemirror_state::utf16::read_json_string;
use serde_json::{Value, value::RawValue};

use super::{LspError, Range};

pub(super) type Object<'a> = BTreeMap<String, &'a RawValue>;

pub(super) fn object<'a>(raw: &'a RawValue, name: &'static str) -> Result<Object<'a>, LspError> {
    serde_json::from_str(raw.get()).map_err(|_| LspError::InvalidFormat(name))
}

pub(super) fn optional<'a>(fields: &Object<'a>, key: &str) -> Option<&'a RawValue> {
    fields.get(key).copied().filter(|raw| raw.get() != "null")
}

pub(super) fn required<'a>(
    fields: &Object<'a>,
    key: &str,
    name: &'static str,
) -> Result<&'a RawValue, LspError> {
    optional(fields, key).ok_or(LspError::InvalidFormat(name))
}

pub(super) fn units(raw: &RawValue, name: &'static str) -> Result<Vec<u16>, LspError> {
    read_json_string(raw.get()).map_err(|_| LspError::InvalidFormat(name))
}

/// The pin treats every markup kind string other than `plaintext` as Markdown.
pub(super) fn is_plaintext(fields: &Object<'_>, name: &'static str) -> Result<bool, LspError> {
    Ok(units(required(fields, "kind", name)?, name)?
        .into_iter()
        .eq("plaintext".encode_utf16()))
}

pub(super) fn range(raw: &RawValue) -> Result<Range, LspError> {
    let value: Value =
        serde_json::from_str(raw.get()).map_err(|_| LspError::InvalidFormat("Range"))?;
    (&value).try_into()
}
