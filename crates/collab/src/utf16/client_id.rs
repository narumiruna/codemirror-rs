use std::sync::Arc;

/// A JavaScript client ID, compared by its exact UTF-16 code units.
/// Unlike a Rust string, an ID can contain unpaired surrogates.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ClientId(Id);

// Canonicalize all well-formed IDs to UTF-8 so strings and equivalent units
// compare and hash identically. Keep ill-formed IDs verbatim.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
enum Id {
    String(Arc<str>),
    Unpaired(Arc<[u16]>),
}

impl ClientId {
    /// Read the exact ID from UTF-16 code units, without replacing surrogates.
    pub fn from_units(units: &[u16]) -> Self {
        match String::from_utf16(units) {
            Ok(text) => text.into(),
            Err(_) => Self(Id::Unpaired(units.into())),
        }
    }

    /// Borrow the ID as a Rust string, or return `None` for unpaired surrogates.
    pub fn as_str(&self) -> Option<&str> {
        match &self.0 {
            Id::String(text) => Some(text),
            Id::Unpaired(_) => None,
        }
    }

    /// Encode the ID as its original UTF-16 code units.
    pub fn to_units(&self) -> Vec<u16> {
        match &self.0 {
            Id::String(text) => text.encode_utf16().collect(),
            Id::Unpaired(units) => units.to_vec(),
        }
    }
}

impl From<&str> for ClientId {
    fn from(text: &str) -> Self {
        Self(Id::String(text.into()))
    }
}

impl From<String> for ClientId {
    fn from(text: String) -> Self {
        Self(Id::String(text.into()))
    }
}

impl Default for ClientId {
    fn default() -> Self {
        Self::from("")
    }
}
