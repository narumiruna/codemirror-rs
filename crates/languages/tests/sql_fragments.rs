use codemirror_languages::language::{
    lezer::SyntaxTree,
    sql::{SqlDialect, sql_syntax_utf16},
};
use codemirror_state::{Change, ChangeSet, Text, utf16 as unit};
use serde_json::Value;

struct Case {
    dialect: String,
    error: String,
    at: usize,
    tail: usize,
    old_hash: u32,
    hash: u32,
    shared: Vec<[usize; 3]>,
}

fn hash(tree: &SyntaxTree) -> u32 {
    let mut hash = 2166136261u32;
    let mut pending = vec![(0, tree.root())];
    while let Some((depth, node)) = pending.pop() {
        for word in [
            depth,
            node.term() as usize,
            node.range().start,
            node.range().end,
        ] {
            hash = (hash ^ word as u32).wrapping_mul(16777619);
        }
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    hash
}

fn wide_node(tree: &SyntaxTree, at: usize, len: usize) -> codemirror_syntax::SyntaxNode<'_> {
    let mut n = tree.raw().root();
    loop {
        if n.range() == (at..at + len) {
            return n;
        }
        n = n
            .children()
            .find(|c| c.range().start <= at && c.range().end >= at + len)
            .unwrap();
    }
}

fn check(row: &Case, old: &SyntaxTree, edited: &SyntaxTree) {
    assert_eq!(hash(old), row.old_hash, "{} original", row.dialect);
    assert_eq!(hash(edited), row.hash, "{} edit", row.dialect);
    for &[before, at, end] in &row.shared {
        assert!(
            wide_node(old, before, end - at).shares_record(wide_node(edited, at, end - at)),
            "{} missing record {}..{}",
            row.dialect,
            at,
            end
        );
    }
}

#[test]
fn actual_parens_packing_controls_identity_below_the_buffer_limit() {
    let lang = SqlDialect::StandardSql.language();
    let pad = "select 1; ".repeat(230);
    for (n, pos, lo, hi, standalone, reused, restored) in
        serde_json::from_str::<Vec<(usize, usize, usize, usize, bool, bool, bool)>>(include_str!(
            "fixtures/sql_packing_edits.json"
        ))
        .unwrap()
    {
        let mut input = format!(
            "{pad}select ( {}){};{pad}",
            "a ".repeat(n),
            " foo".repeat(20)
        )
        .encode_utf16()
        .collect::<Vec<_>>();
        let change = unit::ChangeSet::of(
            input.len(),
            [unit::Change::new(
                pos..pos + 1,
                unit::Text::from_units(&[122]).unwrap(),
            )],
        )
        .unwrap();
        for strict in [true, false] {
            let old = lang
                .utf16_parse_job(input.clone(), strict, None)
                .advance(usize::MAX, usize::MAX)
                .unwrap()
                .unwrap();
            let start = wide_node(old.tree(), lo, hi - lo);
            assert_eq!(!start.is_packed(), standalone, "old {n} {strict}");
            let ch = std::mem::replace(&mut input[pos], 122);
            let edit = lang
                .utf16_parse_job(input.clone(), strict, Some((&old, change.desc())))
                .advance(usize::MAX, usize::MAX)
                .unwrap()
                .unwrap();
            let current = wide_node(edit.tree(), lo, hi - lo);
            assert_eq!(start.shares_record(current), reused, "edit {n} {strict}");
            input[pos] = ch;
            let back = lang
                .utf16_parse_job(input.clone(), strict, Some((&edit, change.desc())))
                .advance(usize::MAX, usize::MAX)
                .unwrap()
                .unwrap();
            assert_eq!(
                current.shares_record(wide_node(back.tree(), lo, hi - lo)),
                restored,
                "restore {n} {strict}"
            );
        }
    }
}

#[test]
fn unit_fragments_check_exact_surrogates_and_configured_parser_identity() {
    let lang = SqlDialect::StandardSql.language();
    let mut source: Vec<_> =
        ("select 1; ".repeat(45) + "select (/*X*/ " + &"name ".repeat(760) + "); select 0;")
            .encode_utf16()
            .collect();
    let x = source.iter().position(|u| *u == b'X' as u16).unwrap();
    source[x] = 0xd800;
    let old = lang
        .utf16_parse_job(source.clone(), false, None)
        .advance(usize::MAX, usize::MAX)
        .unwrap()
        .unwrap();
    let changes = unit::ChangeSet::of(
        source.len(),
        [unit::Change::new(
            0..0,
            unit::Text::from_units(&[32]).unwrap(),
        )],
    )
    .unwrap();
    source.insert(0, 32);
    let configured = lang.configure_language(&[], Some("other"));
    let edit = |language: &codemirror_languages::language::sql::SqlLanguage, units: Vec<u16>| {
        language
            .utf16_parse_job(units, false, Some((&old, changes.desc())))
            .advance(usize::MAX, usize::MAX)
            .unwrap()
            .unwrap()
    };
    let shifted = edit(lang, source.clone());
    assert!(shifted.reused_subtrees > 0);
    assert_eq!(edit(&configured, source.clone()).reused_subtrees, 0);
    assert_eq!(
        edit(SqlDialect::MySql.language(), source.clone()).reused_subtrees,
        0
    );
    source[x + 1] = 0xdc00; // same lossy UTF-8 replacement, different fragment contents
    let stale = edit(lang, source.clone());
    assert_eq!(stale.reused_subtrees, 0);
    assert_eq!(
        hash(stale.tree()),
        hash(&lang.parse_utf16(&source, false).unwrap())
    );
}

#[test]
fn pinned_sql_trees_survive_mapped_edits_in_documents_jobs_and_attachments() {
    for pin in
        serde_json::from_str::<Vec<Value>>(include_str!("fixtures/sql_fragments.json")).unwrap()
    {
        let row = Case {
            dialect: pin["dialect"].as_str().unwrap().into(),
            error: pin["error"].as_str().unwrap().into(),
            at: pin["at"].as_u64().unwrap() as usize,
            tail: pin["tail"].as_u64().unwrap() as usize,
            old_hash: pin["oldHash"].as_u64().unwrap() as u32,
            hash: pin["hash"].as_u64().unwrap() as u32,
            shared: serde_json::from_value(pin["shared"].clone()).unwrap(),
        };
        let lang = SqlDialect::from_export(&row.dialect).unwrap().language();
        let pad = "select 0; ".repeat(30);
        let words = match pin["shape"].as_str().unwrap() {
            "path" => "a.".repeat(620) + "id",
            "recovered" => "tab..name ".to_owned() + &"col ".repeat(310),
            _ => "col ".repeat(310),
        };
        let wide = format!("select {}({}) from tab; ", "item ".repeat(14), words);
        let source = format!("{pad}{} {pad}{wide}{pad}{wide}{pad}{wide}{pad}", row.error);
        let changes = ChangeSet::new(vec![
            Change::new(row.at..row.at + 1, "abc"),
            Change::new(row.tail..row.tail + 1, "23"),
        ])
        .unwrap();
        let old = lang.parse(Text::new(&source));
        let edited = lang.reparse(&old, &changes).unwrap();
        assert!(
            edited.reused_subtrees() >= 3,
            "{} byte counted {}",
            row.dialect,
            edited.reused_subtrees()
        );
        check(
            &row,
            old.parser_tree().unwrap(),
            edited.parser_tree().unwrap(),
        );
        let mut service = codemirror_language::ParseService::new(Text::new(&source), lang.clone());
        let initial = service.ensure(1, 1).unwrap().unwrap().tree().clone();
        service
            .apply_changes(&ChangeSet::single(Change::new(row.at..row.at + 1, "abc")).unwrap())
            .unwrap();
        service
            .apply_changes(
                &ChangeSet::single(Change::new(row.tail + 2..row.tail + 3, "23")).unwrap(),
            )
            .unwrap();
        assert!(service.ensure(usize::MAX, 0).unwrap().is_none());
        let publication = service.ensure(usize::MAX, 1).unwrap().unwrap().tree();
        check(
            &row,
            initial.parser_tree().unwrap(),
            publication.parser_tree().unwrap(),
        );
        let units = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        let changes = unit::ChangeSet::of(
            source.len(),
            [(row.at, "abc"), (row.tail, "23")].map(|(at, s)| {
                unit::Change::new(at..at + 1, unit::Text::from_units(&units(s)).unwrap())
            }),
        )
        .unwrap();
        let before = unit::EditorState::new_with_extensions(
            unit::TextInput::Units(&units(&source)),
            unit::EditorSelection::single(0, 0),
            lang.utf16_extension(false),
        )
        .unwrap();
        let after = before
            .prepare_transaction(&[unit::TransactionSpec {
                changes: Some(unit::TransactionChanges::Prepared(&changes)),
                ..Default::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state;
        let old = sql_syntax_utf16(&before).unwrap().unwrap();
        let new = sql_syntax_utf16(&after).unwrap().unwrap();
        assert!(new.reused_subtrees() >= 3);
        check(&row, old.tree(), new.tree());
        let old = lang
            .utf16_parse_job(units(&source), false, None)
            .advance(source.len(), usize::MAX)
            .unwrap()
            .unwrap();
        if pin["errors"].as_u64().unwrap() > 0 {
            let source = after.text().to_units();
            let expected = lang.parse_utf16(&source, true).unwrap_err();
            let error = lang
                .utf16_parse_job(source, true, Some((&old, changes.desc())))
                .advance(usize::MAX, usize::MAX)
                .unwrap_err();
            assert_eq!(error, expected, "{} strict failure", row.dialect);
        }
        let mut job =
            lang.utf16_parse_job(after.text().to_units(), false, Some((&old, changes.desc())));
        let cut = row.shared[0][1] + 50;
        let staged = loop {
            if let Some(output) = job.advance(cut, 20).unwrap() {
                break output;
            }
        };
        assert!(!staged.complete);
        assert!(staged.reused_subtrees > 0);
        let out = job.advance(usize::MAX, usize::MAX).unwrap().unwrap();
        assert!(out.complete);
        check(&row, old.tree(), out.tree());
    }
}
