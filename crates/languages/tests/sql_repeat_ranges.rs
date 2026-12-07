use std::{collections::HashMap, ops::Range};

use codemirror_languages::language::{
    lezer::{NodeProp, SyntaxTree},
    sql::{SqlDialect, sql_syntax_utf16},
};
use codemirror_state::utf16 as unit;
use serde_json::Value;

fn named(tree: &SyntaxTree) -> (u32, Vec<codemirror_syntax::SyntaxNode<'_>>) {
    let mut pending = vec![(0, tree.raw().root())];
    let mut rows = vec![];
    let mut hash = 2166136261u32;
    while let Some((depth, node)) = pending.pop() {
        for word in [
            depth,
            usize::from(node.term()),
            node.range().start,
            node.range().end,
        ] {
            hash = (hash ^ word as u32).wrapping_mul(16777619);
        }
        pending.extend(node.children().rev().map(|n| (depth + 1, n)));
        rows.push(node);
    }
    (hash, rows)
}

fn packed(tree: &SyntaxTree) -> u64 {
    named(tree)
        .1
        .iter()
        .fold(2166136261u32, |hash, n| {
            (hash ^ u32::from(n.is_packed())).wrapping_mul(16777619)
        })
        .into()
}

fn identity(
    shape: &str,
    old_rows: &[codemirror_syntax::SyntaxNode<'_>],
    rows: &[codemirror_syntax::SyntaxNode<'_>],
    delta: isize,
    shared: &Value,
) {
    let runs: Vec<[usize; 3]> = serde_json::from_value(shared.clone()).unwrap();
    let mut expected = vec![None; rows.len()];
    for [o, n, count] in runs {
        for i in 0..count {
            expected[n + i] = Some(o + i);
        }
    }
    let mut by_range = HashMap::new();
    for (i, n) in old_rows.iter().enumerate() {
        by_range
            .entry((n.term(), n.range()))
            .or_insert_with(Vec::new)
            .push(i);
    }
    for (i, n) in rows.iter().enumerate() {
        let r = n.range();
        let found = [0, delta].into_iter().find_map(|shift| {
            by_range
                .get(&(
                    n.term(),
                    r.start.checked_add_signed(shift)?..r.end.checked_add_signed(shift)?,
                ))?
                .iter()
                .copied()
                .find(|&j| n.shares_record(old_rows[j]))
        });
        assert_eq!(found, expected[i], "{shape} row {i} {} {:?}", n.name(), r);
    }
}

fn raw_case(
    lang: &codemirror_languages::language::sql::SqlLanguage,
    before: &str,
    mount: &[Range<usize>],
    old: &codemirror_languages::language::sql::SqlRangeParseOutput,
    row: &Value,
) {
    use codemirror_languages::language::sql::SqlParserConfig;
    let key = row["key"].as_str().unwrap();
    let prop = NodeProp::new();
    let recipient = match key {
        "stock" => lang.clone(),
        "rename" => lang.configure_language(&[], Some("reports")),
        "mysql" | "lexical" | "new-token" => SqlDialect::MySql.language().clone(),
        "repeat" => lang.with_node_props(&[prop.add(|n| n.is_anonymous().then_some(42u32))]),
        "cutoff" | "above" => lang
            .configure_parser(
                SqlParserConfig {
                    buffer_length: Some(1803),
                    ..Default::default()
                },
                None,
            )
            .unwrap(),
        _ => lang.with_node_props(&[prop.add(|n| (n.name() == "Identifier").then_some(42u32))]),
    };
    let types: Vec<_> = recipient
        .node_types()
        .zip(lang.node_types())
        .filter_map(|(a, b)| (a.id() != b.id()).then_some(a.term()))
        .collect();
    assert_eq!(serde_json::json!(types), row["changed"], "{key}");
    let mut src: Vec<u16> = before.encode_utf16().collect();
    let lexical;
    let old = if key == "lexical" {
        src = before.replacen("x x", "div", 1).encode_utf16().collect();
        lexical = lang.reparse_utf16_ranges(&src, mount, false, None).unwrap();
        &lexical
    } else {
        old
    };
    let at = row["at"].as_u64().unwrap() as usize;
    let insert: Vec<_> = row["insert"].as_str().unwrap().encode_utf16().collect();
    let len = insert.len();
    let mut gaps = vec![(0..at, 0..at), (at..src.len(), at + len..src.len() + len)];
    match row["side"].as_str() {
        Some("left") => gaps.truncate(1),
        Some("right") => {
            gaps.remove(0);
        }
        _ => (),
    }
    src.splice(at..at, insert);
    let selected = serde_json::from_value::<Vec<[usize; 2]>>(row["selected"].clone())
        .unwrap()
        .into_iter()
        .map(|[a, b]| a..b)
        .collect::<Vec<_>>();
    if key == "mask" {
        // The new selection excludes this part even though the document has no edit.
        gaps = vec![
            (0..selected[0].end, 0..selected[0].end),
            (mount[0].end..src.len(), mount[0].end..src.len()),
        ];
    }
    let tree = recipient
        .parse_utf16_with_fragments(&src, &selected, false, old, &gaps)
        .unwrap();
    let (hash, rows) = named(&tree);
    if key == "lexical" {
        assert_ne!(row["fresh"], row["hash"]);
        assert_ne!(u64::from(hash), row["fresh"].as_u64().unwrap());
    }
    assert_eq!(u64::from(hash), row["hash"].as_u64().unwrap(), "{key} {at}");
    assert_eq!(packed(&tree), row["packed"].as_u64().unwrap(), "{key} {at}");
    identity(
        key,
        &named(&old.tree).1,
        &rows,
        -(len as isize),
        &row["shared"],
    );
    let base: Vec<_> = lang.node_types().collect();
    let target: Vec<_> = recipient.node_types().collect();
    let mut stack = vec![tree.root()];
    let mut types = 2166136261u32;
    while let Some(n) = stack.pop() {
        let t = n.node_type().unwrap();
        let i = usize::from(n.term());
        for word in [
            u32::from(t.id() == base[i].id()),
            u32::from(t.id() == target[i].id()),
            n.prop(&prop).copied().unwrap_or(0),
        ] {
            types = (types ^ word).wrapping_mul(16777619);
        }
        stack.extend(n.children().rev());
    }
    assert_eq!(
        u64::from(types),
        row["types"].as_u64().unwrap(),
        "{key} {at} type provenance"
    );
}

#[test]
fn compare_all_named_records_including_packed_rows_inside_repeat_trees() {
    compare(false);
}

#[test]
fn raw_selection_fails_closed_for_invalid_proofs_and_custom_code() {
    use codemirror_languages::language::sql::{SqlContextTracker, SqlParserConfig, SqlTokenizer};
    use codemirror_syntax::{ContextTracker, ExternalTokenizer};
    let stock = SqlDialect::StandardSql.language();
    let before: Vec<_> = format!("select ({});", "x ".repeat(3600))
        .encode_utf16()
        .collect();
    let n = before.len();
    let span = 0..n;
    let ranges = std::slice::from_ref(&span);
    let old = stock
        .reparse_utf16_ranges(&before, ranges, false, None)
        .unwrap();
    let full = [(0..n, 0..n)];
    let none = serde_json::json!([]);
    let old_rows = named(&old.tree).1;
    let fresh = |tree: &SyntaxTree| identity("cold", &old_rows, &named(tree).1, 0, &none);
    for invalid in [
        vec![],
        vec![(0..n, 0..n + 1)],
        vec![(0..n + 1, 0..n + 1)],
        vec![(2000..n, 2000..n), (0..2000, 0..2000)],
        vec![(0..n, 0..n), (10..200, 10..200)],
    ] {
        fresh(
            &stock
                .parse_utf16_with_fragments(&before, ranges, false, &old, &invalid)
                .unwrap(),
        );
    }
    let mut stale = before.clone();
    stale[22] = u16::from(b'y'); // same named terms and ranges; not the saved units
    fresh(
        &stock
            .parse_utf16_with_fragments(&stale, ranges, false, &old, &full)
            .unwrap(),
    );
    let invalid = [0..12, 10..n];
    assert_eq!(
        stock
            .parse_utf16_with_fragments(&before, &invalid, false, &old, &full)
            .unwrap_err(),
        stock
            .parse_utf16_ranges(&before, &invalid, false)
            .unwrap_err()
    );

    let mut bad = before.clone();
    bad.splice(2884..2884, [u16::from(b']')]);
    let span = 0..bad.len();
    let ranges_bad = std::slice::from_ref(&span);
    let gaps = [(0..2884, 0..2884), (2884..n, 2885..bad.len())];
    let strict = stock
        .configure_parser(
            SqlParserConfig {
                strict: Some(true),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(
        strict
            .parse_utf16_with_fragments(&bad, ranges_bad, false, &old, &gaps)
            .unwrap_err(),
        strict
            .parse_utf16_ranges(&bad, ranges_bad, false)
            .unwrap_err()
    );
    let recovered = stock
        .parse_utf16_with_fragments(&bad, ranges_bad, false, &old, &gaps)
        .unwrap();
    let cold = stock.parse_utf16_ranges(&bad, ranges_bad, false).unwrap();
    assert_eq!(
        (named(&recovered).0, packed(&recovered)),
        (named(&cold).0, packed(&cold))
    );
    let pin: Value = serde_json::from_str(include_str!("fixtures/sql_raw_donors.json")).unwrap();
    identity(
        "recovered",
        &old_rows,
        &named(&recovered).1,
        -1,
        &pin["repairShared"],
    );

    let tokenizer = SqlTokenizer::new(ExternalTokenizer::new(Default::default(), |input, _| {
        let (count, term) = match input.peek(0)? {
            Some(115) => (6, 20),
            Some(120) => (1, 18),
            Some(40) => (1, 7),
            Some(41) => (1, 8),
            Some(59) => (1, 13),
            Some(32) => (1, 36),
            _ => return Ok(None),
        };
        input.advance(count)?;
        Ok(Some(input.token(term)))
    }));
    let replacement = [(stock.external_tokenizer(), tokenizer)];
    for config in [
        SqlParserConfig {
            tokenizers: &replacement,
            ..Default::default()
        },
        SqlParserConfig {
            context_tracker: Some(SqlContextTracker::new(|| ContextTracker::new(false))),
            ..Default::default()
        },
    ] {
        let with = stock.configure_parser(config, None).unwrap();
        fresh(
            &with
                .parse_utf16_with_fragments(&before, ranges, true, &old, &full)
                .unwrap(),
        );
        let foreign = with
            .reparse_utf16_ranges(&before, ranges, true, None)
            .unwrap();
        let parsed = stock
            .parse_utf16_with_fragments(&before, ranges, true, &foreign, &full)
            .unwrap();
        identity(
            "foreign hooks",
            &named(&foreign.tree).1,
            &named(&parsed).1,
            0,
            &none,
        );
    }
}

#[test]
fn winning_repair_packing() {
    compare(true);
}

fn compare(check_repair_packing: bool) {
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("fixtures/sql_repeat_ranges.json")).unwrap();
    for c in cases {
        let shape = c["shape"].as_str().unwrap();
        if check_repair_packing == c["error"].is_null() {
            continue;
        }
        let body = match shape {
            "ahead" => format!(
                "{}select {}a{};{}",
                "select x; ".repeat(300),
                "x ".repeat(540),
                " ".repeat(700),
                "select x; ".repeat(200)
            ),
            "statements" => "select x; ".repeat(750),
            "path" => format!("select {}id;", "t.".repeat(3580)),
            "unicode" => format!("select ({});", "'🦀' x ".repeat(1500)),
            "repair" => format!(
                "select (a);{}select ({});",
                " ".repeat(180),
                "x ".repeat(3600)
            ),
            _ => format!(
                "select ({});",
                "x ".repeat(if shape == "cfg0" {
                    250
                } else if shape == "cfg128" {
                    850
                } else if shape == "threshold" {
                    1900
                } else if matches!(shape, "balanced" | "flatten") {
                    6500
                } else {
                    3600
                })
            ),
        };
        let before = if matches!(
            shape,
            "ranges" | "mask" | "origin" | "range-edit" | "range-error"
        ) {
            format!("#head#{}[ignored]{}", &body[..901], &body[901..])
        } else {
            body
        };
        let lang = SqlDialect::from_export(c["dialect"].as_str().unwrap())
            .unwrap()
            .language();
        let lang = if let Some(buffer) = c["buffer"].as_u64() {
            use codemirror_languages::language::sql::SqlParserConfig;
            let cfg = lang
                .configure_parser(
                    SqlParserConfig {
                        buffer_length: Some(buffer as usize),
                        top: Some("Script"),
                        ..Default::default()
                    },
                    Some("reports"),
                )
                .unwrap()
                .configure_language(&[], None);
            assert_eq!(cfg.buffer_length(), buffer as usize);
            assert!(cfg.utf16_data_facet() == lang.utf16_data_facet());
            assert_eq!(
                cfg.configure_parser(
                    SqlParserConfig {
                        top: Some("Other"),
                        ..Default::default()
                    },
                    None
                )
                .unwrap_err(),
                "Invalid top rule name Other"
            );
            let strict = cfg
                .configure_parser(
                    SqlParserConfig {
                        strict: Some(true),
                        ..Default::default()
                    },
                    None,
                )
                .unwrap()
                .configure_language(&[], None);
            let bad = "select (".encode_utf16().collect::<Vec<_>>();
            assert!(strict.parse_raw_utf16(&bad, false).is_err());
            assert!(
                strict
                    .configure_parser(
                        SqlParserConfig {
                            strict: Some(false),
                            ..Default::default()
                        },
                        None
                    )
                    .unwrap()
                    .parse_raw_utf16(&bad, false)
                    .is_ok()
            );
            cfg
        } else {
            lang.clone()
        };
        let ranges = |key: &str| {
            serde_json::from_value::<Vec<[usize; 2]>>(c[key].clone())
                .unwrap()
                .into_iter()
                .map(|[a, b]| a..b)
                .collect::<Vec<Range<_>>>()
        };
        let old_ranges = ranges("mount");
        let next = ranges("next");
        let units = |s: &str| s.encode_utf16().collect::<Vec<_>>();
        let old = lang
            .reparse_utf16_ranges(&units(&before), &old_ranges, false, None)
            .unwrap();
        let pos = c["pos"].as_u64().unwrap() as usize;
        let del = c["del"].as_u64().unwrap() as usize;
        let add = c["add"].as_str().unwrap();
        let mut after = units(&before);
        let changes = unit::ChangeSet::of(
            after.len(),
            [unit::Change::new(
                pos..pos + del,
                unit::Text::from_units(&units(add)).unwrap(),
            )],
        )
        .unwrap();
        after.splice(pos..pos + del, add.encode_utf16());
        if let Some(byte) = c["byte"].as_object() {
            use codemirror_state::{Change, ChangeSet, Text};
            let byte_at = |s: &str, n: usize| String::from_utf16(&units(s)[..n]).unwrap().len();
            let at = byte_at(&before, pos);
            let end = byte_at(&before, pos + del);
            let old = lang.parse(Text::new(&before));
            let changed = lang
                .reparse(&old, &ChangeSet::single(Change::new(at..end, add)).unwrap())
                .unwrap();
            let fresh = lang.parse(changed.text().clone());
            let base = old.parser_tree().unwrap();
            let tree = changed.parser_tree().unwrap();
            assert_eq!(
                named(base).0 as u64,
                byte["old"].as_u64().unwrap(),
                "{shape} byte old"
            );
            assert_eq!(
                named(tree).0 as u64,
                byte["warm"].as_u64().unwrap(),
                "{shape} byte warm"
            );
            assert_eq!(
                named(fresh.parser_tree().unwrap()).0 as u64,
                byte["cold"].as_u64().unwrap(),
                "{shape} byte cold"
            );
            identity(
                shape,
                &named(base).1,
                &named(tree).1,
                (end - at) as isize - add.len() as isize,
                &c["shared"],
            );
            assert_eq!(
                packed(tree),
                c["packed"].as_u64().unwrap(),
                "{shape} byte warm packed"
            );
            if let Some(second) = byte.get("second") {
                let at = byte_at(
                    changed.text().as_str(),
                    c["second"]["at"].as_u64().unwrap() as usize,
                );
                let again = lang
                    .reparse(
                        &changed,
                        &ChangeSet::single(Change::new(at..at, " ")).unwrap(),
                    )
                    .unwrap();
                let result = again.parser_tree().unwrap();
                assert_eq!(
                    named(result).0 as u64,
                    second.as_u64().unwrap(),
                    "{shape} byte second"
                );
                identity(
                    shape,
                    &named(tree).1,
                    &named(result).1,
                    -1,
                    &c["second"]["shared"],
                );
                assert_eq!(
                    packed(result),
                    c["second"]["packed"].as_u64().unwrap(),
                    "{shape} byte second packed"
                );
            }
        }
        for raw in c["raw"].as_array().unwrap() {
            raw_case(&lang, &before, &old_ranges, &old, raw);
        }
        if let Some(switches) = c["switches"].as_array() {
            let slot = unit::Compartment::new();
            let state = unit::EditorState::new_with_extensions(
                unit::TextInput::Units(&units(&before)),
                unit::EditorSelection::single(0, 0),
                slot.of(lang.utf16_extension(false)),
            )
            .unwrap();
            let initial = sql_syntax_utf16(&state).unwrap().unwrap();
            let marker = NodeProp::new();
            let marked = lang
                .with_node_props(&[marker.add(|n| (n.name() == "Identifier").then_some(42u32))]);
            let renamed = lang.configure_language(&[], Some("reports"));
            let i = named(initial.tree())
                .1
                .into_iter()
                .position(|n| n.name() == "Identifier" && n.range().start == 22)
                .unwrap();
            let byte_old = lang.parse(codemirror_state::Text::new(&before));
            for (row, dialect) in
                switches
                    .iter()
                    .zip([&lang, &renamed, &marked, SqlDialect::MySql.language()])
            {
                if row[0] != "stock" {
                    let edit = codemirror_state::ChangeSet::single(codemirror_state::Change::new(
                        pos..pos + del,
                        add,
                    ))
                    .unwrap();
                    let byte = dialect.reparse(&byte_old, &edit).unwrap();
                    assert_eq!(
                        (byte.reused_subtrees(), byte.reuse_stats().resumed_at),
                        (0, 0)
                    );
                    identity(
                        "byte reconfiguration",
                        &named(byte_old.parser_tree().unwrap()).1,
                        &named(byte.parser_tree().unwrap()).1,
                        -1,
                        &serde_json::json!([]),
                    );
                }
                let switched = state
                    .prepare_transaction(&[unit::TransactionSpec {
                        changes: Some(unit::TransactionChanges::Prepared(&changes)),
                        effects: &[slot.reconfigure(dialect.utf16_extension(false))],
                        ..Default::default()
                    }])
                    .unwrap()
                    .apply()
                    .unwrap()
                    .state;
                let output = sql_syntax_utf16(&switched).unwrap().unwrap();
                let shared = named(initial.tree()).1[i].shares_record(named(output.tree()).1[i]);
                assert_eq!(shared, row[1].as_bool().unwrap(), "{}", row[0]);
                let ty = dialect
                    .node_types()
                    .find(|n| n.name() == "Identifier")
                    .unwrap();
                assert_eq!(ty.prop(&marker).copied().map(u64::from), row[2].as_u64());
                let mount = dialect
                    .reparse_utf16_ranges(&after, &next, false, Some((&old, changes.desc())))
                    .unwrap();
                assert_eq!(
                    named(&old.tree).1[i].shares_record(named(&mount.tree).1[i]),
                    shared
                );
            }
        }
        let warm = lang
            .reparse_utf16_ranges(&after, &next, false, Some((&old, changes.desc())))
            .unwrap();
        let cold = lang.parse_utf16_ranges(&after, &next, false).unwrap();
        let (old_hash, old_rows) = named(&old.tree);
        let (hash, rows) = named(&warm.tree);
        assert_eq!(old_hash as u64, c["old"].as_u64().unwrap(), "{shape} old");
        assert_eq!(hash as u64, c["warm"].as_u64().unwrap(), "{shape} warm");
        assert_eq!(
            named(&cold).0 as u64,
            c["cold"].as_u64().unwrap(),
            "{shape} cold"
        );
        identity(
            shape,
            &old_rows,
            &rows,
            del as isize - add.len() as isize,
            &c["shared"],
        );
        if matches!(shape, "flatten" | "repair") {
            let original = lang
                .utf16_parse_job(units(&before), false, None)
                .advance(usize::MAX, usize::MAX)
                .unwrap()
                .unwrap();
            let mut job =
                lang.utf16_parse_job(after.clone(), false, Some((&original, changes.desc())));
            assert!(job.advance(1800, 0).unwrap().is_none());
            let stage = loop {
                if let Some(stage) = job.advance(1800, 7).unwrap() {
                    break stage;
                }
            };
            assert!(!stage.complete && stage.reused_subtrees > 0);
            let output = job.advance(usize::MAX, usize::MAX).unwrap().unwrap();
            assert!(output.complete);
            assert_eq!(named(output.tree()).0, hash);
            assert_eq!(packed(output.tree()), packed(&warm.tree));
            identity(
                shape,
                &named(original.tree()).1,
                &named(output.tree()).1,
                del as isize - add.len() as isize,
                &c["shared"],
            );
        }
        let second = &c["second"];
        assert_eq!(
            packed(&cold),
            c["coldPacked"].as_u64().unwrap(),
            "{shape} cold packed"
        );
        assert_eq!(
            packed(&warm.tree),
            c["packed"].as_u64().unwrap(),
            "{shape} warm packed"
        );
        if !second.is_null() {
            let at = second["at"].as_u64().unwrap() as usize;
            let mut source = after.clone();
            source.insert(at, 32);
            let mount: Vec<Range<_>> =
                serde_json::from_value::<Vec<[usize; 2]>>(second["mount"].clone())
                    .unwrap()
                    .into_iter()
                    .map(|[lo, hi]| lo..hi)
                    .collect();
            let changes = unit::ChangeSet::of(
                after.len(),
                [unit::Change::new(
                    at..at,
                    unit::Text::from_units(&[32]).unwrap(),
                )],
            )
            .unwrap();
            let again = lang
                .reparse_utf16_ranges(&source, &mount, false, Some((&warm, changes.desc())))
                .unwrap();
            let fresh = lang.parse_utf16_ranges(&source, &mount, false).unwrap();
            assert_eq!(named(&fresh).0 as u64, second["cold"].as_u64().unwrap());
            assert_eq!(packed(&fresh), second["coldPacked"].as_u64().unwrap());
            assert_eq!(
                named(&again.tree).0 as u64,
                second["hash"].as_u64().unwrap()
            );
            identity(shape, &rows, &named(&again.tree).1, -1, &second["shared"]);
            assert_eq!(
                packed(&again.tree),
                second["packed"].as_u64().unwrap(),
                "{shape} second packed"
            );
        }
        let strict = lang.reparse_utf16_ranges(&after, &next, true, Some((&old, changes.desc())));
        if let Some(offset) = c["error"].as_u64() {
            let error = strict.unwrap_err();
            assert!(
                matches!(error,codemirror_syntax::ParseError::UnexpectedToken{offset:at,..} if at == offset as usize),
                "{shape} {error:?}"
            );
            assert_eq!(
                lang.parse_utf16_ranges(&after, &next, true).unwrap_err(),
                error
            );
        } else {
            assert_eq!(named(&strict.unwrap().tree).0, hash);
        }
    }
}
