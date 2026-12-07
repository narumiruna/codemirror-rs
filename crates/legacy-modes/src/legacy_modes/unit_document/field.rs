//! Install a lossless lexer in editor state. An unchanged transaction keeps the
//! published document. An edit resumes at a saved line in a new snapshot.
use super::{LegacyUnitDocument, LegacyUnitError};
use crate::legacy_modes::{
    LegacyClike, LegacyCss, LegacyMode, LegacyPython, LegacySql, LegacyXml, asn1::Asn1,
    simple_mode::SimpleMode,
};
use codemirror_language::StreamSettings;
use codemirror_state::{
    ConfigurationError, SyntaxError,
    utf16::{StateField, Text},
};
use codemirror_stream_parser::StreamParser;
use std::sync::Arc;

fn field<M: StreamParser + Clone + Send + Sync + 'static>(
    parse: impl Fn(Text) -> Result<LegacyUnitDocument<M>, LegacyUnitError> + Send + Sync + 'static,
) -> StateField<LegacyUnitDocument<M>>
where
    M::State: Send + Sync,
{
    fn error(e: LegacyUnitError) -> ConfigurationError {
        match e {
            LegacyUnitError::NoProgress { position } => {
                ConfigurationError::StrictSyntax(SyntaxError::LimitExceeded { offset: position })
            }
            _ => ConfigurationError::InvalidFieldData,
        }
    }
    StateField::define_shared(
        move |state| parse(state.text().clone()).map(Arc::new).map_err(error),
        |previous, update| {
            if update.changes().is_empty() {
                return Ok(previous.clone());
            }
            let mut document = (**previous).clone();
            document
                .apply_changes(&update.transaction().changes)
                .map_err(error)?;
            Ok(Arc::new(document))
        },
        Default::default(),
    )
}

macro_rules! syntax_field {
    ($($parser:ty),+) => {$(impl $parser {
        /// Install with `(&field).into()` and query `state.field(&field)`.
        /// Highlights and indentation use original units and stored line breaks.
        pub fn syntax_field_utf16(self, settings: StreamSettings) -> StateField<LegacyUnitDocument<Self>> {
            field(move |text| self.parse_utf16(text, settings))
        }
    })+};
}
syntax_field!(
    LegacyMode,
    Asn1,
    SimpleMode,
    LegacyPython,
    LegacyClike,
    LegacyCss,
    LegacySql,
    LegacyXml
);
