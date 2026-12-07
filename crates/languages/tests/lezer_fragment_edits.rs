use codemirror_languages::{
    language::{
        lezer::{ParseError, SyntaxTree},
        lezer_grammar::{LezerDocument, lezer_syntax_utf16},
    },
    language_data::{NativeSyntax, SupportedDocument, attached_language_snapshot, lezer_language},
};
use codemirror_state::{
    Change, ChangeSet, ConfigurationError, EditError, EditorState, Extension, LINE_SEPARATOR,
    Transaction, utf16,
};
use serde_json::{Value, json};

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/lezer_fragment_edits.jsonl")
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
}

fn source(row: &Value) -> String {
    row["template"]
        .as_str()
        .unwrap()
        .replace(
            "PAYLOAD",
            &row["part"]
                .as_str()
                .unwrap()
                .repeat(row["repeat"].as_u64().unwrap() as usize),
        )
        .replace("Guard", &(" ".repeat(1100) + "Guard"))
}

fn byte_doc(snapshot: &SupportedDocument) -> &LezerDocument {
    let NativeSyntax::LezerGrammar(doc) = snapshot.syntax() else {
        panic!("Lezer syntax")
    };
    doc
}

#[derive(Default)]
struct Summary {
    count: usize,
    errors: usize,
    hash: u32,
}
impl Summary {
    fn new() -> Self {
        Self {
            hash: 2166136261,
            ..Self::default()
        }
    }
    fn add(&mut self, depth: usize, term: u16, span: std::ops::Range<usize>) {
        self.count += 1;
        self.errors += usize::from(term == 0);
        for word in [depth, usize::from(term), span.start, span.end] {
            self.hash = (self.hash ^ word as u32).wrapping_mul(16777619);
        }
    }
    fn result(self) -> Value {
        json!([self.count, self.errors, self.hash])
    }
}

fn byte_summary(doc: &LezerDocument) -> Value {
    let mut rows = Summary::new();
    let mut pending = vec![(0, doc.root())];
    while let Some((depth, node)) = pending.pop() {
        rows.add(depth, node.node_type().unwrap().term(), node.range());
        pending.extend(node.children().rev().map(|n| (depth + 1, n)));
    }
    rows.result()
}

fn unit_summary(tree: &SyntaxTree) -> Value {
    let mut rows = Summary::new();
    let mut pending = vec![(0, tree.root())];
    while let Some((depth, node)) = pending.pop() {
        rows.add(depth, node.term(), node.range());
        pending.extend(node.children().rev().map(|n| (depth + 1, n)));
    }
    rows.result()
}

fn buffer_hash(tree: &SyntaxTree) -> u32 {
    let mut hash = 2166136261u32;
    let mut pending = vec![tree.root()];
    while let Some(n) = pending.pop() {
        hash = (hash ^ u32::from(n.is_packed())).wrapping_mul(16777619);
        pending.extend(n.children().rev());
    }
    hash
}

fn large_bodies(tree: &SyntaxTree) -> Vec<codemirror_syntax::SyntaxNode<'_>> {
    tree.raw()
        .root()
        .children()
        .filter_map(|declaration| {
            declaration
                .children()
                .find(|n| n.name() == "Body" && n.range().len() >= 4096)
        })
        .collect()
}

fn parens(tree: &SyntaxTree) -> codemirror_syntax::SyntaxNode<'_> {
    let mut pending = vec![tree.raw().root()];
    while let Some(n) = pending.pop() {
        if n.name() == "ParenExpression" {
            return n;
        }
        pending.extend(n.children());
    }
    panic!("missing parenthesized expression")
}

fn edits(row: &Value) -> Vec<(usize, usize, usize, usize, String)> {
    serde_json::from_value(row["edits"].clone()).unwrap()
}

fn check_error(err: EditError, pin: &Value) {
    let EditError::Configuration(ConfigurationError::StrictSyntax(ParseError::UnexpectedToken {
        offset,
        ..
    })) = err
    else {
        panic!("expected strict syntax failure, got {err:?}")
    };
    assert_eq!(json!(offset), *pin);
}

fn check_physical(
    row: &Value,
    old: &codemirror_syntax::SyntaxTree,
    new: &codemirror_syntax::SyntaxTree,
) {
    let case = (&row["id"], &row["lf"], &row["strict"]);
    let prior: Vec<_> = old.wast_objects().collect();
    let next: Vec<_> = new.wast_objects().collect();
    assert_eq!(json!([prior.len(), next.len()]), row["objects"], "{case:?}");
    let identity: Vec<_> = next
        .iter()
        .enumerate()
        .filter_map(|(i, o)| prior.iter().position(|p| o.same_object(p)).map(|j| [i, j]))
        .collect();
    assert_eq!(json!(identity), row["identity"], "{case:?}");
}

#[test]
fn byte_attachments_match_fragment_edits_and_keep_rejected_snapshots() {
    for row in fixtures() {
        let source = source(&row);
        let strict = lezer_language().configure(Some(true), Some("strict grammar"));
        let lang = if row["strict"] == true {
            &strict
        } else {
            lezer_language()
        };
        let policy = if row["lf"] == true {
            LINE_SEPARATOR.of("\n".into())
        } else {
            Extension::default()
        };
        let mut state =
            EditorState::with_extensions(&source, Extension::group([lang.extension(), policy]))
                .unwrap();
        let before = attached_language_snapshot(&state).unwrap();
        let changes = ChangeSet::new(
            edits(&row)
                .into_iter()
                .map(|(a, b, _, _, s)| Change::new(a..b, s))
                .collect(),
        )
        .unwrap();
        let result = state.update(Transaction::new(changes));
        if row["error"].is_array() {
            check_error(result.unwrap_err(), &row["error"][1]);
            assert_eq!(state.text().as_str(), source);
        } else {
            result.unwrap();
            let current = attached_language_snapshot(&state).unwrap();
            let doc = byte_doc(&current);
            assert_eq!(byte_summary(doc), row["bytes"], "{row}");
            check_physical(
                &row,
                byte_doc(&before).fragment_tree_utf16().unwrap(),
                doc.fragment_tree_utf16().unwrap(),
            );
        }
        assert_eq!(byte_summary(byte_doc(&before)), row["beforeBytes"]);
    }
}

#[test]
fn lossless_attachments_match_fragment_edits_without_byte_projection() {
    for row in fixtures() {
        let mut units = source(&row).encode_utf16().collect::<Vec<_>>();
        let pair = units
            .windows(4)
            .position(|s| s == [39, 0xd83e, 0xdd80, 39])
            .unwrap()
            + 1;
        units[pair..pair + 2].copy_from_slice(&[92, 0xd800]);
        let strict = lezer_language().configure(Some(true), Some("strict grammar"));
        let lang = if row["strict"] == true {
            &strict
        } else {
            lezer_language()
        };
        let mut config = utf16::StateConfig::default();
        if row["lf"] == true {
            config = config.with_line_separator(&[10]);
        }
        let state = utf16::EditorState::new_with_extensions(
            utf16::TextInput::Units(&units),
            utf16::EditorSelection::single(0, 0),
            utf16::Extension::group([lang.utf16_extension(), config.into()]),
        )
        .unwrap();
        let before = lezer_syntax_utf16(&state).unwrap().unwrap();
        let changes = utf16::ChangeSet::of(
            state.text().len(),
            edits(&row).into_iter().map(|(_, _, a, b, s)| {
                utf16::Change::new(
                    a..b,
                    utf16::Text::from_units(&s.encode_utf16().collect::<Vec<_>>()).unwrap(),
                )
            }),
        )
        .unwrap();
        let result = utf16::TransactionPlan::new(changes).apply(&state);
        if row["error"].is_array() {
            check_error(result.err().unwrap(), &row["error"][0]);
        } else {
            let current = lezer_syntax_utf16(&result.unwrap().state).unwrap().unwrap();
            assert_eq!(current.language().name(), lang.name());
            assert_eq!(unit_summary(current.tree()), row["units"], "{row}");
            let actual = buffer_hash(current.tree());
            let case = (&row["id"], &row["lf"], &row["strict"]);
            assert_eq!(actual, row["buffers"], "{case:?}");
            check_physical(&row, before.tree().raw(), current.tree().raw());
            let expect_parens = row["parenShared"] == true;
            assert_eq!(
                parens(before.tree()).shares_record(parens(current.tree())),
                expect_parens,
                "{row}"
            );
            let shared: Vec<_> = large_bodies(before.tree())
                .into_iter()
                .zip(large_bodies(current.tree()))
                .map(|(a, b)| a.shares_record(b))
                .collect();
            assert_eq!(json!(shared), row["shared"], "{case:?}");
        }
        assert_eq!(unit_summary(before.tree()), row["beforeUnits"]);
        assert_eq!(buffer_hash(before.tree()), row["beforeBuffers"]);
    }
}
