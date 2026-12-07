use codemirror_languages::language::{
    lezer::{NodeProp, SyntaxTree, partial::ParseWrapper},
    sql::{
        SqlContextTracker, SqlDialect, SqlDonorSelection as Select, SqlParserConfig, SqlTokenizer,
    },
};
use codemirror_syntax::{ContextTracker, ExternalOptions, ExternalTokenizer};
use serde_json::{Value, json};

fn pin() -> Value {
    serde_json::from_str(include_str!("fixtures/sql_raw_donors.json")).unwrap()
}
fn document() -> (Vec<u16>, usize) {
    let group = format!("select (div {});", "x ".repeat(3600));
    (
        format!("{group} {group}").encode_utf16().collect(),
        group.len() + 1,
    )
}
fn raw_at(tree: &SyntaxTree, at: usize) -> codemirror_syntax::SyntaxNode<'_> {
    let mut node = tree.raw().root();
    while let Some(child) = node.children().find(|c| c.range().contains(&at)) {
        node = child;
    }
    node
}
fn samples(
    tree: &SyntaxTree,
    prop: &NodeProp<u32>,
    parents: &[&SyntaxTree],
    points: &Value,
) -> Value {
    let mut rows = Vec::new();
    for at in points
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap() as usize)
    {
        let raw = raw_at(tree, at);
        let mut node = tree.root();
        while let Some(child) = node.children().find(|c| c.range().contains(&at)) {
            node = child;
        }
        let mut row = vec![
            json!(node.name()),
            json!(node.range().start),
            json!(node.range().end),
            json!(node.prop(prop).unwrap_or(&0)),
        ];
        row.extend(
            parents
                .iter()
                .map(|p| json!(raw.shares_record(raw_at(p, at)))),
        );
        rows.push(row);
    }
    json!(rows)
}
#[test]
fn mixed_selections_keep_their_rows_and_lexical_decisions_over_generations() {
    let pin = pin();
    let (doc, split) = document();
    let n = doc.len();
    let range = 0..n;
    let ranges = std::slice::from_ref(&range);
    let stock = SqlDialect::StandardSql.language();
    let mysql = SqlDialect::MySql.language();
    let prop = NodeProp::new();
    let marked =
        stock.with_node_props(&[prop.add(|n| (n.name() == "Identifier").then_some(42u32))]);
    let a = marked
        .reparse_utf16_ranges(&doc, ranges, false, None)
        .unwrap();
    let b = mysql
        .reparse_utf16_ranges(&doc, ranges, false, None)
        .unwrap();
    for c in pin["manual"].as_array().unwrap() {
        let open_start = c[0].as_bool().unwrap();
        let open_end = c[1].as_bool().unwrap();
        let see = ParseWrapper::new(move |inner, input| {
            let [f] = input.fragments.as_ref() else {
                panic!("expected the supplied interval")
            };
            assert_eq!(
                (f.old.clone(), f.new.clone(), f.open_start, f.open_end),
                (8..43, 8..43, open_start, open_end)
            );
            inner
        });
        let parser = mysql
            .configure_parser(
                SqlParserConfig {
                    wrap: Some(see),
                    ..Default::default()
                },
                None,
            )
            .unwrap();
        let out = parser
            .parse_utf16_with_donors(
                &doc,
                ranges,
                false,
                &[Select::interval(&a, &(8..43, 8..43), open_start, open_end)],
            )
            .unwrap();
        let row = samples(&out.tree, &prop, &[&a.tree], &json!([8]));
        assert_eq!(
            json!([open_start, open_end, row[0][0], row[0][3], row[0][4]]),
            *c
        );
    }
    let expected = pin["wraps"][0].clone();
    let wrapper = ParseWrapper::new(move |inner, input| {
        if !input.fragments.is_empty() {
            let actual: Vec<_> = input
                .fragments
                .iter()
                .map(|f| json!([f.new.start, f.new.end, f.offset, f.open_start, f.open_end]))
                .collect();
            assert_eq!(json!(actual), expected);
        }
        inner
    });
    let wrapped = mysql
        .configure_parser(
            SqlParserConfig {
                wrap: Some(wrapper),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    let first = wrapped
        .parse_utf16_with_donors(
            &doc,
            ranges,
            false,
            &[
                Select::gaps(&a, &[(0..split, 0..split)]),
                Select::gaps(&b, &[(split..n, split..n)]),
            ],
        )
        .unwrap();
    assert_eq!(
        samples(&first.tree, &prop, &[&a.tree, &b.tree], &pin["points"]),
        pin["first"]
    );
    let stopped = mysql
        .configure_parser(
            SqlParserConfig {
                wrap: Some(ParseWrapper::new(|mut inner, _| {
                    inner.stop_at(22);
                    inner
                })),
                ..Default::default()
            },
            None,
        )
        .unwrap()
        .parse_utf16_with_donors(
            &doc,
            ranges,
            false,
            &[
                Select::gaps(&a, &[(0..split, 0..split)]),
                Select::gaps(&b, &[(split..n, split..n)]),
            ],
        )
        .unwrap();
    let row = samples(&stopped.tree, &prop, &[&a.tree], &json!([8]));
    assert_eq!(
        json!([
            stopped.tree.root().range().end,
            row[0][0],
            row[0][3],
            row[0][4]
        ]),
        pin["stop"]
    );
    let end = stopped.tree.root().range().end;
    let resumed = mysql
        .parse_utf16_with_donors(
            &doc,
            ranges,
            false,
            &[Select::interval(&stopped, &(0..end, 0..end), false, false)],
        )
        .unwrap();
    let row = samples(&resumed.tree, &prop, &[&stopped.tree], &json!([8]));
    assert_eq!(json!([row[0][0], row[0][3], row[0][4]]), pin["stopDonates"]);
    let full = [(0..n, 0..n)];
    let second = stock
        .parse_utf16_with_donors(&doc, ranges, false, &[Select::gaps(&first, &full)])
        .unwrap();
    assert_eq!(
        samples(
            &second.tree,
            &prop,
            &[&a.tree, &b.tree, &first.tree],
            &pin["points"]
        ),
        pin["second"]
    );
    let unchanged = codemirror_state::utf16::ChangeSet::of(n, []).unwrap();
    let auto = wrapped
        .reparse_utf16_ranges(&doc, ranges, false, Some((&first, unchanged.desc())))
        .unwrap();
    assert_eq!(auto.reused_subtrees, 0);
    assert_eq!(raw_at(&auto.tree, 8).name(), "Keyword");
    let overlap = wrapped
        .parse_utf16_with_donors(
            &doc,
            ranges,
            false,
            &[Select::gaps(&a, &full), Select::gaps(&b, &full)],
        )
        .unwrap();
    assert_eq!(overlap.reused_subtrees, 0);
    assert_eq!(raw_at(&overlap.tree, 8).name(), "Keyword");
    // A replaced public tree field no longer witnesses this donor's cache.
    let mut replaced = a;
    replaced.tree = b.tree.clone();
    let rejected = mysql
        .parse_utf16_with_donors(&doc, ranges, false, &[Select::gaps(&replaced, &full)])
        .unwrap();
    assert_eq!(rejected.reused_subtrees, 0);
    assert_eq!(json!(raw_at(&rejected.tree, 8).name()), pin["foreign"]);
}

#[test]
fn inherited_anonymous_roots_keep_the_original_type_check() {
    let pin = pin();
    let (doc, _) = document();
    let n = doc.len();
    let r = 0..n;
    let ranges = std::slice::from_ref(&r);
    let mysql = SqlDialect::MySql.language();
    let stock = SqlDialect::StandardSql.language();
    let prop = NodeProp::new();
    let repeat = NodeProp::new();
    let donor = stock.with_node_props(&[
        prop.add(|t| (t.name() == "Identifier").then_some(42u32)),
        repeat.add(|t| (t.term() == 33).then_some(1u32)),
    ]);
    let before = donor
        .reparse_utf16_ranges(&doc, ranges, false, None)
        .unwrap();
    let first = mysql
        .parse_utf16_with_donors(
            &doc,
            ranges,
            false,
            &[Select::gaps(&before, &[(0..n, 0..n)])],
        )
        .unwrap();
    let mut edit = doc;
    edit.splice(2884..2884, "@ ".encode_utf16());
    let r = 0..edit.len();
    let ranges = std::slice::from_ref(&r);
    let gaps = [(0..2884, 0..2884), (2884..n, 2886..edit.len())];
    let a = mysql
        .parse_utf16_with_fragments(&edit, ranges, false, &first, &gaps)
        .unwrap();
    let b = donor
        .parse_utf16_with_fragments(&edit, ranges, false, &first, &gaps)
        .unwrap();
    for (i, t) in [&*first.tree, &a, &b].iter().enumerate() {
        let row = samples(t, &prop, &[&before.tree], &json!([8]));
        assert_eq!(
            json!([row[0][0], row[0][3], row[0][4]]),
            pin["nestedRows"][i]
        );
    }
}

#[test]
fn strict_errors_and_winning_repairs_use_the_selected_donor() {
    let pin = pin();
    let (doc, _) = document();
    let n = doc.len();
    let at = 2884;
    let stock = SqlDialect::StandardSql.language();
    let mysql = SqlDialect::MySql.language();
    let old = stock
        .reparse_utf16_ranges(&doc, std::slice::from_ref(&(0..n)), false, None)
        .unwrap();
    let mut bad = doc;
    bad.insert(at, u16::from(b']'));
    let gaps = [(0..at, 0..at), (at..n, at + 1..n + 1)];
    let range = 0..n + 1;
    let ranges = std::slice::from_ref(&range);
    let strict = mysql
        .parse_utf16_with_fragments(&bad, ranges, true, &old, &gaps)
        .unwrap_err();
    assert!(
        matches!(strict,codemirror_languages::language::lezer::ParseError::UnexpectedToken{offset,..} if json!(offset)==pin["strict"])
    );
    let recovered = mysql
        .parse_utf16_with_donors(&bad, ranges, false, &[Select::gaps(&old, &gaps)])
        .unwrap();
    let strict_again = mysql
        .parse_utf16_with_fragments(
            &bad,
            ranges,
            true,
            &recovered,
            &[(range.clone(), range.clone())],
        )
        .unwrap();
    let mut walk = vec![strict_again.root()];
    let mut errors = 0;
    while let Some(n) = walk.pop() {
        errors += usize::from(n.is_error());
        walk.extend(n.children());
    }
    assert_eq!(
        json!({"name":raw_at(&strict_again,8).name(),"errors":errors}),
        pin["strictRepair"]
    );
    let mut stack = vec![recovered.tree.root()];
    let mut hash = 2166136261u32;
    while let Some(n) = stack.pop() {
        for v in [usize::from(n.term()), n.range().start, n.range().end] {
            hash = (hash ^ (v as u32)).wrapping_mul(16777619);
        }
        stack.extend(n.children().rev());
    }
    assert_eq!(json!(hash), pin["repairHash"]);
    let doc = format!("select (div {}", "x ".repeat(3600))
        .encode_utf16()
        .collect::<Vec<_>>();
    let span = 0..doc.len();
    let ranges = std::slice::from_ref(&span);
    let old = stock
        .reparse_utf16_ranges(&doc, ranges, false, None)
        .unwrap();
    let again = mysql
        .parse_utf16_with_fragments(&doc, ranges, true, &old, &[(span.clone(), span.clone())])
        .unwrap();
    let mut stack = vec![(again.root(), old.tree.root())];
    let mut same = true;
    while let Some((a, b)) = stack.pop() {
        same &=
            (a.term(), a.range(), a.children().len()) == (b.term(), b.range(), b.children().len());
        stack.extend(a.children().zip(b.children()));
    }
    assert_eq!(
        json!([raw_at(&again, 8).name(), same]),
        pin["strictMissing"]
    );
}

#[test]
fn strict_contexts_compare_physical_hashes_at_the_lr_frontier() {
    use codemirror_languages::language::sql::SqlLanguage;
    let pin = pin();
    let (doc, _) = document();
    let r = 0..doc.len();
    let ranges = std::slice::from_ref(&r);
    let full = [(r.clone(), r.clone())];
    let prop = NodeProp::new();
    let std = SqlDialect::StandardSql.language();
    let mysql = SqlDialect::MySql.language();
    let marked = std.with_node_props(&[prop.add(|n| (n.name() == "Identifier").then_some(42u32))]);
    let configured = |lang: &SqlLanguage, start: i64, dynamic: bool| {
        let tracker = SqlContextTracker::new_deterministic(move || {
            let t = ContextTracker::new(start).with_cold_hash(|cx| *cx);
            if dynamic {
                t.with_shift(|_, t, _, _| Ok((t == 20).then_some(5)))
                    .with_reuse(|_, _, _, _| Ok(Some(7)))
            } else {
                t
            }
        });
        lang.configure_parser(
            SqlParserConfig {
                context_tracker: Some(tracker),
                ..Default::default()
            },
            None,
        )
        .unwrap()
    };
    let a = marked
        .reparse_utf16_ranges(&doc, ranges, false, None)
        .unwrap();
    for c in pin["strictCxs"].as_array().unwrap() {
        let hash = c[0].as_i64().unwrap();
        let tree = configured(mysql, hash, false)
            .parse_utf16_with_fragments(&doc, ranges, false, &a, &full)
            .unwrap();
        let row = samples(&tree, &prop, &[], &json!([8]));
        assert_eq!(json!([hash, row[0][0], row[0][3]]), *c);
    }
    let a = configured(&marked, 4, true)
        .reparse_utf16_ranges(&doc, ranges, false, None)
        .unwrap();
    for c in pin["dynamicCxs"].as_array().unwrap() {
        let parser = c[0]
            .as_i64()
            .map_or_else(|| mysql.clone(), |h| configured(mysql, h, true));
        let d = parser
            .parse_utf16_with_donors(&doc, ranges, false, &[Select::gaps(&a, &full)])
            .unwrap();
        let back = configured(std, 9, true)
            .parse_utf16_with_fragments(&doc, ranges, false, &d, &full)
            .unwrap();
        for (tree, previous, expected) in [(&*d.tree, &*a.tree, &c[1]), (&back, &*d.tree, &c[2])] {
            let rows = samples(tree, &prop, &[previous], &pin["points"]);
            let actual = rows
                .as_array()
                .unwrap()
                .iter()
                .map(|r| json!([r[0], r[3], r[4]]))
                .collect::<Vec<_>>();
            assert_eq!(json!(actual), *expected, "hash {}", c[0]);
        }
    }
}

#[test]
fn deterministic_scanner_observes_the_context_from_the_reuse_hook() {
    let pin = pin();
    let (mut doc, _) = document();
    let at = 2884;
    let n = doc.len();
    let stock = SqlDialect::StandardSql.language();
    let old = stock
        .reparse_utf16_ranges(&doc, std::slice::from_ref(&(0..n)), false, None)
        .unwrap();
    let scanner = SqlTokenizer::new(ExternalTokenizer::new_deterministic(
        ExternalOptions {
            contextual: true,
            ..Default::default()
        },
        |input, stack| {
            let (count, term) = match input.peek(0)? {
                Some(115) => (6, 20),
                Some(100) => (3, 18),
                Some(120) => (1, 18),
                Some(40) => (1, 7),
                Some(41) => (1, 8),
                Some(59) => (1, 13),
                Some(64) => (
                    1,
                    if stack.context::<bool>() == Some(&true) {
                        21
                    } else {
                        18
                    },
                ),
                _ => return Ok(None),
            };
            input.advance(count)?;
            Ok(Some(input.token(term)))
        },
    ));
    let expected: Vec<[usize; 2]> = serde_json::from_value(pin["reuse"].clone()).unwrap();
    let tracker = SqlContextTracker::new_deterministic(move || {
        let expected = expected.clone();
        ContextTracker::new(false)
            .with_non_strict_token_cache()
            .with_reuse(move |_, term, stack, input| {
                assert!(input.position() < stack.byte_offset());
                assert!(expected.contains(&[usize::from(term), stack.byte_offset()]));
                Ok(Some(true))
            })
    });
    let hooked = stock
        .configure_parser(
            SqlParserConfig {
                tokenizers: &[(stock.external_tokenizer(), scanner)],
                context_tracker: Some(tracker),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    doc.splice(at..at, "@ ".encode_utf16());
    let ranges = 0..doc.len();
    let ranges = std::slice::from_ref(&ranges);
    let tree = hooked
        .parse_utf16_with_donors(
            &doc,
            ranges,
            false,
            &[Select::gaps(
                &old,
                &[(0..at, 0..at), (at..n, at + 2..doc.len())],
            )],
        )
        .unwrap();
    assert_eq!(json!(raw_at(&tree.tree, at).term()), pin["hookTerm"]);
    assert_eq!(
        raw_at(&hooked.parse_utf16_ranges(&doc, ranges, false).unwrap(), at).term(),
        18
    );
    let full = [(0..doc.len(), 0..doc.len())];
    let back = stock
        .parse_utf16_with_fragments(&doc, ranges, false, &tree, &full)
        .unwrap();
    assert!(raw_at(&back, at).shares_record(raw_at(&tree.tree, at)));
}
