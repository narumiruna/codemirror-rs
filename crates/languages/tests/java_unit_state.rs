use std::{ops::Range, ptr, sync::Arc};

use codemirror_commands::utf16::CommentTokens;
use codemirror_languages::{
    language::{
        HighlightTag,
        java::{JavaTop, java_syntax_utf16},
        json::json_syntax_utf16,
        lezer::{
            LANGUAGE_DATA, LanguageFacet, NodeProp, ParseError, SyntaxTree,
            select_lr_parent_syntax_utf16, style_tags, unit_highlight_snapshot,
        },
        utf16::{BracketConfig, match_brackets},
        yaml::frontmatter_language::utf16::YamlUnitFrontmatterLanguage,
    },
    language_data::{java_language, json_language},
};
use codemirror_state::{
    Assoc, ConfigurationError, EditError, LanguageData,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Precedence,
        StateConfig, Text, TextInput, TransactionPlan,
    },
};
use serde_json::{Value, json};

fn records() -> impl Iterator<Item = Value> {
    include_str!("fixtures/java_unit_state.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn stock_unit_metadata_has_typed_tokens_and_indent_predicate() {
    let state = EditorState::new(Text::default(), EditorSelection::single(0, 0)).unwrap();
    let rows = java_language()
        .data_facet()
        .read_utf16(&state.context())
        .unwrap();
    let tokens = rows[0]
        .get::<CommentTokens>("commentTokens")
        .expect("typed unit comment tokens");
    let block = tokens.block.as_ref().unwrap();
    assert_eq!(
        json!({"line": String::from_utf16(tokens.line.as_ref().unwrap()).unwrap(),
        "block": {"open": String::from_utf16(&block.0).unwrap(), "close": String::from_utf16(&block.1).unwrap()}}),
        records().next().unwrap()["comments"]
    );
    assert!(rows[0].get::<fn(&str) -> bool>("indentOnInput").is_none());
    let predicate = rows[0]
        .get::<fn(&[u16]) -> bool>("indentOnInput")
        .expect("typed unit indent predicate");
    assert!(predicate(&[32, u16::from(b'}')]));
    assert!(!predicate(&[0xd800, u16::from(b'}')]));
}

const SIDES: [Assoc; 2] = [Assoc::Before, Assoc::After];

fn as_units(value: &Value) -> Vec<u16> {
    serde_json::from_value(value.clone()).unwrap()
}

fn index(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn span(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn probe(value: &'static str) -> LanguageData {
    LanguageData::default().with("probe", value)
}

fn presence(state: &EditorState, row: &Value, points: &[usize]) {
    let java = java_language();
    let ranges = java.find_regions_utf16(state).unwrap();
    assert_eq!(
        json!(ranges.into_iter().map(span).collect::<Vec<_>>()),
        row["regions"]
    );
    let present = |at| SIDES.map(|side| java.is_active_at_utf16(state, at, side).unwrap());
    assert_eq!(
        json!(points.iter().copied().map(present).collect::<Vec<_>>()),
        row["present"]
    );
    assert_eq!(present(state.text().len() + 1), [false; 2]);
    let data = |at| SIDES.map(|side| state.language_data_at::<&str>("probe", at, side).unwrap());
    assert_eq!(
        json!(points.iter().copied().map(data).collect::<Vec<_>>()),
        row["probe"]
    );
}

fn rows(tree: &SyntaxTree, marker: &NodeProp<i32>) -> Vec<Value> {
    let mut pending = vec![(0, tree.root())];
    let mut rows = Vec::new();
    while let Some((depth, node)) = pending.pop() {
        rows.push(json!([
            depth,
            node.term(),
            node.name(),
            node.range().start,
            node.range().end,
            node.prop(marker)
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    rows
}

fn snapshot(state: &EditorState, row: &Value, marker: &NodeProp<i32>) {
    let java = java_syntax_utf16(state).unwrap();
    let json = json_syntax_utf16(state).unwrap();
    assert!(java.is_none() || json.is_none());
    let syntax = java
        .as_ref()
        .map(|s| {
            // Verify identical node rows, not just terms or names, for the entire set.
            let types = s.tree().configured_node_types().unwrap();
            for row in s.language().node_types() {
                assert!(ptr::eq(row, types.get(row.term()).unwrap()));
            }
            (s.language().name(), s.text(), s.tree())
        })
        .or_else(|| {
            json.as_ref()
                .map(|s| (s.language().name(), s.text(), s.tree()))
        });
    assert_eq!(json!(syntax.map(|(name, _, _)| name)), row["active"]);
    assert_eq!(
        json!(syntax.map_or_else(Vec::new, |(_, text, tree)| {
            assert_eq!(state.text(), text);
            rows(tree, marker)
        })),
        row["rows"],
        "{} {}",
        row["top"],
        row["step"]
    );
    let units = state.text().to_units();
    assert_eq!(units, as_units(&row["units"]));
    assert_eq!(json!(state.text().line_count()), row["lines"]);
    let pair = units
        .windows(2)
        .position(|units| units == [0xd83d, 0xde00])
        .unwrap();
    presence(state, row, &[0, pair + 1, units.len()]);
}

fn services(state: &EditorState, row: &Value) {
    let at = index(&row["pos"]);
    let empty = ChangeSet::of(state.text().len(), []).unwrap();
    let selected = state
        .update(&empty, Some(EditorSelection::single(at, at)))
        .unwrap()
        .state;
    let syntax = java_syntax_utf16(state).unwrap().unwrap();
    assert!(Arc::ptr_eq(
        &syntax,
        &java_syntax_utf16(&selected).unwrap().unwrap()
    ));
    let brackets = [index(&row["open"]), at + 1].map(|pos| {
        match_brackets(&selected, pos, Assoc::After, BracketConfig::default())
            .unwrap()
            .map(|b| json!([span(b.start), b.end.map(span), b.matched]))
    });
    let tree = unit_highlight_snapshot(&selected).unwrap().unwrap();
    let range = 0..state.text().len();
    assert_eq!(
        tree.highlight_context(range.clone()),
        syntax.tree().highlight_context()
    );
    let highlights: Vec<_> = tree
        .highlights(range)
        .unwrap()
        .flat_map(|s| {
            s.tags
                .iter()
                .filter(|t| matches!(t.name(), "string" | "labelName"))
                .map(move |t| json!([s.range.start, s.range.end, t.name()]))
        })
        .collect();
    let parent = select_lr_parent_syntax_utf16(&selected)
        .unwrap()
        .unwrap()
        .apply(&selected)
        .unwrap();
    let selection = parent.state.selection();
    assert!(!parent.doc_changed());
    let ranges = selection
        .ranges()
        .iter()
        .map(|r| json!({"anchor": r.anchor(), "head": r.head()}))
        .collect::<Vec<_>>();
    assert_eq!(
        json!({"brackets": brackets, "highlights": highlights,
        "parent": {"ranges": ranges, "main": selection.main_index()}}),
        row["services"]
    );
}

fn plan(state: &EditorState, row: &Value) -> TransactionPlan {
    let edit = row["edit"].as_array().map(|edit| {
        Change::new(
            index(&edit[0])..index(&edit[1]),
            state.to_text(&as_units(&edit[2])).unwrap(),
        )
    });
    TransactionPlan::new(ChangeSet::of(state.text().len(), edit).unwrap())
}

#[test]
fn synchronous_attachment_matches_pinned_replay() {
    for (top, name) in [
        (JavaTop::Program, "Program"),
        (JavaTop::ClassContent, "ClassContent"),
    ] {
        let java = java_language();
        let strict = java.configure(Some(top), Some(true), Some(name));
        let alternate = LanguageFacet::new(Some(probe("alternate")));
        let marker = NodeProp::new();
        let marked_name = format!("{name} marked");
        let marked = strict
            .configure(None, None, Some(&marked_name))
            .with_node_props(&[
                LANGUAGE_DATA.add({
                    let alternate = alternate.clone();
                    move |row| (row.term() == top.term()).then(|| Some(alternate.clone()))
                }),
                marker.add(move |row| match row.name() {
                    "Definition" => Some(8),
                    _ if row.term() == top.term() => Some(7),
                    _ => None,
                }),
                style_tags([("StringLiteral", vec![HighlightTag::new("labelName")])]).unwrap(),
            ]);
        let json = json_language().configure(Some(true), None);
        let (strict, marked, json) = (
            strict.utf16_extension(),
            marked.utf16_extension(),
            json.utf16_extension(),
        );
        let slot = Compartment::new();
        let mut steps = records().filter(|row| row["top"] == name);
        let stock_row = steps.next().unwrap();
        let stock = EditorState::new_with_extensions(
            TextInput::Units(&as_units(&stock_row["source"])),
            EditorSelection::single(index(&stock_row["pos"]), index(&stock_row["pos"])),
            Extension::group([
                StateConfig::default()
                    .with_line_separator(&[u16::from(b'|')])
                    .into(),
                slot.of(Extension::group([
                    json.clone(),
                    strict.clone().with_precedence(Precedence::High),
                ])),
                java.utf16_data(probe("stock")),
                alternate.of_utf16(probe("installed")),
            ]),
        )
        .unwrap();
        snapshot(&stock, &stock_row, &marker);
        services(&stock, &stock_row);
        let retained = java_syntax_utf16(&stock).unwrap().unwrap();
        let root = retained.tree().root().node_type().unwrap();
        assert!(root.data_facet() == Some(java.data_facet()));
        let mut state = stock.clone();
        for row in steps {
            let mut plan = plan(&state, &row);
            let install = match row["step"].as_str().unwrap() {
                "reject" => {
                    plan.effects.push(slot.reconfigure(marked.clone()));
                    plan.selection = Some(EditorSelection::single(0, 0));
                    assert!(matches!(plan.apply(&state), Err(EditError::Configuration(
                        ConfigurationError::StrictSyntax(ParseError::UnexpectedToken { offset, .. })
                    )) if offset == index(&row["error"])));
                    assert!(state.same_snapshot(&stock));
                    assert!(Arc::ptr_eq(
                        &retained,
                        &java_syntax_utf16(&state).unwrap().unwrap()
                    ));
                    continue;
                }
                "edit" => None,
                "configured" => Some(Extension::group([
                    marked.clone(),
                    strict.clone(),
                    json.clone(),
                ])),
                "restore" => Some(Extension::group([strict.clone(), json.clone()])),
                "other" => Some(Extension::group([json.clone(), strict.clone()])),
                "detach" => Some(Extension::default()),
                _ => unreachable!(),
            };
            plan.effects
                .extend(install.map(|ext| slot.reconfigure(ext)));
            state = plan
                .apply(&state)
                .unwrap_or_else(|error| panic!("{name} {}: {error:?}", row["step"]))
                .state;
            snapshot(&state, &row, &marker);
            if row["step"] == "configured" {
                let syntax = java_syntax_utf16(&state).unwrap().unwrap();
                let root = syntax.tree().root().node_type().unwrap();
                assert!(root.data_facet() == Some(&alternate));
                services(&state, &row);
            }
            if row["step"] == "other" {
                let mut rejected =
                    TransactionPlan::new(ChangeSet::of(state.text().len(), []).unwrap());
                rejected
                    .effects
                    .push(slot.reconfigure(Extension::group([strict.clone(), json.clone()])));
                assert!(matches!(
                    rejected.apply(&state),
                    Err(EditError::Configuration(ConfigurationError::StrictSyntax(
                        _
                    )))
                ));
            }
        }
        snapshot(&stock, &stock_row, &marker);
        assert!(Arc::ptr_eq(
            &retained,
            &java_syntax_utf16(&stock).unwrap().unwrap()
        ));
    }
}

#[test]
fn permissive_attachment_keeps_unpaired_units() {
    let row = records().find(|row| row["step"] == "recover").unwrap();
    let state = EditorState::new_with_extensions(
        TextInput::Units(&as_units(&row["source"])),
        EditorSelection::single(0, 0),
        java_language().utf16_extension(),
    )
    .unwrap();
    snapshot(&state, &row, &NodeProp::new());
}

#[test]
fn frontmatter_presence_comes_from_the_mounted_root() {
    let java = java_language().configure(Some(JavaTop::ClassContent), Some(true), None);
    let alternate = LanguageFacet::new(Some(probe("alternate")));
    let replaced = java.with_node_props(&[LANGUAGE_DATA.add({
        let alternate = alternate.clone();
        move |row| (row.term() == JavaTop::ClassContent.term()).then(|| Some(alternate.clone()))
    })]);
    for row in records().filter(|row| row["mount"].is_boolean()) {
        let content = if row["mount"] == true {
            replaced.clone()
        } else {
            java.clone()
        };
        let wrapper = YamlUnitFrontmatterLanguage::new(move |src| content.parse_utf16(src));
        let state = EditorState::new_with_extensions(
            TextInput::Units(&as_units(&row["source"])),
            EditorSelection::single(0, 0),
            Extension::group([
                wrapper.extension(),
                java.utf16_extension(),
                java.utf16_data(probe("stock")),
                alternate.of_utf16(probe("installed")),
            ]),
        )
        .unwrap();
        assert!(java_syntax_utf16(&state).unwrap().is_none());
        let points: Vec<_> = serde_json::from_value(row["points"].clone()).unwrap();
        presence(&state, &row, &points);
    }
}
