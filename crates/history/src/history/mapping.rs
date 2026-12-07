use std::sync::Arc;

use crate::{ChangeDesc, ChangeSet, EditError, SerializationError, Text};

use super::geometry::Geometry;

pub(super) const MISSING_GEOMETRY: SerializationError = SerializationError::InvalidFormat(
    "UTF-16 history: deferred mappings without runtime geometry are not supported",
);

/// A lazy mapping for older events. Only the changed old ranges are retained;
/// the unchanged ranges come from the document on the new side of the map.
#[derive(Clone, Debug)]
pub(super) struct DeferredMapping {
    pub desc: ChangeDesc,
    removed: Result<Arc<[Geometry]>, SerializationError>,
}

impl DeferredMapping {
    pub fn new(desc: ChangeDesc, source: Result<&Geometry, SerializationError>) -> Self {
        let removed = source.and_then(|source| {
            if source.len() != desc.length() {
                return Err(EditError::MismatchedLength.into());
            }
            desc.changed_ranges()
                .map(|(old, _)| Ok(source.slice(old)?))
                .collect()
        });
        Self { desc, removed }
    }

    pub fn from_utf16(desc: ChangeDesc, removed: Vec<Geometry>) -> Self {
        Self {
            desc,
            removed: Ok(removed.into()),
        }
    }

    pub fn has_opaque(&self) -> bool {
        self.removed
            .as_ref()
            .is_ok_and(|removed| removed.iter().any(|part| part.known().is_none()))
    }

    pub fn check_geometry(&self) -> Result<(), EditError> {
        self.removed
            .as_ref()
            .map(|_| ())
            .map_err(|error| match error {
                SerializationError::Edit(edit) => *edit,
                _ => EditError::InvalidRange,
            })
    }

    pub fn byte_only(desc: ChangeDesc) -> Self {
        // An insertion-only description loses no old bytes. Reconstruct its
        // source from the unchanged gaps, just as for a live mapping. A
        // nonempty old range has only a byte count, not a UTF-16 width.
        let removed = desc
            .changed_ranges()
            .map(|(old, _)| {
                old.is_empty()
                    .then(Geometry::default)
                    .ok_or(MISSING_GEOMETRY)
            })
            .collect();
        Self { desc, removed }
    }

    pub fn source(&self, target: &Geometry) -> Result<Geometry, SerializationError> {
        let removed = self.removed.as_ref().map_err(|&error| error)?;
        if target.len() != self.desc.new_length() {
            return Err(EditError::MismatchedLength.into());
        }
        if removed.is_empty() {
            return Ok(target.clone());
        }
        let mut source = Geometry::default();
        let mut pos = 0;
        for ((_, new), old) in self.desc.changed_ranges().zip(removed.iter()) {
            source.append(target.slice(pos..new.start)?)?;
            source.append(old.clone())?;
            pos = new.end;
        }
        source.append(target.slice(pos..target.len())?)?;
        Ok(source)
    }

    /// Obtain the older branch's source by applying only the stored text delta.
    /// Do not run filters, extenders, fields, or effect inverters to get geometry.
    pub fn source_after(
        &self,
        changes: &ChangeSet,
        source: &Text,
    ) -> Result<Geometry, SerializationError> {
        self.removed.as_ref().map_err(|&error| error)?;
        let mut target = source.clone();
        changes.apply_to(&mut target)?;
        self.source(&Geometry::Known(target))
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
        assert_eq!(slices[0].known().unwrap().as_str(), "🐙");
        assert_eq!(mapping.desc.new_length(), end - 4);
    }
}
