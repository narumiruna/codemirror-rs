//! JSON framing stays borrowed so strings can be read as code units, not scalars.
//! Numeric offsets follow `JSON.parse`: convert the token to binary64 first, then
//! require an in-range nonnegative integer. Above 2^53 not every offset is exact.

use std::{
    collections::HashSet,
    fmt::{self, Write},
    sync::Arc,
};

use serde_json::value::RawValue;

use crate::{ConfigurationError, EditError, SerializationError};

use super::input::split_lines;
use super::{
    ChangeDesc, ChangeSet, EditorSelection, EditorState, Extension, FieldRegistration,
    SelectionRange, StateConfig, StateContext, StateField, Text, TextInput,
};

const TEXT: SerializationError = SerializationError::InvalidFormat("UTF-16 text");
const CHANGES: SerializationError = SerializationError::InvalidFormat("UTF-16 change set");
const DESCRIPTION: SerializationError =
    SerializationError::InvalidFormat("UTF-16 change description");
const STATE: SerializationError = SerializationError::InvalidFormat("UTF-16 editor state");
const SELECTION: SerializationError = SerializationError::InvalidFormat("UTF-16 editor selection");
const LF: u16 = b'\n' as u16;
const CR: u16 = b'\r' as u16;

struct JsonOffset(usize);

impl fmt::Display for JsonOffset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let n = self.0 as u128;
        if n > 1 << 53 && (self.0 as f64) as u128 == n {
            // JSON.stringify uses the shortest decimal that recovers this Number,
            // not necessarily its exact integer expansion. usize is below 1e21.
            (self.0 as f64).fmt(f)
        } else {
            // Do not round an integer from a native constructor on output.
            self.0.fmt(f)
        }
    }
}

impl Text {
    /// Encode the logical line array as JSON. Escape isolated surrogates.
    /// A CR or LF that is line content stays in its line string.
    pub fn to_json(&self) -> String {
        let mut out = String::from("[");
        for (index, line) in self.to_lines().into_iter().enumerate() {
            if index != 0 {
                out.push(',');
            }
            write_json_string(&mut out, line).unwrap();
        }
        out.push(']');
        out
    }

    /// Decode a nonempty JSON array of line strings. Each `\uXXXX` escape
    /// reads one unit, even if it is an unpaired surrogate.
    pub fn from_json(json: &str) -> Result<Self, SerializationError> {
        let lines = array(raw(json, TEXT)?, TEXT)?;
        if lines.is_empty() {
            return Err(TEXT);
        }
        read_lines(&lines, TEXT)
    }
}

impl ChangeSet {
    /// Encode the exact sections in document order. An unchanged section is
    /// a unit count. A replacement is `[oldLength, ...insertedLines]`.
    pub fn to_json(&self) -> String {
        let mut out = String::from("[");
        for (index, (old, insert)) in self.sections().enumerate() {
            if index != 0 {
                out.push(',');
            }
            let old = JsonOffset(old);
            if let Some(insert) = insert {
                write!(out, "[{old}").unwrap();
                if !insert.is_empty() {
                    for line in insert.to_lines() {
                        out.push(',');
                        write_json_string(&mut out, line).unwrap();
                    }
                }
                out.push(']');
            } else {
                write!(out, "{old}").unwrap();
            }
        }
        out.push(']');
        out
    }

    /// Decode sections without merging them. Unit counts are nonnegative
    /// integers. The sections determine the original document length;
    /// applying the changes checks that length against the document.
    pub fn from_json(json: &str) -> Result<Self, SerializationError> {
        let parts = array(raw(json, CHANGES)?, CHANGES)?;
        let sections = parts
            .into_iter()
            .map(|part| {
                if part.get().starts_with('[') {
                    let replacement = array(part, CHANGES)?;
                    let (old, lines) = replacement.split_first().ok_or(CHANGES)?;
                    Ok((count(old, CHANGES)?, Some(read_lines(lines, CHANGES)?)))
                } else {
                    Ok((count(part, CHANGES)?, None))
                }
            })
            .collect::<Result<_, SerializationError>>()?;
        Self::from_wire_sections(sections).map_err(|_| SerializationError::LengthOverflow)
    }
}

impl ChangeDesc {
    /// Encode alternating old and new lengths in units. An unchanged
    /// section uses `-1` for its new length.
    pub fn to_json(&self) -> String {
        let mut out = String::from("[");
        for (index, (old, new)) in self.sections().enumerate() {
            if index != 0 {
                out.push(',');
            }
            write!(out, "{},", JsonOffset(old)).unwrap();
            if let Some(new) = new {
                write!(out, "{}", JsonOffset(new)).unwrap();
            } else {
                out.push_str("-1");
            }
        }
        out.push(']');
        out
    }

    /// Decode and preserve the exact section lengths, including boundaries
    /// between adjacent sections of the same kind.
    pub fn from_json(json: &str) -> Result<Self, SerializationError> {
        let parts = array(raw(json, DESCRIPTION)?, DESCRIPTION)?;
        let (pairs, []) = parts.as_chunks::<2>() else {
            return Err(DESCRIPTION);
        };
        let sections = pairs
            .iter()
            .map(|[old, new]| {
                let old = count(old, DESCRIPTION)?;
                let new = if new.get().starts_with('-') && new.get().parse::<f64>() == Ok(-1.0) {
                    None
                } else {
                    Some(count(new, DESCRIPTION)?)
                };
                Ok((old, new))
            })
            .collect::<Result<_, SerializationError>>()?;
        Self::from_wire_sections(sections).map_err(|_| SerializationError::LengthOverflow)
    }
}

impl SelectionRange {
    /// Encode the anchor and head. The wire format omits other metadata.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        self.write_json(&mut out);
        out
    }

    /// Restore endpoints with the default metadata. The document validates
    /// their bounds when the range is installed in a state.
    pub fn from_json(json: &str) -> Result<Self, SerializationError> {
        read_range(raw(json, SELECTION)?)
    }

    fn write_json(&self, out: &mut String) {
        write!(
            out,
            "{{\"anchor\":{},\"head\":{}}}",
            JsonOffset(self.anchor()),
            JsonOffset(self.head())
        )
        .unwrap();
    }
}

impl EditorSelection {
    /// Encode exact endpoint order and the main index, omitting metadata.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        self.write_json(&mut out);
        out
    }

    /// Restore the serialized ranges in their original order, without
    /// merging, and check that the main index refers to one of them.
    pub fn from_json(json: &str) -> Result<Self, SerializationError> {
        read_selection(raw(json, SELECTION)?)
    }

    fn write_json(&self, out: &mut String) {
        out.push_str("{\"ranges\":[");
        for (index, range) in self.ranges().iter().enumerate() {
            if index != 0 {
                out.push(',');
            }
            range.write_json(out);
        }
        write!(out, "],\"main\":{}}}", JsonOffset(self.main_index())).unwrap();
    }
}

use super::fields::ReadContext;
use super::numeric;
type Encoder =
    dyn Fn(&ReadContext<'_>) -> Result<Option<Box<RawValue>>, ConfigurationError> + Send + Sync;
type Decoder = dyn Fn(Box<RawValue>) -> FieldRegistration + Send + Sync;

/// A property name and a lossless JSON codec for a unit state field.
pub struct JsonField {
    name: Vec<u16>,
    encode: Box<Encoder>,
    decode: Box<Decoder>,
}

impl<T: Send + Sync + 'static> StateField<T> {
    /// Name a field in editor JSON and supply its codecs. Raw JSON keeps
    /// UTF-16 string escapes intact, including isolated surrogates.
    pub fn json(
        &self,
        name: impl Into<String>,
        encode: impl Fn(&T, &StateContext<'_>) -> Result<Box<RawValue>, ConfigurationError>
        + Send
        + Sync
        + 'static,
        decode: impl Fn(&RawValue, &StateContext<'_>) -> Result<T, ConfigurationError>
        + Send
        + Sync
        + 'static,
    ) -> JsonField {
        self.json_units(
            name.into().encode_utf16().collect::<Vec<_>>(),
            encode,
            decode,
        )
    }

    /// Like [`Self::json`], but take the name as exact UTF-16 code units.
    /// The name can contain isolated surrogates.
    pub fn json_units(
        &self,
        name: impl Into<Vec<u16>>,
        encode: impl Fn(&T, &StateContext<'_>) -> Result<Box<RawValue>, ConfigurationError>
        + Send
        + Sync
        + 'static,
        decode: impl Fn(&RawValue, &StateContext<'_>) -> Result<T, ConfigurationError>
        + Send
        + Sync
        + 'static,
    ) -> JsonField {
        self.json_optional_units(
            name,
            move |value, state| encode(value, state).map(Some),
            decode,
        )
    }

    /// Like [`Self::json_units`], but allow the encoder to omit the property.
    /// `Ok(None)` corresponds to `undefined` in a field's `toJSON` result.
    /// It differs from encoding JSON `null`, which calls the decoder on restore.
    pub fn json_optional_units(
        &self,
        name: impl Into<Vec<u16>>,
        encode: impl Fn(&T, &StateContext<'_>) -> Result<Option<Box<RawValue>>, ConfigurationError>
        + Send
        + Sync
        + 'static,
        decode: impl Fn(&RawValue, &StateContext<'_>) -> Result<T, ConfigurationError>
        + Send
        + Sync
        + 'static,
    ) -> JsonField {
        let reader = self.reader();
        let field = self.clone();
        let decode = Arc::new(decode);
        JsonField {
            name: name.into(),
            encode: Box::new(move |s| {
                s.with_candidate(|s| {
                    s.with_view(|state| match state.field(&reader)? {
                        Some(value) => encode(&value, state),
                        None => Ok(None),
                    })
                })
            }),
            decode: Box::new(move |value| {
                let decode = decode.clone();
                field.init(move |state| decode(&value, state))
            }),
        }
    }
}

impl<T: Send + Sync + 'static> numeric::StateField<T> {
    /// Register a named codec. An omitted property does not install a decoder.
    pub fn json_optional_units(
        &self,
        name: impl Into<Vec<u16>>,
        encode: impl Fn(
            &T,
            &numeric::StateContext<'_>,
        ) -> Result<Option<Box<RawValue>>, ConfigurationError>
        + Send
        + Sync
        + 'static,
        decode: impl Fn(&RawValue, &numeric::StateContext<'_>) -> Result<T, ConfigurationError>
        + Send
        + Sync
        + 'static,
    ) -> JsonField {
        let reader = self.reader();
        let field = self.checked_field().clone();
        let decode = Arc::new(decode);
        JsonField {
            name: name.into(),
            encode: Box::new(move |s| {
                s.with_number(|s| match s.field(&reader)? {
                    Some(v) => encode(&v, s),
                    None => Ok(None),
                })
            }),
            decode: Box::new(move |v| {
                let decode = decode.clone();
                field.init_resolved(move |s| s.with_number(|s| decode(&v, s)))
            }),
        }
    }
}

// ECMAScript enumerates array-index property names first, in numeric order.
// 2^32-1 and noncanonical spellings (such as "01") are ordinary names.
fn field_index(name: &[u16]) -> Option<u32> {
    if name.is_empty() || (name.len() > 1 && name[0] == b'0' as u16) {
        return None;
    }
    let index = name.iter().try_fold(0u32, |n, &unit| {
        let digit = unit.checked_sub(b'0' as u16).filter(|&d| d < 10)?;
        n.checked_mul(10)?.checked_add(u32::from(digit))
    })?;
    (index != u32::MAX).then_some(index)
}

fn ordered_fields(fields: &[JsonField]) -> Result<Vec<&JsonField>, SerializationError> {
    let doc = b"doc".map(u16::from);
    let selection = b"selection".map(u16::from);
    let mut names = HashSet::from([doc.as_slice(), selection.as_slice()]);
    if fields
        .iter()
        .any(|field| !names.insert(field.name.as_slice()))
    {
        return Err(SerializationError::InvalidFormat("unit state field names"));
    }
    let mut ordered: Vec<_> = fields.iter().collect();
    ordered.sort_by_cached_key(|field| field_index(&field.name).unwrap_or(u32::MAX));
    Ok(ordered)
}

impl EditorState {
    /// Encode `doc` with the retained separator, or LF by default. Selection
    /// offsets count each stored break as one unit. The JSON does not include
    /// the config or field values. Use [`Self::from_json_with_config`] to
    /// restore the config and initialize its fields again.
    pub fn to_json(&self) -> String {
        self.to_json_with_line_separator(self.line_break())
    }

    /// Override the separator for this encoding only. An empty separator
    /// uses LF. The `doc` string does not distinguish stored breaks from
    /// matching content; use [`Text::to_json`] to preserve that distinction.
    pub fn to_json_with_line_separator(&self, separator: &[u16]) -> String {
        let separator = if separator.is_empty() {
            &[LF]
        } else {
            separator
        };
        let mut out = String::from("{");
        self.write_core_fields(&mut out, separator);
        out.push('}');
        out
    }

    fn write_core_fields(&self, out: &mut String, separator: &[u16]) {
        out.push_str("\"doc\":");
        write_json_string(out, self.text().joined_units(separator)).unwrap();
        out.push_str(",\"selection\":");
        self.selection().write_json(out);
    }

    /// Encode installed fields in JavaScript property order. Array indices
    /// precede `doc` and `selection`; other names keep their supplied order.
    /// Names must be unique and must not be `doc` or `selection`.
    pub fn to_json_with_fields(&self, fields: &[JsonField]) -> Result<String, SerializationError> {
        encode_fields(&self.context().read_context(), fields, |out| {
            self.write_core_fields(out, self.line_break())
        })
    }
}

fn encode_fields(
    context: &ReadContext<'_>,
    fields: &[JsonField],
    core: impl FnOnce(&mut String),
) -> Result<String, SerializationError> {
    let fields = ordered_fields(fields)?;
    let split = fields.partition_point(|field| field_index(&field.name).is_some());
    let (indices, names) = fields.split_at(split);
    let write_fields =
        |fields: &[&JsonField], out: &mut String| -> Result<(), SerializationError> {
            for field in fields {
                let Some(value) = (field.encode)(context).map_err(EditError::from)? else {
                    continue;
                };
                // The pin assigns to an ordinary object. The __proto__ setter
                // does not add an own property, but the encoder still runs.
                if field.name.iter().copied().eq("__proto__".encode_utf16()) {
                    continue;
                }
                write_json_string(out, field.name.iter().copied()).unwrap();
                out.push(':');
                out.push_str(value.get());
                out.push(',');
            }
            Ok(())
        };
    let mut out = String::from("{");
    write_fields(indices, &mut out)?;
    core(&mut out);
    out.push(',');
    write_fields(names, &mut out)?;
    out.pop();
    out.push('}');
    Ok(out)
}

impl numeric::EditorState {
    pub fn to_json_with_fields(&self, fields: &[JsonField]) -> Result<String, numeric::Error> {
        let core = self.snapshot().to_json()?;
        Ok(encode_fields(
            &self.context().read_context(),
            fields,
            |out| out.push_str(&core[1..core.len() - 1]),
        )?)
    }
    pub fn from_json_with_extensions(
        json: &str,
        extensions: Extension,
        fields: &[JsonField],
    ) -> Result<Self, numeric::Error> {
        let (units, selection, restored) = read_raw_state_with_fields(json, fields)?;
        let configuration =
            super::Configuration::from_extension(Extension::group([restored.into(), extensions]))?;
        let c = &configuration.settings;
        let snapshot = numeric::StateSnapshot::new(
            split_lines(&units, c.line_separator())?.into(),
            numeric::EditorSelection::from_json(selection.get())?,
            c.line_separator(),
            c.allow_multiple_selections(),
        )?;
        Self::create(snapshot, configuration)
    }
}

impl EditorState {
    /// Restore with the default line breaks: CRLF, CR, and LF. Validate all
    /// selection positions after parsing the document, then keep only the
    /// designated main range. Ignore extra properties.
    pub fn from_json(json: &str) -> Result<Self, SerializationError> {
        Self::from_json_with_config(json, StateConfig::default())
    }

    /// Use `separator` to decode this document only. An empty separator uses
    /// the default line-break rules. The restored state has default settings.
    pub fn from_json_with_line_separator(
        json: &str,
        separator: &[u16],
    ) -> Result<Self, SerializationError> {
        let (text, selection) = read_state(json, separator)?;
        Ok(Self::new(text, selection)?)
    }

    /// Restore and retain the supplied settings for later edits and encoding.
    /// Provide the same settings used to create the original state.
    pub fn from_json_with_config(
        json: &str,
        config: StateConfig,
    ) -> Result<Self, SerializationError> {
        let configuration = super::Configuration::from_settings(config).map_err(EditError::from)?;
        let (text, selection) = read_state(json, configuration.settings.line_separator())?;
        Ok(Self::from_configuration(text, selection, configuration)?)
    }

    /// Restore named fields from the supplied codecs. Present field values
    /// register before the caller's config and override its initializers.
    /// Missing fields use their existing configuration, if any. Field
    /// callbacks see the restored document and normalized selection.
    pub fn from_json_with_fields(
        json: &str,
        config: StateConfig,
        fields: &[JsonField],
    ) -> Result<Self, SerializationError> {
        let (units, selection, mut restored) = read_state_with_fields(json, fields)?;
        restored.append_config(&config);
        Ok(Self::new_with_config(
            TextInput::Units(&units),
            selection,
            restored,
        )?)
    }

    /// Restore a state with ordered groups and compartments. Named values
    /// supply initializers in a default-precedence group before `extensions`.
    /// JSON does not retain the root or its live compartment overrides.
    pub fn from_json_with_extensions(
        json: &str,
        extensions: Extension,
        fields: &[JsonField],
    ) -> Result<Self, SerializationError> {
        let (units, selection, restored) = read_state_with_fields(json, fields)?;
        let root = Extension::group([restored.into(), extensions]);
        Ok(Self::new_with_extensions(
            TextInput::Units(&units),
            selection,
            root,
        )?)
    }
}

fn read_state_with_fields(
    json: &str,
    fields: &[JsonField],
) -> Result<(Vec<u16>, EditorSelection, StateConfig), SerializationError> {
    let (doc, selection, config) = read_raw_state_with_fields(json, fields)?;
    Ok((doc, read_selection(selection)?, config))
}
fn read_raw_state_with_fields<'a>(
    json: &'a str,
    fields: &[JsonField],
) -> Result<(Vec<u16>, &'a RawValue, StateConfig), SerializationError> {
    let fields = ordered_fields(fields)?;
    let value = raw(json, STATE)?;
    let (mut doc, mut selection) = (None, None);
    let mut restored = vec![None; fields.len()];
    visit_fields(value, STATE, |key, value| {
        if key.iter().copied().eq("doc".encode_utf16()) {
            doc = Some(value);
        } else if key.iter().copied().eq("selection".encode_utf16()) {
            selection = Some(value);
        } else if let Some(index) = fields.iter().position(|field| key == field.name.as_slice()) {
            restored[index] = Some(value);
        }
    })?;
    let units = read_string(doc.ok_or(STATE)?, STATE)?;
    let selection = selection.ok_or(STATE)?;
    let mut config = StateConfig::default();
    for (field, value) in fields.iter().zip(restored) {
        if let Some(value) = value {
            config = config.with_field((field.decode)(value.to_owned()));
        }
    }
    Ok((units, selection, config))
}

fn read_state(
    json: &str,
    separator: &[u16],
) -> Result<(Text, EditorSelection), SerializationError> {
    let [Some(doc), Some(selection)] = fields(raw(json, STATE)?, ["doc", "selection"], STATE)?
    else {
        return Err(STATE);
    };
    let text = split_lines(&read_string(doc, STATE)?, separator)?;
    Ok((text, read_selection(selection)?))
}

pub(super) fn raw(
    json: &str,
    invalid: SerializationError,
) -> Result<&RawValue, SerializationError> {
    serde_json::from_str(json).map_err(|_| invalid)
}

pub(super) fn array(
    value: &RawValue,
    invalid: SerializationError,
) -> Result<Vec<&RawValue>, SerializationError> {
    if !value.get().starts_with('[') {
        return Err(invalid);
    }
    serde_json::from_str(value.get()).map_err(|_| invalid)
}

// RawValue handles value framing. Read keys as raw tokens too: deserializing
// into a map of Rust strings would reject isolated surrogates in ignored keys.
pub(super) fn fields<'a, const N: usize>(
    value: &'a RawValue,
    names: [&str; N],
    invalid: SerializationError,
) -> Result<[Option<&'a RawValue>; N], SerializationError> {
    let mut result = [None; N];
    visit_fields(value, invalid, |key, value| {
        for (slot, name) in result.iter_mut().zip(names) {
            if key.iter().copied().eq(name.encode_utf16()) {
                *slot = Some(value);
                break;
            }
        }
    })?;
    Ok(result)
}

fn visit_fields<'a>(
    value: &'a RawValue,
    invalid: SerializationError,
    mut visit: impl FnMut(&[u16], &'a RawValue),
) -> Result<(), SerializationError> {
    let mut rest = value
        .get()
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .ok_or(invalid)?;
    while !trim_ws(rest).is_empty() {
        let key = read_string(take_raw(&mut rest, invalid)?, invalid)?;
        rest = trim_ws(rest).strip_prefix(':').ok_or(invalid)?;
        let value = take_raw(&mut rest, invalid)?;
        // Visit duplicate keys in order; the last occurrence wins.
        visit(&key, value);
        rest = trim_ws(rest);
        if rest.is_empty() {
            break;
        }
        rest = rest.strip_prefix(',').ok_or(invalid)?;
    }
    Ok(())
}

fn take_raw<'a>(
    rest: &mut &'a str,
    invalid: SerializationError,
) -> Result<&'a RawValue, SerializationError> {
    let mut stream = serde_json::Deserializer::from_str(rest).into_iter::<&RawValue>();
    let value = stream.next().ok_or(invalid)?.map_err(|_| invalid)?;
    *rest = &rest[stream.byte_offset()..];
    Ok(value)
}

fn trim_ws(json: &str) -> &str {
    json.trim_start_matches([' ', '\t', '\r', '\n'])
}

fn count(value: &RawValue, invalid: SerializationError) -> Result<usize, SerializationError> {
    let token = value.get();
    // JSON.parse reads every spelling as binary64, including all-digit tokens
    // above the safe integer limit. Check the rounded value before the cast.
    let number: f64 = token.parse().map_err(|_| invalid)?;
    if number < 0.0 || number.is_nan() || number.fract() != 0.0 {
        return Err(invalid);
    }
    if number >= 2f64.powi(usize::BITS as i32) {
        return Err(SerializationError::LengthOverflow);
    }
    Ok(number as usize)
}

pub(super) fn read_lines(
    lines: &[&RawValue],
    invalid: SerializationError,
) -> Result<Text, SerializationError> {
    if lines.is_empty() {
        return Ok(Text::default());
    }
    let units = lines
        .iter()
        .map(|line| read_string(line, invalid))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Text::from_lines(
        &units.iter().map(Vec::as_slice).collect::<Vec<_>>(),
    )?)
}

fn read_selection(value: &RawValue) -> Result<EditorSelection, SerializationError> {
    let [Some(ranges), Some(main)] = fields(value, ["ranges", "main"], SELECTION)? else {
        return Err(SELECTION);
    };
    let ranges = array(ranges, SELECTION)?;
    let main = count(main, SELECTION)?;
    let ranges = ranges
        .into_iter()
        .map(read_range)
        .collect::<Result<_, _>>()?;
    EditorSelection::from_wire_ranges(ranges, main).map_err(|_| SELECTION)
}

fn read_range(value: &RawValue) -> Result<SelectionRange, SerializationError> {
    let [Some(anchor), Some(head)] = fields(value, ["anchor", "head"], SELECTION)? else {
        return Err(SELECTION);
    };
    Ok(SelectionRange::new(
        count(anchor, SELECTION)?,
        count(head, SELECTION)?,
    ))
}

fn read_string(
    value: &RawValue,
    invalid: SerializationError,
) -> Result<Vec<u16>, SerializationError> {
    let mut chars = value
        .get()
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .ok_or(invalid)?
        .chars();
    let mut units = Vec::new();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            units.extend_from_slice(ch.encode_utf16(&mut [0; 2]));
            continue;
        }
        units.push(match chars.next() {
            Some('u') => {
                let (hex, rest) = chars.as_str().split_at_checked(4).ok_or(invalid)?;
                chars = rest.chars();
                u16::from_str_radix(hex, 16).map_err(|_| invalid)?
            }
            Some(ch @ ('"' | '\\' | '/')) => ch as u16,
            Some('b') => 8,
            Some('t') => 9,
            Some('n') => LF,
            Some('f') => 12,
            Some('r') => CR,
            _ => return Err(invalid),
        });
    }
    Ok(units)
}

/// Read one quoted JSON string as UTF-16 units, including isolated surrogates.
/// Reject a non-string value, malformed escapes, and trailing data.
pub fn read_json_string(json: &str) -> Result<Vec<u16>, SerializationError> {
    let invalid = SerializationError::InvalidFormat("UTF-16 JSON string");
    read_string(raw(json, invalid)?, invalid)
}

/// Write one quoted JSON string from UTF-16 units. Valid pairs become UTF-8
/// characters. Isolated surrogates become `\uXXXX` escapes. A sink error can
/// leave a partial string in `out`.
pub fn write_json_string(
    out: &mut impl std::fmt::Write,
    units: impl IntoIterator<Item = u16>,
) -> std::fmt::Result {
    out.write_char('"')?;
    for decoded in char::decode_utf16(units) {
        match decoded {
            Ok('"') => out.write_str("\\\""),
            Ok('\\') => out.write_str("\\\\"),
            Ok('\x08') => out.write_str("\\b"),
            Ok('\t') => out.write_str("\\t"),
            Ok('\n') => out.write_str("\\n"),
            Ok('\x0c') => out.write_str("\\f"),
            Ok('\r') => out.write_str("\\r"),
            Ok(ch @ '\0'..='\x1f') => write!(out, "\\u{:04x}", ch as u16),
            Ok(ch) => out.write_char(ch),
            Err(error) => write!(out, "\\u{:04x}", error.unpaired_surrogate()),
        }?;
    }
    out.write_char('"')
}
