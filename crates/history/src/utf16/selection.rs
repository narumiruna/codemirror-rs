//! Journal selections need not be addressable document positions. Keep the
//! checked fast path, and preserve the pin's Number selection otherwise.
use codemirror_state::{
    Assoc, EditError,
    utf16::{CandidateSelection, ChangeDesc, EditorSelection, PendingSelection, numeric},
};

#[derive(Clone, Debug)]
pub(super) enum StoredSelection {
    Checked(EditorSelection),
    Number(PendingSelection),
}
impl From<&EditorSelection> for StoredSelection {
    fn from(s: &EditorSelection) -> Self {
        Self::Checked(s.clone())
    }
}
impl TryFrom<numeric::EditorSelection> for StoredSelection {
    type Error = EditError;
    fn try_from(s: numeric::EditorSelection) -> Result<Self, EditError> {
        if s.ranges().iter().any(Option::is_none) {
            return Err(EditError::InvalidSelection);
        }
        Ok(match s.to_checked() {
            Ok(s) => Self::Checked(s),
            Err(_) => Self::Number(s.into()),
        })
    }
}
impl StoredSelection {
    pub fn checked(&self) -> Option<&EditorSelection> {
        match self {
            Self::Checked(s) => Some(s),
            Self::Number(_) => None,
        }
    }
    pub fn pending(&self) -> Option<&PendingSelection> {
        match self {
            Self::Checked(_) => None,
            Self::Number(s) => Some(s),
        }
    }
    pub fn selection(&self) -> CandidateSelection<'_> {
        match self {
            Self::Checked(s) => CandidateSelection::Checked(s),
            Self::Number(s) => CandidateSelection::Numeric(s.as_numeric()),
        }
    }
    pub fn to_json(&self) -> String {
        match self {
            Self::Checked(s) => s.to_json(),
            Self::Number(s) => s
                .as_numeric()
                .to_json()
                .expect("journal ranges are defined"),
        }
    }
    pub fn equals(&self, other: &Self, assoc: bool) -> bool {
        match (self, other) {
            (Self::Checked(a), Self::Checked(b)) => a.equals(b, assoc),
            _ => self
                .selection()
                .as_numeric()
                .equals(&other.selection().as_numeric(), assoc)
                .expect("journal ranges are defined"),
        }
    }
    pub fn same_shape(&self, other: &Self) -> bool {
        if let (Self::Checked(a), Self::Checked(b)) = (self, other) {
            a.ranges().len() == b.ranges().len()
                && a.ranges()
                    .iter()
                    .zip(b.ranges())
                    .all(|(a, b)| a.is_empty() == b.is_empty())
        } else {
            let a = self.selection().as_numeric();
            let b = other.selection().as_numeric();
            a.ranges().len() == b.ranges().len()
                && a.ranges()
                    .iter()
                    .zip(b.ranges())
                    .all(|(a, b)| a.map(|r| r.is_empty()) == b.map(|r| r.is_empty()))
        }
    }
    pub fn map_desc(&self, changes: &ChangeDesc, assoc: Assoc) -> Result<Self, EditError> {
        match self {
            Self::Checked(s) => Ok(Self::Checked(s.map_desc(changes, assoc)?)),
            Self::Number(s) => s
                .as_numeric()
                .map(
                    &changes.into(),
                    if assoc == Assoc::Before { -1. } else { 1. },
                )
                .map_err(|_| EditError::InvalidSelection)?
                .try_into(),
        }
    }
}
