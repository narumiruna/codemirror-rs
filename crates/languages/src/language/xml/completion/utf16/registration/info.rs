use super::{
    Attribute, CompletionSource, LocalAttribute, OwnedSchema, PickedCompletion, XmlSchema, source,
};
use crate::utf16::EditorState;
use std::{collections::HashMap, sync::Arc};

/// Schema entries that can supply completion metadata. Indices count entries
/// in declaration order. A named attribute uses its declared option.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum XmlInfoSlot {
    Element(usize),
    Attribute {
        element: Option<usize>,
        index: usize,
    },
    Value {
        element: Option<usize>,
        attribute: usize,
        index: usize,
    },
}

/// A trusted host callback for a selected schema option. The host chooses
/// the result type (for example, styled text or a pending information request).
pub type XmlInfoCallback<T> = Arc<dyn Fn(&EditorState, &PickedCompletion) -> T + Send + Sync>;

/// Completion and info handles for one schema. Queries and ranking never
/// invoke an info callback. The host requests it for the actual selected row.
pub struct XmlSchemaSource<T> {
    source: CompletionSource,
    // The source owns each indexed Arc for at least as long as the index.
    info: HashMap<usize, XmlInfoCallback<T>>,
}

impl<T> XmlSchemaSource<T> {
    pub fn completion_source(&self) -> CompletionSource {
        self.source.clone()
    }

    /// Install the stock XML worker, this source, and optional tag input.
    pub fn extension(&self, close_tags: bool) -> crate::utf16::Extension {
        super::install(self.completion_source(), close_tags)
    }

    /// Return None for generated unknown names, text choices, foreign
    /// options, and entries without a callback. Equal labels are not identity.
    pub fn info(&self, state: &EditorState, option: &Arc<PickedCompletion>) -> Option<T> {
        self.info
            .get(&(Arc::as_ptr(option) as usize))
            .map(|f| f(state, option))
    }
}

/// Compile the same options as `xml_schema_source` and bind optional host
/// info callbacks to their identities. A generated tag label inherits the
/// element callback. A quoted shared value retains its original option.
pub fn xml_schema_source_with_info<T>(
    schema: XmlSchema<'_>,
    mut callbacks: impl FnMut(XmlInfoSlot) -> Option<XmlInfoCallback<T>>,
) -> XmlSchemaSource<T> {
    let owned = OwnedSchema::new(schema);
    let mut info = HashMap::new();
    let mut bind = |slot, options: &[Arc<PickedCompletion>]| {
        if let Some(callback) = callbacks(slot) {
            for option in options {
                info.insert(Arc::as_ptr(option) as usize, callback.clone());
            }
        }
    };
    for (index, element) in owned.elements.iter().enumerate() {
        bind(XmlInfoSlot::Element(index), &element.tags);
    }
    let mut attr = |element, index, attr: &Attribute| {
        bind(
            XmlInfoSlot::Attribute { element, index },
            std::slice::from_ref(&attr.option),
        );
        for (i, value) in attr.values.iter().flatten().enumerate() {
            bind(
                XmlInfoSlot::Value {
                    element,
                    attribute: index,
                    index: i,
                },
                std::slice::from_ref(value),
            );
        }
    };
    for (i, a) in owned.attributes.iter().enumerate() {
        attr(None, i, a);
    }
    for (i, e) in owned.elements.iter().enumerate() {
        for (j, a) in e.attributes.iter().enumerate() {
            if let LocalAttribute::Inline(a) = a {
                attr(Some(i), j, a);
            }
        }
    }
    XmlSchemaSource {
        source: source(owned),
        info,
    }
}
