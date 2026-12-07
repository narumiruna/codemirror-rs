use codemirror_languages::{
    language::wast::{WastUnitSyntax, WastUnitViewport, wast_syntax_utf16},
    language_data::wast_language,
};
use codemirror_state::utf16::{Change, ChangeSet, EditorSelection, EditorState, Text, TextInput};
use codemirror_syntax::SyntaxTree;
use serde_json::{Value, json};
use std::sync::Arc;

fn source() -> Vec<u16> {
    let form = "(func (result i32) (i32.const 7)) ";
    format!(
        "(module {}(export \"tail\"))\n{}",
        form.repeat(160),
        form.repeat(48)
    )
    .encode_utf16()
    .collect()
}
fn syntax(s: &EditorState) -> Arc<WastUnitSyntax> {
    wast_syntax_utf16(s).unwrap().unwrap()
}
fn check<'a>(tree: &'a SyntaxTree, previous: Option<&'a SyntaxTree>, pin: &Value) {
    let step = &pin["step"];
    let hash = |h: u32, x: usize| (h ^ x as u32).wrapping_mul(16777619);
    let mut rows = 0;
    let mut h = 2166136261;
    let mut stack = vec![(0, tree.root())];
    while let Some((d, n)) = stack.pop() {
        let r = n.range();
        h = [
            d,
            usize::from(n.term()),
            r.start,
            r.end,
            usize::from(n.is_packed()),
        ]
        .into_iter()
        .fold(h, hash);
        rows += 1;
        stack.extend(n.children().rev().map(|c| (d + 1, c)));
    }
    assert_eq!(json!([rows, h]), pin["named"], "{step}: named layout");
    let old = previous
        .into_iter()
        .flat_map(|t| t.wast_objects())
        .collect::<Vec<_>>();
    let postorder = |tree: &'a SyntaxTree| {
        let mut rows = Vec::new();
        let mut todo = vec![tree.root()];
        while let Some(n) = todo.pop() {
            rows.push(n);
            todo.extend(n.children());
        }
        rows.reverse();
        rows
    };
    let records = postorder(tree);
    let old_records = previous.map(postorder).unwrap_or_default();
    let mut shared = Vec::new();
    let mut physical = Vec::new();
    for (i, v) in tree.wast_objects().enumerate() {
        let words = if v.term().is_none() {
            v.words()
                .iter()
                .flatten()
                .fold(2166136261, |h, &x| hash(h, usize::from(x)))
        } else {
            0
        };
        let r = v.range();
        physical.push(json!([
            v.depth(),
            v.term().map_or(-1, i32::from),
            r.start,
            r.end,
            words
        ]));
        if let Some(j) = old.iter().position(|o| v.same_object(o)) {
            shared.push([i, j]);
            assert_eq!(v.records().len(), old[j].records().len());
            for (new, old) in v.records().zip(old[j].records()) {
                assert!(records[new].shares_record(old_records[old]));
            }
        }
    }
    assert_eq!(json!(physical), pin["physical"], "{step}: physical layout");
    assert_eq!(
        json!(shared),
        pin["shared"],
        "{step}: actual object identities"
    );
}
fn edit(s: &EditorState, p: &Value) -> EditorState {
    let from = p["from"].as_u64().unwrap() as usize;
    let len = p["len"].as_u64().unwrap() as usize;
    let units = p["insert"]
        .as_str()
        .unwrap()
        .encode_utf16()
        .collect::<Vec<_>>();
    let c = ChangeSet::of(
        s.text().len(),
        [Change::new(
            from..from + len,
            Text::from_units(&units).unwrap(),
        )],
    )
    .unwrap();
    s.update(&c, None).unwrap().state
}
fn check_mixed(lang: &codemirror_languages::language_data::WastLanguage, pins: &[Value]) {
    let mut large = source();
    large.extend(
        "(func (result i32) (i32.const 7)) "
            .repeat(352)
            .encode_utf16(),
    );
    let mut worker = WastUnitViewport::default();
    let cold = EditorState::new_with_extensions(
        TextInput::Units(&large),
        EditorSelection::single(0, 0),
        lang.stock_viewport_extension_utf16(1.try_into().unwrap()),
    )
    .unwrap();
    let seed = worker
        .force(&cold, large.len(), large.len())
        .unwrap()
        .unwrap()
        .state;
    let baseline = syntax(&seed);
    check(baseline.tree().raw(), None, &pins[0]);
    let edited = edit(&seed, &pins[1]);
    let partial = worker
        .force(&edited, 3000, large.len())
        .unwrap()
        .unwrap()
        .state;
    let head = syntax(&partial);
    check(head.tree().raw(), Some(baseline.tree().raw()), &pins[1]);
    let done = worker
        .force(&partial, edited.text().len(), large.len())
        .unwrap()
        .unwrap()
        .state;
    let done = syntax(&done);
    check(done.tree().raw(), Some(head.tree().raw()), &pins[2]);
    let mut prior = pins[2].clone();
    prior["shared"] = prior["prior"].clone();
    check(done.tree().raw(), Some(baseline.tree().raw()), &prior);
}

fn check_bytes(lang: &codemirror_languages::language_data::WastLanguage, pins: &[Value]) {
    use codemirror_languages::language_data::{
        attached_language_snapshot, viewport::WastViewportExt,
    };
    use codemirror_state::{Change, ChangeSet, EditorState, Transaction};
    use codemirror_view::view::EditorView;
    let source = format!(
        ";; 🦀\r\n{}",
        String::from_utf16(&source()).unwrap().replace('\n', "\r\n")
    );
    let mut direct = EditorState::with_extensions(source.as_str(), lang.extension()).unwrap();
    let mut view = EditorView::new(
        EditorState::with_extensions(source.as_str(), lang.viewport_extension().unwrap()).unwrap(),
    );
    let h = |rows: Vec<[usize; 4]>| {
        json!([
            rows.len(),
            rows.iter()
                .flatten()
                .fold(2166136261u32, |h, &x| (h ^ x as u32).wrapping_mul(16777619))
        ])
    };
    for pin in pins {
        if let Some(from) = pin["from"].as_u64() {
            let from = from as usize;
            let len = pin["len"].as_u64().unwrap() as usize;
            let tr = || {
                Transaction::new(
                    ChangeSet::single(Change::new(
                        from..from + len,
                        pin["insert"].as_str().unwrap(),
                    ))
                    .unwrap(),
                )
            };
            direct.update(tr()).unwrap();
            view.update(tr(), (), |_| (None, ())).unwrap();
        }
        let mut rows = Vec::new();
        let snapshot = attached_language_snapshot(&direct).unwrap();
        let codemirror_languages::language_data::NativeSyntax::Wast(doc) = snapshot.syntax() else {
            panic!("expected WAST")
        };
        let mut todo = vec![(0, doc.root())];
        while let Some((d, n)) = todo.pop() {
            rows.push([
                d,
                usize::from(n.node_type().term()),
                n.range().start,
                n.range().end,
            ]);
            todo.extend(n.children().rev().map(|c| (d + 1, c)));
        }
        assert_eq!(h(rows), pin["eof"], "{} byte EOF", pin["step"]);
        let stage = view.wast_syntax_tree(0).unwrap();
        assert_eq!(
            json!(stage.parsed_to),
            pin["through"],
            "{} byte coverage",
            pin["step"]
        );
        let mut rows = Vec::new();
        let mut todo = vec![(0, stage.tree.root())];
        while let Some((d, n)) = todo.pop() {
            rows.push([d, usize::from(n.term()), n.range().start, n.range().end]);
            todo.extend(n.children().rev().map(|c| (d + 1, c)));
        }
        assert_eq!(h(rows), pin["stock"], "{} byte stock stage", pin["step"]);
    }
}
#[test]
fn balanced_repeats_keep_their_pinned_tree_and_buffer_objects() {
    let pins = include_str!("fixtures/wast_repeat_publication.jsonl")
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(pins.len(), 34);
    for group in pins.as_chunks::<17>().0 {
        let [
            seed,
            one,
            stage,
            two,
            cold,
            delete,
            stock,
            first_stage,
            second_stage,
            done_stage,
            replaced,
        ] = &group[..11]
        else {
            unreachable!()
        };
        let lang = wast_language().configure(seed["strict"].as_bool(), None);
        check_bytes(&lang, &group[11..14]);
        check_mixed(&lang, &group[14..]);
        let mut published = EditorState::new_with_extensions(
            TextInput::Units(&source()),
            EditorSelection::single(0, 0),
            lang.stock_viewport_extension_utf16(10_000.try_into().unwrap()),
        )
        .unwrap();
        let mut previous = None::<Arc<WastUnitSyntax>>;
        for (row, change) in [
            (stock, None),
            (first_stage, Some(one)),
            (second_stage, Some(two)),
            (replaced, None),
        ] {
            if let Some(change) = change {
                published = edit(&published, change);
            } else if previous.is_some() {
                let c = ChangeSet::of(
                    published.text().len(),
                    [Change::new(
                        0..published.text().len(),
                        published.text().clone(),
                    )],
                )
                .unwrap();
                published = published.update(&c, None).unwrap().state;
            }
            let snapshot = syntax(&published);
            assert_eq!(json!(snapshot.parsed_to()), row["cutoff"]);
            check(
                snapshot.tree().raw(),
                previous.as_deref().map(|s| s.tree().raw()),
                row,
            );
            previous = Some(snapshot);
            if row["step"] == "stock-second" {
                published = WastUnitViewport::default()
                    .force(
                        &published,
                        published.text().len(),
                        published.text().len() + 1,
                    )
                    .unwrap()
                    .unwrap()
                    .state;
                let done = syntax(&published);
                check(
                    done.tree().raw(),
                    Some(previous.as_ref().unwrap().tree().raw()),
                    done_stage,
                );
                previous = Some(done);
            }
        }
        for job in [false, true] {
            let ext = if job {
                lang.viewport_extension_utf16()
            } else {
                lang.utf16_extension()
            };
            let initial = EditorState::new_with_extensions(
                TextInput::Units(&source()),
                EditorSelection::single(0, 0),
                ext,
            )
            .unwrap();
            let mut worker = WastUnitViewport::default();
            let finish = |worker: &mut WastUnitViewport, s: EditorState| {
                if job {
                    worker
                        .force(&s, s.text().len(), s.text().len() + 1)
                        .unwrap()
                        .unwrap()
                        .state
                } else {
                    s
                }
            };
            let initial = finish(&mut worker, initial);
            let orig = syntax(&initial);
            check(orig.tree().raw(), None, seed);
            let deleted = finish(&mut worker, edit(&initial, delete));
            check(
                syntax(&deleted).tree().raw(),
                Some(orig.tree().raw()),
                delete,
            );
            let first = finish(&mut worker, edit(&initial, one));
            let warm = syntax(&first);
            check(warm.tree().raw(), Some(orig.tree().raw()), one);
            let mut second = edit(&first, two);
            if job {
                let cutoff = stage["cutoff"].as_u64().unwrap() as usize;
                let (rounds, staged) = worker.ensure(&second, cutoff, 1).unwrap();
                assert_eq!(rounds, 1);
                let staged = staged.expect("one repeat jump crosses the cutoff");
                assert_eq!(staged.parsed_to(), cutoff);
                assert!(!staged.complete());
                check(staged.tree().raw(), Some(warm.tree().raw()), stage);
                assert!(wast_syntax_utf16(&second).unwrap().is_none());
                second = worker
                    .publication_plan(&second)
                    .unwrap()
                    .unwrap()
                    .apply(&second)
                    .unwrap()
                    .state;
                assert!(Arc::ptr_eq(&syntax(&second), &staged));
            }
            let second = finish(&mut worker, second);
            let next = syntax(&second);
            check(next.tree().raw(), Some(warm.tree().raw()), two);
            let independent = EditorState::new_with_extensions(
                TextInput::Text(second.text()),
                EditorSelection::single(0, 0),
                lang.utf16_extension(),
            )
            .unwrap();
            check(
                syntax(&independent).tree().raw(),
                Some(next.tree().raw()),
                cold,
            );
            check(orig.tree().raw(), None, seed);
            assert!(Arc::ptr_eq(&syntax(&first), &warm));
        }
    }
}
