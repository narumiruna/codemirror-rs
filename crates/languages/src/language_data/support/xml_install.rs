use std::sync::{Arc, LazyLock};

use crate::{
    Assoc, Change, ChangeSet, EditError, EditorState, Extension, RangeEdit, Transaction,
    autocomplete::session::SourceResult,
    language::{
        LanguageData,
        html::xml_policy_end_tag_name,
        line_projection::splits_crlf,
        markdown::markdown_snapshot,
        xml::{self, NativeXmlSchemaExtension, XmlSchema},
        yaml::frontmatter_language::YamlFrontmatterDocument,
    },
    view::input::input_completion_handler,
};

use super::{
    NativeLanguage, NativeSyntax, SupportedDocument, active_lr_viewport,
    attached_language_snapshot,
    indent_input::{VIEWPORT_INPUT_MAX_BYTES, VIEWPORT_INPUT_MAX_ROUNDS},
    input::close_switched_end_tags,
    route::Grammar,
    xml_language,
};

/// A callable XML `autocomplete` value. Positions use original UTF-8 bytes.
pub type XmlCompletionSource =
    Arc<dyn Fn(&EditorState, usize, bool) -> Option<SourceResult> + Send + Sync>;

pub(super) fn extension() -> Extension {
    static BUNDLE: LazyLock<Extension> =
        LazyLock::new(|| Extension::group([xml_language_extension(), xml_support_extension()]));
    BUNDLE.clone()
}

pub(super) fn xml_support_extension() -> Extension {
    static SUPPORT: LazyLock<Extension> = LazyLock::new(|| xml_support(XmlSchema::default(), true));
    SUPPORT.clone()
}

/// Attach the stock XML language without schema completion or tag auto-close.
pub fn xml_language_extension() -> Extension {
    xml_language().extension()
}

/// Create an owned schema source for attached XML, including XML in Markdown
/// fences, YAML front matter bodies, and published viewport syntax. Register it
/// on the XML language's `autocomplete` data. Results use original byte
/// offsets. A quoted attribute value can span a Markdown prefix. At the end of XML in a
/// closed Markdown fence, do not suggest top-level tags if the XML syntax
/// ends before the host fence and the context has left the XML tree.
/// The text-content whitespace check uses the host's output line separator.
/// The source does not advance viewport parsing or read private stages.
/// This source omits predefined entities. It does not install a parser,
/// register a language-data value, or load a schema.
pub fn xml_schema_source(schema: XmlSchema<'_>) -> XmlCompletionSource {
    let schema = NativeXmlSchemaExtension::new(schema);
    Arc::new(move |state, at, explicit| {
        if active_lr_viewport(&state.context()).is_some() {
            return schema.with_schema(|schema| {
                xml::published_schema_completion(state, at, explicit, schema)
            });
        }
        let Some(snapshot) = attached_language_snapshot(state).or_else(|| markdown_snapshot(state))
        else {
            return schema
                .with_schema(|schema| frontmatter_schema_completion(state, at, explicit, schema));
        };
        let site = snapshot.site(at, Assoc::Before)?;
        let Grammar::Native(NativeSyntax::Xml(doc)) = site.grammar else {
            return None;
        };
        let fence_continues = site.markdown_mount.is_some()
            && site.position.at == doc.text().len()
            // The completion walk can leave an unclosed fence or an indented
            // block and stop in a still-open list or quote instead of Document.
            && matches!(snapshot.syntax(), NativeSyntax::Markdown(markdown)
                if markdown.root().children().any(|block| {
                    let range = block.range();
                    range.start < at && at < range.end
                }));
        schema.with_schema(|schema| {
            xml::schema_completion_source(
                doc,
                (site.position.at, at),
                explicit,
                schema,
                state,
                fence_continues,
                |start| {
                    // The pinned text-content check reads the host document. A
                    // Markdown quote marker between the tag and caret is not space.
                    site.markdown_mount
                        .map_or(start, |mount| mount.source_map().source_offset(start))
                },
            )
        })
    })
}

fn frontmatter_schema_completion(
    state: &EditorState,
    at: usize,
    explicit: bool,
    schema: XmlSchema<'_>,
) -> Option<SourceResult> {
    let mount = YamlFrontmatterDocument::state_snapshot(state)?;
    let mount = mount.as_ref().as_ref()?;
    let NativeSyntax::Xml(doc) = mount.body() else {
        return None;
    };
    let body = mount.body_range();
    if at <= body.start || at > body.end || splits_crlf(state.text().as_str(), at) {
        return None;
    }
    xml::schema_completion_source(
        doc,
        (at - body.start, at),
        explicit,
        schema,
        state,
        false,
        |start| body.start + start,
    )
}

/// Install the stock XML parser and a schema completion source for a headless
/// view. The extension owns a copy of the schema. Pass `false` to omit tag
/// auto-close. Use [`NativeXmlSchemaExtension`] for GPUI schema registration.
pub fn xml_extension(schema: XmlSchema<'_>, auto_close_tags: bool) -> Extension {
    Extension::group([
        xml_language_extension(),
        xml_support(schema, auto_close_tags),
    ])
}

fn xml_support(schema: XmlSchema<'_>, auto_close_tags: bool) -> Extension {
    let source = xml_schema_source(schema);
    let completion =
        xml::stock_data_facet().of(LanguageData::default().with("autocomplete", source));
    if auto_close_tags {
        Extension::group([completion, xml_auto_close_tags_extension()])
    } else {
        completion
    }
}

/// Install the stock XML tag input handler without installing a language or
/// completion source. The headless handler can read XML syntax attached at
/// the root or mounted in a Markdown fence or YAML front matter body. A
/// mounted close edit stays in one source segment and does not replace a
/// Markdown prefix or edit the YAML header.
/// For viewport XML, parse the accepted default in a private job. Keep only
/// the default edit if either document exceeds 64 KiB, the parse fails, or it
/// does not finish within 4,096 rounds. This does not publish the private
/// result or advance the live job.
pub fn xml_auto_close_tags_extension() -> Extension {
    static CLOSE_TAGS: LazyLock<Extension> = LazyLock::new(|| {
        input_completion_handler(|input, default| {
            let start = input.state();
            let at = input.range();
            let typed = input.text();
            if start.read_only() || !at.is_empty() || !matches!(typed, ">" | "/") {
                return Ok(None);
            }
            if !xml_language().is_active_at(start, at.start, Assoc::Before) {
                return Ok(None);
            }
            let state = &default()?.state;
            if let Some(config) = active_lr_viewport(&state.context()) {
                let len = state.text().len();
                if config.language() != NativeLanguage::Xml
                    || start.text().len() > VIEWPORT_INPUT_MAX_BYTES
                    || len > VIEWPORT_INPUT_MAX_BYTES
                {
                    return Ok(None);
                }
                // The close decision uses the candidate's last child.
                // A private prefix cannot prove that a close tag is absent.
                let Ok(step) = config
                    .viewport_job(state.text().clone())
                    .advance(len, VIEWPORT_INPUT_MAX_ROUNDS)
                else {
                    return Ok(None);
                };
                let Some(output) = step.output.filter(|output| output.complete) else {
                    return Ok(None);
                };
                let doc = xml::XmlDocument::from_projected_tree(
                    state.text().clone(),
                    &output.tree,
                    config.lone_cr_breaks(),
                );
                return Ok(
                    xml::close_tags_after(state, &doc, 0, typed, Some(Assoc::Before))?
                        .map(Transaction::with_scroll_into_view),
                );
            }
            let Some(snapshot) =
                attached_language_snapshot(state).or_else(|| markdown_snapshot(state))
            else {
                let mount = YamlFrontmatterDocument::state_snapshot(state);
                let Some(mount) = mount.as_deref().and_then(Option::as_ref) else {
                    return Ok(None);
                };
                let NativeSyntax::Xml(doc) = mount.body() else {
                    return Ok(None);
                };
                return Ok(xml::close_tags_after(
                    state,
                    doc,
                    mount.body_range().start,
                    typed,
                    Some(Assoc::Before),
                )?
                .map(Transaction::with_scroll_into_view));
            };
            match snapshot.syntax() {
                NativeSyntax::Xml(doc) => {
                    Ok(
                        xml::close_tags_after(state, doc, 0, typed, Some(Assoc::Before))?
                            .map(Transaction::with_scroll_into_view),
                    )
                }
                syntax @ NativeSyntax::Html(_) if typed == ">" => {
                    close_switched_end_tags(state, syntax)
                }
                NativeSyntax::Markdown(_) => close_mounted_tags(state, &snapshot, typed),
                _ => Ok(None),
            }
        })
    });
    CLOSE_TAGS.clone()
}

fn close_mounted_tags(
    state: &EditorState,
    snapshot: &SupportedDocument,
    typed: &str,
) -> Result<Option<Transaction>, EditError> {
    let complete = state.change_by_range(|selection| {
        let head = selection.head();
        let mut changes = ChangeSet::default();
        if let Some(site) = snapshot.site(head, Assoc::Before) {
            if let Grammar::Native(NativeSyntax::Xml(doc)) = site.grammar {
                return xml::close_tag_at(
                    doc,
                    site.position.at,
                    typed,
                    selection,
                    Some(Assoc::Before),
                    |at| site.position.source(at),
                );
            }
            // Activation checks only the initial input position. The pin
            // inspects the accepted tree at every selection, including HTML.
            if let Grammar::Html(doc) | Grammar::Native(NativeSyntax::Html(doc)) = site.grammar
                && typed == ">"
                && let Some(name) = xml_policy_end_tag_name(doc, site.position.at)
                && state.text().as_str()[..head].ends_with('>')
            {
                let end = head + usize::from(state.text().as_str()[head..].starts_with('>'));
                changes = ChangeSet::single(Change::new(head..end, format!("</{name}>")))?;
            }
        }
        Ok(RangeEdit {
            changes,
            selection,
            effects: Vec::new(),
        })
    })?;
    Ok((!complete.changes().is_empty()).then(|| complete.with_scroll_into_view()))
}
