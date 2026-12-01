use std::sync::Arc;

use crate::{ChangeDesc, ChangeSet, EditError, SerializationError, Text};

pub(super) const MISSING_GEOMETRY: SerializationError = SerializationError::InvalidFormat(
    "UTF-16 history: deferred mappings without runtime geometry are not supported",
);

/// A lazy mapping for older events. Only the changed old ranges are retained;
/// the unchanged ranges come from the document on the new side of the map.
#[derive(Clone, Debug)]
pub(super) struct DeferredMapping {
    pub desc: ChangeDesc,
    removed: Result<Arc<[Text]>, SerializationError>,
}

impl DeferredMapping {
    pub fn new(desc: ChangeDesc, source: Result<&Text, SerializationError>) -> Self {
        let removed = source.and_then(|source| {
            if source.len() != desc.length() {
                return Err(EditError::MismatchedLength.into());
            }
            desc.changed_ranges()
                .map(|(old, _)| {
                    source
                        .slice_owned(old)
                        .ok_or(EditError::InvalidRange.into())
                })
                .collect()
        });
        Self { desc, removed }
    }

    pub fn byte_only(desc: ChangeDesc) -> Self {
        Self {
            desc,
            removed: Err(MISSING_GEOMETRY),
        }
    }

    pub fn source(&self, target: &Text) -> Result<Text, SerializationError> {
        let removed = self.removed.as_ref().map_err(|&error| error)?;
        if target.len() != self.desc.new_length() {
            return Err(EditError::MismatchedLength.into());
        }
        if removed.is_empty() {
            return Ok(target.clone());
        }
        let mut source = Text::default();
        let mut pos = 0;
        for ((_, new), old) in self.desc.changed_ranges().zip(removed.iter()) {
            if !target.is_valid_range(new.clone()) {
                return Err(EditError::InvalidRange.into());
            }
            let gap = target
                .slice_owned(pos..new.start)
                .ok_or(EditError::InvalidRange)?;
            source = source.append_text(&gap)?.append_text(old)?;
            pos = new.end;
        }
        let tail = target
            .slice_owned(pos..target.len())
            .ok_or(EditError::InvalidRange)?;
        Ok(source.append_text(&tail)?)
    }

    /// Obtain the older branch's source by applying only the stored text delta.
    /// Do not run filters, extenders, fields, or effect inverters to get geometry.
    pub fn source_after(
        &self,
        changes: &ChangeSet,
        source: &Text,
    ) -> Result<Text, SerializationError> {
        self.removed.as_ref().map_err(|&error| error)?;
        let mut target = source.clone();
        changes.apply_to(&mut target)?;
        self.source(&target)
    }
}

#[cfg(test)]
mod tests {
    use super::super::History;
    use crate::{Change, ChangeSet, EditorState, Transaction};

    #[test]
    fn composed_map_retains_only_earliest_changed_bytes() {
        let mut history = History::new(EditorState::new(format!("🐙{}z", "a".repeat(1_000_000))));
        let end = history.state().text().len();
        for (range, insert, record) in [
            (end - 1..end, "x".to_owned(), true),
            (0..4, "b".repeat(10_000), false),
            (0..10_000, String::new(), false),
        ] {
            let changes = ChangeSet::single(Change::new(range, insert)).unwrap();
            history
                .update(
                    Transaction::new(changes).with_add_to_history(record),
                    (),
                    |_| (None, ()),
                )
                .unwrap();
        }
        let entry = &history.undo.entries[0];
        let mapping = entry.mapped.as_ref().unwrap();
        let slices = mapping.removed.as_ref().unwrap();
        assert_eq!(slices.len(), 1);
        assert_eq!(slices[0].as_str(), "🐙");
        assert_eq!(mapping.desc.new_length(), end - 4);
    }
}
