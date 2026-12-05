use std::{collections::BTreeMap, num::NonZeroUsize, sync::Arc};

use codemirror_rs::{
    language::{
        lezer::{LrUnitIndent, UNIT_INDENT},
        yaml::frontmatter_language::utf16::{
            YamlUnitFrontmatterLanguage, yaml_frontmatter_syntax_utf16,
        },
    },
    language_data::{xml_language, yaml_language},
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateConfig,
        TAB_SIZE, Text, TextInput, TransactionPlan,
        language::{
            INDENT_UNIT, IndentContext, IndentOptions, IndentStyle, get_indentation,
            syntax_bracket_gap,
        },
    },
};
use serde_json::Value;

fn fixture() -> impl Iterator<Item = Value> {
    include_str!("fixtures/yaml_frontmatter_utf16_indent.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn fresh(row: &Value, wrapper: Extension) -> EditorState {
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    let doc = text(&lines);
    EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(0, 0),
        Extension::group([
            wrapper,
            INDENT_UNIT.of(IndentStyle::parse("   ").unwrap()),
            TAB_SIZE.of(NonZeroUsize::new(8).unwrap()),
            StateConfig::default().with_line_separator(&[58, 58]).into(),
        ]),
    )
    .unwrap()
}

fn text(lines: &[Vec<u16>]) -> Text {
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

#[derive(Default)]
struct Results {
    total: usize,
    mismatches: Vec<String>,
}

impl Results {
    fn record(&mut self, state: &EditorState, row: &Value) {
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        assert_eq!(state.text(), &text(&lines), "{} stored lines", row["name"]);
        assert_eq!(state.text().to_units(), lines.join(&10));
        let columns: Vec<Option<usize>> = serde_json::from_value(row["columns"].clone()).unwrap();
        assert_eq!(columns.len(), state.text().len() + 1);
        let context = IndentContext::new(state, IndentOptions::default()).unwrap();
        for (at, expected) in columns.into_iter().enumerate() {
            self.check(&context, row, at, expected);
        }
        let options: Vec<(usize, Option<usize>, bool, bool)> =
            serde_json::from_value(row["options"].clone()).unwrap();
        let adjusted: Vec<Option<usize>> = serde_json::from_value(row["adjusted"].clone()).unwrap();
        assert_eq!(options.len(), adjusted.len());
        for ((at, simulate_break, simulate_double_break, use_override), expected) in
            options.into_iter().zip(adjusted)
        {
            let lookup = |start| Some(5 + start % 13);
            let context = IndentContext::new(
                state,
                IndentOptions {
                    simulate_break,
                    simulate_double_break,
                    override_indentation: use_override.then_some(&lookup),
                },
            )
            .unwrap();
            self.check(&context, row, at, expected);
        }
        assert!(get_indentation(&context, state.text().len() + 1).is_err());
    }

    fn check(
        &mut self,
        context: &IndentContext<'_>,
        row: &Value,
        at: usize,
        expected: Option<usize>,
    ) {
        self.total += 1;
        let got = get_indentation(context, at).unwrap();
        if got != expected {
            let options = context.options();
            self.mismatches.push(format!(
                "{} at {at} (split {:?}, double {}, override {}): got {got:?}, pinned {expected:?}",
                row["name"],
                options.simulate_break,
                options.simulate_double_break,
                options.override_indentation.is_some(),
            ));
        }
    }

    fn finish(self) {
        assert!(
            self.mismatches.is_empty(),
            "{}/{} indentation mismatches:\n{}",
            self.mismatches.len(),
            self.total,
            self.mismatches
                .iter()
                .take(40)
                .cloned()
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
}

#[test]
fn mounted_stock_indentation_matches_the_pin_at_every_position() {
    let wrapper = YamlUnitFrontmatterLanguage::new(|source| xml_language().parse_utf16(source));
    let mut results = Results::default();
    for row in fixture().filter(|row| {
        matches!(
            row["name"].as_str().unwrap(),
            "stock"
                | "unfinished"
                | "unterminated-header"
                | "body-only"
                | "empty-header"
                | "empty-body"
                | "empty-document"
        )
    }) {
        let state = fresh(&row, wrapper.extension());
        results.record(&state, &row);
    }
    results.finish();
}

fn configured_wrapper() -> YamlUnitFrontmatterLanguage {
    let stream: LrUnitIndent = Arc::new(|cx| Some(cx.continue_indentation()? + 18));
    let flow: LrUnitIndent = Arc::new(|cx| {
        let start = cx.node().range().start;
        assert_eq!(
            cx.context().state().slice_doc(start..start + 1).unwrap(),
            [0x5b]
        );
        assert_eq!(cx.node().children().next().unwrap().range().start, start);
        Some(cx.base_indent()? + 9)
    });
    let child: LrUnitIndent = Arc::new(|cx| Some(cx.continue_indentation()? + 7));
    let xml_child = child.clone();
    let yaml = yaml_language().with_node_props(&[UNIT_INDENT.add(move |row| match row.name() {
        "Stream" => Some(Some(stream.clone())),
        "FlowSequence" => Some(Some(flow.clone())),
        "QuotedLiteral" => Some(Some(child.clone())),
        _ => None,
    })]);
    let document: LrUnitIndent = Arc::new(|cx| Some(cx.continue_indentation()? + 17));
    let element: LrUnitIndent = Arc::new(|cx| {
        let context = cx.context();
        let range = cx.node().range();
        assert_eq!(
            context
                .state()
                .slice_doc(range.start..range.start + 1)
                .unwrap(),
            [0x3c]
        );
        assert!(range.start < cx.position() && cx.position() <= range.end);
        Some(context.line_indent(range.start, codemirror_rs::Assoc::After)? + context.unit() + 5)
    });
    let xml = xml_language().with_node_props(&[UNIT_INDENT.add(move |row| match row.name() {
        "Document" => Some(Some(document.clone())),
        "Element" => Some(Some(element.clone())),
        "OpenTag" => Some(Some(xml_child.clone())),
        _ => None,
    })]);
    YamlUnitFrontmatterLanguage::with_header(yaml, move |source| xml.parse_utf16(source))
}

#[test]
fn configured_mounts_keep_absolute_positions_and_prior_snapshots() {
    let rows: BTreeMap<_, _> = fixture()
        .map(|row| (row["name"].as_str().unwrap().to_owned(), row))
        .collect();
    let stock = YamlUnitFrontmatterLanguage::new(|source| xml_language().parse_utf16(source));
    let slot = Compartment::new();
    let initial = fresh(&rows["stock"], slot.of(stock.extension()));
    let attached = |state| yaml_frontmatter_syntax_utf16(state).unwrap().unwrap();
    let initial_tree = attached(&initial);
    let no_changes = ChangeSet::of(initial.text().len(), []).unwrap();
    let selected = initial
        .update(&no_changes, Some(EditorSelection::single(4, 4)))
        .unwrap()
        .state;
    assert!(Arc::ptr_eq(&initial_tree, &attached(&selected)));

    let mut plan = TransactionPlan::new(no_changes);
    plan.effects
        .push(slot.reconfigure(configured_wrapper().extension()));
    let replacement = plan.apply(&selected).unwrap().state;
    let configured_tree = attached(&replacement);
    assert!(!Arc::ptr_eq(&initial_tree, &configured_tree));
    let at = replacement.text().line(10).unwrap().range.end;
    let insert = replacement.to_text(&[0xd83e, 0xdd80, 0xd800]).unwrap();
    let changes = ChangeSet::of(replacement.text().len(), [Change::new(at..at, insert)]).unwrap();
    let shifted = replacement.update(&changes, None).unwrap().state;
    for (before, after) in [
        (&initial_tree, 0),
        (&configured_tree, 0),
        (&attached(&shifted), 3),
    ] {
        let header = before.header.as_ref().unwrap();
        let body = before.body.as_ref().unwrap();
        assert_eq!(header.range.start, 4);
        assert_eq!(header.range.end + 4, body.range.start);
        assert_eq!(
            body.range.start,
            configured_tree.body.as_ref().unwrap().range.start + after
        );
        assert_eq!(header.tree.root().range(), 0..header.range.len());
        assert_eq!(body.tree.root().range(), 0..body.range.len());
    }
    let mut results = Results::default();
    for (state, name) in [
        (&replacement, "configured"),
        (&shifted, "shifted"),
        (&initial, "retained-stock"),
        (&replacement, "retained-configured"),
    ] {
        results.record(state, &rows[name]);
        let line = state.text().line(8).unwrap(); // `  vacant: [  ]`
        let gap = line.range.start + 11..line.range.start + 13;
        assert_eq!(syntax_bracket_gap(state, gap.start + 1), Some(gap));
    }
    results.finish();
}
