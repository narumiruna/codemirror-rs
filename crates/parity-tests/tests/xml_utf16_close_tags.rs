use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering::Relaxed},
};

use codemirror_rs::{
    AnnotationType, Assoc, ConfigurationError, EditError, SyntaxError, Transaction,
    language::{
        lezer::{LANGUAGE_DATA, LanguageFacet},
        xml::auto_close_tags_utf16,
    },
    language_data::{json_language, xml_language},
    utf16::{
        CandidateFilterResult, ChangePermission, EditorSelection, EditorState, Extension,
        Precedence, SelectionRange, StateConfig, StateField, Text, TextInput, TransactionExtension,
    },
};
use serde_json::{Value, json};

#[test]
fn direct_xml_input_matches_pinned_utf16_close_tags() {
    let xml = xml_language();
    let strict = xml.configure(Some(true), None).utf16_extension();
    let custom = LanguageFacet::new(None);
    let other_data = xml
        .with_node_props(
            &[LANGUAGE_DATA.add(move |row| row.is_top().then(|| Some(custom.clone())))],
        )
        .utf16_extension();
    let json = json_language();
    let spoofed = json
        .with_node_props(&[
            LANGUAGE_DATA.add(move |row| row.is_top().then(|| Some(xml.data_facet().clone())))
        ])
        .utf16_extension();
    for line in include_str!("fixtures/xml_utf16_close_tags.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = &row["name"];
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let ranges: Vec<[usize; 2]> = serde_json::from_value(row["ranges"].clone()).unwrap();
        let main = serde_json::from_value(row["main"].clone()).unwrap();
        let selection = EditorSelection::new(
            ranges
                .into_iter()
                .map(|[anchor, head]| SelectionRange::new(anchor, head))
                .collect(),
            main,
        )
        .unwrap();
        let sep: Vec<u16> = serde_json::from_value(row["separator"].clone()).unwrap();
        let modes = match row["mode"].as_str().unwrap() {
            "xml" => xml.utf16_extension(),
            "strict" => strict.clone(),
            "otherData" => other_data.clone(),
            "none" => Extension::default(),
            "shadowed" | "spoofed" => {
                let winning = if row["mode"] == "spoofed" {
                    spoofed.clone()
                } else {
                    json.utf16_extension()
                };
                Extension::group([strict.clone(), winning.with_precedence(Precedence::High)])
            }
            mode => panic!("unknown language mode: {mode}"),
        };
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            selection,
            Extension::group([
                modes,
                StateConfig::new(&sep, row["multiple"].as_bool().unwrap())
                    .with_read_only(row["readOnly"].as_bool().unwrap())
                    .into(),
            ]),
        )
        .unwrap_or_else(|e| panic!("{name}: start: {e:?}"));
        let input: Vec<u16> = serde_json::from_value(row["input"].clone()).unwrap();
        let outcome = match auto_close_tags_utf16(&state, &input) {
            Ok(None) => Value::Null,
            Err(EditError::Configuration(ConfigurationError::StrictSyntax(
                SyntaxError::UnexpectedToken { offset, .. },
            ))) => json!({"strictOffset": offset}),
            Err(EditError::InvalidSelection) => json!({"invalidSelection": true}),
            Err(error) => panic!("{name}: plan: {error:?}"),
            Ok(Some(plan)) => {
                let changes: Vec<_> = plan
                    .changes
                    .iter_changes(false)
                    .map(|(old, _, insert)| json!([old.start, old.end, insert.to_lines()]))
                    .collect();
                let tr = state
                    .prepare_transaction(&[plan.as_spec()])
                    .and_then(|candidate| candidate.apply())
                    .unwrap_or_else(|e| panic!("{name}: acceptance: {e:?}"));
                assert!(
                    tr.annotation(Transaction::time_annotation()).is_some(),
                    "{name}"
                );
                assert!(tr.is_user_event("input"), "{name}");
                assert_eq!(tr.inverse.apply(tr.state.text()).unwrap(), doc, "{name}");
                let after = &tr.state;
                let ranges: Vec<_> = after
                    .selection()
                    .ranges()
                    .iter()
                    .map(|r| {
                        let assoc = match r.assoc() {
                            Some(Assoc::Before) => -1,
                            Some(Assoc::After) => 1,
                            None => 0,
                        };
                        json!([r.anchor(), r.head(), assoc, r.bidi_level(), r.goal_column()])
                    })
                    .collect();
                json!({"lines": after.text().to_lines(),
                    "rendered": after.slice_doc(0..after.text().len()).unwrap(),
                    "ranges": ranges, "main": after.selection().main_index(), "changes": changes,
                    "event": tr.annotation(Transaction::user_event_annotation()),
                    "scroll": tr.scroll_into_view})
            }
        };
        assert_eq!(outcome, row["outcome"], "{name}");
    }
}

#[test]
fn xml_preview_runs_no_hooks_and_acceptance_resolves_the_combined_edit_once() {
    for deny in [false, true] {
        let [change, filter, extend, update] =
            std::array::from_fn(|_| Arc::new(AtomicUsize::new(0)));
        let mark = AnnotationType::<bool>::new();
        let field = StateField::new(|_| Ok(()), {
            let update = update.clone();
            move |_, _| {
                update.fetch_add(1, Relaxed);
                Ok(())
            }
        });
        let config = StateConfig::default()
            .with_field(&field)
            .with_change_filter({
                let change = change.clone();
                move |state, plan| {
                    change.fetch_add(1, Relaxed);
                    assert!(plan.is_user_event("input.complete"));
                    assert_eq!(
                        plan.new_doc(state).unwrap().to_units(),
                        [60, 97, 62, 60, 47, 97, 62]
                    );
                    if deny {
                        ChangePermission::Reject
                    } else {
                        ChangePermission::Allow
                    }
                }
            })
            .with_candidate_filter({
                let filter = filter.clone();
                move |candidate| {
                    filter.fetch_add(1, Relaxed);
                    assert_eq!(candidate.plan().changes.is_empty(), deny);
                    Ok(CandidateFilterResult::Keep)
                }
            })
            .with_transaction_extender({
                let extend = extend.clone();
                let mark = mark.clone();
                move |_, plan| {
                    extend.fetch_add(1, Relaxed);
                    assert!(plan.scroll_into_view);
                    TransactionExtension {
                        annotations: vec![mark.of(true)],
                        ..TransactionExtension::default()
                    }
                }
            });
        let extension = Extension::group([xml_language().utf16_extension(), config.into()]);
        let state = EditorState::new_with_extensions(
            TextInput::Units(&[60, 97]),
            EditorSelection::single(2, 2),
            extension.clone(),
        )
        .unwrap();
        let no_close = EditorState::new_with_extensions(
            TextInput::Units(&[60, 97, 62, 60, 47, 97, 62]),
            EditorSelection::single(3, 3),
            extension,
        )
        .unwrap();
        assert!(auto_close_tags_utf16(&no_close, &[62]).unwrap().is_none());
        drop(auto_close_tags_utf16(&state, &[62]).unwrap().unwrap());
        let plan = auto_close_tags_utf16(&state, &[62]).unwrap().unwrap();
        let counts = || [&change, &filter, &extend, &update].map(|calls| calls.load(Relaxed));
        assert_eq!(counts(), [0; 4]);
        let accepted = state
            .prepare_transaction(&[plan.as_spec()])
            .unwrap()
            .apply()
            .unwrap();
        assert_eq!(counts(), [1; 4]);
        assert!(accepted.is_user_event("input.complete"));
        assert!(accepted.scroll_into_view);
        assert_eq!(accepted.annotation(&mark), Some(&true));
        assert_eq!(accepted.doc_changed(), !deny);
        assert_eq!(state.text().to_units(), [60, 97]);
        assert_eq!(accepted.state.text() == state.text(), deny);
    }
}
