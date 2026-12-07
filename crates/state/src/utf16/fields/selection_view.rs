//! Read individual selection properties without requiring a whole checked selection.
use super::{CandidateSelection, ConfigurationError, EditorSelection, numeric};
use crate::utf16::SelectionRange;
use std::{
    cell::OnceCell,
    ops::Deref,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
};

/// Selection visible to an ordinary state callback. Use `number` for exact
/// coordinates. Use `try_main` or `checked` if an absent main is recoverable.
/// The legacy infallible accessors reject the callback on an unavailable read.
pub trait SelectionView: std::fmt::Debug {
    fn number(&self) -> CandidateSelection<'_>;
    fn checked(&self) -> Result<&EditorSelection, ConfigurationError>;
    #[doc(hidden)]
    fn checked_ranges(&self) -> Result<&[SelectionRange], ConfigurationError>;
}
impl SelectionView for EditorSelection {
    fn number(&self) -> CandidateSelection<'_> {
        CandidateSelection::Checked(self)
    }
    fn checked(&self) -> Result<&EditorSelection, ConfigurationError> {
        Ok(self)
    }
    fn checked_ranges(&self) -> Result<&[SelectionRange], ConfigurationError> {
        Ok(self.ranges())
    }
}
#[derive(Debug)]
struct Partial<'a> {
    raw: &'a numeric::EditorSelection,
    ranges: OnceCell<Result<Vec<SelectionRange>, ConfigurationError>>,
}
impl SelectionView for Partial<'_> {
    fn number(&self) -> CandidateSelection<'_> {
        CandidateSelection::Numeric(self.raw)
    }
    fn checked(&self) -> Result<&EditorSelection, ConfigurationError> {
        Err(ConfigurationError::InvalidFieldData)
    }
    fn checked_ranges(&self) -> Result<&[SelectionRange], ConfigurationError> {
        self.ranges
            .get_or_init(|| self.raw.ranges().iter().map(|r| convert(*r)).collect())
            .as_deref()
            .map_err(|e| *e)
    }
}
fn convert(r: Option<numeric::SelectionRange>) -> Result<SelectionRange, ConfigurationError> {
    r.and_then(|r| r.to_checked().ok())
        .ok_or(ConfigurationError::InvalidFieldData)
}
impl dyn SelectionView + '_ {
    pub fn try_main(&self) -> Result<SelectionRange, ConfigurationError> {
        match self.number() {
            CandidateSelection::Checked(s) => Ok(s.main()),
            CandidateSelection::Numeric(s) => convert(s.main()),
        }
    }
    pub fn main(&self) -> SelectionRange {
        require(self.try_main())
    }
    pub fn main_index(&self) -> usize {
        match self.number() {
            CandidateSelection::Checked(s) => s.main_index(),
            CandidateSelection::Numeric(s) => require(
                numeric::index(s.main_index()).map_err(|_| ConfigurationError::InvalidFieldData),
            ),
        }
    }
    pub fn ranges(&self) -> SelectionRanges<'_> {
        SelectionRanges(self)
    }
}
// Full-selection consumers must have a valid checked selection, even if all
// individual ranges happen to be representable. Never make a substitute main.
impl Deref for dyn SelectionView + '_ {
    type Target = EditorSelection;
    fn deref(&self) -> &Self::Target {
        require(self.checked())
    }
}
impl PartialEq<EditorSelection> for dyn SelectionView + '_ {
    fn eq(&self, other: &EditorSelection) -> bool {
        self.checked() == Ok(other)
    }
}
impl From<&dyn SelectionView> for numeric::EditorSelection {
    fn from(s: &dyn SelectionView) -> Self {
        s.number().as_numeric().into_owned()
    }
}

pub struct SelectionRanges<'a>(&'a dyn SelectionView);
impl<'a> SelectionRanges<'a> {
    pub fn len(&self) -> usize {
        match self.0.number() {
            CandidateSelection::Checked(s) => s.ranges().len(),
            CandidateSelection::Numeric(s) => s.ranges().len(),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn iter(&self) -> std::slice::Iter<'a, SelectionRange> {
        require(self.0.checked_ranges()).iter()
    }
}
impl Deref for SelectionRanges<'_> {
    type Target = [SelectionRange];
    fn deref(&self) -> &Self::Target {
        require(self.0.checked_ranges())
    }
}
impl<'a> IntoIterator for SelectionRanges<'a> {
    type Item = &'a SelectionRange;
    type IntoIter = std::slice::Iter<'a, SelectionRange>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

// An existing callback may call infallible `main().head()`. Reject only that
// read, not the entire candidate before the callback even runs. A private
// payload distinguishes this failure from panics in user code.
struct Unavailable;
pub(super) fn require<T>(r: Result<T, ConfigurationError>) -> T {
    r.unwrap_or_else(|_| resume_unwind(Box::new(Unavailable)))
}
pub(super) fn partial<T>(
    f: impl FnOnce() -> Result<T, ConfigurationError>,
) -> Result<T, ConfigurationError> {
    if !cfg!(panic = "unwind") {
        return Err(ConfigurationError::InvalidFieldData);
    }
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(result) => result,
        Err(e) if e.is::<Unavailable>() => Err(ConfigurationError::InvalidFieldData),
        Err(e) => resume_unwind(e),
    }
}

pub(super) fn with_view<T>(
    selection: CandidateSelection<'_>,
    f: impl FnOnce(&dyn SelectionView) -> Result<T, ConfigurationError>,
) -> Result<T, ConfigurationError> {
    match selection {
        CandidateSelection::Checked(s) => f(s),
        CandidateSelection::Numeric(raw) => {
            let view = Partial {
                raw,
                ranges: OnceCell::new(),
            };
            partial(|| f(&view))
        }
    }
}
