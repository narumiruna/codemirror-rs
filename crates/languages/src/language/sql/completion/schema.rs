use std::{borrow::Borrow, collections::HashMap, sync::Arc};

use crate::autocomplete::session::{CompletionItem, SourceResult};

use super::{
    super::{SqlDialectSpec, SqlDocument},
    context::Context,
    object_key_order, word,
};

/// One column completion or an explicit option with its own metadata.
#[derive(Clone, Debug)]
pub enum SqlSchemaOption<T = CompletionItem, K = String> {
    Name(K),
    Item(Box<T>),
}

impl<T> From<&str> for SqlSchemaOption<T> {
    fn from(name: &str) -> Self {
        Self::Name(name.to_owned())
    }
}

impl<T> From<Vec<u16>> for SqlSchemaOption<T, Vec<u16>> {
    fn from(name: Vec<u16>) -> Self {
        Self::Name(name)
    }
}

impl From<CompletionItem> for SqlSchemaOption {
    fn from(item: CompletionItem) -> Self {
        Self::Item(Box::new(item))
    }
}

type NamespaceEntry<T, K> = (K, SqlNamespace<T, K>);

/// The contents of one schema level. `Namespaces` entries retain their order
/// except for array-index keys, which come first in numeric order. In a key,
/// `.` separates levels and `\.` represents a literal dot.
#[derive(Clone, Debug)]
pub enum SqlNamespace<T = CompletionItem, K = String> {
    Completions(Vec<SqlSchemaOption<T, K>>),
    Namespaces(Vec<NamespaceEntry<T, K>>),
    WithSelf {
        completion: Box<T>,
        children: Box<SqlNamespace<T, K>>,
    },
}

/// Schema source inputs. The dialect controls generated identifier quoting;
/// the document supplies the actual syntax tree. Use the same dialect for both.
#[derive(Debug)]
pub struct SqlSchemaConfig<'a, T = CompletionItem, N: ?Sized + ToOwned = str> {
    /// Use identifier delimiters that fit in one UTF-16 code unit.
    pub dialect: SqlDialectSpec<'a>,
    /// Enable schema completion and supply the root level.
    pub schema: Option<&'a SqlNamespace<T, N::Owned>>,
    /// Make the named schema's options available at the root.
    pub default_schema: Option<&'a N>,
    /// Make the named table's options available at the root.
    pub default_table: Option<&'a N>,
    /// Extra options for tables, supported for compatibility with CodeMirror.
    pub tables: &'a [T],
    /// Extra options for schemas, supported for compatibility with CodeMirror.
    pub schemas: &'a [T],
}

impl<T, N: ?Sized + ToOwned> Copy for SqlSchemaConfig<'_, T, N> {}
impl<T, N: ?Sized + ToOwned> Clone for SqlSchemaConfig<'_, T, N> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T, N: ?Sized + ToOwned> Default for SqlSchemaConfig<'_, T, N> {
    fn default() -> Self {
        Self {
            dialect: Default::default(),
            schema: None,
            default_schema: None,
            default_table: None,
            tables: &[],
            schemas: &[],
        }
    }
}

/// A compiled schema completion source. It does not borrow the input schema.
#[derive(Clone, Debug, Default)]
pub struct SqlSchemaCompletionSource(Schema<Options>);

#[derive(Clone, Debug, Default)]
pub(super) struct Schema<T> {
    top: Option<Arc<Level<T>>>,
    default_schema: Option<Vec<u16>>,
    default_table: Option<Vec<u16>>,
}

type Options = Arc<[CompletionItem]>;

/// Build a byte source from Rust strings. Its names and labels can represent
/// Unicode scalars, not isolated surrogate units. Without a schema it declines.
/// With a schema the first delimiter must fit in one UTF-16 unit; use
/// `try_schema_completion_source` to reject an invalid delimiter without a panic.
pub fn schema_completion_source(config: SqlSchemaConfig<'_>) -> SqlSchemaCompletionSource {
    try_schema_completion_source(config)
        .expect("non-scalar SQL identifier quote: use the unit source")
}

/// Reject an opening quote that is only the first half of a supplementary
/// character. SQL uses identifierQuotes[0], not its first Unicode scalar.
pub fn try_schema_completion_source(
    config: SqlSchemaConfig<'_>,
) -> Option<SqlSchemaCompletionSource> {
    if config.schema.is_none() {
        return Some(SqlSchemaCompletionSource::default());
    }
    let first = config
        .dialect
        .identifier_quotes
        .encode_utf16()
        .next()
        .unwrap_or(34);
    let quote = char::from_u32(u32::from(first))?;
    Some(SqlSchemaCompletionSource(compile_schema(
        config,
        |s| s.encode_utf16().collect(),
        |o: &CompletionItem| o.label.encode_utf16().collect(),
        |item| match item {
            SchemaItem::Explicit(item) => *item,
            SchemaItem::Name(label, kind) => {
                // The byte config only supplies strings; path separators are ASCII.
                let mut item = named(
                    String::from_utf16(&label).expect("String schema name"),
                    kind,
                );
                if needs_quotes(&label, config.dialect.case_insensitive_identifiers) {
                    item.insert = Some(format!("{quote}{}{}", item.label, closing_quote(quote)));
                }
                item
            }
        },
    )))
}

#[derive(Clone)]
struct Entry<T> {
    label: Vec<u16>,
    option: T,
}

pub(super) fn compile_schema<I: Clone, T: Clone, N: ?Sized + ToOwned>(
    config: SqlSchemaConfig<'_, I, N>,
    units: fn(&N) -> Vec<u16>,
    label: impl Fn(&T) -> Vec<u16>,
    option: impl Fn(SchemaItem<I>) -> T,
) -> Schema<Arc<[T]>> {
    let build = |item| {
        let option = option(item);
        Entry {
            label: label(&option),
            option,
        }
    };
    let default_schema = config
        .default_schema
        .map(units)
        .filter(|name| !name.is_empty());
    let default_table = config
        .default_table
        .map(units)
        .filter(|name| !name.is_empty());
    let top = config.schema.map(|schema| {
        let mut level = Level::default();
        if let Some(name) = &default_schema {
            level.child(name, &build);
        }
        level.add_namespace(schema, units, &build);
        let tables = config.tables.iter().map(SchemaItem::explicit).map(&build);
        if let Some(name) = &default_schema {
            level.child(name, &build).extend(tables);
        } else {
            level.extend(tables);
        }
        level.extend(config.schemas.iter().map(SchemaItem::explicit).map(&build));
        if let Some(name) = &default_schema {
            level.extend(level.children[name].list.clone());
        }
        if let Some(name) = &default_table {
            let scope = if let Some(schema) = &default_schema {
                level.child(schema, &build)
            } else {
                &mut level
            };
            let columns = scope.child(name, &build).list.clone();
            level.extend(columns);
        }
        Arc::new(level.freeze())
    });
    Schema {
        top,
        default_schema,
        default_table,
    }
}

impl<T> Schema<T> {
    pub(super) fn is_enabled(&self) -> bool {
        self.top.is_some()
    }

    // Look up each path component exactly, trying the configured defaults
    // only when the current level does not contain it.
    pub(super) fn options_for(
        &self,
        parents: impl IntoIterator<Item = impl AsRef<[u16]>>,
    ) -> Option<(&T, bool)> {
        let top = self.top.as_deref()?;
        let default_schema = self.default_schema.as_ref().map(|name| &top.children[name]);
        let default_table = default_schema
            .zip(self.default_table.as_ref())
            .map(|(scope, name)| &scope.children[name]);
        let mut level = top;
        for name in parents {
            loop {
                if let Some(child) = level.children.get(name.as_ref()) {
                    level = child;
                    break;
                }
                level = if std::ptr::eq(level, top) {
                    default_schema?
                } else if default_schema.is_some_and(|scope| std::ptr::eq(level, scope)) {
                    default_table?
                } else {
                    return None;
                };
            }
        }
        Some((&level.list, std::ptr::eq(level, top)))
    }
}

impl SqlSchemaCompletionSource {
    pub(super) fn is_enabled(&self) -> bool {
        self.0.is_enabled()
    }

    /// Return unfiltered options and their replacement range at a valid UTF-8
    /// byte position. Qualified names and aliases use LF for logical line
    /// breaks. Invalid syntax uses the native parser's recovery tree.
    pub fn complete(
        &self,
        doc: &SqlDocument,
        position: usize,
        explicit: bool,
    ) -> Option<SourceResult> {
        if !self.is_enabled() {
            return None;
        }
        let context = Context::at(doc, position)?;
        if context.empty && !explicit {
            return None;
        }
        let mut parents = context.parents.as_slice();
        if let [parent] = parents
            && let Some((_, path)) = context.aliases.iter().find(|(name, _)| name == parent)
        {
            parents = path;
        }
        let (options, at_root) = self
            .0
            .options_for(parents.iter().map(|p| p.encode_utf16().collect::<Vec<_>>()))?;
        let aliases = if at_root {
            context.aliases.as_slice()
        } else {
            &[]
        };
        let with_aliases = || {
            options.iter().cloned().chain(
                aliases
                    .iter()
                    .map(|(name, _)| named(name.as_ref(), "constant")),
            )
        };
        if let Some(open) = context.quoted {
            let close = closing_quote(open);
            let options: Options = with_aliases()
                .map(|mut item| {
                    if !item.label.starts_with(open) {
                        item.label = format!("{open}{}{close}", item.label);
                    }
                    item.insert = None;
                    item
                })
                .collect();
            let mut result = SourceResult::new(context.from, options)
                .with_valid_for(|text, _, _| quoted_span(text));
            if doc.text().as_str()[position..].starts_with(close) {
                result.to = Some(position + close.len_utf8());
            }
            Some(result)
        } else {
            let options = if aliases.is_empty() {
                options.clone()
            } else {
                with_aliases().collect()
            };
            Some(
                SourceResult::new(context.from, options)
                    .with_valid_for(|text, _, _| text.encode_utf16().all(word)),
            )
        }
    }
}

fn quoted_span(text: &str) -> bool {
    let text = text.strip_prefix(['`', '\'', '"', '[']).unwrap_or(text);
    let text = text.strip_suffix(['`', '\'', '"', ']']).unwrap_or(text);
    text.encode_utf16().all(word)
}

fn closing_quote(open: char) -> char {
    if open == '[' { ']' } else { open }
}

fn named(label: impl Into<String>, kind: &str) -> CompletionItem {
    let mut item = CompletionItem::new(label);
    item.kind = Some(kind.to_owned());
    item
}

pub(super) fn needs_quotes(label: &[u16], ignore_case: bool) -> bool {
    let letter = |unit: u16| {
        u8::try_from(unit).is_ok_and(|b| {
            b == b'_' || b.is_ascii_lowercase() || ignore_case && b.is_ascii_uppercase()
        })
    };
    let mut units = label.iter().copied();
    !units.next().is_some_and(letter) || !units.all(|u| letter(u) || matches!(u, 48..=57))
}

#[derive(Clone, Debug)]
pub(super) enum SchemaItem<I> {
    Name(Vec<u16>, &'static str),
    Explicit(Box<I>),
}

impl<I: Clone> SchemaItem<I> {
    fn explicit(item: &I) -> Self {
        Self::Explicit(Box::new(item.clone()))
    }
}

#[derive(Clone, Debug, Default)]
struct Level<T> {
    list: T,
    children: HashMap<Vec<u16>, Level<T>>,
}

impl<T: Clone> Level<Vec<Entry<T>>> {
    fn child<I>(&mut self, name: &[u16], build: &impl Fn(SchemaItem<I>) -> Entry<T>) -> &mut Self {
        self.children.entry(name.to_owned()).or_insert_with(|| {
            if !name.is_empty() && !self.list.iter().any(|item| item.label == name) {
                self.list
                    .push(build(SchemaItem::Name(name.to_owned(), "type")));
            }
            Self::default()
        })
    }

    fn extend(&mut self, options: impl IntoIterator<Item = Entry<T>>) {
        for option in options {
            if let Some(existing) = self.list.iter_mut().find(|item| item.label == option.label) {
                *existing = option;
            } else {
                self.list.push(option);
            }
        }
    }

    fn add_namespace<I: Clone, N: ?Sized + ToOwned>(
        &mut self,
        namespace: &SqlNamespace<I, N::Owned>,
        units: fn(&N) -> Vec<u16>,
        build: &impl Fn(SchemaItem<I>) -> Entry<T>,
    ) {
        match namespace {
            SqlNamespace::Completions(options) => self.extend(options.iter().map(|option| {
                build(match option {
                    SqlSchemaOption::Name(name) => {
                        SchemaItem::Name(units(name.borrow()), "property")
                    }
                    SqlSchemaOption::Item(item) => SchemaItem::Explicit(item.clone()),
                })
            })),
            SqlNamespace::Namespaces(entries) => self.add_namespaces(entries, units, build),
            SqlNamespace::WithSelf { children, .. } => self.add_namespace(children, units, build),
        }
    }

    fn add_namespaces<I: Clone, N: ?Sized + ToOwned>(
        &mut self,
        entries: &[NamespaceEntry<I, N::Owned>],
        units: fn(&N) -> Vec<u16>,
        build: &impl Fn(SchemaItem<I>) -> Entry<T>,
    ) {
        // A repeated object key keeps its position but uses its last value.
        let mut values = HashMap::new();
        for (index, (key, children)) in entries.iter().enumerate() {
            values
                .entry(units(key.borrow()))
                .or_insert((index, children))
                .1 = children;
        }
        let mut ordered: Vec<_> = values.into_iter().collect();
        ordered.sort_by_cached_key(|(key, (index, _))| {
            (object_key_order(key.iter().copied()), *index)
        });
        for (name, (_, mut children)) in ordered {
            let mut item = None;
            if let SqlNamespace::WithSelf {
                completion,
                children: inner,
            } = children
            {
                item = Some(completion);
                children = inner;
            }
            let mut level = &mut *self;
            let parts = namespace_path(&name);
            for (index, part) in parts.iter().enumerate() {
                if index == parts.len() - 1
                    && let Some(item) = item
                {
                    level.extend([build(SchemaItem::Explicit(item.clone()))]);
                }
                level = level.child(part, build);
            }
            level.add_namespace(children, units, build);
        }
    }

    fn freeze(self) -> Level<Arc<[T]>> {
        Level {
            list: self.list.into_iter().map(|entry| entry.option).collect(),
            children: self
                .children
                .into_iter()
                .map(|(key, level)| (key, level.freeze()))
                .collect(),
        }
    }
}

fn namespace_path(name: &[u16]) -> Vec<Vec<u16>> {
    let mut result = Vec::new();
    let mut part = Vec::new();
    let mut units = name.iter().copied().peekable();
    let dot = u16::from(b'.');
    while let Some(unit) = units.next() {
        if unit == dot || unit == 0 {
            result.push(std::mem::take(&mut part));
        } else if unit == u16::from(b'\\') && units.next_if_eq(&dot).is_some() {
            part.push(dot);
        } else {
            part.push(unit);
        }
    }
    result.push(part);
    result
}
