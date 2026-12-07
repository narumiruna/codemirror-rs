//! The stock synchronous source and shared completion engine from `@codemirror/lang-css` 6.3.1.
//! See `docs/licenses/codemirror-lang-css.txt` for the upstream notice.

use std::{
    collections::HashSet,
    sync::{Arc, LazyLock, OnceLock},
};

use crate::{
    Assoc, EditError, LanguageData,
    autocomplete::utf16::{
        Completion, CompletionSource, CompletionSourceResult, CompletionValidity, PickedCompletion,
    },
    language::{
        html::{
            HtmlUnitMount,
            completion_context::{
                HtmlCompletionContext, SparseCompletionContext, markdown_mount_before,
            },
            mount_parent,
        },
        less::{LESS_FRAGMENT_PARSER, LESS_UNIT_PARSER, less_syntax_utf16},
        lezer::{SyntaxNode, SyntaxTree},
        markdown::markdown_syntax_utf16,
        sass::{SassDialect, SassTop, sass_syntax_utf16, unit_parser as sass_unit_parser},
        yaml::frontmatter_language::utf16 as frontmatter,
    },
    utf16::{EditorState, Extension, Facet, Text},
};

use super::super::{CssTop, css_language, css_syntax_utf16};
use super::{AT_RULE_NAMES, PSEUDO_CLASSES, TAG_NAMES, VALUE_CONSTANTS, VALUE_KEYWORDS};

pub(in crate::language) type Options = Arc<[Arc<PickedCompletion>]>;

type PropertiesFacet = Facet<CssPropertySnapshot, Option<CssPropertySnapshot>>;
static PROPERTIES: LazyLock<PropertiesFacet> = LazyLock::new(|| {
    Facet::new(|inputs: &[&CssPropertySnapshot]| inputs.first().map(|value| (**value).clone()))
});

type PropertyCacheFacet = Facet<Arc<PropertyCache>, Option<Arc<PropertyCache>>>;
static PROPERTY_CACHE: LazyLock<PropertyCacheFacet> =
    LazyLock::new(|| Facet::new(|inputs: &[&Arc<PropertyCache>]| inputs.first().copied().cloned()));

/// Immutable property options from a host's style object.
/// Without a snapshot or a successful host capture, the source returns a fresh
/// empty property list, as upstream CSS does without a DOM.
#[derive(Clone, Debug)]
pub struct CssPropertySnapshot(Options);

impl CssPropertySnapshot {
    /// Copy enumerable style keys whose values the host observed to be strings,
    /// including inherited keys. Names are deduplicated and sorted by UTF-16 units.
    pub fn from_style_keys(keys: impl IntoIterator<Item = impl AsRef<[u16]>>) -> Self {
        let mut names = Vec::new();
        for key in keys {
            let key = key.as_ref();
            if ["cssText", "cssFloat"]
                .into_iter()
                .any(|name| key.iter().copied().eq(name.encode_utf16()))
            {
                continue;
            }
            let mut name = Vec::with_capacity(key.len());
            for &unit in key {
                if matches!(unit, 0x41..=0x5a) {
                    name.extend([0x2d, unit + 0x20]);
                } else {
                    name.push(unit);
                }
            }
            names.push(name);
        }
        names.sort_unstable();
        names.dedup();
        let options = names
            .into_iter()
            .map(|name| {
                let mut apply = name.clone();
                apply.extend([0x3a, 0x20]);
                option(&name, "property", Some(&apply))
            })
            .collect();
        Self(options)
    }

    /// Install these property options. The first snapshot in extension precedence
    /// order wins, including an empty snapshot. This does not install a source.
    pub fn extension(self) -> Extension {
        PROPERTIES.of(self)
    }
}

struct PropertyCache {
    capture: Box<dyn Fn() -> Option<CssPropertySnapshot> + Send + Sync>,
    options: OnceLock<Options>,
}

impl PropertyCache {
    fn options(&self) -> Option<Options> {
        if let Some(options) = self.options.get() {
            return Some(options.clone());
        }
        // Call the host outside the cache lock. Concurrent captures use the
        // first options published, including an empty snapshot.
        match (self.capture)() {
            Some(snapshot) => Some(self.options.get_or_init(|| snapshot.0).clone()),
            None => self.options.get().cloned(),
        }
    }
}

/// Capture the host's stylesheet property options on demand. Return `None`
/// when the style object is not available yet, or `Some` for an available
/// object, even if it has no property names. The first successful capture is
/// shared across dialects, mounts, and states that install clones of this
/// extension. Concurrent queries may call `capture` before a result is stored.
/// An explicit [`CssPropertySnapshot::extension`] takes priority. If more than
/// one cache is installed, the first in extension precedence order is used.
pub fn css_property_cache_extension(
    capture: impl Fn() -> Option<CssPropertySnapshot> + Send + Sync + 'static,
) -> Extension {
    PROPERTY_CACHE.of(Arc::new(PropertyCache {
        capture: Box::new(capture),
        options: OnceLock::new(),
    }))
}

/// Install the stock parser, its view worker, and the stock completion source.
/// State updates spend up to one 20 ms slice before publishing syntax.
pub fn css_extension() -> Extension {
    Extension::group([
        css_language().viewport_extension(crate::language::css::timed::stock_budget()),
        css_completion_support(),
    ])
}

/// Register the stock completion datum without installing a parser. Use this
/// with a standalone CSS parser or CSS mounts in Markdown, HTML, Angular,
/// Vue, and [`YamlUnitFrontmatterLanguage`](frontmatter::YamlUnitFrontmatterLanguage).
/// The effective root data facet controls where the source is registered.
pub fn css_completion_support() -> Extension {
    css_language()
        .utf16_data(LanguageData::default().with("autocomplete", css_completion_source().clone()))
}

/// Get the shared stock CSS callback. It applies the CSS variable predicate
/// to the published stylesheet tree, including the other stylesheet dialects
/// in standalone syntax, Markdown code overlays, and YAML front matter bodies.
/// It also queries HTML stylesheet mounts, including those in Angular and Vue.
/// It resolves on the preceding side of a UTF-16 position and does not parse,
/// rank, or filter.
/// Malformed input can give different results if the tree recovers differently.
pub fn css_completion_source() -> &'static CompletionSource {
    static SOURCE: LazyLock<CompletionSource> =
        LazyLock::new(|| stylesheet_completion_source(VariableSyntax::Css));
    &SOURCE
}

/// The node examined by a stylesheet variable predicate. The document and
/// each node range use exact UTF-16 units.
#[derive(Clone, Copy, Debug)]
pub struct CssVariableNode<'a> {
    pub node: SyntaxNode<'a>,
    pub parent: Option<SyntaxNode<'a>>,
    pub next_sibling: Option<SyntaxNode<'a>>,
    pub text: &'a Text,
}

type VariablePredicate = dyn Fn(CssVariableNode<'_>) -> bool + Send + Sync;

/// Create a source with a custom variable predicate. Query current CSS, Less,
/// Sass, and SCSS trees, including Markdown code overlays and YAML front matter
/// bodies. Also query HTML stylesheet mounts regardless of their root data facet.
/// The callback does not install syntax or register data. Fixed options and validity
/// rules are unchanged. As in the pin, the first variable result for a large root is
/// shared by sources that use that tree.
pub fn define_css_completion_source(
    is_variable: impl Fn(CssVariableNode<'_>) -> bool + Send + Sync + 'static,
) -> CompletionSource {
    Arc::new(move |state, pos, explicit| {
        complete_stylesheet(state, pos, explicit, VariableSyntax::Custom(&is_variable))
    })
}

static VALUES: LazyLock<Options> = LazyLock::new(|| {
    items(VALUE_KEYWORDS, "keyword")
        .chain(items(VALUE_CONSTANTS, "constant"))
        .collect()
});
static PSEUDOS: LazyLock<Options> = LazyLock::new(|| items(PSEUDO_CLASSES, "class").collect());
static TAGS: LazyLock<Options> = LazyLock::new(|| items(TAG_NAMES, "type").collect());
static AT_RULES: LazyLock<Options> = LazyLock::new(|| items(AT_RULE_NAMES, "keyword").collect());

// JS \w is ASCII in both anchored validity rules.
static IDENTIFIER: LazyLock<CompletionValidity> = LazyLock::new(|| {
    Arc::new(|text, _, _| {
        if text.is_empty() {
            return true;
        }
        let name = text.strip_prefix(&[0x2d]).unwrap_or(text);
        matches!(name.split_first(), Some((&first, rest)) if word(first) && rest.iter().copied().all(word_or_dash))
    })
});
static VARIABLE: LazyLock<CompletionValidity> = LazyLock::new(|| {
    Arc::new(|text, _, _| {
        matches!(text, [0x2d])
            || text
                .strip_prefix(&[0x2d, 0x2d])
                .is_some_and(|rest| rest.iter().copied().all(word_or_dash))
    })
});

const VARIABLE_CACHE_THRESHOLD: usize = 4096;

// The stock predicates passed to defineCSSCompletionSource. All three use
// the same dash-only variable validity rule, even for @ and $ names.
#[derive(Clone, Copy)]
pub(in crate::language) enum VariableSyntax<'a> {
    Css,
    Less,
    Sass,
    Custom(&'a VariablePredicate),
}

impl VariableSyntax<'_> {
    fn custom(self) -> bool {
        matches!(self, Self::Custom(_))
    }

    fn matches(self, context: CssVariableNode<'_>) -> bool {
        if let Self::Custom(predicate) = self {
            return predicate(context);
        }
        match context.node.name() {
            "VariableName" => true,
            "AtKeyword" => matches!(self, Self::Less),
            "SassVariableName" => matches!(self, Self::Sass),
            _ => false,
        }
    }
}

pub(in crate::language) fn stylesheet_completion_source(
    variables: VariableSyntax<'static>,
) -> CompletionSource {
    Arc::new(move |state, pos, explicit| complete_stylesheet(state, pos, explicit, variables))
}

fn complete_stylesheet(
    state: &EditorState,
    pos: usize,
    explicit: bool,
    variables: VariableSyntax<'_>,
) -> Result<Option<CompletionSourceResult>, EditError> {
    if let Some(syntax) = less_syntax_utf16(state)? {
        return complete_at(
            state,
            syntax.tree().root(),
            None,
            &syntax.large_variables,
            pos,
            explicit,
            variables,
        );
    }
    if let Some(syntax) = sass_syntax_utf16(state)? {
        return complete_at(
            state,
            syntax.tree().root(),
            None,
            &syntax.large_variables,
            pos,
            explicit,
            variables,
        );
    }
    if let Some(syntax) = css_syntax_utf16(state)? {
        return complete_at(
            state,
            syntax.tree().root(),
            None,
            &syntax.large_variables,
            pos,
            explicit,
            variables,
        );
    }
    if let Some(context) = HtmlCompletionContext::active(state)? {
        let Some(mount) = context.mount_before(pos) else {
            return Ok(None);
        };
        return complete_mount(
            state,
            mount,
            || context.host().mount_parent(mount),
            pos,
            explicit,
            variables,
        );
    }
    if let Some(markdown) = markdown_syntax_utf16(state)? {
        if let Some(code) = markdown.code_content_at(pos, Some(Assoc::Before))
            && let Some(cache) = code.stylesheet_variables()
        {
            return complete_at(
                state,
                code.root_in_source(),
                None,
                cache,
                pos,
                explicit,
                variables,
            );
        }
        let Some((html, mount)) = markdown_mount_before(&markdown, pos) else {
            return Ok(None);
        };
        return complete_mount(
            state,
            mount,
            || mount_parent(html.root_in_source(), html.mounts(), mount),
            pos,
            explicit,
            variables,
        );
    }
    if let Some(context) = SparseCompletionContext::active(state)? {
        if let Some(base) = context.base_before(pos)
            && let Some(cache) = base.services.css_variables()
        {
            return complete_at(state, base.root(), None, cache, pos, explicit, variables);
        }
        let Some((html, mount)) = context.mount_before(pos) else {
            return Ok(None);
        };
        return complete_mount(
            state,
            mount,
            || mount_parent(html.root(), &html.mounts, mount),
            pos,
            explicit,
            variables,
        );
    }
    let Some(mounted) = frontmatter::attachment(state)? else {
        return Ok(None);
    };
    let Some(root) = mounted
        .syntax
        .body_root_before(pos, |body| is_stylesheet_tree(&body.tree))
    else {
        return Ok(None);
    };
    complete_at(
        state,
        root,
        Some(mounted.syntax.wrapper.root()),
        &mounted.css_variables,
        pos,
        explicit,
        variables,
    )
}

// Direct calls depend on the grammar, not its language data or rows.
pub(in crate::language) fn is_stylesheet_tree(tree: &SyntaxTree) -> bool {
    // Do not initialize the stylesheet parsers for unrelated custom mounts.
    if !matches!(tree.root().name(), "StyleSheet" | "Styles") {
        return false;
    }
    let raw = tree.raw();
    [CssTop::Sheet, CssTop::Styles].into_iter().any(|top| {
        raw.belongs_to(top.raw_parser().raw()) || raw.belongs_to(top.physical_parser().raw())
    }) || raw.belongs_to(LESS_UNIT_PARSER.raw())
        || raw.belongs_to(LESS_FRAGMENT_PARSER.raw())
        || [SassDialect::Scss, SassDialect::Indented]
            .into_iter()
            .any(|dialect| {
                [SassTop::Sheet, SassTop::Styles].into_iter().any(|top| {
                    raw.belongs_to(sass_unit_parser(dialect, top).raw())
                        || raw
                            .belongs_to(crate::language::sass::physical_parser(dialect, top).raw())
                })
            })
}

fn complete_mount<'a>(
    state: &EditorState,
    mount: &'a HtmlUnitMount,
    parent: impl FnOnce() -> Option<SyntaxNode<'a>>,
    pos: usize,
    explicit: bool,
    variables: VariableSyntax<'_>,
) -> Result<Option<CompletionSourceResult>, EditError> {
    let Some(cache) = mount.css_variables() else {
        return Ok(None);
    };
    let root = mount
        .tree()
        .root_at(mount.range().start)
        .ok_or(EditError::InvalidRange)?;
    complete_at(
        state,
        root,
        variables.custom().then(parent).flatten(),
        cache,
        pos,
        explicit,
        variables,
    )
}

fn complete_at(
    state: &EditorState,
    root: SyntaxNode<'_>,
    root_parent: Option<SyntaxNode<'_>>,
    large_variables: &OnceLock<Options>,
    pos: usize,
    explicit: bool,
    variables: VariableSyntax<'_>,
) -> Result<Option<CompletionSourceResult>, EditError> {
    let text = state.text();
    if pos > text.len() {
        return Ok(None);
    }
    let mut path = vec![root];
    while let Some(child) = child_at(*path.last().unwrap(), pos, true) {
        path.push(child);
    }
    let node = *path.last().unwrap();
    let range = node.range();
    let from = range.start;
    let is_dash = node.is_error() && range.len() == 1 && node_text_is(text, node, "-");
    let property = |from| -> Result<_, EditError> {
        let options = if let Some(snapshot) = state.facet(&PROPERTIES)?.as_ref() {
            snapshot.0.clone()
        } else {
            state
                .facet(&PROPERTY_CACHE)?
                .as_ref()
                .as_ref()
                .and_then(|cache| cache.options())
                .unwrap_or_else(|| Arc::from([]))
        };
        Ok(Some(result(from, options, &IDENTIFIER)))
    };
    let fixed = |from, options: &Options| Ok(Some(result(from, options.clone(), &IDENTIFIER)));

    if node.name() == "PropertyName"
        || (is_dash || node.name() == "TagName")
            && matches!(resolve(&path, range.end).name(), "Block" | "Styles")
    {
        return property(from);
    }
    match node.name() {
        "ValueName" => return fixed(from, &VALUES),
        "PseudoClassName" => return fixed(from, &PSEUDOS),
        _ => {}
    }
    let parent = path[..path.len() - 1].last().copied().or(root_parent);
    let next_sibling = if variables.custom() {
        parent.and_then(|parent| {
            let mut siblings = parent.children();
            siblings.find(|sibling| sibling.range() == range && sibling.term() == node.term())?;
            siblings.next()
        })
    } else {
        None
    };
    let context = CssVariableNode {
        node,
        parent,
        next_sibling,
        text,
    };
    let is_variable = variables.matches(context);
    if is_variable || (explicit || is_dash) && is_var_arg(text, &path) {
        let is_variable = if variables.custom() {
            variables.matches(context)
        } else {
            is_variable
        };
        // astTop stops at the stylesheet root, not the YAML wrapper.
        let names = || variable_names(text, root, root_parent, variables);
        let options = if root.range().len() <= VARIABLE_CACHE_THRESHOLD {
            names()
        } else if let Some(known) = large_variables.get() {
            known.clone()
        } else if variables.custom() {
            // Do not hold a cache lock while calling a trusted predicate.
            let options = names();
            large_variables.get_or_init(|| options).clone()
        } else {
            large_variables.get_or_init(names).clone()
        };
        return Ok(Some(result(
            if is_variable || is_dash { from } else { pos },
            options,
            &VARIABLE,
        )));
    }
    match node.name() {
        "TagName" if path[..path.len() - 1].iter().any(|n| n.name() == "Block") => {
            return property(from);
        }
        "TagName" => return fixed(from, &TAGS),
        "AtKeyword" => return fixed(from, &AT_RULES),
        _ => {}
    }
    if !explicit {
        return Ok(None);
    }
    let above = resolve(&path, pos);
    let before_colon = above
        .children()
        .rfind(|child| child.range().start < pos)
        .is_some_and(|child| child.name() == ":");
    match above.name() {
        "PseudoClassSelector" if before_colon => fixed(pos, &PSEUDOS),
        "Declaration" if before_colon => fixed(pos, &VALUES),
        "ArgList" => fixed(pos, &VALUES),
        "Block" | "Styles" => property(pos),
        _ => Ok(None),
    }
}

fn child_at(node: SyntaxNode<'_>, pos: usize, left: bool) -> Option<SyntaxNode<'_>> {
    node.children()
        .take_while(|child| child.range().start < pos)
        .find(|&node| contains(node, pos, left))
}

fn contains(node: SyntaxNode<'_>, pos: usize, left: bool) -> bool {
    let range = node.range();
    range.start < pos && (pos < range.end || left && pos == range.end)
}

// SyntaxNode.resolve(pos) starts at the selected node and uses strict interior
// containment. First climb to a containing ancestor, then descend from it.
fn resolve<'a>(path: &[SyntaxNode<'a>], pos: usize) -> SyntaxNode<'a> {
    let Some(mut node) = path
        .iter()
        .rev()
        .copied()
        .find(|&node| contains(node, pos, false))
    else {
        return path[0];
    };
    while let Some(child) = child_at(node, pos, false) {
        node = child;
    }
    node
}

fn is_var_arg(text: &Text, path: &[SyntaxNode<'_>]) -> bool {
    let mut nodes = path.iter().rev();
    let node = nodes.next().unwrap();
    let list = if node.name() == "(" || node.is_error() {
        nodes.next().unwrap_or(node)
    } else {
        node
    };
    list.name() == "ArgList"
        && nodes
            .next()
            .and_then(|parent| parent.children().next())
            .is_some_and(|first| first.name() == "Callee" && node_text_is(text, first, "var"))
}

fn variable_names(
    text: &Text,
    root: SyntaxNode<'_>,
    root_parent: Option<SyntaxNode<'_>>,
    variables: VariableSyntax<'_>,
) -> Options {
    let mut pending = vec![(root, root_parent, None::<SyntaxNode<'_>>, false)];
    let mut seen = HashSet::new();
    let mut options = Vec::new();
    while let Some((node, parent, next_sibling, scan)) = pending.pop() {
        // For a big node Lezer recurses through its children instead of
        // scanning that node itself. A small subtree is scanned in preorder.
        let scan = scan || node.range().len() <= VARIABLE_CACHE_THRESHOLD;
        let declaration_name = parent
            .is_some_and(|parent: SyntaxNode<'_>| parent.name() == "Declaration")
            && next_sibling.is_some_and(|sibling| sibling.name() == ":");
        let context = CssVariableNode {
            node,
            parent,
            next_sibling,
            text,
        };
        let is_variable = if variables.custom() {
            scan && variables.matches(context) && declaration_name
        } else {
            scan && declaration_name && variables.matches(context)
        };
        if is_variable {
            let label: Vec<_> = text
                .iter_units(node.range())
                .expect("stylesheet tree range")
                .collect();
            if seen.insert(label.clone()) {
                options.push(option(&label, "variable", None));
            }
        }
        let mut next = None;
        for child in node.children().rev() {
            pending.push((child, Some(node), next, scan));
            next = Some(child);
        }
    }
    options.into()
}

fn node_text_is(text: &Text, node: SyntaxNode<'_>, expected: &str) -> bool {
    text.iter_units(node.range())
        .is_ok_and(|units| units.eq(expected.encode_utf16()))
}

fn word(unit: u16) -> bool {
    matches!(unit, 0x30..=0x39 | 0x41..=0x5a | 0x5f | 0x61..=0x7a)
}

fn word_or_dash(unit: u16) -> bool {
    word(unit) || unit == 0x2d
}

fn result(from: usize, options: Options, validity: &CompletionValidity) -> CompletionSourceResult {
    CompletionSourceResult {
        from,
        to: None,
        options,
        filter: true,
        commit_characters: Vec::new(),
        valid_for: Some(validity.clone()),
    }
}

fn option(label: &[u16], kind: &str, insert: Option<&[u16]>) -> Arc<PickedCompletion> {
    let kind: Vec<_> = kind.encode_utf16().collect();
    Arc::new(PickedCompletion::from(&Completion {
        kind: Some(&kind),
        insert,
        ..Completion::new(label)
    }))
}

fn items(names: &'static str, kind: &'static str) -> impl Iterator<Item = Arc<PickedCompletion>> {
    names
        .split_ascii_whitespace()
        .map(move |name| option(&name.encode_utf16().collect::<Vec<_>>(), kind, None))
}
