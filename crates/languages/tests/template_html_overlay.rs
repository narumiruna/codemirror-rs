use std::{ops::Range, sync::Arc};

use codemirror_languages::language::{
    jinja::{
        TemplateHtmlOverlay, TemplateLanguage, TemplateUnitSyntax, jinja_language,
        jinja_syntax_utf16,
    },
    lezer::SyntaxNode,
    liquid::{liquid_language, liquid_syntax_utf16},
};
use codemirror_state::{
    Assoc,
    utf16::{
        CandidateFilterResult, Change, ChangeSet, Compartment, EditorSelection, EditorState,
        Extension, StateConfig, Text, TextInput, TransactionChanges, TransactionPlan,
        TransactionSpec,
    },
};
use serde_json::{Value, json};

fn records(kind: &str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/template_html_overlay.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |row| row["kind"] == kind)
}

fn language(grammar: &Value) -> &'static TemplateLanguage {
    match grammar.as_str().unwrap() {
        "jinja" => jinja_language(),
        "liquid" => liquid_language(),
        _ => panic!("unknown grammar: {grammar}"),
    }
}

fn syntax(state: &EditorState, lang: &TemplateLanguage) -> Arc<TemplateUnitSyntax> {
    let jinja = jinja_syntax_utf16(state).unwrap();
    let liquid = liquid_syntax_utf16(state).unwrap();
    if lang.name() == "jinja" {
        assert!(liquid.is_none());
        jinja.unwrap()
    } else {
        assert!(jinja.is_none());
        liquid.unwrap()
    }
}

fn text(lines: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(lines.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn state(text: &Text, extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(text),
        EditorSelection::single(0, 0),
        extension,
    )
    .unwrap()
}

fn span(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn nodes(root: SyntaxNode<'_>, overlay: Option<&TemplateHtmlOverlay>) -> Value {
    let mut pending = vec![(0, root)];
    let mut rows = Vec::new();
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        let mut row = json!([
            depth,
            node.term(),
            node.name(),
            range.start,
            range.end,
            node.is_error(),
        ]);
        if let Some(html) = overlay {
            row.as_array_mut().unwrap().push(json!(
                html.source_ranges(range).map(span).collect::<Vec<_>>()
            ));
        }
        rows.push(row);
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(rows)
}

fn check(syntax: &TemplateUnitSyntax, expected: &Value, label: &str) {
    assert_eq!(
        json!(syntax.text().to_units()),
        expected["units"],
        "{label} units"
    );
    assert_eq!(
        nodes(syntax.tree().root(), None),
        expected["outer"],
        "{label} outer"
    );
    let Some(html) = syntax.html_overlay() else {
        assert!(expected["html"].is_null(), "{label} missing HTML");
        return;
    };
    let ranges = html.included_ranges();
    let origin = ranges[0].start;
    let end = ranges.last().unwrap().end;
    assert_eq!(
        html.tree().root().range(),
        0..end - origin,
        "{label} local root"
    );
    assert_eq!(
        html.root_in_source().range(),
        origin..end,
        "{label} source root"
    );
    assert_eq!(
        json!(ranges.iter().cloned().map(span).collect::<Vec<_>>()),
        expected["html"]["ranges"],
        "{label} inclusion"
    );
    assert_eq!(
        nodes(html.root_in_source(), Some(html)),
        expected["html"]["nodes"],
        "{label} HTML"
    );
}

#[test]
fn overlay_ranges_and_both_trees_match_the_stock_wrappers() {
    for row in records("source") {
        let lang = language(&row["grammar"]);
        let label = format!("{} {}", lang.name(), row["label"]);
        let source = text(&row["lines"]);
        let separator = StateConfig::default().with_line_separator(&[u16::from(b'|')]);
        let bare = state(
            &source,
            Extension::group([lang.utf16_extension(), separator.clone().into()]),
        );
        let enabled = lang.with_html_overlay();
        let attached = state(
            &source,
            Extension::group([enabled.utf16_extension(), separator.into()]),
        );
        let bare = syntax(&bare, lang);
        let attached_syntax = syntax(&attached, lang);
        assert!(bare.html_overlay().is_none(), "{label}");
        assert_eq!(
            nodes(bare.tree().root(), None),
            nodes(attached_syntax.tree().root(), None),
            "{label}"
        );
        assert_eq!(
            nodes(
                enabled.parse_utf16(&source.to_units()).unwrap().root(),
                None
            ),
            row["before"]["outer"],
            "{label} raw outer"
        );
        assert_eq!(attached_syntax.text(), &source);
        assert!(
            lang.is_active_at_utf16(&attached, 0, Assoc::Before)
                .unwrap()
        );
        check(&attached_syntax, &row["before"], &label);
        if row["label"] == "broken HTML with a zero-width error" {
            let strict = enabled.configure(Some(true), None);
            let attached = state(&source, strict.utf16_extension());
            check(&syntax(&attached, lang), &row["before"], &label);
        }
    }
}

#[test]
fn overlay_snapshots_use_accepted_edits_and_keep_old_ranges() {
    for row in records("edit") {
        let lang = language(&row["grammar"]);
        let at = row["at"].as_u64().unwrap() as usize;
        let accepted = text(&row["accepted"]);
        let source = text(&row["lines"]);
        let config = StateConfig::default()
            .with_line_separator(&[u16::from(b'|')])
            .with_candidate_filter(move |candidate| {
                if candidate.plan().changes.is_empty() {
                    return Ok(CandidateFilterResult::Keep);
                }
                let mut plan = candidate.plan().clone();
                plan.changes = ChangeSet::of(
                    plan.changes.desc().length(),
                    [Change::new(at..at + 1, accepted.clone())],
                )?;
                Ok(CandidateFilterResult::Replace(plan))
            });
        let slot = Compartment::new();
        let enabled = lang.with_html_overlay().configure(Some(true), None);
        let start = state(
            &source,
            Extension::group([config.into(), slot.of(enabled.utf16_extension())]),
        );
        let first = syntax(&start, lang);
        let proposed =
            ChangeSet::of(source.len(), [Change::new(at..at + 1, Text::default())]).unwrap();
        let applied = start
            .prepare_transaction(&[TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&proposed)),
                ..TransactionSpec::default()
            }])
            .unwrap()
            .apply()
            .unwrap();
        let second = syntax(&applied.state, lang);
        assert!(!Arc::ptr_eq(&first, &second));
        assert_eq!(applied.inverse.apply(applied.state.text()).unwrap(), source);
        check(&second, &row["after"], "filtered edit");
        assert_eq!(second.text().to_units()[at - 1], 0xd83d);
        let html = second.html_overlay().unwrap();
        assert_eq!(html.source_ranges(at..at + 7).count(), 0);
        assert_eq!(
            html.source_ranges(at - 1..at + 8).collect::<Vec<_>>(),
            [at - 1..at, at + 7..at + 8]
        );
        assert_eq!(second.text().to_units()[at + 7], 0xde00);

        let edit = &row["followUp"];
        let at = edit["at"].as_u64().unwrap() as usize;
        let change = ChangeSet::of(
            second.text().len(),
            [Change::new(at..at + 1, text(&edit["lines"]))],
        )
        .unwrap();
        let after = applied
            .state
            .prepare_transaction(&[TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&change)),
                unfiltered: true,
                ..TransactionSpec::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state;
        let third = syntax(&after, lang);
        check(&third, &edit["after"], "stored break edit");
        assert_eq!(third.text().line(1).unwrap().range.end, at + 2);
        assert_eq!(third.text().line(2).unwrap().range.start, at + 3);
        let selected = after
            .update(
                &ChangeSet::of(third.text().len(), []).unwrap(),
                Some(EditorSelection::single(at, at)),
            )
            .unwrap()
            .state;
        assert!(Arc::ptr_eq(&third, &syntax(&selected, lang)));

        let mut plan = TransactionPlan::new(ChangeSet::of(third.text().len(), []).unwrap());
        plan.effects.push(slot.reconfigure(lang.utf16_extension()));
        let bare = plan.apply(&selected).unwrap().state;
        assert!(syntax(&bare, lang).html_overlay().is_none());
        assert!(Arc::ptr_eq(&first, &syntax(&start, lang)));
        check(&first, &row["before"], "retained before edit");
        check(&second, &row["after"], "retained filtered edit");
        check(&third, &edit["after"], "retained after reconfiguration");
    }
}
