use super::{ChangeSet, EditorSelection, Error, Text, parse};
use crate::{
    EditError, SerializationError,
    utf16::{self as unit, input::split_lines, wire},
};

const INVALID: SerializationError = SerializationError::InvalidFormat("numeric editor state");

/// The document and selection part of a state. Use this for JS interchange
/// when the input may have Number coordinates that a checked editor cannot
/// install. This snapshot does not run extension hooks or serialize fields.
#[derive(Clone, Debug)]
pub struct StateSnapshot {
    doc: Text,
    selection: EditorSelection,
    separator: Vec<u16>,
    multiple: bool,
}
impl StateSnapshot {
    pub fn new(
        doc: Text,
        selection: EditorSelection,
        separator: &[u16],
        multiple: bool,
    ) -> Result<Self, Error> {
        validate(&selection, doc.length())?;
        let selection = if multiple {
            selection
        } else {
            selection.as_single()
        };
        Ok(Self {
            doc,
            selection,
            separator: separator.into(),
            multiple,
        })
    }
    pub(in crate::utf16) fn from_parts(
        doc: Text,
        selection: EditorSelection,
        config: &unit::StateConfig,
    ) -> Self {
        Self {
            doc,
            selection,
            separator: config.line_separator().into(),
            multiple: config.allow_multiple_selections(),
        }
    }
    pub(super) fn config(&self) -> unit::StateConfig {
        unit::StateConfig::new(&self.separator, self.multiple)
    }
    pub fn text(&self) -> &Text {
        &self.doc
    }
    pub fn selection(&self) -> &EditorSelection {
        &self.selection
    }
    pub fn slice_doc(&self, from: f64, to: Option<f64>) -> Vec<u16> {
        self.doc.slice_string(
            from,
            to,
            if self.separator.is_empty() {
                &[10]
            } else {
                &self.separator
            },
        )
    }
    pub fn from_json(s: &str, separator: &[u16], multiple: bool) -> Result<Self, Error> {
        let [Some(d), Some(sel)] = wire::fields(parse(s)?, ["doc", "selection"], INVALID)? else {
            return Err(Error::RangeError);
        };
        let doc = split_lines(&unit::read_json_string(d.get())?, separator)?;
        Self::new(
            doc.into(),
            EditorSelection::from_json(sel.get())?,
            separator,
            multiple,
        )
    }
    pub fn to_json(&self) -> Result<String, Error> {
        let mut out = String::from("{\"doc\":");
        unit::write_json_string(&mut out, self.slice_doc(0., None)).unwrap();
        out.push_str(",\"selection\":");
        out.push_str(&self.selection.to_json()?);
        out.push('}');
        Ok(out)
    }
    /// Apply the edit and map the selection with the default before affinity.
    pub fn apply(&self, changes: &ChangeSet) -> Result<Self, Error> {
        Ok(self.updated(changes, None)?.0)
    }
    pub(super) fn updated(
        &self,
        changes: &ChangeSet,
        explicit: Option<&EditorSelection>,
    ) -> Result<(Self, EditorSelection), Error> {
        self.updated_document(changes.apply(&self.doc)?, changes, explicit)
    }
    pub(super) fn updated_document(
        &self,
        doc: Text,
        changes: &ChangeSet,
        explicit: Option<&EditorSelection>,
    ) -> Result<(Self, EditorSelection), Error> {
        let proposed = match explicit {
            Some(s) => {
                validate(s, changes.desc().new_length())?;
                s.clone()
            }
            None => self.selection.map(changes.desc(), -1.)?,
        };
        let selection = if self.multiple {
            proposed.clone()
        } else {
            proposed.as_single()
        };
        Ok((
            Self {
                doc,
                selection,
                ..self.clone()
            },
            proposed,
        ))
    }
    pub fn to_checked(&self) -> Result<unit::EditorState, EditError> {
        let doc = self.doc.to_checked()?;
        unit::EditorState::new_with_config(
            unit::TextInput::Text(&doc),
            self.selection.to_checked()?,
            unit::StateConfig::new(&self.separator, self.multiple),
        )
    }
}
impl From<&unit::EditorState> for StateSnapshot {
    fn from(s: &unit::EditorState) -> Self {
        Self::from(&s.context())
    }
}

pub(super) fn validate(selection: &EditorSelection, length: f64) -> Result<(), Error> {
    // State checks the stored upper endpoint only, before asSingle.
    for r in selection.ranges() {
        if r.ok_or(Error::TypeError)?.to > length {
            return Err(Error::RangeError);
        }
    }
    Ok(())
}

impl From<&unit::StateContext<'_>> for StateSnapshot {
    fn from(s: &unit::StateContext<'_>) -> Self {
        Self {
            doc: s.text().clone().into(),
            selection: s.selection().into(),
            separator: s.line_separator().into(),
            multiple: s.allow_multiple_selections(),
        }
    }
}
