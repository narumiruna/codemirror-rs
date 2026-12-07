use std::ops::Range;

use crate::{Assoc, EditError, MapMode, utf16::Text};

use super::{
    ChangeDesc as OffsetDesc, Payload, RangeTouch, Section, append_specs, compose, flush_specs,
    push, rebase,
};

#[path = "protected.rs"]
mod protected;

/// The old and new extents of an edit in UTF-16 units, without inserted text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ChangeDesc(OffsetDesc);

impl ChangeDesc {
    pub(crate) fn from_wire_sections(
        sections: Vec<(usize, Option<usize>)>,
    ) -> Result<Self, EditError> {
        OffsetDesc::from_section_lengths(sections).and_then(Self::check_lengths)
    }

    pub(crate) fn sections(&self) -> impl Iterator<Item = (usize, Option<usize>)> + '_ {
        self.0.section_lengths()
    }

    pub(crate) fn offset_description(&self) -> &OffsetDesc {
        &self.0
    }

    /// Length before the edit, in UTF-16 units.
    pub fn length(&self) -> usize {
        self.0.length()
    }

    /// Length after the edit, in UTF-16 units.
    pub fn new_length(&self) -> usize {
        self.0.new_length()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Old and new ranges of unchanged sections, in unit coordinates.
    pub fn gaps(&self) -> impl Iterator<Item = (Range<usize>, Range<usize>)> + '_ {
        self.0.gaps()
    }

    /// Old and new ranges of individual changes, in unit coordinates.
    pub fn changed_ranges(&self) -> impl Iterator<Item = (Range<usize>, Range<usize>)> + '_ {
        self.0.changed_ranges()
    }

    /// Old and new ranges of groups of adjacent changes, in unit coordinates.
    pub fn changed_range_groups(&self) -> impl Iterator<Item = (Range<usize>, Range<usize>)> + '_ {
        self.0.changed_range_groups()
    }

    /// Report whether an edit touches or strictly covers this old unit range.
    pub fn touches_range(&self, range: Range<usize>) -> RangeTouch {
        self.0.touches_range(range)
    }

    /// Map a unit position into the result. Return `None` for an invalid
    /// position or a position removed under the requested tracking mode.
    pub fn map_pos(&self, position: usize, assoc: Assoc, mode: MapMode) -> Option<usize> {
        self.0.map_pos(position, assoc, mode)
    }

    /// Describe the inverse edit.
    pub fn inverted(&self) -> Self {
        Self(self.0.inverted())
    }

    /// Describe this edit followed by an edit measured in its result.
    pub fn compose(&self, after: &Self) -> Result<Self, EditError> {
        self.0.compose(&after.0).and_then(Self::check_lengths)
    }

    /// Rebase onto a concurrent edit on the same original text.
    /// Use `before` to give this edit priority at equal insertion positions.
    pub fn map(&self, over: &Self, before: bool) -> Result<Self, EditError> {
        self.0.map(&over.0, before).and_then(Self::check_lengths)
    }

    fn check_lengths(desc: OffsetDesc) -> Result<Self, EditError> {
        let limit = isize::MAX as usize / size_of::<u16>();
        if desc.length().max(desc.new_length()) > limit {
            return Err(EditError::LengthOverflow);
        }
        Ok(Self(desc))
    }
}

/// Replace a range of UTF-16 code units with indexed text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Change {
    pub range: Range<usize>,
    pub insert: Text,
}

impl Change {
    pub fn new(range: Range<usize>, insert: Text) -> Self {
        Self { range, insert }
    }
}

/// A length-bound UTF-16 edit. Unlike byte changes, its payload can start or
/// end between the units of a surrogate pair.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ChangeSet {
    sections: Vec<Section<Text>>,
    desc: ChangeDesc,
}

pub(crate) enum ChangePart<'a> {
    Edit(Change),
    Prepared(&'a ChangeSet),
}

impl ChangeSet {
    /// Combine edits expressed against the same original length. Apply later
    /// overlapping specifications after mapping them through earlier edits.
    pub fn of(length: usize, changes: impl IntoIterator<Item = Change>) -> Result<Self, EditError> {
        Self::from_parts(
            length,
            changes
                .into_iter()
                .map(|change| Ok(ChangePart::Edit(change))),
        )
    }

    pub(crate) fn from_parts<'a>(
        length: usize,
        parts: impl IntoIterator<Item = Result<ChangePart<'a>, EditError>>,
    ) -> Result<Self, EditError> {
        let (mut total, mut group, mut end) = (Vec::new(), Vec::new(), 0);
        for part in parts {
            let Change { range, insert } = match part? {
                ChangePart::Edit(change) => change,
                ChangePart::Prepared(set) => {
                    set.check_length(length)?;
                    flush_specs(length, &mut total, &mut group, end)?;
                    append_specs(&mut total, set.sections.clone())?;
                    end = 0;
                    continue;
                }
            };
            if range.start > range.end || range.end > length {
                return Err(EditError::InvalidRange);
            }
            if range.is_empty() && insert.is_empty() {
                continue;
            }
            if range.start < end {
                flush_specs(length, &mut total, &mut group, end)?;
                end = 0;
            }
            push(&mut group, range.start - end, None, false)?;
            push(&mut group, range.len(), Some(insert), false)?;
            end = range.end;
        }
        flush_specs(length, &mut total, &mut group, end)?;
        if total.is_empty() {
            push(&mut total, length, None, false)?;
        }
        Self::from_sections(total)
    }

    pub(crate) fn from_wire_sections(
        sections: Vec<(usize, Option<Text>)>,
    ) -> Result<Self, EditError> {
        Self::from_sections(
            sections
                .into_iter()
                .map(|(old, insert)| Section { old, insert })
                .collect(),
        )
    }

    fn from_sections(sections: Vec<Section<Text>>) -> Result<Self, EditError> {
        let desc = ChangeDesc::from_wire_sections(
            sections
                .iter()
                .map(|s| (s.old, s.insert.as_ref().map(Text::len)))
                .collect(),
        )?;
        Ok(Self { sections, desc })
    }

    /// Length of the document before this edit, in UTF-16 units.
    pub fn length(&self) -> usize {
        self.desc.length()
    }

    /// Length of the resulting document, in UTF-16 units.
    pub fn new_length(&self) -> usize {
        self.desc.new_length()
    }

    pub fn is_empty(&self) -> bool {
        self.desc.is_empty()
    }

    /// Return the mapping without the inserted text.
    pub fn desc(&self) -> &ChangeDesc {
        &self.desc
    }

    /// Old unit counts and optional inserted text, in document order.
    /// `None` indicates an unchanged section.
    pub fn sections(&self) -> impl ExactSizeIterator<Item = (usize, Option<&Text>)> + '_ {
        self.sections
            .iter()
            .map(|section| (section.old, section.insert.as_ref()))
    }

    /// Iterate over changed ranges in old and new units, with inserted text.
    /// When `individual` is false, join consecutive replacement sections.
    /// Even a zero-length unchanged section separates groups. Insert text
    /// keeps its indexed breaks and original UTF-16 units.
    pub fn iter_changes(
        &self,
        individual: bool,
    ) -> impl Iterator<Item = (Range<usize>, Range<usize>, Text)> + '_ {
        let (mut old, mut new) = (0, 0);
        let mut sections = self.sections().peekable();
        std::iter::from_fn(move || {
            let (length, insert) = sections.find_map(|(length, insert)| {
                if let Some(insert) = insert {
                    Some((length, insert))
                } else {
                    old += length;
                    new += length;
                    None
                }
            })?;
            let (old_start, new_start) = (old, new);
            old += length;
            new += insert.len();
            let mut text = Text::default();
            if !insert.is_empty() {
                text = text.append(insert).expect("validated insert length");
            }
            if !individual {
                while let Some(&(length, Some(next))) = sections.peek() {
                    sections.next();
                    old += length;
                    new += next.len();
                    if !next.is_empty() {
                        text = text
                            .append(next)
                            .expect("group fits the validated change set");
                    }
                }
            }
            Some((old_start..old, new_start..new, text))
        })
    }

    /// Map a position into the result. Return `None` for an invalid position or
    /// a position removed under the requested tracking mode.
    pub fn map_pos(&self, position: usize, assoc: Assoc, mode: MapMode) -> Option<usize> {
        self.desc.map_pos(position, assoc, mode)
    }

    /// Apply the edit without changing the input document.
    pub fn apply(&self, before: &Text) -> Result<Text, EditError> {
        self.check_length(before.len())?;
        if self.is_empty() {
            return Ok(before.clone());
        }
        let mut output = before.clone();
        for (old, new, insert) in self.iter_changes(false) {
            output = output.replace(new.start..new.start + old.len(), &insert)?;
        }
        Ok(output)
    }

    /// Create the reverse edit from the original text, preserving removed units
    /// and line breaks even when they split a surrogate pair.
    pub fn invert(&self, before: &Text) -> Result<Self, EditError> {
        self.check_length(before.len())?;
        let mut from = 0;
        let sections = self
            .sections()
            .map(|(size, insert)| {
                let end = from + size;
                let section = match insert {
                    Some(insert) => Section {
                        old: insert.len(),
                        insert: Some(before.slice(from..end)?),
                    },
                    None => Section {
                        old: size,
                        insert: None,
                    },
                };
                from = end;
                Ok(section)
            })
            .collect::<Result<Vec<_>, EditError>>()?;
        Self::from_sections(sections)
    }

    /// Combine this edit with an edit measured in its result.
    pub fn compose(&self, after: &Self) -> Result<Self, EditError> {
        after.check_length(self.new_length())?;
        if self.is_empty() {
            return Ok(after.clone());
        }
        if after.is_empty() {
            return Ok(self.clone());
        }
        Self::from_sections(compose(&self.sections, &after.sections)?)
    }

    /// Rebase this edit over a concurrent edit on the same original text.
    /// Use `before` to give this set priority at equal insertion positions.
    pub fn map(&self, over: &Self, before: bool) -> Result<Self, EditError> {
        self.map_desc(over.desc(), before)
    }

    /// Rebase as in [`Self::map`], using only the other edit's description.
    pub fn map_desc(&self, over: &ChangeDesc, before: bool) -> Result<Self, EditError> {
        if over.is_empty() {
            self.check_length(over.length())?;
            return Ok(self.clone());
        }
        self.map_sections(over, before)
    }

    /// Rebase this set without the identity shortcut. This implements the
    /// concrete set's `mapDesc` transform, including normalized section
    /// boundaries when `over` has no edits. Keep all inserted unit text.
    pub fn map_sections(&self, over: &ChangeDesc, before: bool) -> Result<Self, EditError> {
        self.check_length(over.length())?;
        Self::from_sections(rebase(&self.sections, &over.0.sections, before)?)
    }

    /// Map the description using this set's section rules. Unlike
    /// [`ChangeDesc::map`], this can join adjacent deletion sections even
    /// when `over` is empty.
    pub fn mapped_desc(&self, over: &ChangeDesc, before: bool) -> Result<ChangeDesc, EditError> {
        self.desc
            .0
            .map_as_set(&over.0, before)
            .and_then(ChangeDesc::check_lengths)
    }

    fn check_length(&self, length: usize) -> Result<(), EditError> {
        if self.length() == length {
            Ok(())
        } else {
            Err(EditError::MismatchedLength)
        }
    }
}

impl Payload for Text {
    fn size(&self) -> usize {
        self.len()
    }

    fn part(&self, range: Range<usize>) -> Result<Self, EditError> {
        self.slice(range)
    }

    fn append(&mut self, other: Self) -> Result<(), EditError> {
        *self = Text::append(self, &other)?;
        Ok(())
    }
}
