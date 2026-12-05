//! Decode framed lossless edit results without converting their text to UTF-8.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::value::RawValue;

use crate::lsp::wire::{object, range, units};

use super::{LspError, Utf16TextDocumentEdit, Utf16TextEdit, Utf16WorkspaceEdit};

impl Utf16TextEdit {
    /// Decode one formatting result: a list of text edits or JSON `null`.
    /// Pass the original JSON result, not a reserialized scalar `Value`.
    /// Preserve every UTF-16 unit in `newText` and reject annotated edits.
    pub fn list_from_json(json: &str) -> Result<Option<Vec<Self>>, LspError> {
        let result: &RawValue =
            serde_json::from_str(json).map_err(|_| LspError::InvalidFormat("TextEdit[]"))?;
        if result.get() == "null" {
            return Ok(None);
        }
        text_edits(result).map(Some)
    }
}

impl Utf16WorkspaceEdit {
    /// Decode a framed text-only workspace edit result or JSON `null`.
    /// Preserve `newText` units and prefer `documentChanges` when present.
    /// Reject resource operations, annotated edits, and repeated document IDs.
    /// This does not validate the ranges against drafts or apply the edits.
    pub fn from_json(json: &str) -> Result<Option<Self>, LspError> {
        let result: &RawValue =
            serde_json::from_str(json).map_err(|_| LspError::InvalidFormat("WorkspaceEdit"))?;
        if result.get() == "null" {
            return Ok(None);
        }
        let fields = object(result, "WorkspaceEdit")?;
        if let Some(changes) = fields.get("documentChanges") {
            let batches: Vec<&RawValue> = serde_json::from_str(changes.get())
                .map_err(|_| LspError::InvalidFormat("WorkspaceEdit"))?;
            let mut seen = BTreeSet::new();
            let changes = batches
                .into_iter()
                .map(|batch| document_edit(batch, &mut seen))
                .collect::<Result<_, _>>()?;
            Ok(Some(Self::DocumentChanges(changes)))
        } else {
            let changes = match fields.get("changes") {
                Some(changes) => object(changes, "WorkspaceEdit")?
                    .into_iter()
                    .map(|(uri, edits)| Ok((uri, text_edits(edits)?)))
                    .collect::<Result<_, _>>()?,
                None => BTreeMap::new(),
            };
            Ok(Some(Self::Changes(changes)))
        }
    }
}

fn text_edits(raw: &RawValue) -> Result<Vec<Utf16TextEdit>, LspError> {
    let array: Vec<&RawValue> =
        serde_json::from_str(raw.get()).map_err(|_| LspError::InvalidFormat("TextEdit[]"))?;
    array.into_iter().map(text_edit).collect()
}

fn text_edit(raw: &RawValue) -> Result<Utf16TextEdit, LspError> {
    let fields = object(raw, "TextEdit")?;
    if fields.contains_key("annotationId") {
        return Err(LspError::UnsupportedWorkspaceEdit("annotated text edits"));
    }
    let invalid = LspError::InvalidFormat("TextEdit");
    let raw_range = fields.get("range").ok_or(invalid.clone())?;
    let new_text = fields.get("newText").ok_or(invalid)?;
    Ok(Utf16TextEdit {
        range: range(raw_range)?,
        new_text: units(new_text, "TextEdit")?,
    })
}

fn document_edit(
    raw: &RawValue,
    seen: &mut BTreeSet<String>,
) -> Result<Utf16TextDocumentEdit, LspError> {
    let fields = object(raw, "TextDocumentEdit")?;
    if fields.contains_key("kind") {
        return Err(LspError::UnsupportedWorkspaceEdit("resource operations"));
    }
    let invalid = LspError::InvalidFormat("TextDocumentEdit");
    let id = object(
        fields.get("textDocument").ok_or(invalid.clone())?,
        "TextDocumentEdit",
    )?;
    let uri: String = serde_json::from_str(id.get("uri").ok_or(invalid.clone())?.get())
        .map_err(|_| invalid.clone())?;
    let version = serde_json::from_str(id.get("version").ok_or(invalid.clone())?.get())
        .map_err(|_| invalid.clone())?;
    if !seen.insert(uri.clone()) {
        return Err(LspError::RepeatedDocument(uri));
    }
    Ok(Utf16TextDocumentEdit {
        uri,
        version,
        edits: text_edits(fields.get("edits").ok_or(invalid)?)?,
    })
}
