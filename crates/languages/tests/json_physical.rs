use codemirror_languages::{
    language::{
        json::{JsonUnitViewport, json_syntax_utf16},
        markdown::{
            MarkdownConfig, MarkdownJsonFence, markdown_code_worker_utf16, markdown_syntax_utf16,
            markdown_utf16_with_json_fence,
        },
    },
    language_data::json_language,
};
use codemirror_state::utf16::{
    Change, ChangeSet, ChangeSpec, EditorSelection, EditorState, Text, TextInput,
    TransactionChanges, TransactionSpec,
};
use codemirror_syntax::{SyntaxTree, session::PhysicalFragments};
use codemirror_view::view::utf16::{EditorView, Viewport};
use serde_json::{Value, json};

fn pin(mode: &str) -> Value {
    include_str!("fixtures/json_physical.jsonl")
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .find(|r| r["mode"] == mode)
        .unwrap()
}

fn case(mode: &str) -> (String, Value) {
    let pin = pin(mode);
    let md = mode == "markdown";
    let sep = if md { "\n> " } else { "\n" };
    let mut doc = format!(
        "{}[{sep}{}null]{}",
        if md { "head\n\n> ```json\n> " } else { "" },
        format!("{}{sep}", pin["item"].as_str().unwrap()).repeat(19),
        if md { "\n> ```\n" } else { "" }
    );
    if mode == "recovery" {
        doc = doc.replacen("\"x\":3", "\"x\":3,", 1);
    }
    assert_eq!(doc.len(), num(&pin["originalLength"]));
    doc.insert_str(num(&pin["gapAt"]), pin["hole"].as_str().unwrap());
    (doc, pin)
}
fn num(v: &Value) -> usize {
    v.as_u64().unwrap() as usize
}
fn text(s: &str) -> Text {
    Text::from_units(&s.encode_utf16().collect::<Vec<_>>()).unwrap()
}
fn change(row: &Value) -> Option<(usize, usize, String)> {
    serde_json::from_value(row["change"].clone()).unwrap()
}
struct Sum(u32, u32);
impl Default for Sum {
    fn default() -> Self {
        Self(0, 2166136261)
    }
}
impl Sum {
    fn row(&mut self, words: impl IntoIterator<Item = usize>) {
        self.0 += 1;
        for n in words {
            self.1 = (self.1 ^ n as u32).wrapping_mul(16777619);
        }
    }
    fn get(self) -> Value {
        json!([self.0, self.1])
    }
}
fn check<'a>(tree: &SyntaxTree, history: impl Iterator<Item = &'a SyntaxTree>, row: &Value) {
    assert_eq!(tree.root().range().end, num(&row["end"]), "end");
    let mut named = Sum::default();
    let mut errors = Vec::new();
    let mut todo = vec![(0, tree.root())];
    while let Some((d, n)) = todo.pop() {
        let r = n.range();
        named.row([
            d,
            usize::from(n.term()),
            r.start,
            r.end,
            usize::from(n.is_packed()),
        ]);
        if n.is_error() {
            errors.push([r.start, r.end]);
        }
        todo.extend(n.children().rev().map(|c| (d + 1, c)));
    }
    assert_eq!(json!(errors), row["errors"], "recovery");
    assert_eq!(named.get(), row["named"], "named geometry");
    let objects: Vec<_> = tree.wast_objects().collect();
    let mut layout = Sum::default();
    let mut words = Sum::default();
    for o in &objects {
        layout.row([
            o.depth(),
            o.term().map_or(usize::MAX, usize::from),
            o.range().start,
            o.range().end,
            o.lookahead(),
        ]);
        for w in o.words() {
            words.row(w.map(usize::from));
        }
    }
    assert_eq!(layout.get(), row["layout"], "physical layout");
    assert_eq!(words.get(), row["words"], "buffer words");
    for (k, old) in history.enumerate() {
        let mut shares = Sum::default();
        for (i, o) in objects.iter().enumerate() {
            if let Some(j) = old.wast_objects().position(|p| p.same_object(o)) {
                shares.row([i, j]);
            }
        }
        assert_eq!(shares.get(), row["shares"][k], "source {k}");
    }
}
fn jobs(mode: &str, strict: bool) {
    let (doc, pin) = case(mode);
    let mut input = text(&doc);
    let mut set = PhysicalFragments::default();
    let mut history = Vec::new();
    for row in pin["rows"].as_array().unwrap() {
        if let Some((at, n, insert)) = change(row) {
            let changes =
                ChangeSet::of(input.len(), [Change::new(at..at + n, text(&insert))]).unwrap();
            input = changes.apply(&input).unwrap();
            set = set.apply_changes(
                changes.desc().gaps(),
                changes.length(),
                changes.new_length(),
            );
        }
        let ranges: Vec<_> = row["ranges"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| num(&r[0])..num(&r[1]))
            .collect();
        let lang = json_language().configure(Some(strict), None);
        let mut job = lang
            .parse_job_utf16_ranges(input.to_units(), &ranges)
            .unwrap();
        job.use_fragments(&set);
        let stop = row["target"].as_u64().map_or(input.len(), |n| n as usize);
        let output = loop {
            let step = job.advance(stop, 53).unwrap();
            if let Some(out) = step.output {
                break out;
            }
            assert_eq!(step.rounds, 53);
        };
        check(
            output.tree.raw(),
            history
                .iter()
                .map(codemirror_languages::language::lezer::SyntaxTree::raw),
            row,
        );
        set = set.add_tree(output.tree.raw());
        history.push(output.tree);
    }
}
#[test]
fn mixed_generation_ranged_jobs() {
    for strict in [false, true] {
        jobs("job", strict);
    }
}
#[test]
fn physical_jobs_after_repair() {
    jobs("recovery", false);
}

#[test]
fn strict_jobs_only_bypass_repair_inside_a_verified_reused_object() {
    let pin = pin("cross-mode");
    let source = text(&format!(
        "[{{\"v\":[{}?]}},{{\"q\":1}}]",
        "12,34,".repeat(950)
    ));
    let parse = |strict, doc: &Text, fragments: &PhysicalFragments| {
        let mut job = json_language()
            .configure(Some(strict), None)
            .parse_job_utf16(doc);
        job.use_fragments(fragments);
        job.advance(doc.len(), usize::MAX)
            .map(|step| step.output.unwrap().tree)
    };
    let empty = PhysicalFragments::default();
    let seed = parse(false, &source, &empty).unwrap();
    check(seed.raw(), std::iter::empty(), &pin["rows"][0]);
    let set = empty.add_tree(seed.raw());
    let warm = parse(true, &source, &set).unwrap();
    check(warm.raw(), std::iter::once(seed.raw()), &pin["rows"][1]);
    let marker = codemirror_languages::language::lezer::NodeProp::new();
    let strict = json_language().configure(Some(true), None);
    for row in pin["configs"].as_array().unwrap() {
        let name = row["name"].as_str().unwrap().to_owned();
        let configured =
            strict.with_node_props(&[marker.add(move |r| (r.name() == name).then_some(1usize))]);
        let mut job = configured.parse_job_utf16(&source);
        job.use_fragments(&set);
        let tree = job
            .advance(source.len(), usize::MAX)
            .unwrap()
            .output
            .unwrap()
            .tree;
        check(tree.raw(), std::iter::once(seed.raw()), row);
        let again = parse(true, &source, &empty.add_tree(tree.raw())).unwrap();
        check(
            again.raw(),
            [seed.raw(), tree.raw()].into_iter(),
            &row["second"],
        );
        for (tree, oracle) in [(&tree, row), (&again, &row["second"])] {
            let mut props = Sum::default();
            let mut todo = vec![tree.root()];
            while let Some(n) = todo.pop() {
                props.row([
                    usize::from(n.term()),
                    n.range().start,
                    n.range().end,
                    n.prop(&marker).copied().unwrap_or(0),
                ]);
                todo.extend(n.children().rev());
            }
            assert_eq!(props.get(), oracle["props"], "mixed configured rows");
        }
    }
    let different = strict.with_node_props(&[marker.add(|_| Some(1usize))]);
    let mut job = different.parse_job_utf16(&source);
    job.use_fragments(&set);
    assert!(
        matches!(job.advance(source.len(),usize::MAX),Err(codemirror_syntax::ParseError::UnexpectedToken{offset,..}) if offset==num(&pin["different"]))
    );
    let at = num(&pin["cold"]);
    let change = ChangeSet::of(source.len(), [Change::new(at..at + 1, text("!"))]).unwrap();
    let cut = set.apply_changes(change.desc().gaps(), change.length(), change.new_length());
    assert!(
        matches!(parse(true,&change.apply(&source).unwrap(),&cut),Err(codemirror_syntax::ParseError::UnexpectedToken{offset,..}) if offset==num(&pin["interior"]))
    );
    let changes = ChangeSet::of(
        source.len(),
        [Change::new(source.len()..source.len(), text(" "))],
    )
    .unwrap();
    let moved = set.apply_changes(
        changes.desc().gaps(),
        changes.length(),
        changes.new_length(),
    );
    for (doc, fragments, key) in [
        (&source, &empty, "cold"),
        (&changes.apply(&source).unwrap(), &moved, "edited"),
    ] {
        assert!(
            matches!(parse(true,doc,fragments),Err(codemirror_languages::language::lezer::ParseError::UnexpectedToken{offset,..}) if offset==num(&pin[key]))
        );
    }
}

#[test]
fn unrelated_grammar_with_the_same_source_cannot_seed_json() {
    use codemirror_languages::{
        language::xml::{XmlUnitViewport, xml_syntax_utf16},
        language_data::xml_language,
    };
    let doc = text(&format!("<root>{}</root>", "<child/>".repeat(700)));
    let state = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(0, 0),
        xml_language().stock_viewport_extension_utf16(1.try_into().unwrap()),
    )
    .unwrap();
    let state = XmlUnitViewport::default()
        .force(&state, doc.len(), usize::MAX)
        .unwrap()
        .unwrap()
        .state;
    let syntax = xml_syntax_utf16(&state).unwrap().unwrap();
    let donors = PhysicalFragments::default().add_tree(syntax.tree().raw());
    assert!(!donors.is_empty());
    assert!(!json_language().parse_job_utf16(&doc).use_fragments(&donors));
}

#[test]
fn strict_mounted_error_after_initialization_keeps_the_published_snapshot() {
    let pin = pin("strict-mount");
    let doc = text(&format!(
        "head\n\n> ```json\n> [\n{}>   ?\n> ]\n> ```",
        ">   22,\n".repeat(670)
    ));
    let ext = markdown_utf16_with_json_fence(
        MarkdownConfig::default(),
        MarkdownJsonFence::new("json", json_language().configure(Some(true), None)),
    );
    let state =
        EditorState::new_with_extensions(TextInput::Text(&doc), EditorSelection::single(0, 0), ext)
            .unwrap();
    let saved = markdown_syntax_utf16(&state).unwrap().unwrap();
    assert_eq!(saved.parsed_to(), num(&pin["coverage"]));
    let mut view = EditorView::new(state);
    let worker = markdown_code_worker_utf16();
    let ticket = worker.pending(&view).unwrap().unwrap();
    let error = worker
        .run(&mut view, &ticket, usize::MAX, ())
        .err()
        .unwrap();
    assert!(
        matches!(error,codemirror_state::EditError::Configuration(codemirror_state::ConfigurationError::StrictSyntax(codemirror_syntax::ParseError::UnexpectedToken{offset,..})) if offset==num(&pin["idleError"]))
    );
    assert!(std::sync::Arc::ptr_eq(
        &saved,
        &markdown_syntax_utf16(view.state()).unwrap().unwrap()
    ));
}

#[test]
fn ranged_donor_verifies_units_and_excluded_ranges_on_each_fork() {
    let (doc, pin) = case("job");
    let start = num(&pin["gapAt"]);
    let ranges = [
        0..start,
        start + pin["hole"].as_str().unwrap().len()..doc.len(),
    ];
    let units: Vec<_> = doc.encode_utf16().collect();
    let parse = |input: Vec<u16>, spans: &[std::ops::Range<usize>], set: &PhysicalFragments| {
        let mut job = json_language()
            .parse_job_utf16_ranges(input, spans)
            .unwrap();
        let used = job.use_fragments(set);
        (
            used,
            job.advance(usize::MAX, usize::MAX)
                .unwrap()
                .output
                .unwrap()
                .tree,
        )
    };
    let (_, seed) = parse(units.clone(), &ranges, &PhysicalFragments::default());
    let set = PhysicalFragments::default().add_tree(seed.raw());
    let mut other = units.clone();
    other[start] = 0xd800;
    let (used, warm) = parse(other.clone(), &ranges, &set);
    assert!(
        used && seed
            .raw()
            .wast_objects()
            .any(|a| warm.raw().wast_objects().any(|b| b.same_object(&a)))
    );
    let mut changed = other.clone();
    changed[start - 1] = 0xdc00;
    assert!(!parse(changed, &ranges, &set).0);
    assert!(!parse(other, std::slice::from_ref(&(0..doc.len())), &set).0);
    assert!(parse(units, &ranges, &set).0);
}
fn coverage(state: &EditorState, md: bool) -> usize {
    if md {
        markdown_syntax_utf16(state).unwrap().unwrap().parsed_to()
    } else {
        json_syntax_utf16(state).unwrap().unwrap().parsed_to()
    }
}
fn attached(md: bool, timed: bool) {
    let mode = if md { "markdown" } else { "attachment" };
    let (doc, pin) = case(mode);
    let ext = if md {
        markdown_utf16_with_json_fence(
            MarkdownConfig::default(),
            MarkdownJsonFence::new("json", json_language().clone()),
        )
    } else if timed {
        json_language().timed_viewport_extension_utf16(|| 0)
    } else {
        json_language().stock_viewport_extension_utf16(100000.try_into().unwrap())
    };
    let mut view = EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Text(&text(&doc)),
            EditorSelection::single(0, 0),
            ext,
        )
        .unwrap(),
    );
    let mut worker = JsonUnitViewport::default();
    let mut history = Vec::new();
    let rows = pin["rows"].as_array().unwrap();
    for row in rows {
        match row["action"].as_str().unwrap() {
            "scroll-edit" => {
                let target = num(&row["target"]);
                view.set_viewport(Viewport::new(view.state().text(), 0..target, []).unwrap())
                    .unwrap();
            }
            "ensure" => {
                let old = view.state().clone();
                let len = old.text().len();
                if md {
                    let worker = markdown_code_worker_utf16();
                    let ticket = worker.pending(&view).unwrap().unwrap();
                    assert!(
                        !worker
                            .run(&mut view, &ticket, 1, ())
                            .unwrap()
                            .unwrap()
                            .published
                    );
                    assert_eq!(coverage(&old, md), coverage(view.state(), md));
                    let ticket = worker.pending(&view).unwrap().unwrap();
                    assert!(
                        worker
                            .run(&mut view, &ticket, usize::MAX, ())
                            .unwrap()
                            .unwrap()
                            .published
                    );
                } else {
                    assert!(worker.ensure(&old, len, usize::MAX).unwrap().1.is_some());
                    assert_eq!(coverage(&old, md), coverage(view.state(), md));
                    let plan = worker.publication_plan(&old).unwrap().unwrap();
                    view.dispatch(&[plan.as_spec()]).unwrap();
                }
            }
            _ => {}
        }
        if let Some((at, n, insert)) = change(row) {
            view.dispatch(&[TransactionSpec {
                changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                    range: at..at + n,
                    insert: TextInput::Text(&text(&insert)),
                }])),
                ..Default::default()
            }])
            .unwrap();
        }
        assert_eq!(
            coverage(view.state(), md),
            num(&row["coverage"]),
            "{mode}: {}",
            row["action"]
        );
        history.push(view.state().clone());
    }
    if md {
        let snaps: Vec<_> = history
            .iter()
            .map(|s| markdown_syntax_utf16(s).unwrap().unwrap())
            .collect();
        for (i, s) in snaps.iter().enumerate() {
            check(
                s.json_overlays()[0].tree().raw(),
                snaps[..i].iter().map(|p| p.json_overlays()[0].tree().raw()),
                &rows[i],
            );
        }
    } else {
        let snaps: Vec<_> = history
            .iter()
            .map(|s| json_syntax_utf16(s).unwrap().unwrap())
            .collect();
        for (i, s) in snaps.iter().enumerate() {
            check(
                s.tree().raw(),
                snaps[..i].iter().map(|p| p.tree().raw()),
                &rows[i],
            );
        }
    }
}
#[test]
fn an_ordinary_transaction_can_use_private_work_without_changing_old_syntax() {
    let pin = pin("private");
    let rows = pin["rows"].as_array().unwrap();
    let (doc, _) = case("attachment");
    let state = EditorState::new_with_extensions(
        TextInput::Text(&text(&doc)),
        EditorSelection::single(0, 0),
        json_language().stock_viewport_extension_utf16(100000.try_into().unwrap()),
    )
    .unwrap();
    let original = json_syntax_utf16(&state).unwrap().unwrap();
    check(original.tree().raw(), std::iter::empty(), &rows[0]);
    let mut worker = JsonUnitViewport::default();
    let (_, ready) = worker.ensure(&state, doc.len(), usize::MAX).unwrap();
    let ready = ready.unwrap();
    let mut observer = JsonUnitViewport::default();
    assert!(observer.available(&state, doc.len()).unwrap());
    let (used, private) = observer.ensure(&state, doc.len(), 0).unwrap();
    assert_eq!(used, 0);
    assert!(std::sync::Arc::ptr_eq(&private.unwrap(), &ready));
    check(
        ready.tree().raw(),
        std::iter::once(original.tree().raw()),
        &rows[1],
    );
    let selected = state
        .prepare_transaction(&[TransactionSpec {
            selection: Some(&EditorSelection::single(77, 77)),
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    assert!(std::sync::Arc::ptr_eq(
        &json_syntax_utf16(&selected).unwrap().unwrap(),
        &ready
    ));
    let at = num(&pin["at"]);
    let edited = state
        .update_specs(
            &[ChangeSpec {
                range: at..at + 2,
                insert: TextInput::Units(&[55, 55]),
            }],
            None,
        )
        .unwrap()
        .state;
    let published = json_syntax_utf16(&edited).unwrap().unwrap();
    assert_eq!(published.parsed_to(), num(&pin["coverage"]));
    check(
        published.tree().raw(),
        [original.tree().raw(), ready.tree().raw()].into_iter(),
        &rows[2],
    );
    assert!(std::sync::Arc::ptr_eq(
        &original,
        &json_syntax_utf16(&state).unwrap().unwrap()
    ));
}

#[test]
fn pending_worker_position_sets_the_edit_target_but_not_the_donors() {
    let pin = pin("private");
    let (doc, _) = case("attachment");
    let doc = text(&doc);
    let state = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(0, 0),
        json_language().stock_viewport_extension_utf16(100000.try_into().unwrap()),
    )
    .unwrap();
    let saved = json_syntax_utf16(&state).unwrap().unwrap();
    let mut worker = JsonUnitViewport::default();
    assert!(
        worker
            .ensure(&state, doc.len(), num(&pin["rounds"]))
            .unwrap()
            .1
            .is_none()
    );
    let at = num(&pin["at"]);
    let next = state
        .update_specs(
            &[ChangeSpec {
                range: at..at + 2,
                insert: TextInput::Units(&[55, 55]),
            }],
            None,
        )
        .unwrap()
        .state;
    let published = json_syntax_utf16(&next).unwrap().unwrap();
    assert_eq!(published.parsed_to(), num(&pin["frontier"]));
    check(
        published.tree().raw(),
        std::iter::once(saved.tree().raw()),
        &pin["pending"],
    );
    assert_eq!(saved.parsed_to(), 3000);
}

#[test]
fn initialization_and_edits_sample_the_clock_after_an_incomplete_advance() {
    let pin = pin("timed");
    let rows = pin["rows"].as_array().unwrap();
    let values = |r: &Value| {
        r["times"]
            .as_array()
            .unwrap()
            .iter()
            .map(num)
            .collect::<std::collections::VecDeque<_>>()
    };
    let samples = std::sync::Arc::new(std::sync::Mutex::new(values(&rows[0])));
    let clock = samples.clone();
    let ext = json_language().timed_viewport_extension_utf16(move || {
        clock
            .lock()
            .unwrap()
            .pop_front()
            .expect("extra clock sample") as u64
    });
    let doc = text(&format!("[0,{}null]", "1,".repeat(6000)));
    let mut state =
        EditorState::new_with_extensions(TextInput::Text(&doc), EditorSelection::single(0, 0), ext)
            .unwrap();
    for (i, row) in rows.iter().enumerate() {
        if i != 0 {
            *samples.lock().unwrap() = values(row);
            state = state
                .update_specs(
                    &[ChangeSpec {
                        range: 0..0,
                        insert: TextInput::Units(&[32]),
                    }],
                    None,
                )
                .unwrap()
                .state;
        }
        assert!(samples.lock().unwrap().is_empty());
        let s = json_syntax_utf16(&state).unwrap().unwrap();
        assert_eq!(
            (s.parsed_to(), s.tree().root().range().end),
            (num(&row["coverage"]), num(&row["end"]))
        );
    }
}

#[test]
fn timed_stop_checks_the_deadline_before_closing_the_crossing_token() {
    let doc = text(&format!("[\"{}\",null]", "y".repeat(3600)));
    for row in pin("timed")["crossing"].as_array().unwrap() {
        let times = std::sync::Arc::new(std::sync::Mutex::new(
            row["times"]
                .as_array()
                .unwrap()
                .iter()
                .map(num)
                .collect::<std::collections::VecDeque<_>>(),
        ));
        let clock = times.clone();
        let ext = json_language().timed_viewport_extension_utf16(move || {
            clock.lock().unwrap().pop_front().unwrap() as u64
        });
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            ext,
        )
        .unwrap();
        assert!(times.lock().unwrap().is_empty());
        let s = json_syntax_utf16(&state).unwrap().unwrap();
        assert_eq!(
            (s.parsed_to(), s.tree().root().range().end),
            (num(&row["coverage"]), num(&row["end"]))
        );
    }
}

#[test]
fn interrupted_edit_separates_coverage_from_the_next_token_or_reused_object() {
    let pin = pin("interrupted");
    let doc = text(&format!(
        "[0,{}0,{{\"x\":\"{}\"}},null,0]{}",
        " ".repeat(80),
        "y".repeat(1200),
        " ".repeat(4700)
    ));
    for row in pin["rows"].as_array().unwrap() {
        // The native quota includes one position round for takeTree's close.
        let rounds = num(&row["rounds"]) + 1;
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            json_language().stock_viewport_extension_utf16(rounds.try_into().unwrap()),
        )
        .unwrap();
        let old = JsonUnitViewport::default()
            .force(&state, doc.len(), usize::MAX)
            .unwrap()
            .unwrap()
            .state;
        let edited = old
            .update_specs(
                &[ChangeSpec {
                    range: 1..2,
                    insert: TextInput::Units(&[32, 49]),
                }],
                None,
            )
            .unwrap()
            .state;
        let seed = json_syntax_utf16(&old).unwrap().unwrap();
        let hot = json_syntax_utf16(&edited).unwrap().unwrap();
        assert_eq!(hot.parsed_to(), num(&row["coverage"]));
        check(hot.tree().raw(), std::iter::once(seed.tree().raw()), row);
    }
}
#[test]
fn edit_after_scroll_and_private_publication() {
    attached(false, false);
}
#[test]
fn timed_scroll_edit_and_publication_keep_the_pinned_physical_objects() {
    attached(false, true);
}
#[test]
fn edited_quoted_fence_keeps_verified_physical_children() {
    attached(true, false);
}
