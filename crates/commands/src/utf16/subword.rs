use codemirror_state::{
    Assoc, CharCategory, EditError,
    utf16::{CharCategorizer, EditorSelection, EditorState, SelectionRange, TransactionPlan},
};

use super::{GroupGeometry, cluster_motion::move_while, motion_atoms::MotionAtoms, move_selection};

/// Move each caret by one logical subword, or collapse a nonempty range to
/// its edge in `direction`. Skip leading space, then move over a camel-case
/// subword, word punctuation such as underscores, or other punctuation.
/// Use document order without visual bidi, host atomic ranges, or locale
/// dictionary segmentation. Return `None` if the selection and caret
/// association do not change.
pub fn cursor_subword_logical(
    state: &EditorState,
    direction: Assoc,
) -> Result<Option<TransactionPlan>, EditError> {
    move_selection(state, direction, false, |range| {
        move_subword(state, range, direction)
    })
}

/// Extend each selection by one logical subword. Keep its anchor unless
/// an undirectional range must swap its endpoints to extend in `direction`.
/// Use the same boundaries as [`cursor_subword_logical`].
pub fn select_subword_logical(
    state: &EditorState,
    direction: Assoc,
) -> Result<Option<TransactionPlan>, EditError> {
    move_selection(state, direction, true, |range| {
        move_subword(state, range, direction)
    })
}

/// Host visual geometry and locale word segmentation for subword motion.
pub trait SubwordGeometry: GroupGeometry {
    /// Return the first interior segment boundary for forward motion, or the
    /// last one for backward motion. The offset is in the supplied UTF-16
    /// text in document order. Return `None` for one segment, or when the host
    /// does not have a locale segmenter.
    fn word_boundary(&mut self, units: &[u16], direction: Assoc) -> Option<usize>;
}

/// Move by a subword in visual order. Collapse nonempty selections to their
/// edge in `direction`. Atomic skipping runs before locale segmentation.
pub fn cursor_subword(
    state: &EditorState,
    direction: Assoc,
    geometry: &mut dyn SubwordGeometry,
) -> Result<Option<TransactionPlan>, EditError> {
    visual_subword(state, direction, false, geometry)
}

/// Extend each selection by a visual subword with the same rules as
/// [`cursor_subword`].
pub fn select_subword(
    state: &EditorState,
    direction: Assoc,
    geometry: &mut dyn SubwordGeometry,
) -> Result<Option<TransactionPlan>, EditError> {
    visual_subword(state, direction, true, geometry)
}

fn visual_subword(
    state: &EditorState,
    direction: Assoc,
    extend: bool,
    geometry: &mut dyn SubwordGeometry,
) -> Result<Option<TransactionPlan>, EditError> {
    let atoms = MotionAtoms::new(state)?;
    move_selection(state, direction, extend, |range| {
        let mut scan = Scan::new(state, range, direction);
        let target = geometry.move_by_char(range, direction, &mut |units| {
            scan.take(units, |pos| lookahead(state, pos))
        });
        let target = atoms.skip_walk(range, target)?;
        let linear = match direction {
            Assoc::Before => range.from().checked_sub(scan.steps),
            Assoc::After => range.from().checked_add(scan.steps),
        };
        if scan.category == Category::Normal(CharCategory::Word) && linear == Some(target.from()) {
            let from = range.head().min(target.head());
            let to = range.head().max(target.head());
            let units = state.slice_doc(from..to)?;
            if units.len() > 1
                && units.iter().any(|&unit| unit >= 0x4e00)
                && let Some(boundary) = geometry.word_boundary(&units, direction)
            {
                // Segment the slice in document order, but add the offset to
                // the command's directional head. These bases can differ
                // inside a bidi run when extending a nonempty range.
                let base = if direction == Assoc::After {
                    range.head()
                } else {
                    target.head()
                };
                let at = base
                    .checked_add(boundary)
                    .ok_or(EditError::InvalidSelection)?;
                if boundary == 0 || boundary >= units.len() || at > state.text().len() {
                    return Err(EditError::InvalidSelection);
                }
                let assoc = if direction == Assoc::After {
                    Assoc::Before
                } else {
                    Assoc::After
                };
                return Ok(EditorSelection::cursor(at, Some(assoc), None, None));
            }
        }
        Ok(target)
    })
}

#[derive(PartialEq, Eq)]
enum Category {
    Normal(CharCategory),
    WordPunctuation,
}

pub(super) struct Scan {
    categorizer: CharCategorizer,
    forward: bool,
    ahead: f64,
    category: Category,
    saw_upper: bool,
    saw_lower: bool,
    done: bool,
    steps: usize,
}

impl Scan {
    fn new(state: &EditorState, range: SelectionRange, direction: Assoc) -> Self {
        Self::at(
            state.char_categorizer(range.from()),
            range.from() as f64,
            direction,
        )
    }
    pub(super) fn at(categorizer: CharCategorizer, from: f64, direction: Assoc) -> Self {
        Self {
            categorizer,
            forward: direction == Assoc::After,
            ahead: from,
            category: Category::Normal(CharCategory::Space),
            saw_upper: false,
            saw_lower: false,
            done: false,
            steps: 0,
        }
    }

    pub(super) fn word_steps(&self) -> Option<usize> {
        (self.category == Category::Normal(CharCategory::Word)).then_some(self.steps)
    }
    pub(super) fn take(
        &mut self,
        cluster: &[u16],
        lookahead: impl FnOnce(f64) -> Vec<u16>,
    ) -> bool {
        use Category::{Normal, WordPunctuation};
        use CharCategory::{Space, Word};

        if self.done {
            return false;
        }
        if self.forward {
            self.ahead += cluster.len() as f64;
        }
        let current = match self.categorizer.category(cluster) {
            Word if cluster.first().is_some_and(|&unit| unit < 128)
                && !cluster.iter().copied().all(is_ascii_alphanumeric) =>
            {
                WordPunctuation
            }
            normal => Normal(normal),
        };
        if self.category == Normal(Space) {
            self.category = current;
        } else if current != self.category {
            return false;
        }
        if self.category == Normal(Word) {
            if is_lowercase_form(cluster) {
                if !self.forward && self.saw_upper {
                    return false;
                }
                self.saw_lower = true;
            } else if self.saw_lower {
                if self.forward {
                    return false;
                }
                self.done = true;
            } else {
                if self.forward && self.saw_upper {
                    let next = lookahead(self.ahead);
                    if self.categorizer.category(&next) == Word && is_lowercase_form(&next) {
                        return false;
                    }
                }
                self.saw_upper = true;
            }
        }
        self.steps += 1;
        true
    }
}

fn move_subword(
    state: &EditorState,
    range: SelectionRange,
    direction: Assoc,
) -> Result<SelectionRange, EditError> {
    let mut scan = Scan::new(state, range, direction);
    move_while(state.text(), range, direction, |cluster| {
        Ok(scan.take(cluster, |pos| lookahead(state, pos)))
    })
}

fn lookahead(state: &EditorState, pos: f64) -> Vec<u16> {
    let at = pos as usize;
    if at < state.text().len() {
        state.slice_doc(at..at + 1).expect("one unit")
    } else {
        Vec::new()
    }
}

fn is_ascii_alphanumeric(unit: u16) -> bool {
    matches!(unit, 0x30..=0x39 | 0x41..=0x5a | 0x61..=0x7a)
}

fn is_lowercase_form(units: &[u16]) -> bool {
    char::decode_utf16(units.iter().copied()).all(|point| {
        point
            .ok()
            .is_none_or(|ch| ch.to_lowercase().eq(std::iter::once(ch)))
    })
}
