use codemirror_languages::language::{lezer::SyntaxTree, sql::SqlDialect};
use serde_json::{Value, json};

fn shape(tree: &SyntaxTree) -> Value {
    let mut hash = 2166136261u32;
    let mut packed = hash;
    let mut count = 0;
    let mut stack = vec![(0, tree.raw().root())];
    while let Some((depth, n)) = stack.pop() {
        count += 1;
        for val in [depth, usize::from(n.term()), n.range().start, n.range().end] {
            hash = (hash ^ val as u32).wrapping_mul(16777619);
        }
        packed = (packed ^ u32::from(n.is_packed())).wrapping_mul(16777619);
        stack.extend(n.children().rev().map(|c| (depth + 1, c)));
    }
    json!([tree.root().range().end, count, hash, packed])
}

#[test]
fn installed_sql_publishes_the_visible_viewport_before_eof_and_maps_edits() {
    use codemirror_languages::language::sql::{sql_parse_worker_utf16, sql_syntax_utf16};
    use codemirror_state::utf16::{
        ChangeSpec, EditorSelection, EditorState, TextInput, TransactionChanges, TransactionSpec,
    };
    use codemirror_view::view::utf16::{EditorView, Viewport};
    let rows: Vec<Value> = serde_json::from_str(include_str!("fixtures/sql_worker.json")).unwrap();
    for row in rows {
        let lang = SqlDialect::StandardSql.language();
        let doc = row["prefix"].as_str().unwrap().to_string()
            + &row["part"]
                .as_str()
                .unwrap()
                .repeat(row["repeat"].as_u64().unwrap() as usize)
            + row["tail"].as_str().unwrap();
        let units = doc.encode_utf16().collect::<Vec<_>>();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            codemirror_state::utf16::Extension::group([
                lang.utf16_support(false, Default::default(), false),
                codemirror_languages::language::sql::sql_parse_clock_utf16(|| 1000),
            ]),
        )
        .unwrap();
        let snap = |s: &EditorState| {
            let out = sql_syntax_utf16(s).unwrap().unwrap();
            json!([out.parsed_to(), shape(out.tree())])
        };
        assert_eq!(snap(&state), row["installed"], "initial {:?}", row["part"]);
        if row["wakes"].as_array().unwrap().is_empty() {
            continue;
        }
        let mut view = EditorView::new(state.clone());
        view.set_viewport(Viewport::new(view.state().text(), 0..3400, []).unwrap())
            .unwrap();
        let edit = [ChangeSpec {
            range: units.len()..units.len(),
            insert: TextInput::Units(&[32]),
        }];
        assert_eq!(
            snap(&state.update_specs(&edit, None).unwrap().state),
            row["wakes"][0],
            "unserved edit"
        );
        let worker = sql_parse_worker_utf16();
        let mut now = || 1000;
        fn clock(
            now_ms: &mut dyn FnMut() -> u64,
        ) -> codemirror_languages::language::sql::SqlIdleClock<'_> {
            codemirror_languages::language::sql::SqlIdleClock {
                now_ms,
                input_pending: None,
                time_remaining_ms: None,
            }
        }
        let ticket = worker.pending(&view).unwrap().unwrap();
        assert!(
            !worker
                .run(&mut view, &ticket, 1, clock(&mut now))
                .unwrap()
                .unwrap()
                .published
        );
        for i in [1, 2] {
            let t = worker.pending(&view).unwrap().unwrap();
            assert!(
                worker
                    .run(&mut view, &t, usize::MAX, clock(&mut now))
                    .unwrap()
                    .unwrap()
                    .published
            );
            assert_eq!(snap(view.state()), row["wakes"][i], "wake {i}");
        }
        view.dispatch(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&edit)),
            ..Default::default()
        }])
        .unwrap();
        assert!(worker.pending(&view).unwrap().is_none());
        assert_eq!(snap(view.state()), row["wakes"][3], "append");
        assert_eq!(snap(&state), row["installed"]);
    }
}

#[test]
fn sql_job_stages_match_pinned_stops_and_resume_to_eof() {
    let rows: Vec<Value> = serde_json::from_str(include_str!("fixtures/sql_worker.json")).unwrap();
    for row in rows {
        let lang = SqlDialect::StandardSql.language();
        let doc = row["prefix"].as_str().unwrap().to_string()
            + &row["part"]
                .as_str()
                .unwrap()
                .repeat(row["repeat"].as_u64().unwrap() as usize)
            + row["tail"].as_str().unwrap();
        let units = doc.encode_utf16().collect::<Vec<_>>();
        let mut job = lang.utf16_parse_job(units.clone(), false, None);
        for stop in row["stops"].as_array().unwrap() {
            let cut = stop[0].as_u64().unwrap() as usize;
            let output = loop {
                if let Some(out) = job.advance(cut, 13).unwrap() {
                    break out;
                }
            };
            assert_eq!(
                shape(output.tree()),
                stop[1],
                "part {:?} at {cut}",
                row["part"]
            );
            if !output.complete && row["installed"][0] == cut {
                assert_eq!(shape(output.tree()), row["installed"][1]);
            }
        }
    }
}
