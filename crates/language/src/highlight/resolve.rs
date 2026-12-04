use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

use codemirror_state::extension::FacetId;

use crate::{LanguageId, LanguageRootId};

mod shared_root;
pub use shared_root::{HighlightPaintRoot, PaintModule};

use super::{
    Color, HighlightProperties, HighlightTag, TagKey, TagModifier, TextDecoration,
    TextDecorationColor, TextDecorationStyle, TextDecorationThickness, modifiers::ModifierPattern,
};

/// A native tag selector. `new` matches named tags. Use `From<&HighlightTag>`
/// to match a custom definition, independently of its name. A more specific
/// tag can fall back to this selector.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HighlightSelector<'a> {
    key: TagKey<'a>,
    modifiers: ModifierPattern<'a>,
}

impl<'a> HighlightSelector<'a> {
    pub const fn new(name: &'a str) -> Self {
        Self {
            key: TagKey::Named(name),
            modifiers: ModifierPattern::EMPTY,
        }
    }

    #[must_use]
    pub const fn with_modifier(mut self, modifier: TagModifier) -> Self {
        self.modifiers.standard |= modifier.bit();
        self
    }
}

impl<'a> From<&'a HighlightTag> for HighlightSelector<'a> {
    fn from(tag: &'a HighlightTag) -> Self {
        Self {
            key: tag.key(),
            modifiers: tag.modifiers.pattern(),
        }
    }
}

/// Explicit resets for competing highlight declarations on the same span.
/// A `false` field does not declare a reset.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct HighlightResets {
    /// Set font weight to normal.
    pub normal_weight: bool,
    /// Set font style to normal.
    pub normal_style: bool,
    /// Clear the decoration line. Does not set the other decoration properties.
    pub no_decoration: bool,
}

impl HighlightResets {
    pub const NONE: Self = Self {
        normal_weight: false,
        normal_style: false,
        no_decoration: false,
    };
}

/// Native declarations shared by one or more tag selectors. Construct a
/// rule with [`Self::new`] and add explicit resets with [`Self::with_resets`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HighlightRule<'a> {
    pub selectors: &'a [HighlightSelector<'a>],
    /// Property values before explicit resets. `false` and `None` are unset.
    pub properties: HighlightProperties,
    resets: HighlightResets,
}

impl<'a> HighlightRule<'a> {
    pub const fn new(
        selectors: &'a [HighlightSelector<'a>],
        properties: HighlightProperties,
    ) -> Self {
        Self {
            selectors,
            properties,
            resets: HighlightResets::NONE,
        }
    }

    /// Declare resets that override the corresponding values in `properties`.
    #[must_use]
    pub const fn with_resets(mut self, resets: HighlightResets) -> Self {
        self.resets = resets;
        self
    }
}

/// Appearance used to select active styles.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HighlightTheme {
    Light,
    Dark,
}

/// Scope information for a parsed span. For languages with configured
/// node-type rows this also identifies the root and its effective data facet.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HighlightContext {
    language: LanguageId,
    node_type: Option<LanguageRootId>,
    data_facet: Option<FacetId>,
}

impl HighlightContext {
    /// Create a context with no root or data facet.
    pub const fn new(language: LanguageId) -> Self {
        Self {
            language,
            node_type: None,
            data_facet: None,
        }
    }

    pub const fn language(self) -> LanguageId {
        self.language
    }

    /// Set the current root's identity and effective data facet.
    #[must_use]
    pub const fn with_root(mut self, root: LanguageRootId, facet: Option<FacetId>) -> Self {
        self.node_type = Some(root);
        self.data_facet = facet;
        self
    }
}

/// An ordered set of native syntax highlight rules for one span.
///
/// This resolves foreground, bold, italic, and the line, style, color, and
/// thickness of a single text decoration. It does not generate CSS classes or
/// traverse a syntax tree. [`HighlightResets`] cancel competing highlight
/// declarations on this span only. A winning reset is returned as `false` or
/// `None`, like an unset property. It does not reset the host's base style.
#[derive(Clone, Copy, Debug)]
pub struct HighlightStyle<'a> {
    identity: StyleIdentity,
    rules: &'a [HighlightRule<'a>],
    scope: Option<Scope<'a>>,
    all: HighlightProperties,
    all_resets: HighlightResets,
    theme: Option<HighlightTheme>,
}

#[derive(Clone, Copy, Debug)]
enum StyleIdentity {
    Runtime(usize),
    Static(&'static AtomicU8),
}

impl PartialEq for StyleIdentity {
    fn eq(&self, other: &Self) -> bool {
        match (*self, *other) {
            (Self::Runtime(a), Self::Runtime(b)) => a == b,
            (Self::Static(a), Self::Static(b)) => std::ptr::eq(a, b),
            _ => false,
        }
    }
}

impl Eq for HighlightStyle<'_> {}

impl PartialEq for HighlightStyle<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.rules == other.rules && self.same_configuration(other)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Scope<'a> {
    Tag(&'a HighlightTag),
    Language(LanguageId),
    Facet(FacetId, Option<LanguageId>),
    NodeType(LanguageRootId, Option<LanguageId>),
}

#[derive(Clone, Copy)]
enum ScopeInput<'a> {
    Tag(Option<&'a HighlightTag>),
    Parsed(Option<HighlightContext>),
}

impl Scope<'_> {
    fn matches(self, input: ScopeInput<'_>) -> bool {
        match (self, input) {
            (Self::Tag(scope), ScopeInput::Tag(Some(tag))) => scope == tag,
            (Self::Language(scope), ScopeInput::Parsed(Some(context))) => scope == context.language,
            (Self::Facet(scope, language), ScopeInput::Parsed(Some(context))) => {
                Some(scope) == context.data_facet
                    && language.is_none_or(|id| id == context.language)
            }
            (Self::NodeType(scope, language), ScopeInput::Parsed(Some(context))) => {
                Some(scope) == context.node_type && language.is_none_or(|id| id == context.language)
            }
            _ => false,
        }
    }
}

impl<'a> HighlightStyle<'a> {
    /// Create a distinct style definition, even if its rules equal or share
    /// storage with the rules of another style. Copies retain this identity.
    /// For a constant definition, use [`crate::static_highlight_style!`].
    pub fn define(rules: &'a [HighlightRule<'a>]) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .expect("highlight style identities exhausted");
        Self::new(rules, StyleIdentity::Runtime(id))
    }

    #[doc(hidden)]
    pub const fn define_static(rules: &'a [HighlightRule<'a>], key: &'static AtomicU8) -> Self {
        Self::new(rules, StyleIdentity::Static(key))
    }

    const fn new(rules: &'a [HighlightRule<'a>], identity: StyleIdentity) -> Self {
        Self {
            identity,
            rules,
            scope: None,
            all: HighlightProperties::EMPTY,
            all_resets: HighlightResets::NONE,
            theme: None,
        }
    }

    fn same_configuration(&self, other: &Self) -> bool {
        self.scope == other.scope
            && self.all == other.all
            && self.all_resets == other.all_resets
            && self.theme == other.theme
    }

    fn same_definition(&self, other: &Self) -> bool {
        self.identity == other.identity
            && self.same_configuration(other)
            && (std::ptr::eq(self.rules, other.rules) || self.rules == other.rules)
    }

    fn active_in(&self, theme: HighlightTheme) -> bool {
        self.theme.is_none_or(|value| value == theme)
    }

    /// Check whether both styles refer to the same nonempty slice of rules.
    /// This checks storage, not rule values or other style settings. Use a
    /// named static array when the rule storage must have a unique address.
    #[must_use]
    pub fn shares_rule_storage_with(&self, other: &Self) -> bool {
        !self.rules.is_empty() && std::ptr::eq(self.rules, other.rules)
    }

    /// Restrict this style to a matching caller-supplied scope tag (including
    /// its modifiers). The scope is separate from the span's token tags.
    /// The host supplies the tag for the current syntax region; matching uses
    /// value equality, not parser or node-type identity.
    #[must_use]
    pub const fn with_scope(mut self, scope: &'a HighlightTag) -> Self {
        self.scope = Some(Scope::Tag(scope));
        self
    }

    /// Restrict this style to the given language and variant. This replaces
    /// the previous scope. Use [`highlighting_for_language`] or
    /// [`highlighting_for_context`] to resolve it.
    #[must_use]
    pub const fn with_language_scope(mut self, language: LanguageId) -> Self {
        self.scope = Some(Scope::Language(language));
        self
    }

    /// Restrict this style to a root with this effective data facet. The
    /// match uses facet identity, not the name or defaults. This replaces
    /// the previous scope. Use [`highlighting_for_context`] to resolve it.
    #[must_use]
    pub fn with_data_facet_scope(mut self, facet: impl Into<FacetId>) -> Self {
        self.scope = Some(Scope::Facet(facet.into(), None));
        self
    }

    /// Restrict this style to an exact root row, not its grammar or term ID.
    /// This replaces the previous scope. Use [`highlighting_for_context`]
    /// to resolve it.
    #[must_use]
    pub fn with_node_type_scope(mut self, root: impl Into<LanguageRootId>) -> Self {
        self.scope = Some(Scope::NodeType(root.into(), None));
        self
    }

    /// Restrict this style to a language with this effective data facet.
    /// This replaces the previous scope. Use [`highlighting_for_context`]
    /// to resolve it.
    #[must_use]
    pub fn with_language_facet_scope(
        mut self,
        language: LanguageId,
        facet: impl Into<FacetId>,
    ) -> Self {
        self.scope = Some(Scope::Facet(facet.into(), Some(language)));
        self
    }

    /// Restrict this style to a language and an exact root identity. This
    /// replaces the previous scope. Use [`highlighting_for_context`] to
    /// resolve it.
    #[must_use]
    pub fn with_language_node_type_scope(
        mut self,
        language: LanguageId,
        root: impl Into<LanguageRootId>,
    ) -> Self {
        self.scope = Some(Scope::NodeType(root.into(), Some(language)));
        self
    }

    /// Set properties for every span in scope, including spans with no tags.
    /// Declarations from matching rules take precedence.
    #[must_use]
    pub const fn with_all(mut self, properties: HighlightProperties) -> Self {
        self.all = properties;
        self
    }

    /// Declare resets for every span in scope, including spans with no tags.
    /// These override the corresponding values set by [`Self::with_all`].
    /// Declarations from matching rules take precedence.
    #[must_use]
    pub const fn with_all_resets(mut self, resets: HighlightResets) -> Self {
        self.all_resets = resets;
        self
    }

    /// Restrict this style to one appearance when used as an active layer.
    #[must_use]
    pub const fn with_theme(mut self, theme: HighlightTheme) -> Self {
        self.theme = Some(theme);
        self
    }

    /// Resolve one span without layer or appearance selection. For each tag,
    /// use the most specific rule from its definition or name and its
    /// ancestors. For identical selectors the last rule
    /// wins as a whole. Across separately matched tags the later rule wins
    /// for each property it sets.
    #[must_use]
    pub fn resolve(
        &self,
        tags: &[HighlightTag],
        scope: Option<&HighlightTag>,
    ) -> HighlightProperties {
        self.resolve_in(tags, ScopeInput::Tag(scope)).properties()
    }

    fn resolve_in(&self, tags: &[HighlightTag], input: ScopeInput<'_>) -> Declarations {
        if self.scope.is_some_and(|scope| !scope.matches(input)) {
            return Declarations::default();
        }
        let mut foreground = None;
        let mut bold = None;
        let mut italic = None;
        let mut decoration = None;
        let mut decoration_style = None;
        let mut decoration_color = None;
        let mut decoration_thickness = None;
        for tag in tags {
            let Some(index) = self.matching_rule(tag) else {
                continue;
            };
            let rule = self.rules[index];
            let declarations = Declarations::new(rule.properties, rule.resets);
            keep_later(&mut foreground, index, declarations.foreground);
            keep_later(&mut bold, index, declarations.bold);
            keep_later(&mut italic, index, declarations.italic);
            keep_later(&mut decoration, index, declarations.text_decoration);
            keep_later(
                &mut decoration_style,
                index,
                declarations.text_decoration_style,
            );
            keep_later(
                &mut decoration_color,
                index,
                declarations.text_decoration_color,
            );
            keep_later(
                &mut decoration_thickness,
                index,
                declarations.text_decoration_thickness,
            );
        }
        let mut style = Declarations::new(self.all, self.all_resets);
        style.apply(Declarations {
            foreground: foreground.map(|(_, value)| value),
            bold: bold.map(|(_, value)| value),
            italic: italic.map(|(_, value)| value),
            text_decoration: decoration.map(|(_, value)| value),
            text_decoration_style: decoration_style.map(|(_, value)| value),
            text_decoration_color: decoration_color.map(|(_, value)| value),
            text_decoration_thickness: decoration_thickness.map(|(_, value)| value),
        });
        style
    }

    fn matching_rule(&self, tag: &HighlightTag) -> Option<usize> {
        let selector = HighlightSelector::from(tag);
        let tag_modifiers = selector.modifiers;
        let mut parents = tag.parent_keys();
        let mut key = Some(selector.key);
        while let Some(base) = key {
            let mut best = None;
            for (index, rule) in self.rules.iter().enumerate().rev() {
                for selector in rule.selectors {
                    let modifiers = selector.modifiers;
                    if selector.key != base || !modifiers.is_subset_of(tag_modifiers) {
                        continue;
                    }
                    if modifiers == tag_modifiers {
                        return Some(index);
                    }
                    if best
                        .is_none_or(|(previous, _)| modifiers.compare_specificity(previous).is_gt())
                    {
                        best = Some((modifiers, index));
                    }
                }
            }
            if let Some((_, index)) = best {
                return Some(index);
            }
            key = match base {
                TagKey::Named(name) => parent_tag(name)
                    .map(TagKey::Named)
                    .or_else(|| parents.next()),
                TagKey::Defined(_) => parents.next(),
            };
        }
        None
    }
}

fn keep_later<T>(best: &mut Option<(usize, T)>, index: usize, value: Option<T>) {
    if let Some(value) = value
        && best.as_ref().is_none_or(|(earlier, _)| index > *earlier)
    {
        *best = Some((index, value));
    }
}

// Keep absent and reset distinct until all competing rules and layers resolve.
#[derive(Default)]
struct Declarations {
    foreground: Option<Color>,
    bold: Option<bool>,
    italic: Option<bool>,
    text_decoration: Option<Option<TextDecoration>>,
    text_decoration_style: Option<TextDecorationStyle>,
    text_decoration_color: Option<TextDecorationColor>,
    text_decoration_thickness: Option<TextDecorationThickness>,
}

impl Declarations {
    fn new(properties: HighlightProperties, resets: HighlightResets) -> Self {
        Self {
            foreground: properties.foreground,
            bold: (resets.normal_weight || properties.bold).then_some(!resets.normal_weight),
            italic: (resets.normal_style || properties.italic).then_some(!resets.normal_style),
            text_decoration: if resets.no_decoration {
                Some(None)
            } else {
                properties.text_decoration.map(Some)
            },
            text_decoration_style: properties.text_decoration_style,
            text_decoration_color: properties.text_decoration_color,
            text_decoration_thickness: properties.text_decoration_thickness,
        }
    }

    fn apply(&mut self, higher: Self) {
        self.foreground = higher.foreground.or(self.foreground);
        self.bold = higher.bold.or(self.bold);
        self.italic = higher.italic.or(self.italic);
        self.text_decoration = higher.text_decoration.or(self.text_decoration);
        self.text_decoration_style = higher.text_decoration_style.or(self.text_decoration_style);
        self.text_decoration_color = higher.text_decoration_color.or(self.text_decoration_color);
        self.text_decoration_thickness = higher
            .text_decoration_thickness
            .or(self.text_decoration_thickness);
    }

    fn properties(&self) -> HighlightProperties {
        HighlightProperties {
            foreground: self.foreground,
            bold: self.bold.unwrap_or(false),
            italic: self.italic.unwrap_or(false),
            text_decoration: self.text_decoration.flatten(),
            text_decoration_style: self.text_decoration_style,
            text_decoration_color: self.text_decoration_color,
            text_decoration_thickness: self.text_decoration_thickness,
        }
    }
}

/// An entry in extension precedence order for native syntax highlighting.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HighlightLayer<'a> {
    Active(HighlightStyle<'a>),
    Fallback(HighlightStyle<'a>),
    /// An active highlighter with host-supplied properties and no module identity.
    Resolved(HighlightProperties),
}

impl HighlightLayer<'_> {
    fn is_active(self, theme: HighlightTheme) -> bool {
        match self {
            Self::Active(style) => style.active_in(theme),
            Self::Resolved(_) => true,
            Self::Fallback(_) => false,
        }
    }
}

fn first_fallback<'a>(layers: &[HighlightLayer<'a>]) -> Option<HighlightStyle<'a>> {
    layers.iter().find_map(|layer| match *layer {
        HighlightLayer::Fallback(style) => Some(style),
        _ => None,
    })
}

/// Resolve the native properties for one span in extension precedence order.
///
/// The first registration of an active style sets its paint precedence,
/// even if that registration is a fallback. Separate definitions with
/// equal rules do not share precedence. Theme-mismatched active layers are
/// inactive. Scope-mismatched and unmatched active layers still prevent
/// fallback. With no active layers, only the first fallback is used, even
/// if it has no match. A fallback's appearance restriction is ignored.
/// [`HighlightResets`] take part in precedence; the returned properties do not
/// distinguish a winning reset of this kind from an unset property.
#[must_use]
pub fn highlighting_for(
    layers: &[HighlightLayer<'_>],
    tags: &[HighlightTag],
    scope: Option<&HighlightTag>,
    theme: HighlightTheme,
) -> HighlightProperties {
    highlighting_for_scope(layers, tags, ScopeInput::Tag(scope), theme)
}

/// Resolve layers using only the language identity. `None` matches only
/// unscoped styles. Tag, facet, and root scopes are not considered. Layer
/// precedence and fallback selection are the same as in [`highlighting_for`].
#[must_use]
pub fn highlighting_for_language(
    layers: &[HighlightLayer<'_>],
    tags: &[HighlightTag],
    language: Option<LanguageId>,
    theme: HighlightTheme,
) -> HighlightProperties {
    highlighting_for_context(layers, tags, language.map(HighlightContext::new), theme)
}

/// Resolve layers using context from parsed syntax. Language, facet, and root
/// scopes can match in the same stack. Tag scopes are not considered. `None`
/// matches only unscoped styles. Layer precedence
/// and fallback selection are the same as in [`highlighting_for`].
#[must_use]
pub fn highlighting_for_context(
    layers: &[HighlightLayer<'_>],
    tags: &[HighlightTag],
    context: Option<HighlightContext>,
    theme: HighlightTheme,
) -> HighlightProperties {
    highlighting_for_scope(layers, tags, ScopeInput::Parsed(context), theme)
}

fn highlighting_for_scope(
    layers: &[HighlightLayer<'_>],
    tags: &[HighlightTag],
    scope: ScopeInput<'_>,
    theme: HighlightTheme,
) -> HighlightProperties {
    if !layers.iter().any(|layer| layer.is_active(theme)) {
        return first_fallback(layers).map_or(HighlightProperties::EMPTY, |style| {
            style.resolve_in(tags, scope).properties()
        });
    }

    let mut output = Declarations::default();
    for (index, layer) in layers.iter().enumerate().rev() {
        let declarations = match *layer {
            HighlightLayer::Active(style) if style.active_in(theme) => style.resolve_in(tags, scope),
            // The later active registration enables the style. Applying its
            // declarations again here gives them the earlier paint rank.
            HighlightLayer::Fallback(style)
                if style.active_in(theme)
                    && layers[index + 1..].iter().any(|layer| {
                        matches!(layer, HighlightLayer::Active(active) if active.same_definition(&style))
                    }) =>
            {
                style.resolve_in(tags, scope)
            }
            HighlightLayer::Resolved(properties) => {
                Declarations::new(properties, HighlightResets::NONE)
            }
            _ => continue,
        };
        output.apply(declarations);
    }
    output.properties()
}

// Standard tag parents from @lezer/highlight 1.2.5.
fn parent_tag(name: &str) -> Option<&'static str> {
    Some(match name {
        "lineComment" | "blockComment" | "docComment" => "comment",
        "variableName" | "typeName" | "propertyName" | "className" | "labelName" | "namespace"
        | "macroName" => "name",
        "tagName" => "typeName",
        "attributeName" => "propertyName",
        "string" | "number" | "bool" | "regexp" | "escape" | "color" | "url" => "literal",
        "docString" | "character" | "attributeValue" => "string",
        "integer" | "float" => "number",
        "self" | "null" | "atom" | "unit" | "modifier" | "operatorKeyword" | "controlKeyword"
        | "definitionKeyword" | "moduleKeyword" => "keyword",
        "derefOperator" | "arithmeticOperator" | "logicOperator" | "bitwiseOperator"
        | "compareOperator" | "updateOperator" | "definitionOperator" | "typeOperator"
        | "controlOperator" => "operator",
        "separator" | "bracket" => "punctuation",
        "angleBracket" | "squareBracket" | "paren" | "brace" => "bracket",
        "heading" | "contentSeparator" | "list" | "quote" | "emphasis" | "strong" | "link"
        | "monospace" | "strikethrough" => "content",
        "heading1" | "heading2" | "heading3" | "heading4" | "heading5" | "heading6" => "heading",
        "documentMeta" | "annotation" | "processingInstruction" => "meta",
        _ => return None,
    })
}
