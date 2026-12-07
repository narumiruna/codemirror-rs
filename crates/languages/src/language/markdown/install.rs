use std::sync::{Arc, LazyLock};

use crate::{
    Assoc, ConfigurationError, EditError, EditorState, Extension, Facet, LINE_SEPARATOR,
    Precedence, StateContext, StateEffectType, StateField, StateFieldOptions, Transaction,
    TransactionValidation,
    autocomplete::session::SourceResult,
    commands::CommandResult,
    language::{
        IndentDecision, LanguageData, StreamSettings, fold::fold_service,
        indent_service::syntax_indent_fallback, language_data_provider, wast::WastLinePolicy,
    },
    language_data::{NativeLanguage, NativeSyntax, SupportedDocument, SyntaxUpdateError},
    view::{
        clipboard_paste_handler,
        keymap::{KeyBinding, keymap_input},
    },
};

use super::{
    MarkdownDocument, MarkdownMarkupCommand, MarkdownParserConfig, delete_markup_backward,
    insert_newline_continue_markup, markdown_keymap, paste_url_as_link,
};

/// Options with native consumers in the Markdown package extension.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MarkdownConfig {
    /// Enable the Enter and Backspace markup commands for host key dispatch.
    pub add_keymap: bool,
    /// Register the tag source in Markdown prose, not in mounted HTML.
    pub complete_html_tags: bool,
    /// Convert a URL paste over the main plain-text selection to a link.
    /// This runs before the clipboard input filters.
    pub paste_url_as_link: bool,
}

impl Default for MarkdownConfig {
    fn default() -> Self {
        Self {
            add_keymap: true,
            complete_html_tags: true,
            paste_url_as_link: true,
        }
    }
}

#[derive(Clone)]
struct InstalledConfig {
    host: MarkdownConfig,
    parser: Arc<MarkdownParserConfig>,
}

static CONFIG: LazyLock<Facet<InstalledConfig, Option<InstalledConfig>>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&InstalledConfig]| inputs.first().map(|config| (*config).clone()))
});
static DEFAULT_PARSER: LazyLock<Arc<MarkdownParserConfig>> = LazyLock::new(Arc::default);

struct MarkdownRefresh {
    source: Arc<SupportedDocument>,
    parser: Arc<MarkdownParserConfig>,
    published: Arc<SupportedDocument>,
}

static REFRESH: LazyLock<StateEffectType<Arc<MarkdownRefresh>>> =
    LazyLock::new(|| StateEffectType::with_validation(validate_refresh));

static DOCUMENT: LazyLock<StateField<SupportedDocument>> = LazyLock::new(|| {
    StateField::define_shared(
        |state| {
            let config = state.facet(&CONFIG)?;
            let config = config
                .as_ref()
                .as_ref()
                .ok_or(ConfigurationError::InvalidFieldData)?;
            parse(state, config).map(Arc::new)
        },
        |previous: &Arc<SupportedDocument>, update| {
            let next = update.state().facet(&CONFIG)?;
            let next = next
                .as_ref()
                .as_ref()
                .ok_or(ConfigurationError::InvalidFieldData)?;
            let policy = mount_line_policy(update.state())?;
            if let Some(refresh) = refresh_effects(update.transaction()).next() {
                if !Arc::ptr_eq(&refresh.parser, &next.parser)
                    || mount_line_policy(update.start())? != policy
                {
                    return Err(ConfigurationError::InvalidFieldData);
                }
                return Ok(Arc::clone(&refresh.published));
            }
            let start = update.start().facet(&CONFIG)?;
            let previous_policy = syntax(previous).mount_line_policy;
            if !start
                .as_ref()
                .as_ref()
                .is_some_and(|start| Arc::ptr_eq(&start.parser, &next.parser))
                || previous_policy.lone_cr_breaks() != policy.lone_cr_breaks()
                || (previous_policy != policy
                    && previous.markdown_mounts().any(|mount| {
                        matches!(
                            mount.language(),
                            NativeLanguage::LezerGrammar
                                | NativeLanguage::Python
                                | NativeLanguage::Wast
                        )
                    }))
            {
                return parse(update.state(), next).map(Arc::new);
            }
            let changes = update.transaction().changes();
            if changes.is_empty() {
                Ok(Arc::clone(previous))
            } else if previous_policy != policy {
                // An edit can add a mount that needs the full policy to a
                // snapshot kept across equivalent separator settings.
                parse(update.state(), next).map(Arc::new)
            } else {
                previous
                    .reparse(changes)
                    .map(Arc::new)
                    .map_err(|error| match error {
                        SyntaxUpdateError::StrictSyntax(error) => {
                            ConfigurationError::StrictSyntax(error)
                        }
                        _ => ConfigurationError::InvalidFieldData,
                    })
            }
        },
        StateFieldOptions::default().provide(|_| {
            Extension::group([
                crate::language::stock_brackets::markdown_bracket_provider(),
                super::quotes::extension(),
                crate::language::stock_folds::markdown_fold_extension(),
                clipboard_paste_handler(markdown_paste_transaction),
                syntax_indent_fallback(|state, lines| {
                    let Some(snapshot) = markdown_snapshot(state) else {
                        return IndentDecision::Defer;
                    };
                    snapshot
                        .markdown_code_indentation(state, lines)
                        .map_or(IndentDecision::Inherit, IndentDecision::Column)
                }),
                fold_service(|state, start, end| {
                    let snapshot = markdown_snapshot(state)?;
                    syntax(&snapshot).heading_fold(start, end)
                }),
                language_data_provider(|state, at, side| {
                    let Some(snapshot) = markdown_snapshot(state) else {
                        return Vec::new();
                    };
                    if let Some(data) = snapshot.markdown_mounted_data_at(state, at, side) {
                        return data;
                    }
                    let mut data = snapshot.data_at(at, side);
                    if config(state).is_some_and(|config| config.complete_html_tags)
                        && snapshot.language_at(at, side) == Some(NativeLanguage::Markdown)
                    {
                        data.push(Arc::clone(&HTML_TAG_COMPLETION));
                    }
                    data
                }),
            ])
        }),
    )
});

/// The callable `autocomplete` datum on the Markdown host language.
pub type MarkdownCompletionSource = fn(&EditorState, usize, bool) -> Option<SourceResult>;

static HTML_TAG_COMPLETION: LazyLock<Arc<LanguageData>> = LazyLock::new(|| {
    Arc::new(LanguageData::default().with(
        "autocomplete",
        complete_html_tag as MarkdownCompletionSource,
    ))
});

/// Install CommonMark for the whole document, with native HTML mounts and
/// no code-fence parser. The extension tracks accepted edits in UTF-8 bytes
/// and registers heading folds before syntax fallback. The installed syntax
/// can fold mounted HTML when there is no Markdown fold on the queried line.
/// Fold ranges use the original source bytes, including any quote markup in
/// the range. The first configuration in extension precedence order wins.
/// Default HTML support supplies one CSS completion source at CSS mounts.
/// The host can pass raw clipboard text to [`crate::view::plan_clipboard_paste`].
/// An enabled URL paste handler runs before plain-text input filters.
pub fn markdown(config: MarkdownConfig) -> Extension {
    install(config, Arc::clone(&DEFAULT_PARSER))
}

/// Install a selected Markdown dialect and native code parsers.
/// The editor resolves a named parser before the fallback. It rebuilds the
/// snapshot when the parser configuration changes. A strict child parse error
/// rejects state creation or the complete transaction. Mounted Python and
/// WAST under explicit LF keep CR before LF as syntax content. Native line
/// queries on raw text still treat CRLF as one break. Mounted Python supplies
/// indentation, bracket matching, and folds in quoted fences. Indentation uses
/// host columns, including any Markdown prefix for delimiter alignment.
/// Mounted Python, JSON, and contiguous Lezer grammar fences supply quote syntax
/// in original bytes unless a higher-precedence provider is installed.
/// This does not install automatic
/// bracket input. Named fence selection does not install the selected language's
/// completion support. For a stylesheet, install
/// [`NativeLanguage::stylesheet_support_extension`] separately if needed.
pub fn markdown_with_parser(config: MarkdownConfig, parser: MarkdownParserConfig) -> Extension {
    install(config, Arc::new(parser))
}

/// Return the parser options from `markdown_with_parser`. A stock
/// `markdown` installation leaves the native host's own fence routing alone.
pub fn configured_markdown_parser(state: &EditorState) -> Option<Arc<MarkdownParserConfig>> {
    let config = state
        .context()
        .facet(&CONFIG)
        .expect("typed Markdown config");
    let parser = &config.as_ref().as_ref()?.parser;
    (!Arc::ptr_eq(parser, &DEFAULT_PARSER)).then(|| Arc::clone(parser))
}

fn install(host: MarkdownConfig, parser: Arc<MarkdownParserConfig>) -> Extension {
    let keys = if host.add_keymap {
        keymap_input(Vec::from(markdown_keymap())).with_precedence(Precedence::High)
    } else {
        Extension::default()
    };
    Extension::group([
        crate::language_data::independent_parser(|state, text| {
            let context = state.context();
            let config = context.facet(&CONFIG)?;
            config
                .as_ref()
                .as_ref()
                .map(|config| parse_text(&context, text, config))
                .transpose()
        }),
        CONFIG.of(InstalledConfig { host, parser }),
        DOCUMENT.extension(),
        keys,
        // The stock HTML support also registers a CSS source for any CSS mount.
        NativeLanguage::Css
            .stylesheet_support_extension()
            .expect("stock CSS"),
    ])
}

fn mount_line_policy(state: &StateContext<'_>) -> Result<WastLinePolicy, ConfigurationError> {
    Ok(WastLinePolicy::for_editor(
        state.facet(&LINE_SEPARATOR)?.as_deref(),
    ))
}

fn parse(
    state: &StateContext<'_>,
    config: &InstalledConfig,
) -> Result<SupportedDocument, ConfigurationError> {
    parse_text(state, state.text().clone(), config)
}

fn parse_text(
    state: &StateContext<'_>,
    text: crate::Text,
    config: &InstalledConfig,
) -> Result<SupportedDocument, ConfigurationError> {
    SupportedDocument::parse_markdown_with_mount_lines(
        text,
        StreamSettings::default(),
        Arc::clone(&config.parser),
        mount_line_policy(state)?,
    )
    .map_err(ConfigurationError::StrictSyntax)
}

/// The active syntax snapshot, or `None` if the extension is not installed.
/// Use [`markdown_completions`] to query the configured completion sources.
pub fn markdown_snapshot(state: &EditorState) -> Option<Arc<SupportedDocument>> {
    state
        .context()
        .field(&DOCUMENT)
        .expect("typed Markdown document field")
}

/// Stage a syntax-only update for fences whose selected loads now have support.
/// The host polls the loads separately. This does not run the resolver, start
/// attempts, or change the state. Return `None` if there is nothing to publish.
/// Apply the transaction to a state with the same Markdown snapshot and parser.
/// It does not record history. It bypasses filters, but extenders still run.
/// A stale plan or a combined text, selection, or parser change is rejected.
pub fn plan_markdown_refresh(state: &EditorState) -> Result<Option<Transaction>, EditError> {
    let (Some(source), Some(parser)) =
        (markdown_snapshot(state), configured_markdown_parser(state))
    else {
        return Ok(None);
    };
    let policy = mount_line_policy(&state.context())?;
    let Some(published) = source
        .refresh_markdown_mounts(policy)
        .map_err(ConfigurationError::StrictSyntax)?
    else {
        return Ok(None);
    };
    let refresh = MarkdownRefresh {
        source,
        parser,
        published: Arc::new(published),
    };
    Ok(Some(
        Transaction::default()
            .with_effects([REFRESH.of(Arc::new(refresh))])
            .with_add_to_history(false)
            .without_filtering(),
    ))
}

fn refresh_effects(transaction: &Transaction) -> impl Iterator<Item = &Arc<MarkdownRefresh>> {
    transaction
        .effects()
        .iter()
        .filter_map(|effect| effect.get(&REFRESH))
}

fn validate_refresh(
    refresh: &Arc<MarkdownRefresh>,
    transaction: &Transaction,
    start: StateContext<'_>,
    phase: TransactionValidation<'_>,
) -> Result<(), ConfigurationError> {
    let valid = match phase {
        TransactionValidation::Before => {
            refresh_effects(transaction).nth(1).is_none()
                && transaction.changes().is_empty()
                && transaction.selection().is_none()
                && !transaction.add_to_history()
                && start
                    .field(&DOCUMENT)?
                    .is_some_and(|doc| Arc::ptr_eq(&doc, &refresh.source))
        }
        TransactionValidation::After(next) => {
            // The field update does not run if reconfiguration removes Markdown.
            start.selection() == next.selection()
                && next
                    .field(&DOCUMENT)?
                    .is_some_and(|doc| Arc::ptr_eq(&doc, &refresh.published))
        }
        TransactionValidation::Configuration(_) => true,
    };
    valid
        .then_some(())
        .ok_or(ConfigurationError::InvalidFieldData)
}

fn config(state: &EditorState) -> Option<MarkdownConfig> {
    state
        .context()
        .facet(&CONFIG)
        .expect("typed Markdown config")
        .as_ref()
        .as_ref()
        .map(|config| config.host)
}

fn syntax(document: &SupportedDocument) -> &MarkdownDocument {
    let NativeSyntax::Markdown(syntax) = document.syntax() else {
        unreachable!("Markdown support uses Markdown syntax");
    };
    syntax
}

/// Get the configured markup bindings. A host should try these before its
/// default bindings, falling through when the command returns no transaction.
pub fn markdown_keymap_for(state: &EditorState) -> Option<[KeyBinding<MarkdownMarkupCommand>; 2]> {
    config(state).filter(|config| config.add_keymap)?;
    Some(markdown_keymap())
}

/// Plan a stock binding from the opt-in Markdown extension. Return `None`
/// when disabled, read-only, or the command cannot edit all selection ranges.
/// Call [`insert_newline_continue_markup`] or [`delete_markup_backward`] to
/// run a command independently of the keymap.
pub fn plan_markdown_markup(state: &EditorState, command: MarkdownMarkupCommand) -> CommandResult {
    if !config(state).is_some_and(|config| config.add_keymap) {
        return Ok(None);
    }
    match command {
        MarkdownMarkupCommand::Continue => insert_newline_continue_markup(state),
        MarkdownMarkupCommand::DeleteBackward => delete_markup_backward(state),
    }
}

/// Try only Markdown's paste policy on raw clipboard text. Return `None`
/// when disabled, read-only, or the paste is not eligible. For full routing,
/// including plain-text fallback, use [`crate::view::plan_clipboard_paste`] instead.
pub fn plan_markdown_paste(state: &EditorState, clipboard: &str) -> CommandResult {
    Ok(markdown_paste_transaction(state, clipboard))
}

fn markdown_paste_transaction(state: &EditorState, clipboard: &str) -> Option<Transaction> {
    if state.read_only() || !config(state).is_some_and(|config| config.paste_url_as_link) {
        return None;
    }
    let snapshot = markdown_snapshot(state)?;
    if snapshot.language_at(state.selection().main().range().start, Assoc::After)
        != Some(NativeLanguage::Markdown)
    {
        return None;
    }
    paste_url_as_link(syntax(&snapshot), state, clipboard)
}

/// Query the installed completion source at an original UTF-8 byte offset.
/// Mounted HTML services are independent of `complete_html_tags`.
pub fn markdown_completions(
    state: &EditorState,
    position: usize,
    explicit: bool,
) -> Vec<SourceResult> {
    let Some(snapshot) = markdown_snapshot(state) else {
        return Vec::new();
    };
    match snapshot.language_at(position, Assoc::Before) {
        Some(NativeLanguage::Markdown) => state
            .language_data_at::<MarkdownCompletionSource>("autocomplete", position, Assoc::Before)
            .into_iter()
            .filter_map(|source| source(state, position, explicit))
            .collect(),
        Some(_) => snapshot.completions(position, explicit),
        None => Vec::new(),
    }
}

fn complete_html_tag(state: &EditorState, at: usize, explicit: bool) -> Option<SourceResult> {
    config(state).filter(|config| config.complete_html_tags)?;
    let snapshot = markdown_snapshot(state)?;
    if snapshot.language_at(at, Assoc::Before) != Some(NativeLanguage::Markdown) {
        return None;
    }
    super::markdown_completion_source(syntax(&snapshot), at, explicit)
}
