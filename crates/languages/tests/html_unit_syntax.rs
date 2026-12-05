use std::{ops::Range, ptr, sync::Arc};

use codemirror_autocomplete::autocomplete::utf16::CompletionSource;
use codemirror_commands::utf16::CommentTokens;
use codemirror_language::{HighlightContext, lezer::select_tags};
use codemirror_languages::{
    language::{
        BidiIsolateOptions, HighlightTag,
        html::{HtmlOptions, html_language, html_syntax_utf16},
        json::json_syntax_utf16,
        lezer::{
            CLOSED_BY, GROUP, ISOLATE, LANGUAGE_DATA, LanguageFacet, LrUnitBracketHandle,
            LrUnitFold, LrUnitIndent, OPENED_BY, ParseError, SyntaxTree,
            UNIT_BRACKET_MATCHING_HANDLE, UNIT_FOLD, UNIT_INDENT, cursor_lr_syntax_utf16,
            select_lr_parent_syntax_utf16, style_tags, unit_bidi_isolate_marks,
            unit_highlight_snapshot,
        },
        utf16::{
            BracketConfig, IndentContext, IndentOptions, foldable, get_indentation, match_brackets,
        },
    },
    language_data::{NativeLanguage, json_language},
};
use codemirror_state::{
    Assoc, ConfigurationError, EditError, LanguageData,
    utf16::{
        Change, ChangeSet, ChangeSpec, Compartment, EditorSelection, EditorState, Extension,
        Precedence, StateConfig, Text, TextInput, TransactionChanges, TransactionPlan,
        TransactionSpec,
    },
};
use codemirror_view::view::bidi::Direction;
use serde_json::{Value, json};

fn records(kind: &'static str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/html_unit_syntax.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |row| row["kind"] == kind)
}

fn units(value: &Value) -> Vec<u16> {
    serde_json::from_value(value.clone()).unwrap()
}

fn at(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn span(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn probe(value: &'static str) -> LanguageData {
    LanguageData::default().with("probe", value)
}

fn state_for(input: TextInput<'_>, extension: Extension) -> EditorState {
    EditorState::new_with_extensions(input, EditorSelection::single(0, 0), extension).unwrap()
}

#[test]
fn stock_data_and_distinct_grammar_rows_match_the_pins() {
    let row = records("metadata").next().unwrap();
    let html = html_language();
    let state = state_for(TextInput::Units(&[]), html.utf16_extension());
    let data = html.data_facet().read_utf16(&state.context()).unwrap();
    let data = &data[0];
    let comments = data.get::<CommentTokens>("commentTokens").unwrap();
    assert!(comments.line.is_none());
    assert_eq!(json!(comments.block), row["block"]);
    assert_eq!(json!(data.get::<Vec<u16>>("wordChars")), row["wordChars"]);
    let predicate = data.get::<fn(&[u16]) -> bool>("indentOnInput").unwrap();
    for input in row["predicates"].as_array().unwrap() {
        assert_eq!(json!(predicate(&units(&input[0]))), input[1], "{input}");
    }
    let expected = row["types"].as_array().unwrap();
    assert_eq!(html.node_types().len(), expected.len());
    for (ty, expected) in html.node_types().zip(expected) {
        let isolate = ty
            .prop(&ISOLATE)
            .and_then(|value| *value)
            .map(|value| format!("{value:?}").to_lowercase());
        let style = select_tags(ty, std::iter::empty()).map(|style| {
            (
                style
                    .tags
                    .iter()
                    .map(HighlightTag::name)
                    .collect::<Vec<_>>(),
                style.opaque,
                style.inherit,
            )
        });
        assert_eq!(
            json!([
                ty.term(),
                ty.name(),
                ty.is_top(),
                ty.is_error(),
                ty.is_skipped(),
                ty.is_anonymous(),
                ty.prop(&GROUP),
                isolate,
                ty.prop(&OPENED_BY),
                ty.prop(&CLOSED_BY),
                ty.prop(&UNIT_FOLD).is_some_and(Option::is_some),
                ty.prop(&UNIT_INDENT).is_some_and(Option::is_some),
                ty.prop(&UNIT_BRACKET_MATCHING_HANDLE)
                    .is_some_and(Option::is_some),
                ty.data_facet().is_some(),
                style,
            ]),
            *expected,
            "term {}",
            ty.term()
        );
    }
}

fn tree_rows(tree: &SyntaxTree) -> Value {
    let mut rows = Vec::new();
    let mut pending = vec![(0, tree.root())];
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        rows.push(json!([
            depth,
            node.term(),
            node.name(),
            range.start,
            range.end
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(rows)
}

fn check_services(state: &EditorState, row: &Value, facet: &LanguageFacet) {
    let step = &row["step"];
    let html = html_language();
    let syntax = html_syntax_utf16(state).unwrap().unwrap();
    let tree = syntax.tree();
    assert!(json_syntax_utf16(state).unwrap().is_none());
    assert_eq!(tree.root().range(), 0..state.text().len());
    assert_eq!(syntax.text(), state.text());
    assert_eq!(state.text().to_units(), units(&row["doc"]));
    let lines: Vec<_> = (1..=state.text().line_count())
        .map(|index| state.text().line(index).unwrap().text.to_units())
        .collect();
    assert_eq!(json!(lines), row["lines"], "stored lines for {step}");
    assert!(!tree.has_incremental_state());
    let node_types = tree.configured_node_types().unwrap();
    for ty in syntax.language().node_types() {
        assert!(ptr::eq(ty, node_types.get(ty.term()).unwrap()));
    }
    let root = tree.root().node_type().unwrap();
    assert!(root.data_facet() == Some(facet));
    assert_eq!(
        tree_rows(tree),
        row["syntax"],
        "tree for {step} ({})",
        row["dialect"]
    );
    let regions: Vec<_> = html
        .find_regions_utf16(state)
        .unwrap()
        .into_iter()
        .map(span)
        .collect();
    assert_eq!(json!(regions), row["regions"]);
    for (i, pos) in row["points"].as_array().unwrap().iter().map(at).enumerate() {
        let sides = [Assoc::Before, Assoc::After];
        let active = sides.map(|side| html.is_active_at_utf16(state, pos, side).unwrap());
        assert_eq!(
            json!(active),
            row["active"][i],
            "active for {step} at {pos}"
        );
        let data = sides.map(|side| state.language_data_at::<&str>("probe", pos, side).unwrap());
        assert_eq!(json!(data), row["probe"][i], "data for {step} at {pos}");
        assert!(
            state
                .language_data_at::<CompletionSource>("autocomplete", pos, Assoc::After)
                .unwrap()
                .is_empty()
        );
    }
    let cx = IndentContext::new(state, IndentOptions::default()).unwrap();
    for q in row["indent"].as_array().unwrap() {
        assert_eq!(
            json!(get_indentation(&cx, at(&q[0])).unwrap()),
            q[1],
            "indent for {step}: {q}"
        );
    }
    for q in row["simulated"].as_array().unwrap() {
        let pos = at(&q[0]);
        let start = state.text().line_at(pos).unwrap().range.start;
        let override_column = |line| (line == start).then_some(9_usize);
        let cx = IndentContext::new(
            state,
            IndentOptions {
                simulate_break: Some(pos),
                simulate_double_break: q[1].as_bool().unwrap(),
                override_indentation: Some(&override_column),
            },
        )
        .unwrap();
        assert_eq!(
            json!(get_indentation(&cx, pos).unwrap()),
            q[2],
            "simulated indent for {step}: {q}"
        );
    }
    for q in row["folds"].as_array().unwrap() {
        let line = at(&q[0][0])..at(&q[0][1]);
        assert_eq!(
            json!(foldable(state, line).map(span)),
            q[1],
            "fold for {step}: {q}"
        );
    }
    let mut brackets = Vec::new();
    for pos in row["bracketPoints"].as_array().unwrap().iter().map(at) {
        for (dir, side) in [(-1, Assoc::Before), (1, Assoc::After)] {
            if let Some(hit) = match_brackets(state, pos, side, BracketConfig::default()).unwrap() {
                brackets.push(json!([
                    pos,
                    dir,
                    [span(hit.start), hit.end.map(span), hit.matched]
                ]));
            }
        }
    }
    assert_eq!(json!(brackets), row["brackets"], "brackets for {step}");
    for q in row["selection"].as_array().unwrap() {
        let pos = at(&q[0]);
        let state = state
            .update(
                &ChangeSet::of(state.text().len(), []).unwrap(),
                Some(EditorSelection::single(pos, pos)),
            )
            .unwrap()
            .state;
        let parent = select_lr_parent_syntax_utf16(&state).unwrap().map(|plan| {
            let main = plan.selection.unwrap().main();
            [main.from(), main.to()]
        });
        assert_eq!(json!(parent), q[1], "parent for {step} at {pos}");
        for (index, side) in [(2, Assoc::Before), (3, Assoc::After)] {
            let target = cursor_lr_syntax_utf16(&state, side)
                .unwrap()
                .map(|plan| plan.selection.unwrap().main().head());
            assert_eq!(
                json!(target),
                q[index],
                "syntax motion for {step} at {pos} ({side:?})"
            );
        }
    }
    let full = 0..state.text().len();
    let snapshot = unit_highlight_snapshot(state).unwrap().unwrap();
    let scope = HighlightContext::new(NativeLanguage::Html.highlight_id())
        .with_root(root.id(), Some(facet.id()));
    assert_eq!(snapshot.highlight_context(full.clone()), Some(scope));
    for pos in row["points"].as_array().unwrap().iter().map(at) {
        assert_eq!(snapshot.highlight_context(pos..pos), Some(scope));
    }
    let mut highlights: Vec<(usize, usize, String)> = Vec::new();
    for item in snapshot.highlights(full.clone()).unwrap() {
        let style = item
            .tags
            .iter()
            .map(HighlightTag::name)
            .collect::<Vec<_>>()
            .join(" ");
        if let Some(last) = highlights
            .last_mut()
            .filter(|last| last.1 == item.range.start && last.2 == style)
        {
            last.1 = item.range.end;
        } else {
            highlights.push((item.range.start, item.range.end, style));
        }
    }
    assert_eq!(
        json!(highlights),
        row["highlights"],
        "highlights for {step}"
    );
    let marks = unit_bidi_isolate_marks(
        state,
        &[full],
        BidiIsolateOptions {
            always_isolate: true,
            text_direction: Direction::Ltr,
            per_line_text_direction: false,
        },
    )
    .unwrap();
    let iso: Vec<_> = marks
        .iter(0)
        .map(|mark| {
            assert_eq!(mark.value.class(), "cm-iso");
            let dir = match mark.value.bidi_direction() {
                None => "auto",
                Some(Direction::Ltr) => "ltr",
                Some(Direction::Rtl) => "rtl",
            };
            json!([mark.from, mark.to, dir])
        })
        .collect();
    assert_eq!(json!(iso), row["iso"], "isolates for {step}");
}

#[test]
fn stock_raw_document_services_survive_edits_and_configuration() {
    let mut rows = records("service");
    let stock = rows.next().unwrap();
    let changed = rows.next().unwrap();
    let html = html_language();
    let slot = Compartment::new();
    let alternate = LanguageFacet::with_utf16_default(None, Some(probe("alternate")));
    let json = json_language().configure(Some(true), None);
    let state = state_for(
        TextInput::Units(&units(&stock["source"])),
        Extension::group([
            StateConfig::default()
                .with_line_separator(&units(&stock["separator"]))
                .into(),
            slot.of(Extension::group([
                json.utf16_extension(),
                html.utf16_extension().with_precedence(Precedence::High),
            ])),
            html.utf16_data(probe("stock")),
            alternate.of_utf16(probe("installed")),
        ]),
    );
    check_services(&state, &stock, html.data_facet());
    let original = html_syntax_utf16(&state).unwrap().unwrap();
    let refs = alternate.clone();
    let fold: LrUnitFold =
        Arc::new(|node, _| Some(node.children().next()?.range().end + 1..node.range().end - 1));
    let indent: LrUnitIndent = Arc::new(|_| Some(11));
    let handle: LrUnitBracketHandle =
        Arc::new(|node| node.children().find(|child| child.name() == "StartTag"));
    let configured = html.with_node_props(&[
        LANGUAGE_DATA.add(move |row| row.is_top().then(|| Some(refs.clone()))),
        UNIT_FOLD.add(move |row| (row.name() == "Element").then(|| Some(fold.clone()))),
        UNIT_INDENT.add(move |row| (row.name() == "OpenTag").then(|| Some(indent.clone()))),
        ISOLATE.add(|row| (row.name() == "AttributeValue").then_some(None)),
        UNIT_BRACKET_MATCHING_HANDLE
            .add(move |row| (row.name() == "OpenTag").then(|| Some(handle.clone()))),
        style_tags([("Comment", vec![HighlightTag::new("labelName")])]).unwrap(),
    ]);
    let edit = &changed["edit"];
    let pos = at(&edit[0]);
    let changes = ChangeSet::of(
        state.text().len(),
        [Change::new(
            pos..at(&edit[1]),
            state.to_text(&units(&edit[2])).unwrap(),
        )],
    )
    .unwrap();
    let mut plan = TransactionPlan::new(changes);
    plan.selection = Some(EditorSelection::single(pos, pos));
    plan.effects.push(slot.reconfigure(Extension::group([
        configured.utf16_extension(),
        html.utf16_extension(),
        json.utf16_extension(),
    ])));
    let edited = plan.apply(&state).unwrap();
    check_services(&edited.state, &changed, &alternate);
    assert_eq!(
        edited.inverse.apply(edited.state.text()).unwrap(),
        *state.text()
    );
    assert_eq!(edited.state.selection().main().head(), pos);
    assert!(Arc::ptr_eq(
        &original,
        &html_syntax_utf16(&state).unwrap().unwrap()
    ));
    let adopted = html_syntax_utf16(&edited.state).unwrap().unwrap();
    let empty = ChangeSet::of(edited.state.text().len(), []).unwrap();
    let selected = edited
        .state
        .update(&empty, Some(EditorSelection::single(pos + 1, pos + 1)))
        .unwrap()
        .state;
    assert!(Arc::ptr_eq(
        &adopted,
        &html_syntax_utf16(&selected).unwrap().unwrap()
    ));
    let mut plan = TransactionPlan::new(empty);
    plan.effects.push(slot.reconfigure(html.utf16_extension()));
    let reconfigured = plan.apply(&selected).unwrap().state;
    assert!(!Arc::ptr_eq(
        &adopted,
        &html_syntax_utf16(&reconfigured).unwrap().unwrap()
    ));
    assert!(
        html.is_active_at_utf16(&reconfigured, pos, Assoc::After)
            .unwrap()
    );

    for row in rows {
        let state = if let Some(dialect) = row["dialect"].as_str() {
            let options = HtmlOptions {
                match_closing_tags: !dialect.contains("noMatch"),
                self_closing_tags: dialect.contains("selfClosing"),
            };
            state_for(
                TextInput::Units(&units(&row["source"])),
                html.configure(Some(options), None).utf16_extension(),
            )
        } else {
            let lines: Vec<_> = row["stored"]
                .as_array()
                .unwrap()
                .iter()
                .map(units)
                .collect();
            let text =
                Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
            state_for(TextInput::Text(&text), html.utf16_extension())
        };
        check_services(&state, &row, html.data_facet());
    }
}

#[test]
fn strict_failure_and_language_switch_are_atomic() {
    let row = records("transaction").next().unwrap();
    let html = html_language();
    let slot = Compartment::new();
    let valid = units(&row["valid"]);
    let initial = html.utf16_extension();
    let state = state_for(TextInput::Units(&valid), slot.of(initial.clone()));
    let old = html_syntax_utf16(&state).unwrap().unwrap();
    let invalid = units(&row["invalid"]);
    let edits = [ChangeSpec {
        range: 0..valid.len(),
        insert: TextInput::Units(&invalid),
    }];
    let strict = html.configure(None, Some(true));
    let candidate = state
        .prepare_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&edits)),
            selection: Some(&EditorSelection::single(1, 1)),
            effects: &[slot.reconfigure(strict.utf16_extension())],
            ..Default::default()
        }])
        .unwrap();
    assert_eq!(candidate.new_doc().unwrap().to_units(), invalid);
    let error = candidate.state().unwrap_err();
    let EditError::Configuration(ConfigurationError::StrictSyntax(ParseError::UnexpectedToken {
        offset,
        ..
    })) = error
    else {
        panic!("unexpected syntax error: {error:?}");
    };
    assert_eq!(offset, at(&row["offset"]));
    assert_eq!(candidate.apply().unwrap_err(), error);
    let changes = ChangeSet::of(
        valid.len(),
        [Change::new(
            0..valid.len(),
            state.to_text(&units(&row["switched"])).unwrap(),
        )],
    )
    .unwrap();
    let mut plan = TransactionPlan::new(changes);
    let head = at(&row["selection"]);
    plan.selection = Some(EditorSelection::single(head, head));
    plan.effects
        .push(slot.reconfigure(json_language().utf16_extension()));
    let switched = plan.apply(&state).unwrap();
    assert_eq!(switched.state.selection().main().head(), head);
    assert!(html_syntax_utf16(&switched.state).unwrap().is_none());
    assert_eq!(
        json!(
            json_syntax_utf16(&switched.state)
                .unwrap()
                .unwrap()
                .tree()
                .root()
                .name()
        ),
        row["top"]
    );
    assert_eq!(
        switched.inverse.apply(switched.state.text()).unwrap(),
        *state.text()
    );
    let mut restore = TransactionPlan::new(
        ChangeSet::of(
            switched.state.text().len(),
            [Change::new(
                0..switched.state.text().len(),
                state.text().clone(),
            )],
        )
        .unwrap(),
    );
    restore.effects.push(slot.reconfigure(initial.clone()));
    let restored = restore.apply(&switched.state).unwrap().state;
    assert!(json_syntax_utf16(&restored).unwrap().is_none());
    let restored_syntax = html_syntax_utf16(&restored).unwrap().unwrap();
    assert_eq!(restored_syntax.text(), state.text());
    assert_eq!(tree_rows(restored_syntax.tree()), row["restored"]);
    assert!(slot.get(&state) == Some(&initial));
    assert_eq!(state.text().to_units(), valid);
    assert_eq!(state.selection().main().head(), 0);
    assert!(Arc::ptr_eq(
        &old,
        &html_syntax_utf16(&state).unwrap().unwrap()
    ));
}
