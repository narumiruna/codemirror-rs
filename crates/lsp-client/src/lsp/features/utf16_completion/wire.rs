//! Decode completion result JSON while keeping text fields as UTF-16 units.

use serde_json::value::RawValue;

use crate::lsp::{
    LspError, Utf16TextEdit,
    wire::{Object, object, optional, range, required, units},
};

use super::{
    InsertTextFormat, Utf16CompletionDocumentation, Utf16CompletionEdit, Utf16CompletionEditRange,
    Utf16ServerCompletionItem, Utf16ServerCompletionList,
};

impl Utf16ServerCompletionList {
    /// Decode a completion array, completion list, or JSON `null` from a
    /// complete result. Pass the original JSON, not a scalar `Value`.
    /// Unknown properties are ignored. Missing or null optional fields are
    /// absent, but an explicit empty commit or side-edit list is kept.
    /// This checks shape, not the result's positions against a draft.
    pub fn from_json(json: &str) -> Result<Option<Self>, LspError> {
        const LIST: &str = "CompletionList";
        let raw: &RawValue =
            serde_json::from_str(json).map_err(|_| LspError::InvalidFormat(LIST))?;
        if raw.get() == "null" {
            return Ok(None);
        }
        if raw.get().starts_with('[') {
            return Ok(Some(Self {
                items: items(raw)?,
                ..Self::default()
            }));
        }
        let fields = object(raw, LIST)?;
        let defaults = optional(&fields, "itemDefaults")
            .map(|value| object(value, "CompletionList.itemDefaults"))
            .transpose()?
            .unwrap_or_default();
        let items = items(required(&fields, "items", "CompletionList.items")?)?;
        let is_incomplete = optional(&fields, "isIncomplete")
            .map(|raw| {
                serde_json::from_str(raw.get())
                    .map_err(|_| LspError::InvalidFormat("CompletionList.isIncomplete"))
            })
            .transpose()?
            .unwrap_or(false);
        Ok(Some(Self {
            items,
            is_incomplete,
            default_edit_range: optional(&defaults, "editRange")
                .map(edit_range)
                .transpose()?,
            default_insert_text_format: format(optional(&defaults, "insertTextFormat"))?,
            default_commit_characters: characters(optional(&defaults, "commitCharacters"))?,
        }))
    }
}

fn items(raw: &RawValue) -> Result<Vec<Utf16ServerCompletionItem>, LspError> {
    let items: Vec<&RawValue> = serde_json::from_str(raw.get())
        .map_err(|_| LspError::InvalidFormat("CompletionList.items"))?;
    items.into_iter().map(item).collect()
}

fn item(raw: &RawValue) -> Result<Utf16ServerCompletionItem, LspError> {
    let fields = object(raw, "CompletionItem")?;
    let field = |key, name| {
        optional(&fields, key)
            .map(|raw| units(raw, name))
            .transpose()
    };
    Ok(Utf16ServerCompletionItem {
        label: units(
            required(&fields, "label", "CompletionItem.label")?,
            "CompletionItem.label",
        )?,
        filter_text: field("filterText", "CompletionItem.filterText")?,
        sort_text: field("sortText", "CompletionItem.sortText")?,
        detail: field("detail", "CompletionItem.detail")?,
        kind: optional(&fields, "kind").map(kind).transpose()?,
        documentation: optional(&fields, "documentation")
            .map(documentation)
            .transpose()?,
        insert_text: field("insertText", "CompletionItem.insertText")?,
        text_edit_text: field("textEditText", "CompletionItem.textEditText")?,
        text_edit: optional(&fields, "textEdit").map(text_edit).transpose()?,
        insert_text_format: format(optional(&fields, "insertTextFormat"))?,
        commit_characters: characters(optional(&fields, "commitCharacters"))?,
        additional_text_edits: optional(&fields, "additionalTextEdits")
            .map(|edits| Utf16TextEdit::list_from_json(edits.get()))
            .transpose()?
            .flatten(),
    })
}

fn kind(raw: &RawValue) -> Result<u32, LspError> {
    serde_json::from_str::<u32>(raw.get())
        .ok()
        .filter(|&number| number <= i32::MAX as u32)
        .ok_or(LspError::InvalidFormat("CompletionItem.kind"))
}

fn documentation(raw: &RawValue) -> Result<Utf16CompletionDocumentation, LspError> {
    const DOC: &str = "CompletionItem.documentation";
    if raw.get().starts_with('"') {
        return units(raw, DOC).map(Utf16CompletionDocumentation::String);
    }
    let fields = object(raw, DOC)?;
    let markup: String = serde_json::from_str(required(&fields, "kind", DOC)?.get())
        .map_err(|_| LspError::InvalidFormat(DOC))?;
    let value = units(required(&fields, "value", DOC)?, DOC)?;
    match markup.as_str() {
        "plaintext" => Ok(Utf16CompletionDocumentation::PlainText(value)),
        "markdown" => Ok(Utf16CompletionDocumentation::Markdown(value)),
        _ => Err(LspError::InvalidFormat(DOC)),
    }
}

fn format(raw: Option<&RawValue>) -> Result<Option<InsertTextFormat>, LspError> {
    match raw.map(RawValue::get) {
        None => Ok(None),
        Some("1") => Ok(Some(InsertTextFormat::PlainText)),
        Some("2") => Ok(Some(InsertTextFormat::Snippet)),
        _ => Err(LspError::InvalidFormat("completion insertTextFormat")),
    }
}

fn characters(raw: Option<&RawValue>) -> Result<Option<Vec<Vec<u16>>>, LspError> {
    const CHARS: &str = "completion commitCharacters";
    raw.map(|raw| {
        let strings: Vec<&RawValue> =
            serde_json::from_str(raw.get()).map_err(|_| LspError::InvalidFormat(CHARS))?;
        strings.into_iter().map(|raw| units(raw, CHARS)).collect()
    })
    .transpose()
}

fn text_edit(raw: &RawValue) -> Result<Utf16CompletionEdit, LspError> {
    const EDIT: &str = "CompletionItem.textEdit";
    let fields = object(raw, EDIT)?;
    let range = match optional(&fields, "range") {
        Some(raw) => Utf16CompletionEditRange::Single(range(raw)?),
        None => insert_replace(&fields)?,
    };
    Ok(Utf16CompletionEdit {
        range,
        new_text: units(required(&fields, "newText", EDIT)?, EDIT)?,
    })
}

fn edit_range(raw: &RawValue) -> Result<Utf16CompletionEditRange, LspError> {
    let fields = object(raw, "completion edit range")?;
    if fields.contains_key("insert") || fields.contains_key("replace") {
        insert_replace(&fields)
    } else {
        range(raw).map(Utf16CompletionEditRange::Single)
    }
}

fn insert_replace(fields: &Object<'_>) -> Result<Utf16CompletionEditRange, LspError> {
    const EDIT: &str = "completion insert/replace range";
    Ok(Utf16CompletionEditRange::InsertReplace {
        insert: range(required(fields, "insert", EDIT)?)?,
        replace: range(required(fields, "replace", EDIT)?)?,
    })
}
