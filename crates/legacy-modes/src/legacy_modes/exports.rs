use super::{CSS_KEYWORDS, CssKeywords, LegacyMode};

/// A typed constructor export. Use the corresponding Rust factory to supply its configuration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LegacyFactory {
    Asn1,
    Clike,
    Css,
    Python,
    SimpleMode,
    Sql,
    Xml,
}

/// A named export of a pinned `@codemirror/legacy-modes/mode/*` module.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LegacyExport {
    Mode(LegacyMode),
    Factory(LegacyFactory),
    Keywords(&'static CssKeywords),
}

impl LegacyExport {
    /// Resolve the exact module subpath and export spelling. Factory names
    /// are distinct from stock parser names, even in the same module.
    pub fn from_export(module: &str, export: &str) -> Option<Self> {
        let path = module.strip_prefix("@codemirror/legacy-modes/mode/")?;
        Some(match (path, export) {
            ("asn1", "asn1") => Self::Factory(LegacyFactory::Asn1),
            ("clike", "clike") => Self::Factory(LegacyFactory::Clike),
            ("css", "mkCSS") => Self::Factory(LegacyFactory::Css),
            ("python", "mkPython") => Self::Factory(LegacyFactory::Python),
            ("simple-mode", "simpleMode") => Self::Factory(LegacyFactory::SimpleMode),
            ("sql", "sql") => Self::Factory(LegacyFactory::Sql),
            ("xml", "mkXML") => Self::Factory(LegacyFactory::Xml),
            ("css", "keywords") => Self::Keywords(&CSS_KEYWORDS),
            _ => Self::Mode(LegacyMode::from_export(module, export)?),
        })
    }
}
