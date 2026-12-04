//! Lossless wire representation for signature help and its retrigger context.

use std::fmt;

use codemirror_state::utf16::write_json_string;
use serde_json::value::RawValue;

use super::{
    ReplyData, Utf16ServerSignatureHelp, Utf16SignatureDocumentation as Doc,
    Utf16SignatureInformation, Utf16SignatureParameter, Utf16SignatureParameterLabel as Label,
    Utf16SignatureRequest, Utf16SignatureTrigger as Trigger,
};
use crate::lsp::{
    LspError,
    wire::{Object, object, optional, required, units},
};

pub(super) fn result(json: &str) -> Result<(Option<Utf16ServerSignatureHelp>, &str), LspError> {
    const INFO: &str = "SignatureHelp";
    const SIGNATURES: &str = "SignatureHelp.signatures";
    let raw: &RawValue = serde_json::from_str(json).map_err(|_| LspError::InvalidFormat(INFO))?;
    if raw.get() == "null" {
        return Ok((None, raw.get()));
    }
    let fields = object(raw, INFO)?;
    let signatures = read_list(
        required(&fields, "signatures", SIGNATURES)?,
        SIGNATURES,
        signature,
    )?;
    Ok((
        Some(Utf16ServerSignatureHelp {
            signatures,
            active_signature: index(&fields, "activeSignature")?,
            active_parameter: index(&fields, "activeParameter")?,
        }),
        raw.get(),
    ))
}

fn read_list<T>(
    raw: &RawValue,
    name: &'static str,
    read: impl FnMut(&RawValue) -> Result<T, LspError>,
) -> Result<Vec<T>, LspError> {
    let items: Vec<&RawValue> =
        serde_json::from_str(raw.get()).map_err(|_| LspError::InvalidFormat(name))?;
    items.into_iter().map(read).collect()
}

fn signature(raw: &RawValue) -> Result<Utf16SignatureInformation, LspError> {
    const LABEL: &str = "SignatureInformation.label";
    let fields = object(raw, "SignatureInformation")?;
    Ok(Utf16SignatureInformation {
        label: units(required(&fields, "label", LABEL)?, LABEL)?,
        documentation: optional(&fields, "documentation")
            .map(documentation)
            .transpose()?,
        parameters: optional(&fields, "parameters")
            .map(|raw| read_list(raw, "SignatureInformation.parameters", parameter))
            .transpose()?,
        active_parameter: index(&fields, "activeParameter")?,
    })
}

fn parameter(raw: &RawValue) -> Result<Utf16SignatureParameter, LspError> {
    const LABEL: &str = "ParameterInformation.label";
    let fields = object(raw, "ParameterInformation")?;
    let label = required(&fields, "label", LABEL)?;
    let label = if label.get().starts_with('"') {
        Label::String(units(label, LABEL)?)
    } else {
        let [start, end]: [u32; 2] =
            serde_json::from_str(label.get()).map_err(|_| LspError::InvalidFormat(LABEL))?;
        if start > i32::MAX as u32 || end > i32::MAX as u32 {
            return Err(LspError::InvalidFormat(LABEL));
        }
        Label::Offsets(start as usize..end as usize)
    };
    Ok(Utf16SignatureParameter {
        label,
        documentation: optional(&fields, "documentation")
            .map(documentation)
            .transpose()?,
    })
}

fn index(fields: &Object<'_>, name: &'static str) -> Result<Option<usize>, LspError> {
    optional(fields, name)
        .map(|raw| {
            serde_json::from_str::<u32>(raw.get())
                .ok()
                .filter(|&index| index <= i32::MAX as u32)
                .map(|index| index as usize)
                .ok_or(LspError::InvalidFormat(name))
        })
        .transpose()
}

fn documentation(raw: &RawValue) -> Result<Doc, LspError> {
    const DOC: &str = "documentation";
    const KIND: &str = "MarkupContent.kind";
    if raw.get().starts_with('"') {
        return units(raw, DOC).map(Doc::String);
    }
    let fields = object(raw, DOC)?;
    let kind: String = serde_json::from_str(required(&fields, "kind", KIND)?.get())
        .map_err(|_| LspError::InvalidFormat(KIND))?;
    let value = units(required(&fields, "value", DOC)?, DOC)?;
    match kind.as_str() {
        "plaintext" => Ok(Doc::PlainText(value)),
        "markdown" => Ok(Doc::Markdown(value)),
        _ => Err(LspError::InvalidFormat(KIND)),
    }
}

impl Utf16SignatureRequest {
    /// Encode a request's parameters for a host-owned transport. Preserve the
    /// original reply object from [`Self::resolve_from_json`] on a retrigger.
    /// A manually typed reply uses its known fields. Visible overload changes
    /// do not change the original active indices sent to the server.
    pub fn params_json(&self) -> String {
        let mut json = String::new();
        self.write_params_json(&mut json).unwrap();
        json
    }

    pub(in crate::lsp) fn write_params_json(&self, json: &mut impl fmt::Write) -> fmt::Result {
        let context = self.context();
        write!(
            json,
            "{{\"context\":{{\"triggerKind\":{}",
            context.trigger().kind()
        )?;
        let invoked = *context.trigger() == Trigger::Invoked;
        if invoked {
            write_active(json, context.active_signature_help.as_deref())?;
        }
        write!(json, ",\"isRetrigger\":{}", context.is_retrigger())?;
        if let Trigger::Character(character) = context.trigger() {
            json.write_str(",\"triggerCharacter\":")?;
            write_json_string(json, character.iter().copied())?;
        }
        if !invoked {
            write_active(json, context.active_signature_help.as_deref())?;
        }
        let position = self.position();
        write!(
            json,
            "}},\"position\":{{\"line\":{},\"character\":{}}},\"textDocument\":{{\"uri\":",
            position.line, position.character
        )?;
        write_json_string(json, self.uri().encode_utf16())?;
        json.write_str("}}")
    }
}

fn write_active(json: &mut impl fmt::Write, data: Option<&ReplyData>) -> fmt::Result {
    let Some(data) = data else { return Ok(()) };
    json.write_str(",\"activeSignatureHelp\":")?;
    if let Some(raw) = &data.raw {
        return json.write_str(raw);
    }
    let help = &data.help;
    json.write_str("{\"signatures\":")?;
    write_list(json, &help.signatures, write_signature)?;
    write_index(json, "activeSignature", help.active_signature)?;
    write_index(json, "activeParameter", help.active_parameter)?;
    json.write_char('}')
}

fn write_list<W: fmt::Write, T>(
    json: &mut W,
    values: &[T],
    write: impl Fn(&mut W, &T) -> fmt::Result,
) -> fmt::Result {
    json.write_char('[')?;
    for (index, value) in values.iter().enumerate() {
        if index > 0 {
            json.write_char(',')?;
        }
        write(json, value)?;
    }
    json.write_char(']')
}

fn write_signature(json: &mut impl fmt::Write, info: &Utf16SignatureInformation) -> fmt::Result {
    json.write_str("{\"label\":")?;
    write_json_string(json, info.label.iter().copied())?;
    write_documentation(json, info.documentation.as_ref())?;
    if let Some(parameters) = &info.parameters {
        json.write_str(",\"parameters\":")?;
        write_list(json, parameters, write_parameter)?;
    }
    write_index(json, "activeParameter", info.active_parameter)?;
    json.write_char('}')
}

fn write_parameter(json: &mut impl fmt::Write, parameter: &Utf16SignatureParameter) -> fmt::Result {
    json.write_str("{\"label\":")?;
    match &parameter.label {
        Label::String(units) => write_json_string(json, units.iter().copied())?,
        Label::Offsets(span) => write!(json, "[{},{}]", span.start, span.end)?,
    }
    write_documentation(json, parameter.documentation.as_ref())?;
    json.write_char('}')
}

fn write_index(json: &mut impl fmt::Write, name: &str, value: Option<usize>) -> fmt::Result {
    if let Some(value) = value {
        write!(json, ",\"{name}\":{value}")?;
    }
    Ok(())
}

fn write_documentation(json: &mut impl fmt::Write, doc: Option<&Doc>) -> fmt::Result {
    let Some(doc) = doc else { return Ok(()) };
    json.write_str(",\"documentation\":")?;
    let (kind, value) = match doc {
        Doc::String(value) => return write_json_string(json, value.iter().copied()),
        Doc::PlainText(value) => ("plaintext", value),
        Doc::Markdown(value) => ("markdown", value),
    };
    write!(json, "{{\"kind\":\"{kind}\",\"value\":")?;
    write_json_string(json, value.iter().copied())?;
    json.write_char('}')
}
