use codemirror_languages::language::{
    lezer::{
        ParseError, SyntaxTree,
        partial::{ParseWrapper, Partial, PartialParse, PartialTree},
    },
    sql::{SqlDialect, SqlParserConfig, sql_syntax_utf16},
};
use codemirror_state::utf16 as unit;
use serde_json::{Value, json};

struct Delay<'a> {
    inner: Partial<'a>,
    first: bool,
    replace: bool,
}
impl PartialParse for Delay<'_> {
    fn advance(&mut self, u: usize, r: usize) -> Result<Option<PartialTree>, ParseError> {
        if std::mem::take(&mut self.first) {
            return Ok(None);
        }
        if self.replace {
            return Ok(Some(PartialTree::new(
                SqlDialect::StandardSql.language().parse_utf16(&[], false)?,
            )));
        }
        self.inner.advance(u, r)
    }
    fn parsed_pos(&self) -> usize {
        self.inner.parsed_pos()
    }
    fn stopped_at(&self) -> Option<usize> {
        self.inner.stopped_at()
    }
    fn stop_at(&mut self, n: usize) {
        self.inner.stop_at(n)
    }
}
fn rows(tree: &SyntaxTree) -> Value {
    let mut v = vec![];
    let mut todo = vec![tree.root()];
    while let Some(n) = todo.pop() {
        let r = n.range();
        v.push(json!([n.name(), r.start, r.end]));
        todo.extend(n.children().rev());
    }
    json!(v)
}
#[test]
fn custom_token_and_context_hooks_change_exact_unit_trees() {
    use codemirror_languages::language::sql::{SqlContextTracker, SqlTokenizer};
    use codemirror_syntax::{ContextTracker, ExternalOptions, ExternalTokenizer};
    let pin: Vec<Value> = serde_json::from_str(include_str!("fixtures/sql_wrappers.json")).unwrap();
    let c = &pin[4];
    let stock = SqlDialect::StandardSql.language();
    let source = [97, 32, 98, 32, 0xd800];
    let to = SqlTokenizer::new(ExternalTokenizer::new(
        ExternalOptions {
            contextual: true,
            ..Default::default()
        },
        |input, stack| {
            let term = match input.peek(0)? {
                Some(97) => 20,
                Some(98) if stack.context::<bool>() == Some(&true) => 21,
                Some(98 | 0xd800) => 18,
                _ => return Ok(None),
            };
            input.advance(1)?;
            Ok(Some(input.token(term)))
        },
    ));
    let from = stock.external_tokenizer();
    let tokens = stock
        .configure_parser(
            SqlParserConfig {
                tokenizers: &[(from.clone(), to)],
                ..Default::default()
            },
            None,
        )
        .unwrap();
    let tracker = SqlContextTracker::new(|| {
        ContextTracker::new(false)
            .with_non_strict_token_cache()
            .with_shift(|ctx, t, _, _| Ok(Some(*ctx || t == 20)))
    });
    let ctx = tokens
        .configure_parser(
            SqlParserConfig {
                context_tracker: Some(tracker),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    let stale = ctx
        .configure_parser(
            SqlParserConfig {
                tokenizers: &[(
                    from,
                    SqlTokenizer::new(ExternalTokenizer::new(Default::default(), |_, _| Ok(None))),
                )],
                ..Default::default()
            },
            None,
        )
        .unwrap();
    for (lang, key) in [
        (&tokens, "customTokens"),
        (&ctx, "context"),
        (&stale, "stale"),
        (stock, "inert"),
    ] {
        assert_eq!(rows(&lang.parse_utf16(&source, false).unwrap()), c[key]);
    }
    let state = unit::EditorState::new_with_extensions(
        unit::TextInput::Units(&source),
        unit::EditorSelection::single(0, 0),
        ctx.utf16_extension(false),
    )
    .unwrap();
    assert_eq!(
        rows(sql_syntax_utf16(&state).unwrap().unwrap().tree()),
        c["host"]
    );
}

#[test]
fn composed_wrappers_change_completed_trees_in_direct_ranged_and_hosted_parses() {
    let pin: Vec<Value> = serde_json::from_str(include_str!("fixtures/sql_wrappers.json")).unwrap();
    let stock = SqlDialect::StandardSql.language();
    let doc = "select x; select y;".encode_utf16().collect::<Vec<_>>();
    for c in &pin[..2] {
        let full = c["full"] == true;
        let stop = if full { 6 } else { 11 };
        let inner = ParseWrapper::new(move |mut parse, input| {
            assert_eq!(parse.parsed_pos(), 0);
            assert_eq!(input.ranges.len(), if full { 1 } else { 2 });
            assert!(input.fragments.is_empty());
            assert_eq!(String::from_utf16(&input.units[..6]).unwrap(), "select");
            parse.stop_at(stop);
            parse
        });
        let outer = ParseWrapper::new(move |parse, _| {
            assert_eq!(parse.stopped_at(), Some(stop));
            Box::new(Delay {
                inner: parse,
                first: true,
                replace: false,
            })
        });
        let with = stock
            .configure_parser(
                SqlParserConfig {
                    wrap: Some(inner),
                    ..Default::default()
                },
                None,
            )
            .unwrap()
            .configure_parser(
                SqlParserConfig {
                    wrap: Some(outer),
                    ..Default::default()
                },
                None,
            )
            .unwrap();
        let ranges = if full {
            std::iter::once(0..doc.len()).collect()
        } else {
            vec![2..7, 10..19]
        };
        let tree = with.parse_utf16_ranges(&doc, &ranges, false).unwrap();
        assert_eq!(rows(&tree), c["expected"]);
        let warm = with
            .reparse_utf16_ranges(&doc, &ranges, false, None)
            .unwrap();
        assert_eq!(rows(&warm.tree), c["expected"]);
        if full {
            assert_eq!(
                rows(
                    with.parse(codemirror_state::Text::new("select x; select y;"))
                        .parser_tree()
                        .unwrap()
                ),
                c["expected"]
            );
            assert_eq!(
                rows(&with.parse_raw_utf16(&doc, false).unwrap()),
                c["expected"]
            );
            let state = unit::EditorState::new_with_extensions(
                unit::TextInput::Units(&doc),
                unit::EditorSelection::single(0, 0),
                with.utf16_extension(false),
            )
            .unwrap();
            assert_eq!(
                rows(sql_syntax_utf16(&state).unwrap().unwrap().tree()),
                c["host"]
            );
        }
    }
    let replace = ParseWrapper::new(|inner, _| {
        Box::new(Delay {
            inner,
            first: false,
            replace: true,
        })
    });
    let with = stock
        .configure_parser(
            SqlParserConfig {
                wrap: Some(replace),
                strict: Some(true),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(
        rows(
            &with
                .parse_utf16(&"select (".encode_utf16().collect::<Vec<_>>(), false)
                .unwrap()
        ),
        pin[2]["replacement"]
    );
    let fr = pin[3]["fragments"][1].clone();
    let swap = ParseWrapper::new(move |inner, input| {
        let replace = !input.fragments.is_empty();
        if replace {
            let v: Vec<_> = input
                .fragments
                .iter()
                .map(|f| json!([f.new.start, f.new.end, f.offset, f.open_start, f.open_end]))
                .collect();
            assert_eq!(json!(v), fr);
        }
        Box::new(Delay {
            inner,
            first: false,
            replace,
        })
    });
    let lang = stock
        .configure_parser(
            SqlParserConfig {
                wrap: Some(swap),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    let source = format!("select {};", "x ".repeat(2200));
    let old = lang.parse(codemirror_state::Text::new(&source));
    let change =
        codemirror_state::ChangeSet::single(codemirror_state::Change::new(2000..2000, " "))
            .unwrap();
    let updated = lang.reparse(&old, &change).unwrap();
    assert_eq!(rows(updated.parser_tree().unwrap()), pin[3]["edited"]);
    let u = source.encode_utf16().collect::<Vec<_>>();
    let state = unit::EditorState::new_with_extensions(
        unit::TextInput::Units(&u),
        unit::EditorSelection::single(0, 0),
        lang.utf16_extension(false),
    )
    .unwrap();
    let changes = unit::ChangeSet::of(
        u.len(),
        [unit::Change::new(
            2000..2000,
            unit::Text::from_units(&[32]).unwrap(),
        )],
    )
    .unwrap();
    let updated = state
        .prepare_transaction(&[unit::TransactionSpec {
            changes: Some(unit::TransactionChanges::Prepared(&changes)),
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    assert_eq!(
        rows(sql_syntax_utf16(&updated).unwrap().unwrap().tree()),
        pin[3]["edited"]
    );
}
