use codemirror_rs::{
    Change, ChangeSet, EditorState, Transaction,
    language::json::{JsonDocument, json_syntax_utf16, parse_raw_utf16},
    language_data::{NativeSyntax, attached_language_snapshot, json_extension, json_language},
    utf16 as u,
};
use serde_json::{Value, json};

// The fixture is the complete syntax output from the pinned @codemirror/lang-json
// editor attachment and cold parser. No JavaScript runs in this test.

fn number(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn units(text: &str) -> u::Text {
    u::Text::from_lines(&[&text.encode_utf16().collect::<Vec<_>>()]).unwrap()
}

fn byte_at(source: &str, unit: usize) -> usize {
    let mut at = 0;
    for (byte, ch) in source.char_indices() {
        if at == unit {
            return byte;
        }
        at += ch.len_utf16();
        assert!(at <= unit, "fixture edit split a scalar");
    }
    assert_eq!(at, unit);
    source.len()
}

fn byte_rows(doc: &JsonDocument) -> Value {
    let mut pending = vec![(0, doc.root())];
    let mut rows = Vec::new();
    let source = doc.text().as_str();
    let at = |byte| source[..byte].encode_utf16().count();
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        rows.push(json!([
            depth,
            node.kind().name(),
            at(range.start),
            at(range.end)
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(rows)
}

fn unit_rows(tree: &codemirror_rs::language::lezer::SyntaxTree) -> Value {
    let mut pending = vec![(0, tree.root())];
    let mut rows = Vec::new();
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        rows.push(json!([depth, node.name(), range.start, range.end]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(rows)
}

fn fixture() -> impl Iterator<Item = Value> {
    include_str!("fixtures/json_recovery_warm.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn source(row: &Value) -> String {
    format!(
        "[0,20,21,{}{{\"m\":\"{}\",}}{},22,23,{}0]",
        " ".repeat(number(&row["left"])),
        row["payload"].as_str().unwrap().repeat(number(&row["n"])),
        " ".repeat(number(&row["right"])),
        " ".repeat(number(&row["pad"])),
    )
}

#[test]
fn complete_warm_tree_in_both_synchronous_json_attachments() {
    for row in fixture().filter(|row| row["revisions"].is_null()) {
        let name = row["name"].as_str().unwrap();
        let source = source(&row);
        let text = units(&source);
        let mut edits = vec![(1..2, "]")];
        if !row["insert"].is_null() {
            let at = number(&row["insert"]);
            edits.push((at..at, " "));
        }
        edits.push((text.len() - 2..text.len() - 1, "[0]"));
        let changes = ChangeSet::new(
            edits
                .iter()
                .map(|(range, text)| {
                    Change::new(
                        byte_at(&source, range.start)..byte_at(&source, range.end),
                        *text,
                    )
                })
                .collect(),
        )
        .unwrap();
        let mut byte = EditorState::with_extensions(&source, json_extension()).unwrap();
        byte.update(Transaction::new(changes.clone())).unwrap();
        let snapshot = attached_language_snapshot(&byte).unwrap();
        let NativeSyntax::Json(doc) = snapshot.syntax() else {
            panic!("missing byte JSON attachment");
        };

        let unit = u::EditorState::new_with_extensions(
            u::TextInput::Text(&text),
            u::EditorSelection::single(0, 0),
            json_language().utf16_extension(),
        )
        .unwrap();
        let old_unit = json_syntax_utf16(&unit).unwrap().unwrap();
        let original_rows = unit_rows(old_unit.tree());
        let unit_changes = u::ChangeSet::of(
            text.len(),
            edits
                .iter()
                .map(|(range, text)| u::Change::new(range.clone(), units(text))),
        )
        .unwrap();
        let unit = unit.update(&unit_changes, None).unwrap().state;
        let syntax = json_syntax_utf16(&unit).unwrap().unwrap();
        assert!(syntax.complete());
        assert_eq!(
            unit.text().to_units(),
            units(byte.text().as_str()).to_units()
        );
        let raw = JsonDocument::parse(codemirror_rs::Text::new(&source))
            .reparse(&changes)
            .unwrap();
        let cold = parse_raw_utf16(&unit.text().to_units(), false).unwrap();
        assert_eq!(byte_rows(&raw), row["cold"], "raw byte: {name}");
        assert_eq!(unit_rows(&cold), row["cold"], "cold UTF-16: {name}");

        let reuse = matches!(
            name,
            "4097"
                | "shifted-4097"
                | "4098"
                | "wider-6144"
                | "wide-8192"
                | "above-native-pack-8193"
                | "above-native-pack-both"
                | "unicode-shifted"
                | "direct-1009"
        );
        assert!(!reuse || row["shared"] == true, "oracle identity: {name}");
        assert_eq!(row["hot"] != row["cold"], reuse, "oracle: {name}");
        let expected = if reuse { "hot" } else { "cold" };
        assert_eq!(
            (byte_rows(doc), unit_rows(syntax.tree())),
            (row[expected].clone(), row[expected].clone()),
            "byte and UTF-16 attachments: {name}"
        );
        assert_eq!(doc.reused_json_recovery(), reuse, "byte reuse: {name}");
        assert_eq!(
            syntax.tree().raw().reused_json_recovery(),
            reuse,
            "unit reuse: {name}"
        );
        assert!(!raw.reused_json_recovery());
        if reuse {
            let old = old_unit
                .tree()
                .raw()
                .root()
                .children()
                .next()
                .unwrap()
                .children()
                .find(|node| node.name() == "Object")
                .unwrap();
            let new = syntax
                .tree()
                .raw()
                .root()
                .children()
                .find(|node| node.name() == "Object")
                .unwrap();
            assert!(old.shares_record(new));
        }
        assert_eq!(
            unit_rows(old_unit.tree()),
            original_rows,
            "retained snapshot: {name}"
        );
    }
}

fn shares_object(
    before: &codemirror_rs::language::lezer::SyntaxTree,
    after: &codemirror_rs::language::lezer::SyntaxTree,
) -> bool {
    let [old, new] = [before, after].map(|tree| {
        let mut pending = vec![tree.raw().root()];
        loop {
            let node = pending.pop().expect("recovered Object");
            if node.name() == "Object" {
                break node;
            }
            pending.extend(node.children().rev());
        }
    });
    old.shares_record(new)
}

#[test]
fn recovered_standalone_object_after_one_prefix_edit() {
    for line in include_str!("fixtures/json_recovery_one_edge.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let source = format!(
            "[0,20,21,{}{{\"m\":\"{}\",}}{},22,23,{}{}",
            " ".repeat(number(&row["left"])),
            row["payload"].as_str().unwrap().repeat(number(&row["n"])),
            " ".repeat(number(&row["right"])),
            " ".repeat(number(&row["after"])),
            row["tail"].as_str().unwrap(),
        );
        let from = number(&row["from"]);
        let to = number(&row["to"]);
        let insert = row["insert"].as_str().unwrap();
        let changes = ChangeSet::new(vec![Change::new(
            byte_at(&source, from)..byte_at(&source, to),
            insert,
        )])
        .unwrap();
        let mut byte = EditorState::with_extensions(&source, json_extension()).unwrap();
        byte.update(Transaction::new(changes)).unwrap();
        let byte_snapshot = attached_language_snapshot(&byte).unwrap();
        let NativeSyntax::Json(doc) = byte_snapshot.syntax() else {
            panic!("missing byte JSON attachment");
        };

        let text = units(&source);
        let unit = u::EditorState::new_with_extensions(
            u::TextInput::Text(&text),
            u::EditorSelection::single(0, 0),
            json_language().utf16_extension(),
        )
        .unwrap();
        let old = json_syntax_utf16(&unit).unwrap().unwrap();
        let original = unit_rows(old.tree());
        let edit = u::ChangeSet::of(text.len(), [u::Change::new(from..to, units(insert))]).unwrap();
        let unit = unit.update(&edit, None).unwrap().state;
        let edited = json_syntax_utf16(&unit).unwrap().unwrap();
        assert!(edited.complete());
        assert_eq!(
            unit.text().to_units(),
            units(byte.text().as_str()).to_units()
        );
        let cold = parse_raw_utf16(&unit.text().to_units(), false).unwrap();
        assert_eq!(unit_rows(&cold), row["cold"], "cold: {name}");
        assert!(!cold.raw().reused_json_recovery());
        assert_eq!(byte_rows(doc), row["hot"], "accepted byte syntax: {name}");
        assert_eq!(
            unit_rows(edited.tree()),
            row["hot"],
            "accepted unit syntax: {name}"
        );
        let shared = row["shared"].as_bool().unwrap();
        assert_eq!(row["hot"] != row["cold"], shared, "oracle: {name}");
        assert_eq!(doc.reused_json_recovery(), shared, "byte sharing: {name}");
        assert_eq!(
            shares_object(old.tree(), edited.tree()),
            shared,
            "unit sharing: {name}"
        );
        if shared {
            // A short graft is not packing evidence for the next revision.
            assert!(!edited.tree().raw().has_json_recovery_candidate());
        }
        assert_eq!(unit_rows(old.tree()), original, "retained syntax: {name}");
    }
}

#[test]
fn repeated_grafts_keep_recovered_objects_and_exact_shifts() {
    for row in fixture().filter(|row| !row["revisions"].is_null()) {
        let name = row["name"].as_str().unwrap();
        let source = source(&row);
        let mut byte = EditorState::with_extensions(&source, json_extension()).unwrap();
        let mut unit = u::EditorState::new_with_extensions(
            u::TextInput::Text(&units(&source)),
            u::EditorSelection::single(0, 0),
            json_language().utf16_extension(),
        )
        .unwrap();
        let originals = json_syntax_utf16(&unit).unwrap().unwrap();
        let original_rows = unit_rows(originals.tree());
        for (i, rev) in row["revisions"].as_array().unwrap().iter().enumerate() {
            let case = format!("{name}, edit {}", i + 1);
            let before = json_syntax_utf16(&unit).unwrap().unwrap();
            assert_eq!(rev["shared"], true, "oracle identity: {case}");
            assert_ne!(rev["hot"], rev["cold"], "oracle warm path: {case}");
            let edits: Vec<_> = rev["edits"]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| {
                    (
                        number(&e["from"])..number(&e["to"]),
                        e["insert"].as_str().unwrap(),
                    )
                })
                .collect();
            let old = byte.text().as_str();
            let changes = ChangeSet::new(
                edits
                    .iter()
                    .map(|(r, s)| Change::new(byte_at(old, r.start)..byte_at(old, r.end), *s))
                    .collect(),
            )
            .unwrap();
            byte.update(Transaction::new(changes)).unwrap();
            let changes = u::ChangeSet::of(
                unit.text().len(),
                edits
                    .iter()
                    .map(|(r, s)| u::Change::new(r.clone(), units(s))),
            )
            .unwrap();
            unit = unit.update(&changes, None).unwrap().state;
            assert_eq!(
                unit.text().to_units(),
                units(byte.text().as_str()).to_units(),
                "{case}"
            );

            let snapshot = attached_language_snapshot(&byte).unwrap();
            let NativeSyntax::Json(doc) = snapshot.syntax() else {
                panic!("missing byte JSON attachment")
            };
            let after = json_syntax_utf16(&unit).unwrap().unwrap();
            assert!(after.complete(), "{case}");
            assert_eq!(byte_rows(doc), rev["hot"], "warm bytes: {case}");
            assert_eq!(unit_rows(after.tree()), rev["hot"], "warm units: {case}");
            let cold = parse_raw_utf16(&unit.text().to_units(), false).unwrap();
            assert_eq!(unit_rows(&cold), rev["cold"], "cold units: {case}");
            assert!(doc.reused_json_recovery(), "warm bytes: {case}");
            assert!(
                after.tree().raw().reused_json_recovery(),
                "warm units: {case}"
            );
            assert!(shares_object(before.tree(), after.tree()), "{case}");
        }
        assert_eq!(
            unit_rows(originals.tree()),
            original_rows,
            "retained snapshot: {name}"
        );
    }
}
