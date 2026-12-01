use std::sync::LazyLock;

use super::{HtmlAttributeSpec, HtmlCompletionConfig, HtmlTagSpec, schema};

pub(crate) struct CompletionSchema {
    pub(super) tags: Vec<Tag>,
    pub(super) globals: Vec<Attribute>,
}

pub(super) struct Tag {
    pub(super) name: Box<str>,
    pub(super) attributes: Vec<Attribute>,
    pub(super) children: Option<Box<[String]>>,
    pub(super) global_attrs: bool,
}

pub(super) struct Attribute {
    pub(super) name: Box<str>,
    pub(super) values: Option<Box<[String]>>,
}

pub(crate) static STOCK_SCHEMA: LazyLock<CompletionSchema> =
    LazyLock::new(|| CompletionSchema::new(HtmlCompletionConfig::default()));

impl CompletionSchema {
    pub(crate) fn new(config: HtmlCompletionConfig<'_>) -> Self {
        Self {
            tags: merge(schema::TAGS, config.extra_tags, |tag| tag.name)
                .into_iter()
                .map(Tag::from)
                .collect(),
            globals: merge(
                schema::GLOBAL_ATTRIBUTES,
                config.extra_global_attributes,
                |attr| attr.name,
            )
            .into_iter()
            .map(Attribute::from)
            .collect(),
        }
    }
}

impl From<HtmlTagSpec<'_>> for Tag {
    fn from(tag: HtmlTagSpec<'_>) -> Self {
        Self {
            name: tag.name.into(),
            attributes: merge(&[], tag.attributes, |attr| attr.name)
                .into_iter()
                .map(Attribute::from)
                .collect(),
            children: tag.children.map(own_strings),
            global_attrs: tag.global_attrs,
        }
    }
}

impl From<HtmlAttributeSpec<'_>> for Attribute {
    fn from(attr: HtmlAttributeSpec<'_>) -> Self {
        Self {
            name: attr.name.into(),
            values: attr.values.map(own_strings),
        }
    }
}

fn own_strings(values: &[&str]) -> Box<[String]> {
    values.iter().map(|&value| value.to_owned()).collect()
}

fn merge<'a, T: Copy>(base: &[T], extra: &[T], name: impl Fn(&T) -> &'a str) -> Vec<T> {
    let mut result = base.to_vec();
    for item in extra {
        if let Some(existing) = result.iter_mut().find(|value| name(value) == name(item)) {
            *existing = *item;
        } else {
            result.push(*item);
        }
    }
    // JavaScript enumerates array-index keys before the other object keys.
    result.sort_by_key(|value| {
        let key = name(value);
        key.parse::<u32>()
            .ok()
            .filter(|&index| index != u32::MAX && index.to_string() == key)
            .unwrap_or(u32::MAX)
    });
    result
}
