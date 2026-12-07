use super::{
    ChangeSet, EditorSelection, EditorState, EffectMapping, Error, SelectionRange, Text,
    TransactionPlan,
};
use crate::utf16::{StateEffect, TextInput};

/// The changes use the initial document. The range and effects use the
/// document after this callback's changes only.
#[derive(Clone, Debug)]
pub struct RangeEdit {
    pub changes: ChangeSet,
    pub selection: SelectionRange,
    pub effects: Vec<StateEffect>,
}
impl EditorState {
    /// Split the input using this state's configured line separator.
    pub fn to_text(&self, units: &[u16]) -> Result<Text, Error> {
        Ok(TextInput::Units(units)
            .parse(self.context().config())?
            .into())
    }
    /// Plan replacement at every range, without rounding endpoints or running
    /// transaction hooks. Use `to_text` to parse raw units before insertion.
    pub fn replace_selection(&self, text: &Text) -> Result<TransactionPlan, Error> {
        let len = self.snapshot().text().length();
        self.change_by_range(|range| {
            let range = range.ok_or(Error::TypeError)?;
            Ok(RangeEdit {
                changes: ChangeSet::replace(len, range.from, range.to, text.clone())?,
                selection: SelectionRange::cursor(range.from + text.length(), -1., None, None),
                effects: vec![],
            })
        })
    }
    /// Combine independent per-range plans in selection order. A missing
    /// range is passed to the callback as `None`, not as an invented caret.
    pub fn change_by_range(
        &self,
        mut edit: impl FnMut(Option<SelectionRange>) -> Result<RangeEdit, Error>,
    ) -> Result<TransactionPlan, Error> {
        let selection = self.snapshot().selection();
        let mut ranges = selection.ranges().iter().copied();
        let first = edit(ranges.next().flatten())?;
        let mut changes = first.changes;
        let mut result = vec![first.selection];
        let mut effects = first.effects;
        for range in ranges {
            let next = edit(range)?;
            let mapped = next.changes.map(&changes, false)?;
            for r in &mut result {
                *r = r.map(mapped.desc(), -1.)?;
            }
            let before = changes.map_desc(next.changes.desc(), true)?;
            result.push(next.selection.map(before.desc(), -1.)?);
            changes = changes.compose(&mapped)?;
            effects = EffectMapping::Full(&mapped).map(&effects)?;
            effects.extend(EffectMapping::Full(&before).map(&next.effects)?);
        }
        Ok(TransactionPlan {
            selection: Some(EditorSelection::create(result, selection.main_index())?),
            effects,
            ..TransactionPlan::new(changes)
        })
    }
}
