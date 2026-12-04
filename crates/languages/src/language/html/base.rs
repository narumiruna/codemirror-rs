use std::sync::Arc;

use crate::{Text, language_data::JsonLanguage};

use super::{
    CompletionSchema, HtmlAttributes, HtmlCompletionConfig, HtmlCustomDocument,
    HtmlNestedAttribute, HtmlNestedLanguage, HtmlNestedParser, HtmlNesting, HtmlOptions,
    json_mount::ConfiguredJsonMount,
};

type Parse = dyn Fn(Text) -> Box<dyn HtmlCustomDocument> + Send + Sync;
type Predicate = dyn Fn(&HtmlAttributes<'_>) -> bool + Send + Sync;

/// An owned parser for a custom HTML mount. Its result is positioned relative
/// to the supplied text, not to the containing HTML document.
#[derive(Clone)]
pub struct HtmlMountParser {
    name: &'static str,
    parse: Arc<Parse>,
}

impl HtmlMountParser {
    pub fn new<D: HtmlCustomDocument>(
        name: &'static str,
        parse: impl Fn(Text) -> D + Send + Sync + 'static,
    ) -> Self {
        Self {
            name,
            parse: Arc::new(move |text| Box::new(parse(text))),
        }
    }

    /// Mount a configured JSON parser, including its node properties and root
    /// data facet. Register it with [`HtmlBase::with_body`] to override a stock
    /// script route. The stock JSON MIME route still parses a JavaScript
    /// expression. This adapter installs no JSON editor extensions.
    ///
    /// In projected HTML, a body across template gaps retains the original
    /// positions in [`super::HtmlMount::json_ranged_tree`]. The compact syntax
    /// services exclude the gaps. Permissive parsing can fall back to compact
    /// syntax if the ranged parser cannot finish within its limits.
    ///
    /// An invalid strict mount rejects an attachment or edit in root HTML and
    /// in HTML projected from Jinja, Liquid, or PHP. The error uses original
    /// source bytes. Other HTML hosts leave the invalid mount unparsed.
    pub fn json(language: JsonLanguage) -> Self {
        Self::new("json", move |_| ConfiguredJsonMount::new(language.clone()))
    }

    fn borrowed(&self) -> HtmlNestedParser<'_> {
        HtmlNestedParser {
            name: self.name,
            parse: self.parse.as_ref(),
        }
    }
}

#[derive(Clone)]
struct Body {
    tag: String,
    accepts: Arc<Predicate>,
    parser: HtmlMountParser,
}

#[derive(Clone)]
struct Attribute {
    name: String,
    tag: Option<String>,
    parser: HtmlMountParser,
}

/// Native HTML base configuration for an editor attachment. It owns the
/// trusted callbacks, so an attached document can reuse the same routing
/// rules on edits. Routes precede the stock routes, in registration order.
#[derive(Clone)]
pub struct HtmlBase {
    pub options: HtmlOptions,
    pub auto_close_tags: bool,
    bodies: Vec<Body>,
    attributes: Vec<Attribute>,
    completion: Option<Arc<CompletionSchema>>,
}

impl Default for HtmlBase {
    fn default() -> Self {
        Self {
            options: HtmlOptions::default(),
            auto_close_tags: true,
            bodies: Vec::new(),
            attributes: Vec::new(),
            completion: None,
        }
    }
}

impl HtmlBase {
    /// Mount the given parser in bodies whose opening tag and attributes
    /// match the rule. The predicate receives the original attribute spelling.
    pub fn with_body(
        mut self,
        tag: impl Into<String>,
        accepts: impl Fn(&HtmlAttributes<'_>) -> bool + Send + Sync + 'static,
        parser: HtmlMountParser,
    ) -> Self {
        self.bodies.push(Body {
            tag: tag.into(),
            accepts: Arc::new(accepts),
            parser,
        });
        self
    }

    /// Mount the given parser in values of this attribute. `tag` limits the
    /// rule to openings with that name. Attribute and tag matching is exact.
    pub fn with_attribute(
        mut self,
        name: impl Into<String>,
        tag: Option<&str>,
        parser: HtmlMountParser,
    ) -> Self {
        self.attributes.push(Attribute {
            name: name.into(),
            tag: tag.map(str::to_owned),
            parser,
        });
        self
    }

    /// Copy extra tags and attributes for HTML completions. This changes
    /// suggestions but not the grammar or the registered mount routes.
    pub fn with_completion(mut self, config: HtmlCompletionConfig<'_>) -> Self {
        self.completion = Some(Arc::new(CompletionSchema::new(config)));
        self
    }

    pub(crate) fn completion(&self) -> Option<Arc<CompletionSchema>> {
        self.completion.clone()
    }

    pub(crate) fn with_nesting<T>(&self, run: impl FnOnce(HtmlNesting<'_>) -> T) -> T {
        let bodies: Vec<_> = self
            .bodies
            .iter()
            .map(|entry| HtmlNestedLanguage {
                tag: &entry.tag,
                attrs: Some(entry.accepts.as_ref()),
                parser: entry.parser.borrowed(),
            })
            .collect();
        let attributes: Vec<_> = self
            .attributes
            .iter()
            .map(|entry| HtmlNestedAttribute {
                name: &entry.name,
                tag_name: entry.tag.as_deref(),
                parser: entry.parser.borrowed(),
            })
            .collect();
        run(HtmlNesting {
            nested_languages: &bodies,
            nested_attributes: &attributes,
        })
    }
}
