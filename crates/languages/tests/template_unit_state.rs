use std::{ops::Range, ptr, sync::Arc};

use codemirror_autocomplete::autocomplete::{
    brackets::utf16::CloseBracketData, utf16::completion_sources_at,
};
use codemirror_commands::utf16::CommentTokens;
use codemirror_language::lezer::select_tags;
use codemirror_languages::{
    language::{
        HighlightTag, TagModifier,
        jinja::{TemplateUnitSyntax, jinja_syntax_utf16},
        lezer::{
            CLOSED_BY, GROUP, LANGUAGE_DATA, LanguageFacet, OPENED_BY, ParseError, SyntaxTree,
            UNIT_FOLD, UNIT_INDENT, style_tags, unit_highlight_snapshot,
        },
        liquid::liquid_syntax_utf16,
        utf16::{IndentContext, IndentOptions, foldable, get_indentation},
    },
    language_data::{TemplateLanguage, jinja_language, json_language, liquid_language},
};
use codemirror_state::{
    Assoc, ConfigurationError, EditError, LanguageData,
    utf16::{
        CandidateFilterResult, Change, ChangePermission, ChangeSet, Compartment, EditorSelection,
        EditorState, Extension, Precedence, StateConfig, Text, TextInput, TransactionChanges,
        TransactionPlan, TransactionSpec,
    },
};
use serde_json::{Value, json};

fn records(kind: &str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/template_unit_state.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |row| row["kind"] == kind)
}

fn language(name: &Value) -> &'static TemplateLanguage {
    match name.as_str() {
        Some("jinja") => jinja_language(),
        Some("liquid") => liquid_language(),
        _ => panic!("unknown template language {name}"),
    }
}

fn syntax(state: &EditorState, lang: &TemplateLanguage) -> Option<Arc<TemplateUnitSyntax>> {
    let jinja = jinja_syntax_utf16(state).unwrap();
    let liquid = liquid_syntax_utf16(state).unwrap();
    if lang.name() == "jinja" {
        assert!(liquid.is_none());
        jinja
    } else {
        assert!(jinja.is_none());
        liquid
    }
}

fn text(lines: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(lines.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn state(text: &Text, ext: Extension) -> Result<EditorState, EditError> {
    EditorState::new_with_extensions(TextInput::Text(text), EditorSelection::single(0, 0), ext)
}

fn tags(tags: &[HighlightTag]) -> Vec<&str> {
    tags.iter()
        .map(|tag| match (tag.name(), tag.modifiers()) {
            (name, []) => name,
            ("variableName", [TagModifier::Definition]) => "variableName.definition",
            ("variableName", [TagModifier::Function]) => "variableName.function",
            ("variableName", [TagModifier::Special]) => "variableName.special",
            ("variableName", [TagModifier::Standard]) => "variableName.standard",
            _ => panic!("unexpected tag {tag:?}"),
        })
        .collect()
}

#[test]
fn stock_rows_and_typed_triggers_match_pins() {
    for row in records("rows") {
        let lang = language(&row["grammar"]);
        let actual = lang
            .node_types()
            .map(|node| {
                let style = select_tags(node, std::iter::empty());
                json!([
                    node.term(),
                    node.name(),
                    node.is_top(),
                    node.is_skipped(),
                    node.is_anonymous(),
                    node.is_error(),
                    node.prop(&GROUP),
                    node.prop(&OPENED_BY),
                    node.prop(&CLOSED_BY),
                    node.prop(&UNIT_INDENT).is_some(),
                    node.prop(&UNIT_FOLD).is_some(),
                    node.data_facet() == Some(lang.data_facet()),
                    style.map(|style| json!([tags(style.tags), style.inherit, style.opaque]))
                ])
            })
            .collect::<Vec<_>>();
        let expected = row["rows"].as_array().unwrap();
        assert_eq!(actual.len(), expected.len(), "{}", lang.name());
        for (actual, expected) in actual.iter().zip(expected) {
            assert_eq!(actual, expected, "{}", lang.name());
        }
        let state = state(&Text::default(), Extension::default()).unwrap();
        let data = lang.data_facet().read_utf16(&state.context()).unwrap();
        assert_eq!(data.len(), 1);
        let data = &data[0];
        let indent = data.get::<fn(&[u16]) -> bool>("indentOnInput").unwrap();
        let keys = if data.get::<CommentTokens>("commentTokens").is_some() {
            vec!["commentTokens", "indentOnInput"]
        } else {
            vec!["indentOnInput"]
        };
        assert!(data.get::<CloseBracketData>("closeBrackets").is_none());
        assert!(data.get::<Vec<u16>>("wordChars").is_none());
        assert_eq!(json!(keys), row["keys"]);
        let prefixes: Vec<Vec<u16>> = serde_json::from_value(row["prefixes"].clone()).unwrap();
        assert_eq!(
            json!(
                prefixes
                    .iter()
                    .map(|prefix| indent(prefix))
                    .collect::<Vec<_>>()
            ),
            row["matches"]
        );
    }
}

fn span(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn nodes(tree: &SyntaxTree) -> Vec<Value> {
    let mut pending = vec![(0, tree.root())];
    let mut rows = Vec::new();
    while let Some((depth, node)) = pending.pop() {
        let row = node.node_type().unwrap();
        let [from, to] = span(node.range());
        assert_eq!(row.term(), node.term());
        assert_eq!(row.name(), node.name());
        rows.push(json!([depth, node.term(), node.name(), from, to]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    rows
}

fn check_snapshot(state: &EditorState, row: &Value, lang: &TemplateLanguage, label: &str) {
    let syntax = syntax(state, lang).unwrap();
    assert_eq!(syntax.text(), state.text());
    assert_eq!(syntax.name(), lang.name());
    let tree = syntax.tree();
    let range = tree.root().range();
    assert_eq!(range, 0..state.text().len());
    assert_eq!(json!(state.text().to_units()), row["units"], "{label}");
    let types = tree.configured_node_types().unwrap();
    assert!(
        lang.node_types()
            .all(|node| ptr::eq(node, types.get(node.term()).unwrap()))
    );
    assert_eq!(json!(nodes(tree)), row["nodes"], "{label} nodes");
    let high = unit_highlight_snapshot(state).unwrap().unwrap();
    assert_eq!(
        high.highlight_context(range.clone()),
        tree.highlight_context()
    );
    let highlights = high
        .highlights(range.clone())
        .unwrap()
        .map(|h| json!([h.range.start, h.range.end, tags(h.tags)]))
        .collect::<Vec<_>>();
    assert_eq!(json!(highlights), row["highlights"], "{label} highlights");
    let context = IndentContext::new(state, IndentOptions::default()).unwrap();
    let mut indents = Vec::new();
    let mut folds = Vec::new();
    for n in 1..=state.text().line_count() {
        let line = state.text().line(n).unwrap().range;
        indents.push(get_indentation(&context, line.start).unwrap());
        folds.push(foldable(state, line).map(span));
    }
    assert_eq!(json!(folds), row["folds"], "{label} folds");
    assert_eq!(json!(indents), row["indents"], "{label} indents");
    for query in row["simulated"].as_array().unwrap() {
        let (at, double, expected): (usize, bool, Option<usize>) =
            serde_json::from_value(query.clone()).unwrap();
        let context = IndentContext::new(
            state,
            IndentOptions {
                simulate_break: Some(at),
                simulate_double_break: double,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            get_indentation(&context, at).unwrap(),
            expected,
            "{label} simulated {query}"
        );
    }
    assert_eq!(
        json!(
            lang.find_regions_utf16(state)
                .unwrap()
                .into_iter()
                .map(span)
                .collect::<Vec<_>>()
        ),
        row["regions"]
    );
    let inner = state
        .text()
        .to_units()
        .windows(2)
        .position(|p| p == [0xd83d, 0xde00])
        .map_or(0, |at| at + 1);
    let sides = [Assoc::Before, Assoc::After];
    let positions = [0, inner, range.end];
    assert_eq!(
        json!(
            positions.map(|at| sides.map(|side| lang.is_active_at_utf16(state, at, side).unwrap()))
        ),
        row["presence"]
    );
    assert!(
        !lang
            .is_active_at_utf16(state, range.end + 1, Assoc::Before)
            .unwrap()
    );
    let data =
        positions.map(|at| {
            sides.map(|side| {
                let comments = state
                    .language_data_at::<CommentTokens>("commentTokens", at, side)
                    .unwrap();
                let comments = comments.iter().map(|comment| {
            assert!(comment.block.is_none());
            json!({"line": String::from_utf16(comment.line.as_deref().unwrap()).unwrap()})
        }).collect::<Vec<_>>();
                assert!(
                    state
                        .language_data_at::<CloseBracketData>("closeBrackets", at, side)
                        .unwrap()
                        .is_empty()
                );
                assert!(
                    state
                        .language_data_at::<Vec<u16>>("wordChars", at, side)
                        .unwrap()
                        .is_empty()
                );
                assert!(completion_sources_at(state, at).unwrap().is_empty());
                let triggers = state
                    .language_data_at::<fn(&[u16]) -> bool>("indentOnInput", at, side)
                    .unwrap();
                json!({"commentTokens": comments, "indentOnInput": triggers.len(),
            "closeBrackets": [], "wordChars": [], "autocomplete": []})
            })
        });
    assert_eq!(json!(data), row["data"], "{label} metadata");
}

fn strict_offset(error: EditError) -> usize {
    match error {
        EditError::Configuration(ConfigurationError::StrictSyntax(
            ParseError::UnexpectedToken { offset, .. },
        )) => offset,
        _ => panic!("expected strict syntax rejection: {error:?}"),
    }
}

#[test]
fn syntax_and_services_preserve_stored_units_and_surrogate_halves() {
    for row in records("source") {
        let lang = language(&row["grammar"]);
        let label = format!("{} {}", lang.name(), row["label"]);
        let original = text(&row["lines"]);
        let strict = lang.configure(Some(true), None);
        let make = |lang: &TemplateLanguage| {
            state(
                &original,
                Extension::group([
                    lang.utf16_extension(),
                    StateConfig::default()
                        .with_line_separator(&[b'|' as u16])
                        .into(),
                ]),
            )
        };
        let before = if let Some(offset) = row["offset"].as_u64() {
            assert_eq!(
                strict_offset(make(&strict).unwrap_err()) as u64,
                offset,
                "{label}"
            );
            make(lang).unwrap()
        } else {
            make(&strict).unwrap()
        };
        assert_eq!(before.text(), &original);
        check_snapshot(&before, &row, lang, &label);
        if let Some(at) = row["edit"]["at"].as_u64() {
            let at = usize::try_from(at).unwrap();
            let old = syntax(&before, lang).unwrap();
            let edit = Change::new(at..at + 1, Text::from_lines(&[&[b'q' as u16]]).unwrap());
            let applied = before
                .update(&ChangeSet::of(original.len(), [edit]).unwrap(), None)
                .unwrap();
            assert_eq!(
                applied.state.text().to_units()[at - 1..=at],
                [0xd83d, b'q' as u16]
            );
            check_snapshot(&applied.state, &row["edit"]["after"], lang, &label);
            assert_eq!(
                applied.inverse.apply(applied.state.text()).unwrap(),
                original
            );
            assert!(Arc::ptr_eq(&old, &syntax(&before, lang).unwrap()));
        }
    }
}

#[test]
fn precedence_and_configured_root_data_follow_the_winning_snapshot() {
    for (lang, other) in [
        (jinja_language(), liquid_language()),
        (liquid_language(), jinja_language()),
    ] {
        let bad = Text::from_lines(&[&[0xd83d, 0xde00], &[b'{' as u16, b'{' as u16]]).unwrap();
        let strict = other.configure(Some(true), Some("inactive strict"));
        let alt = LanguageFacet::with_utf16_default(
            None,
            Some(LanguageData::default().with("probe", "alternate")),
        );
        let root = alt.clone();
        let configured = lang.configure(None, Some("configured")).with_node_props(&[
            LANGUAGE_DATA.add(move |row| row.is_top().then(|| Some(root.clone()))),
            style_tags([("{{", vec![HighlightTag::new("labelName")])]).unwrap(),
        ]);
        let no_data =
            lang.with_node_props(&[LANGUAGE_DATA.add(|row| row.is_top().then_some(None))]);
        let winning = lang.utf16_extension();
        let slot = Compartment::new();
        let before = state(
            &bad,
            Extension::group([
                slot.of(Extension::group([
                    strict.utf16_extension(),
                    winning.clone(),
                    winning.with_precedence(Precedence::High),
                ])),
                alt.of_utf16(LanguageData::default().with("probe", "installed")),
            ]),
        )
        .unwrap();
        let original = syntax(&before, lang).unwrap();
        assert_eq!(original.name(), lang.name());
        let reconfigure = |state: &EditorState, extension| {
            let mut plan = TransactionPlan::new(ChangeSet::of(state.text().len(), []).unwrap());
            plan.effects.push(slot.reconfigure(extension));
            plan.apply(state).unwrap().state
        };
        let configured_state = reconfigure(
            &before,
            Extension::group([configured.utf16_extension(), strict.utf16_extension()]),
        );
        let published = syntax(&configured_state, lang).unwrap();
        assert_eq!(published.name(), "configured");
        let selected = configured_state
            .update(
                &ChangeSet::of(bad.len(), []).unwrap(),
                Some(EditorSelection::single(1, 1)),
            )
            .unwrap()
            .state;
        assert!(Arc::ptr_eq(&published, &syntax(&selected, lang).unwrap()));
        assert!(!lang.is_active_at_utf16(&selected, 1, Assoc::After).unwrap());
        let regions = lang.find_regions_utf16(&selected).unwrap();
        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0], 0..bad.len());
        assert_eq!(
            selected
                .language_data_at::<&str>("probe", 1, Assoc::After)
                .unwrap(),
            ["installed", "alternate", "installed", "alternate"]
        );
        let high = unit_highlight_snapshot(&selected).unwrap().unwrap();
        assert_eq!(
            tags(high.highlights(3..5).unwrap().next().unwrap().tags),
            ["labelName"]
        );
        let cleared = reconfigure(&selected, no_data.utf16_extension());
        assert!(
            syntax(&cleared, lang)
                .unwrap()
                .tree()
                .root()
                .node_type()
                .unwrap()
                .data_facet()
                .is_none()
        );
        assert!(
            cleared
                .language_data_at::<&str>("probe", 1, Assoc::Before)
                .unwrap()
                .is_empty()
        );
        let detached = reconfigure(&cleared, Extension::default());
        assert!(syntax(&detached, lang).is_none());
        assert!(unit_highlight_snapshot(&detached).unwrap().is_none());
        assert!(Arc::ptr_eq(&original, &syntax(&before, lang).unwrap()));
    }
}

#[test]
fn strict_switches_use_accepted_text_and_errors_leave_the_old_state_unchanged() {
    for row in records("switch") {
        let target = language(&row["grammar"]);
        let strict = target.configure(Some(true), Some("strict"));
        let starting = match row["from"].as_str().unwrap() {
            "json" => json_language().utf16_extension(),
            "bare" => Extension::default(),
            _ => language(&row["from"]).utf16_extension(),
        };
        let before = text(&row["before"]);
        let accepted = text(&row["accepted"]);
        let slot = Compartment::new();
        let config = StateConfig::default();
        let config = match row["hook"].as_str() {
            Some("replace") => {
                let accepted = accepted.clone();
                config.with_candidate_filter(move |candidate| {
                    let mut replacement = candidate.plan().clone();
                    let len = replacement.changes.desc().length();
                    replacement.changes =
                        ChangeSet::of(len, [Change::new(0..len, accepted.clone())])?;
                    Ok(CandidateFilterResult::Replace(replacement))
                })
            }
            Some("reject") => config.with_change_filter(|_, _| ChangePermission::Reject),
            None => config,
            hook => panic!("unexpected hook {hook:?}"),
        };
        let start = state(
            &before,
            Extension::group([slot.of(starting), config.into()]),
        )
        .unwrap();
        let previous = unit_highlight_snapshot(&start).unwrap();
        let change = ChangeSet::of(
            before.len(),
            [Change::new(0..before.len(), text(&row["proposal"]))],
        )
        .unwrap();
        let prepared = start.prepare_transaction(&[TransactionSpec {
            effects: &[slot.reconfigure(strict.utf16_extension())],
            changes: Some(TransactionChanges::Prepared(&change)),
            ..Default::default()
        }]);
        let outcome = match prepared {
            Err(error) => json!({"phase": "prepare", "offset": strict_offset(error)}),
            Ok(candidate) => match candidate.state() {
                Err(error) => {
                    assert_eq!(candidate.apply().unwrap_err(), error);
                    json!({"phase": "state", "offset": strict_offset(error)})
                }
                Ok(state) => {
                    let state = state.clone();
                    let applied = candidate.apply().unwrap();
                    assert!(state.same_snapshot(&applied.state));
                    assert_eq!(state.text(), &accepted);
                    assert_eq!(applied.inverse.apply(state.text()).unwrap(), before);
                    let syntax = syntax(&state, target).unwrap();
                    assert_eq!(syntax.name(), "strict");
                    json!({"units": state.text().to_units(), "nodes": nodes(syntax.tree())})
                }
            },
        };
        assert_eq!(outcome, row["result"], "{} {}", target.name(), row["label"]);
        assert_eq!(start.text(), &before);
        assert_eq!(
            unit_highlight_snapshot(&start).unwrap().is_some(),
            previous.is_some()
        );
    }
}
