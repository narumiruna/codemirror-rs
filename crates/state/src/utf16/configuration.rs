//! Ordered configuration groups and compartments for unit-coordinate states.

use std::{
    collections::HashMap,
    fmt,
    sync::{Arc, LazyLock},
};

use crate::{
    ConfigurationError, Precedence,
    field_value::{Key, next_key},
};

use super::{
    EditorState, FieldRegistration, StateConfig, StateEffect, StateEffectType, facets::Provider,
};

/// A reusable slot in a lossless editor configuration.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Compartment(Key);

impl Compartment {
    pub fn new() -> Self {
        Self(next_key())
    }

    /// Install the slot with its initial content.
    pub fn of(&self, content: impl Into<Extension>) -> Extension {
        Extension::new(Kind::Compartment(self.0, content.into()))
    }

    /// Replace the slot's content, if it is present in the resulting root.
    pub fn reconfigure(&self, content: impl Into<Extension>) -> StateEffect {
        COMPARTMENT.of((self.0, content.into()))
    }

    /// Read this compartment in a Number editor without converting its geometry.
    pub fn get_numeric<'a>(&self, state: &'a super::numeric::EditorState) -> Option<&'a Extension> {
        state
            .configuration
            .layout
            .as_ref()?
            .compartments
            .get(&self.0)
    }

    /// Read the slot's current content. An uninstalled slot has no content.
    pub fn get<'a>(&self, state: &'a EditorState) -> Option<&'a Extension> {
        state
            .0
            .configuration
            .layout
            .as_ref()?
            .compartments
            .get(&self.0)
    }
}

impl Default for Compartment {
    fn default() -> Self {
        Self::new()
    }
}

struct Node {
    key: Key,
    kind: Kind,
}

enum Kind {
    Settings(StateConfig),
    Group(Vec<Extension>),
    Priority(Precedence, Extension),
    Compartment(Key, Extension),
    Field(FieldRegistration),
    Facet(Arc<Provider>),
}

/// A shareable group, slot, or set of lossless state settings. Clones share
/// the same identity. Register a group with [`EditorState::new_with_extensions`].
#[derive(Clone)]
pub struct Extension(Arc<Node>);

impl Extension {
    fn new(kind: Kind) -> Self {
        Self(Arc::new(Node {
            key: next_key(),
            kind,
        }))
    }

    pub(super) fn field(registration: FieldRegistration) -> Self {
        Self::new(Kind::Field(registration))
    }

    pub(super) fn facet(provider: Arc<Provider>) -> Self {
        Self::new(Kind::Facet(provider))
    }

    pub fn group(extensions: impl IntoIterator<Item = Extension>) -> Self {
        Self::new(Kind::Group(extensions.into_iter().collect()))
    }

    /// Sort this group earlier or later when combining settings. An inner
    /// precedence wrapper sets its own priority instead of inheriting this one.
    pub fn with_precedence(self, precedence: Precedence) -> Self {
        Self::new(Kind::Priority(precedence, self))
    }

    /// Replace root groups while keeping overrides for compartments still in
    /// the result. This discards earlier appends.
    pub fn reconfigure(self) -> StateEffect {
        RECONFIGURE.of(self)
    }

    /// Append this group to the root in transaction effect order.
    pub fn append(self) -> StateEffect {
        APPEND_CONFIG.of(self)
    }
}

impl Default for Extension {
    fn default() -> Self {
        Self::group([])
    }
}

impl From<StateConfig> for Extension {
    fn from(settings: StateConfig) -> Self {
        Self::new(Kind::Settings(settings))
    }
}

impl PartialEq for Extension {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Extension {}

impl fmt::Debug for Extension {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("Extension")
            .field(&self.0.key)
            .finish()
    }
}

enum ConfigChange<'a> {
    Replace(&'a Extension),
    Append(&'a Extension),
    Compartment(Key, &'a Extension),
}

impl<'a> ConfigChange<'a> {
    fn read(effect: &'a StateEffect) -> Option<Self> {
        if let Some(extension) = effect.get(&RECONFIGURE) {
            Some(Self::Replace(extension))
        } else if let Some(extension) = effect.get(&APPEND_CONFIG) {
            Some(Self::Append(extension))
        } else {
            effect
                .get(&COMPARTMENT)
                .map(|(key, extension)| Self::Compartment(*key, extension))
        }
    }
}

/// Replace the root configuration, discarding earlier appends.
pub static RECONFIGURE: LazyLock<StateEffectType<Extension>> = LazyLock::new(StateEffectType::new);
/// Append an extension to the current root configuration.
pub static APPEND_CONFIG: LazyLock<StateEffectType<Extension>> =
    LazyLock::new(StateEffectType::new);

static COMPARTMENT: LazyLock<StateEffectType<(Key, Extension)>> =
    LazyLock::new(StateEffectType::new);

#[derive(Clone, Debug, Eq, PartialEq)]
struct Layout {
    roots: Vec<Extension>,
    compartments: HashMap<Key, Extension>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Configuration {
    pub(super) settings: StateConfig,
    layout: Option<Arc<Layout>>,
}

impl Configuration {
    pub(super) fn from_settings(settings: StateConfig) -> Result<Self, ConfigurationError> {
        if settings
            .fields
            .iter()
            .any(|field| field.provides().is_some())
        {
            Self::from_extension(settings.into())
        } else {
            Ok(Self {
                settings,
                layout: None,
            })
        }
    }

    pub(super) fn from_extension(root: Extension) -> Result<Self, ConfigurationError> {
        Self::resolve(Layout {
            roots: vec![root],
            compartments: HashMap::new(),
        })
    }

    fn changes(effects: &[StateEffect]) -> impl Iterator<Item = ConfigChange<'_>> {
        effects.iter().filter_map(ConfigChange::read)
    }

    pub(super) fn has_changes(effects: &[StateEffect]) -> bool {
        Self::changes(effects).next().is_some()
    }

    pub(super) fn next(&self, effects: &[StateEffect]) -> Result<Option<Self>, ConfigurationError> {
        let mut changes = Self::changes(effects).peekable();
        if changes.peek().is_none() {
            return Ok(None);
        }
        let mut layout = self.layout.as_deref().cloned().unwrap_or_else(|| Layout {
            roots: vec![self.settings.clone().into()],
            compartments: HashMap::new(),
        });
        for change in changes {
            match change {
                ConfigChange::Replace(root) => {
                    layout.roots.clear();
                    layout.roots.push(root.clone());
                }
                ConfigChange::Append(root) => layout.roots.push(root.clone()),
                ConfigChange::Compartment(key, content) => {
                    layout.compartments.insert(key, content.clone());
                }
            }
        }
        Self::resolve(layout).map(Some)
    }

    fn resolve(mut layout: Layout) -> Result<Self, ConfigurationError> {
        let mut compiler = Compiler {
            previous: &layout.compartments,
            active: HashMap::new(),
            seen: HashMap::new(),
            buckets: Default::default(),
        };
        for extension in &layout.roots {
            compiler.visit(extension, Precedence::Default)?;
        }
        let mut settings = StateConfig::default();
        for entry in compiler.buckets.into_iter().flatten() {
            match entry {
                Entry::Node(node) => match &node.kind {
                    Kind::Settings(added) => settings.append_settings(added),
                    Kind::Facet(provider) => settings.add_provider(provider.clone()),
                    _ => unreachable!("only providers and settings are flattened as nodes"),
                },
                Entry::Field(field) | Entry::Initializer(field) => {
                    field.register(&mut settings.fields)
                }
            }
        }
        layout.compartments = compiler.active;
        // Keep roots when flattening any of them could remove precedence or
        // lose the source of a provided compartment.
        let structured = layout.roots.iter().any(|root| match &root.0.kind {
            Kind::Settings(added) => added.fields.iter().any(|field| field.provides().is_some()),
            _ => true,
        });
        Ok(Self {
            settings,
            layout: structured.then(|| Arc::new(layout)),
        })
    }
}

struct Compiler<'a> {
    previous: &'a HashMap<Key, Extension>,
    active: HashMap<Key, Extension>,
    seen: HashMap<Key, usize>,
    buckets: [Vec<Entry>; 5],
}

enum Entry {
    Node(Arc<Node>),
    Field(FieldRegistration),
    Initializer(FieldRegistration),
}

impl Entry {
    fn key(&self) -> Option<Key> {
        match self {
            Self::Node(node) => Some(node.key),
            Self::Field(field) => Some(field.key()),
            Self::Initializer(_) => None,
        }
    }
}

impl Compiler<'_> {
    fn prioritize(&mut self, key: Key, bucket: usize) -> (bool, bool) {
        let previous = self.seen.get(&key).copied();
        if let Some(old) = previous {
            if old <= bucket {
                return (false, false);
            }
            self.buckets[old].retain(|entry| entry.key() != Some(key));
        }
        self.seen.insert(key, bucket);
        (true, previous.is_some())
    }

    fn visit_field(
        &mut self,
        registration: &FieldRegistration,
        precedence: Precedence,
    ) -> Result<(), ConfigurationError> {
        let bucket = precedence as usize;
        let (field, init) = registration.registrations();
        if self.prioritize(field.key(), bucket).0 {
            self.buckets[bucket].push(Entry::Field(field));
            if let Some(provides) = registration.provides() {
                self.visit(provides, precedence)?;
            }
        }
        if let Some(init) = init {
            self.buckets[bucket].push(Entry::Initializer(init));
        }
        Ok(())
    }

    fn visit(
        &mut self,
        extension: &Extension,
        precedence: Precedence,
    ) -> Result<(), ConfigurationError> {
        let node = &extension.0;
        let bucket = precedence as usize;
        let (visit, moved) = self.prioritize(node.key, bucket);
        if !visit {
            return Ok(());
        }
        if moved && let Kind::Compartment(key, _) = &node.kind {
            self.active.remove(key);
        }
        match &node.kind {
            Kind::Settings(settings) => {
                self.buckets[bucket].push(Entry::Node(node.clone()));
                for field in &settings.fields {
                    self.visit_field(field, precedence)?;
                }
            }
            Kind::Field(field) => self.visit_field(field, precedence)?,
            Kind::Facet(provider) => {
                self.buckets[bucket].push(Entry::Node(node.clone()));
                if let Some(enabled) = &provider.definition.enables {
                    self.visit(enabled, Precedence::Default)?;
                }
            }
            Kind::Group(nodes) => {
                for child in nodes {
                    self.visit(child, precedence)?;
                }
            }
            Kind::Priority(precedence, child) => self.visit(child, *precedence)?,
            Kind::Compartment(key, initial) => {
                if self.active.contains_key(key) {
                    return Err(ConfigurationError::DuplicateCompartment);
                }
                let content = self.previous.get(key).unwrap_or(initial).clone();
                self.active.insert(*key, content.clone());
                self.visit(&content, precedence)?;
            }
        }
        Ok(())
    }
}
