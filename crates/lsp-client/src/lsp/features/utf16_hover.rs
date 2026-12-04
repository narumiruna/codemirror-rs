use std::{ops::Range as UnitRange, sync::Arc, time::Duration};

use codemirror_view::view::utf16::tooltips::{
    HoverOptions, HoverTooltip, Tooltip, hover_tooltip_with_time,
};
use serde_json::{Value, json, value::RawValue};

use super::FeatureError;
use crate::lsp::{
    LspError, Position, Range, Utf16DocumentId, Utf16DocumentWorkspace, Utf16WorkspaceFile,
    position::{unit_position, unit_range},
    wire::{object, optional, range, required, units},
};

mod exchange;

pub use exchange::{Utf16HoverExchange, Utf16HoverPublication, hover_exchange_utf16};

/// Untrusted documentation. All fields contain exact UTF-16 units.
/// A legacy hover string is Markdown. A language-tagged `MarkedString` is code.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Utf16Documentation {
    PlainText(Vec<u16>),
    Markdown(Vec<u16>),
    Code { language: Vec<u16>, value: Vec<u16> },
}

/// A typed hover reply before mapping. An omitted or null range is `None`.
/// Keep documentation items in server order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16ServerHover {
    pub range: Option<Range>,
    pub contents: Vec<Utf16Documentation>,
}

impl Utf16ServerHover {
    /// Decode the original hover result, including JSON `null`. A single
    /// string or documentation object becomes a one-item list. Preserve the
    /// order and exact UTF-16 units of legacy strings, code, and markup.
    /// The contents remain inert; the caller owns request and rendering policy.
    pub fn from_json(json: &str) -> Result<Option<Self>, LspError> {
        hover_result(json)?.map(Self::decode).transpose()
    }

    fn decode(raw: &RawValue) -> Result<Self, LspError> {
        const CONTENTS: &str = "Hover.contents";
        let fields = object(raw, "Hover")?;
        let raw = required(&fields, "contents", CONTENTS)?;
        let contents = if raw.get().starts_with('[') {
            let entries: Vec<&RawValue> =
                serde_json::from_str(raw.get()).map_err(|_| LspError::InvalidFormat(CONTENTS))?;
            entries
                .into_iter()
                .map(documentation)
                .collect::<Result<_, _>>()?
        } else {
            vec![documentation(raw)?]
        };
        Ok(Self {
            range: optional(&fields, "range").map(range).transpose()?,
            contents,
        })
    }
}

fn hover_result(json: &str) -> Result<Option<&RawValue>, LspError> {
    let raw: &RawValue =
        serde_json::from_str(json).map_err(|_| LspError::InvalidFormat("Hover"))?;
    Ok((raw.get() != "null").then_some(raw))
}

fn documentation(raw: &RawValue) -> Result<Utf16Documentation, LspError> {
    const CONTENTS: &str = "Hover.contents";
    const KIND: &str = "MarkupContent.kind";
    if raw.get().starts_with('"') {
        return units(raw, CONTENTS).map(Utf16Documentation::Markdown);
    }
    let fields = object(raw, CONTENTS)?;
    let value = units(required(&fields, "value", CONTENTS)?, CONTENTS)?;
    if fields.contains_key("kind") {
        let kind: String = serde_json::from_str(required(&fields, "kind", KIND)?.get())
            .map_err(|_| LspError::InvalidFormat(KIND))?;
        match kind.as_str() {
            "plaintext" => Ok(Utf16Documentation::PlainText(value)),
            "markdown" => Ok(Utf16Documentation::Markdown(value)),
            _ => Err(LspError::InvalidFormat(KIND)),
        }
    } else {
        let language = units(
            required(&fields, "language", "MarkedString")?,
            "MarkedString",
        )?;
        Ok(Utf16Documentation::Code { language, value })
    }
}

/// Register a lossless LSP hover source. A zero duration uses View's stock
/// dwell delay. Hide on accepted document edits, not selection-only changes.
/// The host runs the View session, flushes sync, and sends the request. Use
/// [`hover_exchange_utf16`] to bind and resolve one call.
pub fn hover_tooltips_utf16(hover_time: Duration) -> HoverTooltip {
    hover_tooltip_with_time(
        HoverOptions {
            hide_on: Some(Arc::new(|update, _| !update.changes().is_empty())),
            ..HoverOptions::default()
        },
        hover_time,
    )
}

/// A resolved hover on the unchanged draft.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16Hover {
    /// Half-open UTF-16 unit range. A stored break counts as one unit.
    /// `None` remains absent. [`Self::tooltip`] anchors it at the request.
    pub range: Option<UnitRange<usize>>,
    pub contents: Vec<Utf16Documentation>,
    source_offset: usize,
}

impl Utf16Hover {
    /// Project an above-text tooltip in the same accepted draft. An absent
    /// server range uses the exact request offset. The host renders contents
    /// and handles tooltip lifetime; this does not install a source.
    pub fn tooltip(&self) -> Tooltip {
        let range = self
            .range
            .clone()
            .unwrap_or(self.source_offset..self.source_offset);
        let mut tooltip = Tooltip::new(range.start);
        tooltip.end = Some(range.end);
        tooltip.above = true;
        tooltip
    }
}

/// Typed request data for one synchronized document and open lifetime.
#[derive(Debug)]
pub struct Utf16HoverRequest {
    id: Utf16DocumentId,
    version: i32,
    edit_guard: Arc<()>,
    source_offset: usize,
    position: Position,
}

/// Prepare a hover request at the exact UTF-16 unit offset, using stored line
/// boundaries. An offset inside a surrogate pair is valid. Return `None` past
/// EOF. Flush pending changes first. The caller checks the capability, sends
/// the request, and matches its response. This helper does not send data.
pub fn hover_request_utf16(
    workspace: &Utf16DocumentWorkspace,
    id: &Utf16DocumentId,
    source_offset: usize,
) -> Result<Option<Utf16HoverRequest>, FeatureError> {
    let file = workspace
        .file(id)
        .ok_or_else(|| LspError::MissingDocument(id.uri().into()))?;
    if file.has_pending_changes() {
        return Err(FeatureError::UnsyncedDocument(id.uri().into()));
    }
    let Some(position) = unit_position(file.synced(), source_offset)? else {
        return Ok(None);
    };
    Ok(Some(Utf16HoverRequest {
        id: id.clone(),
        version: file.version(),
        edit_guard: Arc::clone(file.edit_guard()),
        source_offset,
        position,
    }))
}

impl Utf16HoverRequest {
    pub fn method(&self) -> &'static str {
        "textDocument/hover"
    }

    pub fn capability(&self) -> &'static str {
        "hoverProvider"
    }

    pub fn uri(&self) -> &str {
        self.id.uri()
    }

    pub fn position(&self) -> Position {
        self.position
    }

    pub fn version(&self) -> i32 {
        self.version
    }

    pub fn source_offset(&self) -> usize {
        self.source_offset
    }

    /// Encode the coordinates and scalar URI for this request.
    pub fn params(&self) -> Value {
        json!({"textDocument": {"uri": self.uri()}, "position": {
            "line": self.position.line, "character": self.position.character,
        }})
    }

    /// Map the range of a matching typed reply. `None` is an empty result.
    /// Reject a nonempty reply if the source closed, its version changed, or
    /// any accepted source edit occurred, even if it left the same text.
    /// Reject invalid or reversed positions. This does not render contents.
    pub fn resolve(
        &self,
        workspace: &Utf16DocumentWorkspace,
        reply: Option<Utf16ServerHover>,
    ) -> Result<Option<Utf16Hover>, FeatureError> {
        let Some(reply) = reply else {
            return Ok(None);
        };
        self.map_reply(self.current_source(workspace)?, reply)
            .map(Some)
    }

    /// Resolve the original JSON result from a matching reply. As in
    /// [`Self::resolve`], JSON `null` does not produce a tooltip. For a
    /// non-null value, check the source before decoding hover fields.
    pub fn resolve_from_json(
        &self,
        workspace: &Utf16DocumentWorkspace,
        json: &str,
    ) -> Result<Option<Utf16Hover>, FeatureError> {
        let Some(raw) = hover_result(json)? else {
            return Ok(None);
        };
        let file = self.current_source(workspace)?;
        self.map_reply(file, Utf16ServerHover::decode(raw)?)
            .map(Some)
    }

    fn current_source<'a>(
        &self,
        workspace: &'a Utf16DocumentWorkspace,
    ) -> Result<&'a Utf16WorkspaceFile, FeatureError> {
        let file = workspace.file(&self.id);
        let current = file.map(|file| file.version());
        file.filter(|file| {
            file.version() == self.version && Arc::ptr_eq(file.edit_guard(), &self.edit_guard)
        })
        .ok_or_else(|| FeatureError::StaleResponse {
            uri: self.uri().into(),
            requested: self.version,
            current,
        })
    }

    fn map_reply(
        &self,
        file: &Utf16WorkspaceFile,
        reply: Utf16ServerHover,
    ) -> Result<Utf16Hover, FeatureError> {
        let range = reply
            .range
            .map(|range| unit_range(file.synced(), range))
            .transpose()?;
        Ok(Utf16Hover {
            range,
            contents: reply.contents,
            source_offset: self.source_offset,
        })
    }
}
