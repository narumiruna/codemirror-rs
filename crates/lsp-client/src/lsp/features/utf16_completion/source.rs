use super::*;
use codemirror_autocomplete::autocomplete::utf16::{CompletionApply, CompletionResultWithHooks};
use codemirror_state::{EditError, utf16::Text};

struct Extra {
    index: usize,
    insert: Vec<u16>,
    edits: Vec<Utf16TextEdit>,
}

impl Utf16CompletionList {
    /// Convert the reply to a source result in the original request coordinates.
    /// Replay maps side edits and replaces only options with a custom apply action.
    pub fn into_source_result(self) -> Arc<CompletionResultWithHooks> {
        let mut extras = Vec::new();
        let mut options = Vec::with_capacity(self.items.len());
        for (index, i) in self.items.into_iter().enumerate() {
            let mut picked = i.picked(&Completion::new(&i.filter_label));
            picked.display_label = Some(i.display_label);
            picked.sort_text = i.sort_text;
            picked.detail = i.detail;
            picked.kind = i
                .kind
                .and_then(option_kind)
                .map(|s| s.encode_utf16().collect());
            picked.info_markdown = matches!(
                i.documentation,
                Some(Utf16CompletionDocumentation::Markdown(_))
            );
            picked.info = i.documentation.map(|d| match d {
                Utf16CompletionDocumentation::String(s)
                | Utf16CompletionDocumentation::PlainText(s)
                | Utf16CompletionDocumentation::Markdown(s) => s,
            });
            if i.insert_text_format == InsertTextFormat::Snippet {
                picked.snippet = Some(Arc::new(Snippet::parse_utf16(&snippet_template(
                    &i.insert_text,
                ))));
            } else if let Some(edits) = i.additional_text_edits {
                extras.push(Extra {
                    index,
                    insert: i.insert_text,
                    edits,
                });
            } else if i.insert_text != i.filter_label {
                picked.insert = Some(i.insert_text);
            }
            options.push(Arc::new(picked));
        }
        let result = CompletionSourceResult {
            from: self.request_range.start,
            to: Some(self.request_range.end),
            options: options.into(),
            filter: true,
            commit_characters: self.commit_characters.unwrap_or_default(),
            valid_for: self.validity.map(|rule| {
                Arc::new(
                    move |text: &[u16], range: UnitRange<usize>, state: &EditorState| {
                        rule.matches(text, range, state)
                    },
                ) as CompletionValidity
            }),
        };
        if extras.is_empty() {
            return Arc::new(result.into());
        }
        actions(result, self.snapshot.synced, extras.into(), None)
    }
}

fn actions(
    mut result: CompletionSourceResult,
    doc: Text,
    extras: Arc<[Extra]>,
    mapping: Option<Arc<ChangeDesc>>,
) -> Arc<CompletionResultWithHooks> {
    let options = Arc::make_mut(&mut result.options);
    for (i, extra) in extras.iter().enumerate() {
        let (extras, doc, mapping) = (extras.clone(), doc.clone(), mapping.clone());
        Arc::make_mut(&mut options[extra.index]).apply =
            Some(CompletionApply::new(move |state, _, primary| {
                let extra = &extras[i];
                prepare_extra(
                    state,
                    primary,
                    &extra.insert,
                    &doc,
                    &extra.edits,
                    mapping.as_deref(),
                )
                .map(Some)
                .map_err(|_| EditError::InvalidRange)
            }));
    }
    Arc::new(CompletionResultWithHooks {
        result,
        map: Some(Arc::new(move |previous, change| {
            let next = match mapping.as_ref() {
                Some(old) => old.compose(change).ok()?,
                None => change.clone(),
            };
            Some(actions(
                previous.result.clone(),
                doc.clone(),
                extras.clone(),
                Some(Arc::new(next)),
            ))
        })),
        update: None,
        get_match: None,
    })
}

pub(super) fn prepare_extra<'a>(
    state: &'a EditorState,
    primary: UnitRange<usize>,
    insert: &[u16],
    doc: &Text,
    edits: &[Utf16TextEdit],
    mapping: Option<&ChangeDesc>,
) -> Result<PreparedTransaction<'a>, LspError> {
    let base =
        insert_completion_text(state, primary, insert).map_err(|_| LspError::InvalidChangeSet)?;
    let mut changes = Vec::with_capacity(edits.len());
    for edit in edits {
        let range = match unit_range(doc, edit.range) {
            Ok(range) => range,
            Err(LspError::InvalidPosition(_)) => continue,
            Err(error) => return Err(error),
        };
        let start = if let Some(mapping) = mapping {
            if mapping.touches_range(range.clone()) != RangeTouch::None {
                continue;
            }
            mapping
                .map_pos(range.start, Assoc::After, MapMode::Simple)
                .ok_or(LspError::InvalidChangeSet)?
        } else {
            range.start
        };
        changes.push(ChangeSpec {
            range: start..start + range.len(),
            insert: TextInput::Units(&edit.new_text),
        });
    }
    // The two specs start on the same draft. The state maps the primary
    // selection through the accepted side edits and runs transaction hooks once.
    state
        .prepare_transaction(&[
            base.as_spec(),
            TransactionSpec {
                changes: Some(TransactionChanges::Specs(&changes)),
                ..Default::default()
            },
        ])
        .map_err(|_| LspError::InvalidChangeSet)
}
