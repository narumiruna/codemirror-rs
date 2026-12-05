use std::sync::Arc;

use codemirror_rs::{
    Assoc, ConfigurationError, EditError, LanguageData,
    language::{
        go::go_syntax_utf16,
        lezer::{LANGUAGE_DATA, LanguageFacet, NodeProp, ParseError, SyntaxTree},
        lezer_grammar::lezer_syntax_utf16,
    },
    language_data::{go_language, lezer_language},
    utf16::{
        ChangeSpec, Compartment, EditorSelection, EditorState, Extension, StateConfig, Text,
        TextInput, TransactionChanges, TransactionSpec, commands::CommentTokens,
    },
};
use serde_json::{Value, json};

fn text(row: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn nodes(tree: &SyntaxTree) -> Value {
    let mut pending = vec![(0, tree.root())];
    let mut rows = Vec::new();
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

fn at(row: &Value, key: &str) -> usize {
    row[key].as_u64().unwrap() as usize
}

fn snapshot(state: &EditorState, row: &Value, marker: &NodeProp<u8>) {
    let syntax = lezer_syntax_utf16(state).unwrap();
    let go = go_syntax_utf16(state).unwrap();
    assert!(syntax.is_none() || go.is_none());
    let tree = syntax
        .as_ref()
        .map(|s| s.tree())
        .or_else(|| go.as_ref().map(|s| s.tree()));
    let name = syntax
        .as_ref()
        .map(|s| s.language().name())
        .or_else(|| go.as_ref().map(|s| s.language().name()));
    assert_eq!(json!(name), row["name"]);
    assert_eq!(tree.map(nodes).unwrap_or_else(|| json!([])), row["rows"]);
    assert_eq!(
        json!(tree.and_then(|tree| tree.root().node_type()?.prop(marker))),
        row["marker"]
    );
    assert_eq!(state.text(), &text(row));
    assert_eq!(json!(state.text().to_units()), row["units"]);
    if let Some(syntax) = &syntax {
        assert_eq!(syntax.text(), state.text());
        let top = syntax
            .language()
            .node_types()
            .find(|ty| ty.is_top())
            .unwrap();
        assert!(std::ptr::eq(top, syntax.tree().root().node_type().unwrap()));
    }

    let at = at(row, "at");
    let language = lezer_language();
    assert_eq!(
        json!(
            language
                .is_active_at_utf16(state, at, Assoc::After)
                .unwrap()
        ),
        row["active"]
    );
    let regions: Vec<_> = language
        .find_regions_utf16(state)
        .unwrap()
        .into_iter()
        .map(|r| [r.start, r.end])
        .collect();
    assert_eq!(json!(regions), row["regions"]);
    let lookup = |key| {
        state
            .language_data_at::<&'static str>(key, at, Assoc::After)
            .unwrap()
    };
    assert_eq!(json!(lookup("probe")), row["probe"]);
    let indent: Vec<_> = state
        .language_data_at::<fn(&[u16]) -> bool>("indentOnInput", at, Assoc::After)
        .unwrap()
        .into_iter()
        .map(|test| {
            [
                &[125][..],
                &[9, 125],
                &[0xa0, 125],
                &[0x85, 125],
                &[125, 10],
                &[0xd800, 125],
            ]
            .map(test)
        })
        .collect();
    assert_eq!(json!(indent), row["indent"]);
    let comments: Vec<_> = state
        .language_data_at::<CommentTokens>("commentTokens", at, Assoc::After)
        .unwrap()
        .into_iter()
        .map(|comment| {
            let (open, close) = comment.block.unwrap();
            [comment.line.unwrap(), open, close].map(|units| String::from_utf16(&units).unwrap())
        })
        .collect();
    assert_eq!(json!(comments), row["comments"]);
}

#[test]
fn strict_lezer_unit_syntax_keeps_retained_state_and_respects_language_precedence() {
    let cases: Vec<Value> = include_str!("fixtures/lezer_utf16_state.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let slot = Compartment::new();
    let marker = NodeProp::new();
    let alt = LanguageFacet::with_utf16_default(
        None,
        Some(LanguageData::default().with("probe", "alternate")),
    );
    let strict = lezer_language().configure(Some(true), None);
    let configured = strict.with_node_props(&[
        LANGUAGE_DATA.add(move |row| row.is_top().then(|| Some(alt.clone()))),
        marker.add(|row| row.is_top().then_some(7)),
    ]);
    let other = go_language().configure(Some(true), None);
    let mut state = EditorState::new_with_extensions(
        TextInput::Text(&text(&cases[0])),
        EditorSelection::single(0, 0),
        Extension::group([
            StateConfig::default().with_line_separator(&[58, 58]).into(),
            strict.utf16_data(LanguageData::default().with("probe", "stock")),
            slot.of(Extension::group([
                strict.utf16_extension(),
                other.utf16_extension(),
            ])),
        ]),
    )
    .unwrap();
    let retained = state.clone();
    snapshot(&state, &cases[0], &marker);
    let old = lezer_syntax_utf16(&state).unwrap().unwrap();
    let selection = EditorSelection::single(at(&cases[1], "at"), at(&cases[1], "at"));
    state = state
        .resolve_transaction(&[TransactionSpec {
            selection: Some(&selection),
            ..Default::default()
        }])
        .unwrap()
        .apply(&state)
        .unwrap()
        .state;
    assert!(Arc::ptr_eq(
        &lezer_syntax_utf16(&state).unwrap().unwrap(),
        &old
    ));
    snapshot(&state, &cases[1], &marker);

    let unit = state
        .text()
        .to_units()
        .iter()
        .position(|&unit| unit == 0xd800)
        .unwrap();
    let insert = [0xdc00];
    let edits = [ChangeSpec {
        range: unit..unit + 1,
        insert: TextInput::Units(&insert),
    }];
    state = state
        .resolve_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&edits)),
            ..Default::default()
        }])
        .unwrap()
        .apply(&state)
        .unwrap()
        .state;
    snapshot(&state, &cases[2], &marker);

    let effect = slot.reconfigure(Extension::group([
        configured.utf16_extension(),
        other.utf16_extension(),
    ]));
    state = state
        .resolve_transaction(&[TransactionSpec {
            effects: &[effect],
            ..Default::default()
        }])
        .unwrap()
        .apply(&state)
        .unwrap()
        .state;
    snapshot(&state, &cases[3], &marker);
    let offset = at(&cases[4], "offset");
    let invalid = [ChangeSpec {
        range: offset..offset + 1,
        insert: TextInput::Units(&[93]),
    }];
    let rejected = state
        .resolve_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&invalid)),
            ..Default::default()
        }])
        .and_then(|plan| plan.apply(&state))
        .err();
    assert!(
        matches!(rejected, Some(EditError::Configuration(ConfigurationError::StrictSyntax(ParseError::UnexpectedToken { offset: at, .. }))) if at == offset)
    );
    snapshot(&state, &cases[3], &marker);

    let doc = text(&cases[5]);
    let edits = [ChangeSpec {
        range: 0..state.text().len(),
        insert: TextInput::Text(&doc),
    }];
    let effect = slot.reconfigure(Extension::group([
        other.utf16_extension(),
        configured.utf16_extension(),
    ]));
    state = state
        .resolve_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&edits)),
            effects: &[effect],
            ..Default::default()
        }])
        .unwrap()
        .apply(&state)
        .unwrap()
        .state;
    snapshot(&state, &cases[5], &marker);
    let effect = slot.reconfigure(Extension::default());
    state = state
        .resolve_transaction(&[TransactionSpec {
            effects: &[effect],
            ..Default::default()
        }])
        .unwrap()
        .apply(&state)
        .unwrap()
        .state;
    snapshot(&state, &cases[6], &marker);
    snapshot(&retained, &cases[7], &marker);
    assert!(Arc::ptr_eq(
        &lezer_syntax_utf16(&retained).unwrap().unwrap(),
        &old
    ));
}
