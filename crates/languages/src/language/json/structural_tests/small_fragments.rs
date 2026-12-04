use super::*;
use crate::{language::json::json_syntax_utf16, utf16 as units};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("../../../../tests/fixtures/json_small_fragment_reuse.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn input(case: &Value) -> (String, &str, usize) {
    let size = case["size"].as_u64().unwrap() as usize;
    let left = " ".repeat(case["left"].as_u64().unwrap_or(64) as usize);
    let padding = " ".repeat(case["padding"].as_u64().unwrap() as usize);
    let payload = case["payload"].as_str().unwrap_or("");
    let content = "a".repeat(size - 13 - payload.encode_utf16().count());
    let neighbors = if case["first"] == true { "" } else { "20,21," };
    let inner = format!("{{\"marker\":\"{payload}{content}\"}}");
    let (body, tail) = if case["nested"] == true {
        let pad = " ".repeat(64);
        (format!("{{\"outer\":{pad}{inner},\"tail\":{padding}"), "}]")
    } else {
        let pad = " ".repeat(64);
        (format!("{inner}{pad},22,23,{padding}"), "]")
    };
    (
        format!("[0,{neighbors}{left}{body}1{tail}"),
        case["insert"].as_str().unwrap_or("123"),
        1 + tail.len(),
    )
}

fn target<'a>(tree: &'a SyntaxTree, case: &Value) -> SyntaxNode<'a> {
    let outer = object(tree);
    if case["nested"] != true {
        return outer;
    }
    outer
        .children()
        .find(|n| n.name() == "Property")
        .unwrap()
        .children()
        .find(|n| n.name() == "Object")
        .unwrap()
}

fn assert_rows(tree: &SyntaxTree, expected: &Value, id: &str) {
    let (count, rows) = rows(tree);
    let expected: Vec<[usize; 4]> = serde_json::from_value(expected.clone()).unwrap();
    assert_eq!(count, expected.len(), "{id}");
    for (actual, [depth, term, from, to]) in rows.lines().zip(expected) {
        assert_eq!(actual, format!("{depth} {term} {from} {to}"), "{id}");
    }
}

fn assert_reuse(case: &Value, old: &SyntaxTree, hot: &SyntaxTree, cold: &SyntaxTree, shift: usize) {
    let id = case["id"].as_str().unwrap();
    let old = target(old, case);
    let current = target(hot, case);
    // The small tier does not model Lezer's repeat packing.
    let shared = case["shares"] == true && id != "repeat-tree-1024";
    assert!(!old.shares_record(target(cold, case)), "{id}: cold parse");
    assert_eq!(old.shares_record(current), shared, "{id}: Object identity");
    assert_eq!(hot.reused_subtrees(), usize::from(shared), "{id}");
    if shared {
        assert_shared(old, current, shift as isize);
    }
}

#[test]
fn byte_attachment_shares_small_shifted_objects() {
    for case in cases() {
        let id = case["id"].as_str().unwrap();
        let (source, insert, tail) = input(&case);
        let right = source.len() - tail;
        let mut state = EditorState::with_extensions(&source, json_language().extension()).unwrap();
        let retained = attached_language_snapshot(&state).unwrap();
        let NativeSyntax::Json(seed) = retained.syntax() else {
            panic!("expected JSON attachment");
        };
        let changes = ChangeSet::new(vec![
            Change::new(1..2, insert),
            Change::new(right..right + 1, "false"),
        ])
        .unwrap();
        state.update(Transaction::new(changes)).unwrap();
        let current = attached_language_snapshot(&state).unwrap();
        let NativeSyntax::Json(hot) = current.syntax() else {
            panic!("expected JSON attachment");
        };
        let cold = JsonDocument::parse_editor(hot.text().clone(), true);
        assert_eq!(
            hot.text().len(),
            case["documentBytes"].as_u64().unwrap() as usize
        );
        assert_rows(original_tree(seed), &case["byteBefore"], id);
        assert_rows(original_tree(hot), &case["byteAfter"], id);
        assert_rows(original_tree(&cold), &case["byteAfter"], id);
        assert_reuse(
            &case,
            original_tree(seed),
            original_tree(hot),
            original_tree(&cold),
            insert.len() - 1,
        );
    }
}

fn text(input: &str) -> units::Text {
    units::Text::from_lines(&[&input.encode_utf16().collect::<Vec<_>>()]).unwrap()
}

#[test]
fn unit_attachment_shares_small_shifted_objects() {
    for case in cases() {
        let id = case["id"].as_str().unwrap();
        let (source, insert, tail) = input(&case);
        let source = text(&source);
        let right = source.len() - tail;
        let state = units::EditorState::new_with_extensions(
            units::TextInput::Text(&source),
            units::EditorSelection::single(0, 0),
            json_language().utf16_extension(),
        )
        .unwrap();
        let seed = json_syntax_utf16(&state).unwrap().unwrap();
        let changes = units::ChangeSet::of(
            source.len(),
            [
                units::Change::new(1..2, text(insert)),
                units::Change::new(right..right + 1, text("false")),
            ],
        )
        .unwrap();
        let next = state.update(&changes, None).unwrap().state;
        let hot = json_syntax_utf16(&next).unwrap().unwrap();
        let cold = json_language().parse_utf16(next.text()).unwrap();
        assert_eq!(
            next.text().len(),
            case["documentUnits"].as_u64().unwrap() as usize
        );
        assert_rows(seed.tree().raw(), &case["before"], id);
        assert_rows(hot.tree().raw(), &case["after"], id);
        assert_rows(cold.raw(), &case["after"], id);
        assert_reuse(
            &case,
            seed.tree().raw(),
            hot.tree().raw(),
            cold.raw(),
            insert.encode_utf16().count() - 1,
        );
    }
}
