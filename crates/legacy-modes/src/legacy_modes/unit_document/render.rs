//! Lossless highlight queries for a scalar editor snapshot. The scanner uses
//! stored lines. Returned offsets never refer to the private scanner text.

use std::ops::Range;

use codemirror_language::{HighlightSpan, HighlightTag, StreamSettings};
use codemirror_state::{
    Text,
    line_projection::{EditorOffsets, editor_lines},
    utf16,
};
use codemirror_stream_parser::StreamParser;

use super::{LegacyMode, LegacyUnitDocument, LegacyUnitError, UnitDecode};
use crate::legacy_modes::simple_mode::SimpleMode;
use crate::legacy_modes::{LegacyClike, LegacyCss, LegacyPython, LegacySql, LegacyXml, asn1::Asn1};

/// One highlight in logical UTF-16 units (one unit per stored break).
/// `bytes` is absent if either endpoint splits a Unicode scalar. Use `units`
/// to paint in that case; do not slice or change the original string.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LegacyRenderSpan {
    pub units: Range<usize>,
    pub bytes: Option<Range<usize>>,
    pub tags: Vec<HighlightTag>,
}

impl LegacyMode {
    /// Render the current byte editor snapshot through this stock mode. Unlike
    /// a byte-only `StreamViewport`, this preserves intra-scalar boundaries.
    pub fn render(
        self,
        text: &Text,
        settings: StreamSettings,
    ) -> Result<Vec<LegacyRenderSpan>, LegacyUnitError> {
        let doc = self.parse_utf16(unit_lines(text)?, settings)?;
        Ok(collect(text, doc.tokens(0..doc.text().len()).unwrap()))
    }
}

impl SimpleMode {
    /// Parse stored lines without converting unpaired surrogate units to scalar text.
    pub fn parse_utf16(
        &self,
        source: utf16::Text,
        settings: StreamSettings,
    ) -> Result<LegacyUnitDocument<Self>, LegacyUnitError> {
        let mut state = self.start_state(settings.indent_unit);
        state.decode = Some(UnitDecode(true));
        LegacyUnitDocument::new(self.clone(), source, settings, state)
    }

    /// Render this compiled rule set on original UTF-16 values. Captures and
    /// callbacks can observe a lone half even when the editor stores UTF-8.
    pub fn render(
        &self,
        text: &Text,
        settings: StreamSettings,
    ) -> Result<Vec<LegacyRenderSpan>, LegacyUnitError> {
        let doc = self.parse_utf16(unit_lines(text)?, settings)?;
        Ok(collect(text, doc.tokens(0..doc.text().len()).unwrap()))
    }
}

macro_rules! unit_factory {
    ($($parser:ty),+) => {$(impl $parser {
    /// Parse stored lines in original UTF-16 units, including unpaired surrogates.
    pub fn parse_utf16(
        &self,
        source: utf16::Text,
        settings: StreamSettings,
    ) -> Result<LegacyUnitDocument<Self>, LegacyUnitError> {
        LegacyUnitDocument::new(
            self.clone(),
            source,
            settings,
            self.start_state(settings.indent_unit),
        )
    }

    pub fn render(
        &self,
        text: &Text,
        settings: StreamSettings,
    ) -> Result<Vec<LegacyRenderSpan>, LegacyUnitError> {
        let doc = self.parse_utf16(unit_lines(text)?, settings)?;
        Ok(collect(text, doc.tokens(0..doc.text().len()).unwrap()))
    }
    })+};
}
unit_factory!(Asn1, LegacyCss, LegacyPython, LegacySql, LegacyXml);

impl LegacyClike {
    pub fn parse_utf16(
        &self,
        source: utf16::Text,
        settings: StreamSettings,
    ) -> Result<LegacyUnitDocument<Self>, LegacyUnitError> {
        let mut state = self.start_state(settings.indent_unit);
        state.retain_stalls = true;
        LegacyUnitDocument::new(self.clone(), source, settings, state)
    }
    pub fn render(
        &self,
        text: &Text,
        settings: StreamSettings,
    ) -> Result<Vec<LegacyRenderSpan>, LegacyUnitError> {
        let doc = self.parse_utf16(unit_lines(text)?, settings)?;
        Ok(collect(text, doc.tokens(0..doc.text().len()).unwrap()))
    }
}

fn collect<'a>(
    text: &Text,
    spans: impl Iterator<Item = HighlightSpan<'a>>,
) -> Vec<LegacyRenderSpan> {
    let offsets = EditorOffsets::for_text(text);
    spans
        .map(|span| {
            let range = offsets.source(span.range.start)..offsets.source(span.range.end);
            LegacyRenderSpan {
                units: span.range,
                bytes: text.is_valid_range(range.clone()).then_some(range),
                tags: span.tags.to_vec(),
            }
        })
        .collect()
}

fn unit_lines(text: &Text) -> Result<utf16::Text, LegacyUnitError> {
    let lines = (!text.has_explicit_lines())
        .then(|| editor_lines(text.as_str()))
        .flatten();
    let text = lines.as_ref().unwrap_or(text);
    let lines: Vec<Vec<u16>> = (1..=text.line_count())
        .map(|n| text.line(n).unwrap().text.encode_utf16().collect())
        .collect();
    utf16::Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>())
        .map_err(LegacyUnitError::Edit)
}
