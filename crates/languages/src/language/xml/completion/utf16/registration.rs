use std::sync::Arc;

mod info;
pub use info::{XmlInfoCallback, XmlInfoSlot, XmlSchemaSource, xml_schema_source_with_info};

use crate::{
    LanguageData,
    autocomplete::utf16::{CompletionSource, CompletionSourceResult, PickedCompletion},
    language::xml::auto_close_tag_input_utf16,
    language_data::xml_language,
    utf16::Extension,
};

use super::{
    AttrSlot, Choice, TagLabel, XmlAttrSpec, XmlAttribute, XmlCompletion, XmlElementSpec,
    XmlSchema, XmlValue, attribute_completion, query, text_completion, value_completion,
};

/// Make a synchronous completion source that owns the supplied schema.
/// Schema options keep their identity across queries to this source. A closer
/// for a tag not in the schema is a new option each time.
/// Query published XML, including direct YAML bodies and Markdown code
/// overlays. For mounted XML, register this source as `autocomplete` with
/// `xml_language().utf16_data(...)`, without adding a whole-document XML
/// parser. This source does not install a parser or read a schema from the
/// document or file system.
pub fn xml_schema_source(schema: XmlSchema<'_>) -> CompletionSource {
    source(OwnedSchema::new(schema))
}

fn source(schema: OwnedSchema) -> CompletionSource {
    Arc::new(move |state, position, explicit| {
        schema.with_schema(|view| {
            Ok(query(state, position, explicit, view, |choice| {
                schema.pick(choice)
            })?
            .map(|result| {
                let validity = result.valid_for;
                CompletionSourceResult {
                    from: result.from,
                    to: result.to,
                    options: result.options.into(),
                    filter: true,
                    commit_characters: Vec::new(),
                    valid_for: Some(Arc::new(move |text, _, _| validity.matches_utf16(text))),
                }
            }))
        })
    })
}

/// Install the stock XML parser worker and one owned schema source. Initial
/// work targets 3,000 units. An edit can publish a partial tree. Tag input
/// and schema queries use that publication until the host delivers idle work.
/// This does not start a completion session.
pub fn xml_extension(schema: XmlSchema<'_>, close_tags: bool) -> Extension {
    install(xml_schema_source(schema), close_tags)
}

fn install(source: CompletionSource, close_tags: bool) -> Extension {
    let language = xml_language();
    Extension::group([
        language.stock_extension_utf16(),
        language.utf16_data(LanguageData::default().with("autocomplete", source)),
        if close_tags {
            auto_close_tag_input_utf16()
        } else {
            Extension::default()
        },
    ])
}

struct OwnedSchema {
    elements: Vec<Element>,
    attributes: Vec<Attribute>,
}

impl OwnedSchema {
    fn new(schema: XmlSchema<'_>) -> Self {
        let attributes: Vec<_> = schema
            .attributes
            .iter()
            .copied()
            .map(Attribute::new)
            .collect();
        let elements = schema
            .elements
            .iter()
            .map(|spec| {
                Element::new(spec, |name| {
                    schema
                        .declared_attribute(name)
                        .map(|i| attributes[i].option.clone())
                })
            })
            .collect();
        Self {
            elements,
            attributes,
        }
    }

    fn pick(&self, choice: Choice) -> Arc<PickedCompletion> {
        match choice {
            Choice::Tag(i, label) => self.elements[i].tags[label as usize].clone(),
            Choice::Text(element, i) => self.elements[element].text_content[i].clone(),
            Choice::Attribute(slot) => match slot {
                AttrSlot::Declared(i) => self.attributes[i].option.clone(),
                AttrSlot::Local(element, i) => match &self.elements[element].attributes[i] {
                    LocalAttribute::Named(option) => option.clone(),
                    LocalAttribute::Inline(attr) => attr.option.clone(),
                },
            },
            Choice::Value(slot, i) => {
                let attr = match slot {
                    AttrSlot::Declared(i) => &self.attributes[i],
                    AttrSlot::Local(element, i) => {
                        let LocalAttribute::Inline(attr) = &self.elements[element].attributes[i]
                        else {
                            unreachable!("selected inline values")
                        };
                        attr
                    }
                };
                attr.values.as_ref().expect("selected values")[i].clone()
            }
            Choice::UnknownClose(name, label) => pick(label.completion(name, None)),
        }
    }

    fn with_schema<R>(&self, query: impl FnOnce(XmlSchema<'_>) -> R) -> R {
        // Keep the borrowed query view in the same order as the owned slots.
        let elements = self
            .elements
            .iter()
            .map(ElementView::new)
            .collect::<Vec<_>>();
        let locals = elements
            .iter()
            .map(ElementView::attributes)
            .collect::<Vec<_>>();
        let specs = elements
            .iter()
            .zip(&locals)
            .map(|(element, attributes)| element.spec(attributes))
            .collect::<Vec<_>>();
        let attrs = self
            .attributes
            .iter()
            .map(AttributeView::new)
            .collect::<Vec<_>>();
        let globals = attrs.iter().map(AttributeView::spec).collect::<Vec<_>>();
        query(XmlSchema {
            elements: &specs,
            attributes: &globals,
        })
    }
}

fn pick(option: XmlCompletion<'_>) -> Arc<PickedCompletion> {
    Arc::new(PickedCompletion::from(&option.as_completion()))
}

struct Element {
    tags: [Arc<PickedCompletion>; TagLabel::ALL.len()],
    children: Option<Vec<Vec<u16>>>,
    text_content: Vec<Arc<PickedCompletion>>,
    top: bool,
    attributes: Vec<LocalAttribute>,
}

impl Element {
    fn new(
        spec: &XmlElementSpec<'_>,
        declared: impl Fn(&[u16]) -> Option<Arc<PickedCompletion>>,
    ) -> Self {
        Self {
            tags: TagLabel::ALL.map(|tag| pick(tag.completion(spec.name, spec.completion))),
            children: spec
                .children
                .map(|names| names.iter().map(|name| name.to_vec()).collect()),
            text_content: spec
                .text_content
                .iter()
                .map(|label| pick(text_completion(label)))
                .collect(),
            top: spec.top,
            attributes: spec
                .attributes
                .iter()
                .map(|attr| match *attr {
                    XmlAttribute::Named(name) => {
                        LocalAttribute::Named(declared(name).unwrap_or_else(|| {
                            pick(attribute_completion(XmlAttrSpec {
                                name,
                                ..XmlAttrSpec::default()
                            }))
                        }))
                    }
                    XmlAttribute::Inline(spec) => LocalAttribute::Inline(Attribute::new(spec)),
                })
                .collect(),
        }
    }
}

struct Attribute {
    option: Arc<PickedCompletion>,
    values: Option<Vec<Arc<PickedCompletion>>>,
    global: bool,
}

enum LocalAttribute {
    Named(Arc<PickedCompletion>),
    Inline(Attribute),
}

impl Attribute {
    fn new(spec: XmlAttrSpec<'_>) -> Self {
        Self {
            option: pick(attribute_completion(spec)),
            values: spec.values.map(|values| {
                values
                    .iter()
                    .copied()
                    .map(|value| match value {
                        XmlValue::Shared(item) if item.label.first() == Some(&super::QUOTE) => {
                            item.clone()
                        }
                        other => pick(value_completion(other)),
                    })
                    .collect()
            }),
            global: spec.global,
        }
    }
}

struct AttributeView<'a> {
    attribute: &'a Attribute,
    values: Option<Vec<XmlValue<'a>>>,
}

impl<'a> AttributeView<'a> {
    fn new(attribute: &'a Attribute) -> Self {
        let values = attribute.values.as_ref().map(|values| {
            values
                .iter()
                .map(|item| XmlValue::Completion(item.as_completion()))
                .collect()
        });
        Self { attribute, values }
    }

    fn spec(&self) -> XmlAttrSpec<'_> {
        XmlAttrSpec {
            name: &self.attribute.option.label,
            values: self.values.as_deref(),
            global: self.attribute.global,
            completion: Some(self.attribute.option.as_completion()),
        }
    }
}

struct ElementView<'a> {
    element: &'a Element,
    children: Option<Vec<&'a [u16]>>,
    text_content: Vec<&'a [u16]>,
    local: Vec<Option<AttributeView<'a>>>,
}

impl<'a> ElementView<'a> {
    fn new(element: &'a Element) -> Self {
        Self {
            element,
            children: element
                .children
                .as_ref()
                .map(|names| names.iter().map(Vec::as_slice).collect()),
            text_content: element
                .text_content
                .iter()
                .map(|item| item.label.as_slice())
                .collect(),
            local: element
                .attributes
                .iter()
                .map(|attr| match attr {
                    LocalAttribute::Named(_) => None,
                    LocalAttribute::Inline(spec) => Some(AttributeView::new(spec)),
                })
                .collect(),
        }
    }

    fn attributes(&self) -> Vec<XmlAttribute<'_>> {
        self.element
            .attributes
            .iter()
            .zip(&self.local)
            .map(|(attr, local)| match attr {
                LocalAttribute::Named(option) => XmlAttribute::Named(&option.label),
                LocalAttribute::Inline(_) => {
                    XmlAttribute::Inline(local.as_ref().expect("inline view").spec())
                }
            })
            .collect()
    }

    fn spec<'s>(&'s self, attributes: &'s [XmlAttribute<'s>]) -> XmlElementSpec<'s> {
        let option = &self.element.tags[TagLabel::Name as usize];
        XmlElementSpec {
            name: &option.label,
            children: self.children.as_deref(),
            text_content: &self.text_content,
            top: self.element.top,
            attributes,
            completion: Some(option.as_completion()),
        }
    }
}
