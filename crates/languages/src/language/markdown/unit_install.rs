use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use codemirror_commands::utf16::CommentTokens;

use crate::language::utf16::{BracketSyntax, bracket_syntax_provider};
use crate::{
    Assoc, ConfigurationError, EditError, LanguageData, Precedence, Transaction,
    language::{
        html::{HtmlLanguage, markdown_tag_input_utf16, utf16::markdown_html_completion_support},
        lezer::{LanguageFacet, UnitNode, fold_unit_node, unit_indent, unit_quote_provider},
        unit_language::{self, ActiveMarkdown},
        utf16::{
            FoldSyntax, IndentContext, IndentSyntax, fold_service, fold_syntax_provider,
            indent_syntax_provider,
        },
    },
    utf16::{
        ChangeDesc, EditorState, Extension, PreparedTransaction, StateContext, StateEffectType,
        StateField, TransactionSpec,
    },
    view::utf16::{clipboard_paste_handler, keymap::keymap_input},
};

use super::{
    BLOCK_COMMENT, MarkdownConfig, MarkdownDialect, MarkdownJsonFence, MarkdownSyntaxSource,
    MarkdownUnitCodeConfig, MarkdownUnitCodeLoadResolver, MarkdownUnitCodeParser,
    MarkdownUnitCodeResolver, MarkdownUnitCodeSelection, MarkdownUnitSyntax,
    markdown_completion_support_utf16, markdown_keymap, paste_url_as_link_utf16,
    unit_html::{MarkdownHtml, indent_html},
};

/// Shared metadata facet for the lossless Markdown dialects.
pub fn markdown_data_facet_utf16() -> &'static LanguageFacet {
    static DATA: LazyLock<LanguageFacet> = LazyLock::new(|| {
        LanguageFacet::new(Some(LanguageData::default().with(
            "commentTokens",
            CommentTokens {
                line: None,
                block: Some((
                    BLOCK_COMMENT.0.encode_utf16().collect(),
                    BLOCK_COMMENT.1.encode_utf16().collect(),
                )),
            },
        )))
    });
    &DATA
}

/// Attach the synchronous CommonMark projection and its block fold and
/// indentation rules. The winning language reparses accepted edits. If the
/// projection cannot represent a document, publish no tree without rejecting
/// the edit. This attachment does not parse mounts or install input handlers.
pub fn commonmark_utf16_extension() -> Extension {
    static EXTENSION: LazyLock<Extension> =
        LazyLock::new(|| parser_extension(MarkdownDialect::CommonMark));
    EXTENSION.clone()
}

/// Attach the Extended projection with stock `markdownLanguage` block
/// folds, indentation rules, and metadata, without mounts or editor bindings.
pub fn extended_markdown_utf16_extension() -> Extension {
    static EXTENSION: LazyLock<Extension> =
        LazyLock::new(|| parser_extension(MarkdownDialect::Extended));
    EXTENSION.clone()
}

fn parser_extension(dialect: MarkdownDialect) -> Extension {
    install_parser(ActiveMarkdown {
        dialect,
        html: None,
        code: None,
    })
}

fn install_parser(parser: ActiveMarkdown) -> Extension {
    static SERVICES: LazyLock<Extension> = LazyLock::new(|| {
        Extension::group([
            unit_language::metadata_provider(),
            fold_syntax_provider(|state| {
                markdown_syntax_utf16(state)
                    .expect("resolved CommonMark unit syntax")
                    .map(|syntax| syntax as Arc<dyn FoldSyntax>)
            }),
            indent_syntax_provider(|state| {
                markdown_syntax_utf16(state)
                    .expect("resolved CommonMark unit syntax")
                    .map(|syntax| syntax as Arc<dyn IndentSyntax>)
            }),
        ])
    });
    let staged = stages_code(&parser);
    let extension = Extension::group([unit_language::register_markdown(parser), SERVICES.clone()]);
    if staged {
        super::unit_viewport::markdown_code_worker_utf16().with_syntax(extension)
    } else {
        extension
    }
}

fn stages_code(parser: &ActiveMarkdown) -> bool {
    parser
        .code
        .as_ref()
        .is_some_and(MarkdownUnitCodeSelection::stages_code)
}

/// Attach the CommonMark projection with heading folds and the prose HTML
/// tag completion source. The host paste planner tries the URL link handler
/// before input filters. Enter and Backspace bind at high precedence.
/// Stock HTML overlays supply language data, block folds, schema completion,
/// and automatic tag closing. The overlays mount CSS and script text,
/// including quoted ranges, and install their completion sources. This does
/// not start a session.
pub fn markdown_utf16_extension() -> Extension {
    static EXTENSION: LazyLock<Extension> =
        LazyLock::new(|| markdown_utf16_with_config(MarkdownConfig::default()));
    EXTENSION.clone()
}

/// Parser and language support options for one lossless Markdown attachment.
/// The default uses CommonMark, stock HTML, and no code parser.
#[derive(Clone)]
pub struct MarkdownUnitConfig {
    parser: ActiveMarkdown,
    html_support: Option<Extension>,
    default_code_support: Extension,
}

impl Default for MarkdownUnitConfig {
    fn default() -> Self {
        Self::new(MarkdownDialect::CommonMark)
    }
}

impl MarkdownUnitConfig {
    /// Select the outer Markdown dialect and use stock HTML overlays.
    pub fn new(dialect: MarkdownDialect) -> Self {
        Self {
            parser: ActiveMarkdown {
                dialect,
                html: Some(MarkdownHtml::Stock),
                code: None,
            },
            html_support: None,
            default_code_support: Extension::default(),
        }
    }

    /// Replace the stock HTML parser and support. Supply only parser-free
    /// support. An empty extension installs no HTML support.
    pub fn with_html_base(mut self, base: &HtmlLanguage, support: Extension) -> Self {
        self.parser.html = Some(MarkdownHtml::Configured(base.clone()));
        self.html_support = Some(support);
        self
    }

    /// Select code parsers by ordered exact rules and an optional default.
    pub fn with_code_languages(mut self, code: MarkdownUnitCodeConfig) -> Self {
        self.parser.code = (!code.is_empty()).then_some(MarkdownUnitCodeSelection::Rules(code));
        self
    }

    /// Select preloaded code parsers by the exact first word of a fence.
    pub fn with_code_language_resolver(
        mut self,
        resolve: Arc<MarkdownUnitCodeResolver>,
        default: Option<MarkdownUnitCodeParser>,
    ) -> Self {
        self.parser.code = Some(MarkdownUnitCodeSelection::Resolve { resolve, default });
        self
    }

    /// Select preloaded code parsers or loads that the host can poll.
    pub fn with_deferred_code_languages(
        mut self,
        resolve: Arc<MarkdownUnitCodeLoadResolver>,
        default: Option<MarkdownUnitCodeParser>,
    ) -> Self {
        self.parser.code = Some(MarkdownUnitCodeSelection::Deferred { resolve, default });
        self
    }

    /// Install parser-free support from the default code language. Named
    /// parsers do not install their support when a fence selects them.
    pub fn with_default_code_support(mut self, support: Extension) -> Self {
        self.default_code_support = support;
        self
    }
}

/// Attach one lossless Markdown parser with its chosen dialect, HTML and code
/// parsers, and explicit support extensions. A support-only reconfiguration
/// retains the snapshot when the parser configuration does not change.
pub fn markdown_utf16_configured(
    config: MarkdownConfig,
    language: MarkdownUnitConfig,
) -> Extension {
    install_markdown(
        config,
        install_parser(language.parser),
        Extension::group([
            language.html_support.unwrap_or_else(stock_html_support),
            language.default_code_support,
        ]),
    )
}

/// Attach lossless Markdown with independent controls for markup keys,
/// prose tag completion, and URL paste. Heading folds stay enabled.
/// Changing only this support configuration retains the syntax snapshot.
pub fn markdown_utf16_with_config(config: MarkdownConfig) -> Extension {
    markdown_utf16_configured(config, MarkdownUnitConfig::default())
}

/// Attach lossless CommonMark with the given HTML parser for HTML blocks,
/// inline tags, and block comments. The parser uses original UTF-16 ranges
/// without quote marks. Its dialect, root node properties, and nested mounts
/// are retained. An HTML or configured JSON mount parse error rejects the
/// state change. Reuse the same base handle to retain syntax across support
/// changes that do not edit the document.
///
/// Pass only support extensions in `base_support`, not the base's parser
/// attachment. Use an empty extension for no HTML support. Markdown's prose
/// tag completion still uses the stock HTML tag names.
pub fn markdown_utf16_with_html_base(
    config: MarkdownConfig,
    base: &HtmlLanguage,
    base_support: Extension,
) -> Extension {
    markdown_utf16_configured(
        config,
        MarkdownUnitConfig::default().with_html_base(base, base_support),
    )
}

/// Attach lossless CommonMark with the stock Markdown support and one
/// configured JSON fence rule. The JSON tree and its language data and
/// regions are published without installing JSON support or bindings.
/// A live strict JSON error rejects the edit or publication at its document
/// offset. A work limit omits the affected overlay. Replacing the rule or
/// parser handle rebuilds the snapshot.
/// The JSON tree supplies clipped highlights, eligible folds, indentation,
/// and bracket matching within the included source ranges.
pub fn markdown_utf16_with_json_fence(
    config: MarkdownConfig,
    fence: MarkdownJsonFence,
) -> Extension {
    markdown_utf16_with_code_languages(config, fence.into_code_config())
}

/// Attach lossless CommonMark with stock Markdown support and configured
/// code overlays. A block uses only its nonempty `CodeText` ranges, without
/// joining them or rewriting source units. A strict syntax error in a CSS,
/// JavaScript, JSON, or Lezer grammar mount rejects publication at its document
/// offset. Published overlays supply unit syntax services and root language
/// data without installing the selected languages' editor extensions.
/// JSON, Lezer, Rust, SQL, WAST, and XML fences stage the initial 3,000 UTF-16 units. The current
/// Markdown block and its final token may end later. Deliver idle work through
/// [`super::markdown_code_worker_utf16`] to publish further mounted syntax.
/// Strict grammar rules apply only to the stage being parsed. Reusing the same ordered
/// rules and parser handles retains the snapshot on support-only changes.
pub fn markdown_utf16_with_code_languages(
    config: MarkdownConfig,
    code: MarkdownUnitCodeConfig,
) -> Extension {
    markdown_utf16_configured(
        config,
        MarkdownUnitConfig::default().with_code_languages(code),
    )
}

/// Attach lossless CommonMark with stock Markdown support and a synchronous
/// code-language resolver. Call it for each newly parsed fence with nonempty
/// `CodeInfo`, even if the fence has no body. Pass only the first word, without
/// case folding or decoding. ECMAScript whitespace ends the word, which can
/// be empty. Fences without info and indented blocks use the default directly.
/// Reusing a complete mounted block or reading a snapshot does not call the resolver.
///
/// Returning a parser selects it without installing its editor extension.
/// Returning `None` selects the default, if present. A selected parser follows
/// the same error rules as [`markdown_utf16_with_code_languages`]. Failure
/// does not select the default. Reuse the same resolver `Arc`
/// and default parser handle to retain the snapshot on reconfiguration when
/// the document does not change.
pub fn markdown_utf16_with_code_language_resolver(
    config: MarkdownConfig,
    resolve: Arc<MarkdownUnitCodeResolver>,
    default_code_language: Option<MarkdownUnitCodeParser>,
) -> Extension {
    markdown_utf16_configured(
        config,
        MarkdownUnitConfig::default().with_code_language_resolver(resolve, default_code_language),
    )
}

/// Attach CommonMark with a resolver that can select a shared parser load.
/// Parsing starts or joins selected loads but never polls them. The host
/// polls the pending loads and prepares an update with
/// [`prepare_markdown_code_refresh_utf16`]. A selected load does not use the
/// default parser. Selecting a parser does not install its editor support.
pub fn markdown_utf16_with_deferred_code_languages(
    config: MarkdownConfig,
    resolve: Arc<MarkdownUnitCodeLoadResolver>,
    default_code_language: Option<MarkdownUnitCodeParser>,
) -> Extension {
    markdown_utf16_configured(
        config,
        MarkdownUnitConfig::default().with_deferred_code_languages(resolve, default_code_language),
    )
}

fn stock_html_support() -> Extension {
    Extension::group([
        markdown_html_completion_support(),
        markdown_tag_input_utf16(),
    ])
}

fn install_markdown(
    config: MarkdownConfig,
    parser: Extension,
    html_support: Extension,
) -> Extension {
    static BRACKETS: LazyLock<Extension> = LazyLock::new(|| {
        bracket_syntax_provider(|state| {
            let has_html = unit_language::active_markdown(&state.context())
                .expect("resolved Markdown configuration")
                .is_some_and(|config| config.html.is_some());
            if !has_html {
                return None;
            }
            markdown_syntax_utf16(state)
                .expect("resolved Markdown unit syntax")
                .map(|syntax| syntax as Arc<dyn BracketSyntax>)
        })
    });
    static HEADING_FOLDS: LazyLock<Extension> = LazyLock::new(|| {
        fold_service(|state, line| {
            markdown_syntax_utf16(state)
                .expect("resolved CommonMark unit syntax")?
                .heading_fold(line)
        })
    });
    static KEYS: LazyLock<Extension> =
        LazyLock::new(|| keymap_input(markdown_keymap().into()).with_precedence(Precedence::High));
    static PASTE_LINK: LazyLock<Extension> = LazyLock::new(|| {
        clipboard_paste_handler(|state, input| {
            let Some(syntax) = markdown_syntax_utf16(state)? else {
                return Ok(None);
            };
            paste_url_as_link_utf16(&syntax, state, input)
        })
    });
    Extension::group(
        [
            Some(parser),
            Some(BRACKETS.clone()),
            Some(unit_quote_provider()),
            Some(HEADING_FOLDS.clone()),
            Some(html_support),
            config
                .complete_html_tags
                .then(markdown_completion_support_utf16),
            config.add_keymap.then(|| KEYS.clone()),
            config.paste_url_as_link.then(|| PASTE_LINK.clone()),
        ]
        .into_iter()
        .flatten(),
    )
}

struct CodeRefresh {
    source: Arc<MarkdownUnitSyntax>,
    published: Arc<MarkdownUnitSyntax>,
}

static CODE_REFRESH: LazyLock<StateEffectType<CodeRefresh>> = LazyLock::new(StateEffectType::new);

/// Prepare a refresh of fences whose loads have supplied a parser. This
/// does not call the resolver or start or poll a load. The candidate does
/// not record history and goes through the editor's transaction hooks.
/// A replacement document or Markdown parser uses the usual parse path.
pub fn prepare_markdown_code_refresh_utf16(
    state: &EditorState,
) -> Result<Option<PreparedTransaction<'_>>, EditError> {
    let Some(source) = markdown_syntax_utf16(state)? else {
        return Ok(None);
    };
    let Some(published) = source.refresh_code()? else {
        return Ok(None);
    };
    Ok(Some(state.prepare_transaction(&[TransactionSpec {
        effects: &[CODE_REFRESH.of(CodeRefresh {
            source,
            published: Arc::new(published),
        })],
        annotations: &[Transaction::add_to_history_annotation().of(false)],
        ..TransactionSpec::default()
    }])?))
}

static SYNTAX: LazyLock<StateField<Option<Arc<MarkdownUnitSyntax>>>> = LazyLock::new(|| {
    StateField::new(parse_active, |previous, update| {
        let state = update.state();
        let Some(config) = unit_language::active_markdown(state)? else {
            return Ok(None);
        };
        let same_parser =
            unit_language::active_markdown(&update.start().context())?.as_ref() == Some(&config);
        if update.changes().is_empty() && same_parser {
            if let Some(old) = previous
                && let Some(next) = super::unit_viewport::adopt(old, update)
            {
                return Ok(Some(next.clone()));
            }
            if let Some(source) = previous
                && let Some(refresh) = update
                    .transaction()
                    .effects
                    .iter()
                    .find_map(|effect| effect.get(&CODE_REFRESH))
                && Arc::ptr_eq(source, &refresh.source)
            {
                return Ok(Some(refresh.published.clone()));
            }
            return Ok(previous.clone());
        }
        let reuse = previous
            .as_deref()
            .filter(|_| same_parser)
            .map(|syntax| (syntax, update.changes()));
        parse(state, config, reuse)
    })
});

pub(in crate::language) fn unit_syntax_field() -> Extension {
    (&*SYNTAX).into()
}

fn parse_active(
    state: &StateContext<'_>,
) -> Result<Option<Arc<MarkdownUnitSyntax>>, ConfigurationError> {
    let Some(config) = unit_language::active_markdown(state)? else {
        return Ok(None);
    };
    parse(state, config, None)
}

fn parse(
    state: &StateContext<'_>,
    config: ActiveMarkdown,
    reuse: Option<(&MarkdownUnitSyntax, &ChangeDesc)>,
) -> Result<Option<Arc<MarkdownUnitSyntax>>, ConfigurationError> {
    let text = state.text();
    let staged = stages_code(&config);
    let (target, revision) = if staged {
        reuse.map_or_else(
            || {
                (
                    crate::view::INITIAL_PARSE_UNITS.min(text.len()),
                    Arc::default(),
                )
            },
            |(old, changes)| {
                (
                    old.revision.edit_target(changes, old.coverage),
                    old.revision.changed(changes),
                )
            },
        )
    } else {
        (text.len(), Arc::default())
    };
    let mut jobs = Vec::new();
    let Some(mut syntax) = prepare(
        text,
        config,
        target,
        revision,
        reuse,
        staged.then_some(&mut jobs),
    )?
    else {
        return Ok(None);
    };
    for mut job in jobs {
        match job.advance(usize::MAX) {
            Ok(step) => {
                if let Some(output) = step.output {
                    syntax.mount_result(job, output);
                }
            }
            Err(error) => job.check_error(error)?,
        }
    }
    Ok(Some(Arc::new(syntax)))
}

pub(super) fn prepare(
    text: &crate::utf16::Text,
    config: ActiveMarkdown,
    target: usize,
    revision: Arc<unit_language::viewport::Revision>,
    reuse: Option<(&MarkdownUnitSyntax, &ChangeDesc)>,
    jobs: Option<&mut Vec<super::unit_code::CodeWork>>,
) -> Result<Option<MarkdownUnitSyntax>, ConfigurationError> {
    let Some(mut syntax) = MarkdownUnitSyntax::parse_to(
        MarkdownSyntaxSource::Stored(text.clone()),
        config.dialect,
        target,
        revision,
    ) else {
        return Ok(None);
    };
    if let Some(html) = config.html {
        syntax = syntax.with_html(text, &html)?;
    }
    if let Some(code) = config.code {
        syntax = syntax.with_code_languages(&code, reuse, jobs)?;
    }
    Ok(Some(syntax))
}

/// Read the accepted Markdown snapshot without parsing. Return `None`
/// when Markdown is inactive or the projection declines the document.
pub fn markdown_syntax_utf16(
    state: &EditorState,
) -> Result<Option<Arc<MarkdownUnitSyntax>>, ConfigurationError> {
    syntax_in_context(&state.context())
}

pub(in crate::language) fn syntax_in_context(
    state: &StateContext<'_>,
) -> Result<Option<Arc<MarkdownUnitSyntax>>, ConfigurationError> {
    Ok(state
        .field(&SYNTAX)?
        .and_then(|value| value.as_ref().clone()))
}

impl FoldSyntax for MarkdownUnitSyntax {
    fn foldable(&self, state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
        let root = self
            .code_overlay_at(line.end, Assoc::After)
            .map(|code| UnitNode::unmounted(code.root_in_source()))
            .or_else(|| {
                self.html_overlay_at(line.end, Assoc::After)
                    .ok()
                    .flatten()
                    .map(UnitNode::markdown_html)
            });
        let inner = root
            .and_then(|root| fold_unit_node(root, state, line.clone(), true, state.text().len()));
        self.block_fold_from(line, inner)
    }
}

impl IndentSyntax for MarkdownUnitSyntax {
    fn indentation(&self, context: &IndentContext<'_>, position: usize) -> Option<usize> {
        let left = self.code_root_at(position, Some(Assoc::Before));
        let root = left.or_else(|| {
            self.code_on_outer_stack(position, None)
                .map(|code| code.root_in_source())
        });
        if let Some(root) = root {
            unit_indent::indent_markdown_overlay(
                UnitNode::unmounted(root),
                context,
                position,
                left.is_some(),
            )
        } else {
            indent_html(self, context, position)
        }
    }

    fn bracket_gap(&self, position: usize) -> Option<Range<usize>> {
        self.mounted_root_at(position, None)
            .and_then(|root| unit_indent::node_bracket_gap(root, position))
    }
}
